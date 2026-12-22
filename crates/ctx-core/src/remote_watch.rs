//! 開場時看遠端有沒有比較新（F-142，2026-12-23，Rust 才有）。
//!
//! 人在好幾台機器上工作，每場開頭都要自己打一次 `git pull`；忘了打，agent 就從舊版本開工。
//! 開場時在背景 `git fetch`（不等它，開場不變慢），抓完之後的第一個 hook 才看結果：
//! 遠端真的比較新就告訴 agent 一句，沒有就什麼都不說。
//!
//! 只 fetch：不動工作區、不合併、不 push。要不要 pull 照工作區狀態給不同的話——乾淨又能快轉才請它先 pull，
//! 其餘一律先問人。`config.yaml` 的 `session.fetch_on_open: false` 整個關掉。

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::Result;

/// 這麼久還沒抓完（沒網路、要密碼）就算了。
const GIVE_UP: Duration = Duration::from_secs(10 * 60);
/// 剛抓過就不再抓。
const RECENT: Duration = Duration::from_secs(3 * 60);
/// 最多列幾個新 commit 的標題。
const TITLES: usize = 3;

/// 一場等著看結果的會話（`.state/remote_watch/<會話 id>.json`）。
#[derive(Debug, Serialize, Deserialize)]
struct Watch {
    path: String,
    /// `FETCH_HEAD` 的位置（worktree 各有一份）
    fetch_head: PathBuf,
    /// 開始抓的時間（Unix 毫秒）
    since_ms: u64,
    /// 開場時已經說過的那一句；抓完結果一樣就不再說
    told: Option<String>,
}

fn dir(spine_dir: &Path) -> PathBuf {
    spine_dir.join(".state").join("remote_watch")
}

fn file_of(spine_dir: &Path, payload: &Value) -> Option<PathBuf> {
    let id = payload.get("session_id").and_then(Value::as_str)?;
    crate::history::valid_session_id(id).then(|| dir(spine_dir).join(format!("{id}.json")))
}

fn git(path: &Path, args: &[&str]) -> Option<String> {
    let o = Command::new("git")
        .arg("-C")
        .arg(path)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

fn ms(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// `FETCH_HEAD` 寫完的時間；還在抓的時候它是空的。
fn fetched_at(fetch_head: &Path) -> Option<u64> {
    let m = std::fs::metadata(fetch_head).ok()?;
    (m.len() > 0).then(|| m.modified().ok().map(ms)).flatten()
}

/// 開場：回傳現在就知道的落後（上次抓下來的），並起背景 fetch、記下這場等著看結果。
/// 沒有上游分支、設定關掉＝什麼都不做。
pub fn start(spine_dir: &Path, repo: &Path, payload: &Value) -> Option<String> {
    if !crate::config::load(spine_dir).is_ok_and(|c| c.fetch_on_open()) {
        return None;
    }
    git(repo, &["rev-parse", "--abbrev-ref", "@{upstream}"])?;
    let told = note(repo);
    if !crate::exe::background_disabled() {
        let _ = fetch(spine_dir, repo, payload, told.clone());
    }
    told
}

fn fetch(spine_dir: &Path, repo: &Path, payload: &Value, told: Option<String>) -> Result<()> {
    let Some(file) = file_of(spine_dir, payload) else {
        return Ok(());
    };
    let Some(head) = git(repo, &["rev-parse", "--git-path", "FETCH_HEAD"]) else {
        return Ok(());
    };
    let fetch_head = repo.join(head);
    let now = ms(SystemTime::now());
    let recent =
        fetched_at(&fetch_head).filter(|t| now.saturating_sub(*t) < RECENT.as_millis() as u64);
    sweep(spine_dir, now);
    std::fs::create_dir_all(dir(spine_dir))?;
    crate::fsutil::write_atomic(
        &file,
        serde_json::to_string(&Watch {
            path: repo.to_string_lossy().into_owned(),
            fetch_head,
            since_ms: recent.unwrap_or(now),
            told,
        })?
        .as_bytes(),
    )?;
    if recent.is_none() {
        let mut c = Command::new("git");
        c.arg("-C")
            .arg(repo)
            .args(["fetch", "--quiet"])
            // 背景裡沒有人能輸入密碼：要問就直接失敗
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("SSH_ASKPASS_REQUIRE", "never")
            .env("GCM_INTERACTIVE", "never")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        crate::exe::detach(&mut c);
        c.spawn()?;
    }
    Ok(())
}

/// 沒等到結果就結束的會話留下的檔。
fn sweep(spine_dir: &Path, now: u64) {
    let Ok(rd) = std::fs::read_dir(dir(spine_dir)) else {
        return;
    };
    for p in rd.flatten().map(|e| e.path()) {
        let at = std::fs::metadata(&p).and_then(|m| m.modified()).map(ms);
        if at.is_ok_and(|t| now.saturating_sub(t) > GIVE_UP.as_millis() as u64) {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// 抓完了沒；抓完就看一次結果（一場只說一次）。回傳要告訴 agent 的一句，沒有新東西＝None。
pub fn take(spine_dir: &Path, payload: &Value) -> Option<String> {
    let file = file_of(spine_dir, payload)?;
    let w: Watch = serde_json::from_str(&std::fs::read_to_string(&file).ok()?).ok()?;
    let now = ms(SystemTime::now());
    if fetched_at(&w.fetch_head).is_none_or(|t| t < w.since_ms) {
        if now.saturating_sub(w.since_ms) > GIVE_UP.as_millis() as u64 {
            let _ = std::fs::remove_file(&file);
        }
        return None;
    }
    let _ = std::fs::remove_file(&file);
    note(Path::new(&w.path)).filter(|n| w.told.as_ref() != Some(n))
}

/// 本機落後上游時的那一句（只看已經抓下來的）。
pub fn note(repo: &Path) -> Option<String> {
    let up = git(repo, &["rev-parse", "--abbrev-ref", "@{upstream}"])?;
    let counts = git(
        repo,
        &["rev-list", "--left-right", "--count", "HEAD...@{upstream}"],
    )?;
    let mut n = counts.split_whitespace().map(|x| x.parse::<usize>());
    let (ahead, behind) = (n.next()?.ok()?, n.next()?.ok()?);
    if behind == 0 {
        return None;
    }
    let titles = git(
        repo,
        &[
            "log",
            "--format=%s",
            &format!("-{TITLES}"),
            "HEAD..@{upstream}",
        ],
    )?
    .lines()
    .map(|t| format!("「{}」", crate::pystr::take_chars(t, 40)))
    .collect::<Vec<_>>()
    .join("、");
    // 沒追蹤的新檔不擋快轉（真的撞到 git 自己會拒絕）
    let dirty =
        git(repo, &["status", "--porcelain", "--untracked-files=no"]).is_none_or(|s| !s.is_empty());
    let what = match (dirty, ahead) {
        (false, 0) => {
            "工作區乾淨、可以快轉：先 `git pull --ff-only` 再開始，並跟使用者說一聲".to_string()
        }
        (true, 0) => "但工作區有沒 commit 的改動：先告訴使用者，不要自己 stash 或合併".to_string(),
        (_, a) => {
            format!("但本機也有 {a} 個還沒推的 commit（兩邊分岔）：先告訴使用者，不要自己合併")
        }
    };
    Some(format!(
        "遠端 {up} 比本機新 {behind} 個 commit（{titles}{}）。{what}。",
        if behind > TITLES { "…" } else { "" }
    ))
}

/// 交接時的工作區狀態（F-143）：人最常追問的「乾淨嗎、都 push 了嗎」，由工具算好、agent 照唸。
/// 不是 git repo＝None。落後只看已經抓下來的。
pub fn workspace(repo: &Path) -> Option<String> {
    let dirty = git(repo, &["status", "--porcelain"])?.lines().count();
    let files = match dirty {
        0 => "工作區乾淨".to_string(),
        n => format!("{n} 個檔還沒 commit"),
    };
    let pushed = match git(
        repo,
        &["rev-list", "--left-right", "--count", "HEAD...@{upstream}"],
    ) {
        None => "這個分支沒有對應的遠端分支".to_string(),
        Some(c) => {
            let n: Vec<usize> = c
                .split_whitespace()
                .filter_map(|x| x.parse().ok())
                .collect();
            match n[..] {
                [0, 0] => "commit 都推了".into(),
                [a, 0] => format!("{a} 個 commit 還沒 push"),
                [0, b] => format!("遠端比本機新 {b} 個 commit"),
                [a, b] => format!("{a} 個 commit 還沒 push、遠端也新 {b} 個（分岔）"),
                _ => return Some(files),
            }
        }
    };
    Some(format!("{files}；{pushed}"))
}

/// App 會話的 hook（用完工具／你送出訊息）：把這句併進要印的 JSON。`out`＝這次 hook 本來要印的（可能是空的）。
pub fn on_hook(event_name: &str, payload: &Value, target: Option<&str>, out: String) -> String {
    let spine = target
        .map(Path::new)
        .and_then(Path::parent)
        .and_then(Path::parent)
        .and_then(Path::parent);
    let Some(line) = spine.and_then(|d| take(d, payload)) else {
        return out;
    };
    let before = serde_json::from_str::<Value>(&out)
        .ok()
        .and_then(|v| {
            v["hookSpecificOutput"]["additionalContext"]
                .as_str()
                .map(|t| format!("{t}\n\n"))
        })
        .unwrap_or_default();
    json!({"hookSpecificOutput": {"hookEventName": event_name,
           "additionalContext": format!("{before}{line}")}})
    .to_string()
}
