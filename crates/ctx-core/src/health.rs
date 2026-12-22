//! 健康指標（2026-10-10，ideation F-36／N-07；Rust 才有，Python 沒有對應模組）。
//!
//! 功能一個個加上去之後，要能用數字回答「真用幾天下來有沒有用」——量的是**行為有沒有改變**，
//! 不是功能有沒有跑起來：
//! - 交接率：會話結束時有沒有交接（交接 vs hook 記的「沒交接」）
//! - 推薦命中率：反芻推的新料有沒有被讀（引用）或拿來試
//! - 判斷結果記錄率：滿回顧天數的判斷，有幾成記了結果（outcome）
//! - 未結：期間開了幾項、關了幾項、現在逾期幾項
//! - 工具用量：MCP 每次呼叫記在 `.state/metrics.jsonl`（[`record_call`]），算次數、平均毫秒、失敗數與失敗原因（錯誤碼）
//! - 名片覆蓋（F-57）：沒封存的 repo 有幾個寫了介紹／角色、還沒寫的是哪些（只看 registry，不讀 README）
//!
//! 全部只讀檔，不改任何東西。

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use chrono::{Duration, Local, NaiveDateTime};
use serde_json::{json, Value};

use crate::agentapi::{self, event_ref};
use crate::ruminate::{self, LinkStatus};
use crate::spine::{self, EventType};
use crate::Result;

fn metrics_path(spine_dir: &Path) -> PathBuf {
    spine_dir.join(".state").join("metrics.jsonl")
}

/// MCP 每次工具呼叫記一行（`{"at","tool","ms","ok"}`）。寫不進去就算了——紀錄不能擋住工具。
pub fn record_call(spine_dir: &Path, tool: &str, ms: u128, ok: bool) {
    record_call_with(spine_dir, tool, ms, ok, None);
}

/// 同 [`record_call`]，失敗時多記錯誤碼（`"error":"cross_scope"`…）——health 才說得出失敗是為什麼
/// （2026-10-21 之前只有失敗數，handoff 失敗 3 次查不出原因）。
pub fn record_call_with(spine_dir: &Path, tool: &str, ms: u128, ok: bool, error: Option<&str>) {
    let p = metrics_path(spine_dir);
    if let Some(parent) = p.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut line = json!({
        "at": Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        "tool": tool, "ms": ms as u64, "ok": ok,
    });
    if let Some(code) = error.filter(|c| !ok && !c.is_empty()) {
        line["error"] = json!(code);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&p)
    {
        let _ = writeln!(f, "{line}");
    }
}

fn agent_calls_path(spine_dir: &Path) -> PathBuf {
    spine_dir.join(".state").join("agent_calls.jsonl")
}

/// 程式化呼叫 `claude -p` 每次記一行（F-84；`{"at","ms","ok","read_only","model"}`）——碰撞判定、ask_repo、
/// 助手、backfill 都走這裡，另計額度，先讓它看得見。寫不進去就算了。
pub fn record_agent_call(
    spine_dir: &Path,
    ms: u128,
    ok: bool,
    read_only: bool,
    model: Option<&str>,
) {
    let p = agent_calls_path(spine_dir);
    if let Some(parent) = p.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let line = json!({
        "at": Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        "ms": ms as u64, "ok": ok, "read_only": read_only, "model": model,
    });
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&p)
    {
        let _ = writeln!(f, "{line}");
    }
}

/// 「還沒寫介紹」最多列幾個 id（其餘只給數字）。
const UNDESCRIBED_SHOWN: usize = 10;
/// #68：寫介紹之後又有這麼多 commit＝介紹可能過時。
pub const PROFILE_STALE_COMMITS: u64 = 50;

/// #68（Rust 才有，2026-10-18）：介紹可能過時的 repo——spine 裡最近一筆改介紹的紀錄
/// （`〔registry〕<id> 名片：…介紹＝…`）之後，repo 又有 [`PROFILE_STALE_COMMITS`] 個以上 commit。
/// 介紹寫在 registry 但 spine 找不到紀錄的（手改 YAML）不判斷。各 repo 的 git 同時跑。
fn stale_profiles(events: &[spine::Event], repos: &[&crate::registry::Repo]) -> Vec<Value> {
    let described_at = |id: &str| -> Option<String> {
        let head = format!("{}{id} 名片：", spine::ADMIN_TAG);
        events
            .iter()
            .filter(|e| {
                e.etype == EventType::Decision
                    && e.body.starts_with(&head)
                    && e.body.contains("介紹＝")
            })
            .map(spine::Event::stamp)
            .max()
    };
    let todo: Vec<(String, std::path::PathBuf, String)> = repos
        .iter()
        .filter(|r| r.description().is_some())
        .filter_map(|r| described_at(&r.id()).map(|at| (r.id(), r.path(), at)))
        .collect();
    let counts: Vec<Option<u64>> = std::thread::scope(|sc| {
        let hs: Vec<_> = todo
            .iter()
            .map(|(_, path, at)| {
                sc.spawn(move || {
                    if !path.is_dir() {
                        return None;
                    }
                    let (rc, out) = crate::crossref::git(
                        path,
                        &["rev-list", "--count", &format!("--since={at}"), "HEAD"],
                        std::time::Duration::from_secs(10),
                    );
                    (rc == 0).then(|| out.trim().parse().ok()).flatten()
                })
            })
            .collect();
        hs.into_iter().map(|h| h.join().ok().flatten()).collect()
    });
    let mut out: Vec<Value> = todo
        .iter()
        .zip(counts)
        .filter_map(|((id, _, at), n)| {
            n.filter(|n| *n >= PROFILE_STALE_COMMITS)
                .map(|n| json!({"repo": id, "described_at": at, "commits": n}))
        })
        .collect();
    out.sort_by_key(|v| std::cmp::Reverse(v["commits"].as_u64().unwrap_or(0)));
    out
}

fn ratio(n: usize, d: usize) -> Value {
    if d == 0 {
        Value::Null
    } else {
        json!(((n as f64 / d as f64) * 100.0).round() / 100.0)
    }
}

/// spine 靜態入口的狀態（F-132）：過期的檔、被手寫檔擋住的檔；查不了就帶 error。
/// 每個 repo 跑一次 `git remote get-url`，所以不放在 [`health`] 裡（App 的 build_state 每次都呼叫它、只讀檔）——
/// `ctx health` 另外接上 `home` 鍵。
pub fn home_status(spine_dir: &Path) -> Value {
    match crate::home::check(spine_dir) {
        Ok(c) => json!({"stale": c.stale(), "conflicts": c.conflicts()}),
        Err(e) => json!({"stale": [], "conflicts": [], "error": e.to_string()}),
    }
}

/// 會話後端（F-128）：設定要哪個、hc 在哪、什麼版本（跑 `hc --version`，不碰 core）、App 上次是不是退回了 PTY。
/// 要跑外部指令，所以跟 [`home_status`] 一樣不放在 [`health`] 裡（App 的 build_state 不跑），`ctx health` 另外接上。
pub fn session_backend(spine_dir: &Path) -> Value {
    use crate::term::BackendKind;
    let cfg = crate::config::load(spine_dir).ok();
    let configured = cfg
        .as_ref()
        .map(|c| c.session_backend())
        .unwrap_or(Ok(BackendKind::Pty));
    let mut v = match configured {
        Err(raw) => json!({
            "configured": BackendKind::Pty.as_str(),
            "problem": format!("config session.backend 不認得「{raw}」（可用 pty、herdr-core）"),
        }),
        Ok(BackendKind::Pty) => json!({"configured": BackendKind::Pty.as_str()}),
        Ok(BackendKind::HerdrCore) => {
            let session = cfg
                .as_ref()
                .map(|c| c.hc_session())
                .unwrap_or_else(|| crate::config::DEFAULT_HC_SESSION.to_string());
            let hc_path = cfg.as_ref().and_then(|c| c.hc_path());
            let mut v =
                json!({"configured": BackendKind::HerdrCore.as_str(), "hc_session": session});
            if cfg!(not(unix)) {
                v["problem"] = json!("這個平台（Windows）還不支援 herdr-core 後端");
            }
            match crate::hc::locate::find_hc(hc_path.as_deref()) {
                Ok(exe) => {
                    let setup = crate::hc::locate::HcSetup {
                        exe: exe.clone(),
                        session,
                        env: Vec::new(),
                    };
                    v["hc_path"] = json!(exe.to_string_lossy());
                    match setup.version() {
                        Some(ver) => v["hc_version"] = json!(ver),
                        None => {
                            v["problem"] = json!(format!("{} --version 跑不起來", exe.display()))
                        }
                    }
                }
                Err(reason) => v["problem"] = json!(reason),
            }
            v
        }
    };
    if let Some(app) = crate::term::read_backend_status(spine_dir) {
        v["app"] = serde_json::to_value(app).unwrap_or(Value::Null);
    }
    v
}

/// 近 `days` 天的健康指標。`now`＝None 用現在（測試可指定）。
pub fn health(spine_dir: &Path, days: i64, now: Option<NaiveDateTime>) -> Result<Value> {
    let now = now.unwrap_or_else(|| Local::now().naive_local());
    let since = (now - Duration::days(days))
        .format("%Y-%m-%d %H:%M")
        .to_string();
    let today = now.format("%Y-%m-%d").to_string();
    let events = spine::iter_events(spine_dir)?;
    let recent: Vec<&spine::Event> = events.iter().filter(|e| e.stamp() >= since).collect();

    // 交接率
    let handoffs = recent
        .iter()
        .filter(|e| e.etype == EventType::Decision && e.body.starts_with("交接"))
        .count();
    let missed = recent
        .iter()
        .filter(|e| e.source == "hook" && e.body.contains("沒有交接"))
        .count();

    // 推薦命中率（期間找到的推薦）
    let links: Vec<ruminate::Link> = ruminate::load_state(spine_dir)
        .links
        .into_iter()
        .filter(|l| l.found >= since)
        .collect();
    let cites = crate::crossref::load_cites(spine_dir);
    let used = links
        .iter()
        .filter(|l| {
            l.status == LinkStatus::Used
                || cites
                    .iter()
                    .any(|c| format!("{}:{}", c.provider, c.rel) == l.reference && c.at >= l.found)
        })
        .count();
    let dismissed = links
        .iter()
        .filter(|l| l.status == LinkStatus::Dismissed)
        .count();

    // 判斷結果記錄率：滿回顧天數、人／agent／回填寫的判斷（同 retro_candidates 的口徑）
    let due = agentapi::retro_candidates(spine_dir, &events, None, now).len();
    let outcomes: Vec<&str> = events
        .iter()
        .filter(|e| e.etype == EventType::Outcome)
        .filter_map(|e| e.kv("ref"))
        .collect();
    let with_outcome = events
        .iter()
        .filter(|e| {
            (e.etype == EventType::Decision || spine::is_decide_record(e))
                && outcomes.contains(&event_ref(e).as_str())
        })
        .count();

    // 使用者以外的人下的判斷（F-139）：期間內幾筆、幾個人
    let judged: Vec<String> = recent
        .iter()
        .filter(|e| matches!(e.etype, EventType::Decision | EventType::Outcome))
        .filter_map(|e| agentapi::judged_by(e))
        .collect();
    let judges: std::collections::BTreeSet<&String> = judged.iter().collect();

    // 未結
    let opened = recent
        .iter()
        .filter(|e| e.etype == EventType::OpenLoop && !e.body.starts_with("closed"))
        .count();
    let closed = recent
        .iter()
        .filter(|e| e.etype == EventType::OpenLoop && e.body.starts_with("closed"))
        .count();
    let open_now = spine::open_loops_of(&events);
    let overdue = open_now
        .iter()
        .filter(|e| {
            e.kv("due")
                .is_some_and(|d| !d.is_empty() && d < today.as_str())
        })
        .count();

    // 助手（F-63）：App 的「?」與 agent 的 workbench_apply 各用了幾次、幾次有做事、幾次中途失敗、幾次復原
    let assists: Vec<&&spine::Event> = recent
        .iter()
        .filter(|e| {
            e.etype == EventType::Presented
                && (e.source == "assist" || e.body.starts_with("助手（"))
        })
        .collect();
    let assist = json!({
        "runs": assists.iter().filter(|e| !e.body.starts_with("助手：復原：")).count(),
        "from_agent": assists.iter().filter(|e| e.source == "agent").count(),
        "did_something": assists
            .iter()
            .filter(|e| !e.body.starts_with("助手：復原：") && e.body.contains("\n做了："))
            .count(),
        "failed": assists.iter().filter(|e| e.body.contains("\n失敗停下：")).count(),
        "undone": assists.iter().filter(|e| e.body.starts_with("助手：復原：")).count(),
    });

    // 工具用量
    // (次數, 總毫秒, 失敗數, 失敗原因→次數)
    let mut tools: BTreeMap<String, (usize, u64, usize, BTreeMap<String, usize>)> = BTreeMap::new();
    if let Ok(text) = std::fs::read_to_string(metrics_path(spine_dir)) {
        for v in text
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        {
            if v["at"].as_str().is_none_or(|a| a < since.as_str()) {
                continue;
            }
            let e = tools
                .entry(v["tool"].as_str().unwrap_or("?").to_string())
                .or_default();
            e.0 += 1;
            e.1 += v["ms"].as_u64().unwrap_or(0);
            if v["ok"] != true {
                e.2 += 1;
                let code = v["error"].as_str().unwrap_or("?").to_string();
                *e.3.entry(code).or_default() += 1;
            }
        }
    }
    let tool_rows: Vec<Value> = tools
        .iter()
        .map(|(t, (n, ms, err, kinds))| {
            let mut row =
                json!({"tool": t, "calls": n, "avg_ms": ms / (*n as u64).max(1), "errors": err});
            if !kinds.is_empty() {
                row["error_kinds"] = json!(kinds);
            }
            row
        })
        .collect();

    // 程式化呼叫（F-84）：期間幾次、今天幾次、平均多久、失敗幾次
    let mut calls = (0usize, 0usize, 0u64, 0usize);
    if let Ok(text) = std::fs::read_to_string(agent_calls_path(spine_dir)) {
        for v in text
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        {
            let Some(at) = v["at"].as_str() else { continue };
            if at < since.as_str() {
                continue;
            }
            calls.0 += 1;
            if at.starts_with(&today) {
                calls.1 += 1;
            }
            calls.2 += v["ms"].as_u64().unwrap_or(0);
            if v["ok"] != true {
                calls.3 += 1;
            }
        }
    }
    let policy = crate::config::load(spine_dir)
        .map(|c| c.programmatic())
        .unwrap_or(crate::config::Programmatic::Allow)
        .as_str();
    let agent_calls = json!({
        "calls": calls.0, "today": calls.1,
        "avg_ms": calls.2 / (calls.0 as u64).max(1), "errors": calls.3,
        "policy": policy,
    });

    // 名片覆蓋：repo 多了以後靠名片找、agent 開場靠名冊認組員；沒寫的列出來（給行動出口）
    let data = crate::registry::load(spine_dir)?;
    let live: Vec<&crate::registry::Repo> = data
        .repos
        .iter()
        .filter(|r| r.tier() != Some(crate::registry::Tier::Archived))
        .collect();
    let undescribed: Vec<String> = live
        .iter()
        .filter(|r| r.description().is_none())
        .map(|r| r.id())
        .collect();
    let with_role = live.iter().filter(|r| r.role().is_some()).count();
    let stale = stale_profiles(&events, &live);

    // F-148：判斷有沒有真的留在這裡（R45 定的兩週指標）
    let loads = agentapi::check_loads(&events, now);
    let sum = |f: fn(&agentapi::CheckLoad) -> usize| loads.iter().map(f).sum::<usize>();
    let standards = crate::standards::list(spine_dir)?;
    let total =
        |f: fn(&crate::standards::Standard) -> usize| standards.iter().map(f).sum::<usize>();
    let in_session = crate::decision_log::history_of(&events)
        .iter()
        .filter(|a| a.in_session && !a.withdrawn() && a.at >= since)
        .count();
    let repeat = crate::repeats::cached(spine_dir)?.into_iter().next();
    let judgement = json!({
        "in_session": in_session,
        "standards": {"count": standards.len(), "passed": total(|s| s.passed),
                      "verified": total(|s| s.verified), "failed": total(|s| s.failed),
                      "skipped": total(|s| s.skipped)},
        "to_check": {"days": agentapi::LOAD_DAYS, "waiting": sum(|l| l.waiting),
                     "opened": sum(|l| l.opened), "closed": sum(|l| l.closed)},
        "repeat": repeat.map(|r| json!({"text": r.text, "sessions": r.sessions})),
    });

    Ok(json!({
        "ok": true, "days": days, "since": since,
        "judgement": judgement,
        "profiles": {"repos": live.len(), "described": live.len() - undescribed.len(),
                     "with_role": with_role,
                     "undescribed": undescribed.iter().take(UNDESCRIBED_SHOWN).collect::<Vec<_>>(),
                     "undescribed_more": undescribed.len().saturating_sub(UNDESCRIBED_SHOWN),
                     "stale": stale},
        "handoff": {"handoffs": handoffs, "missed": missed, "rate": ratio(handoffs, handoffs + missed)},
        "fresh": {"found": links.len(), "used": used, "dismissed": dismissed, "hit_rate": ratio(used, links.len())},
        "decisions": {"with_outcome": with_outcome, "awaiting_retro": due,
                      "outcome_rate": ratio(with_outcome, with_outcome + due),
                      "judged_by_others": judged.len(), "judges": judges.len()},
        "loops": {"opened": opened, "closed": closed, "open_now": open_now.len(), "overdue": overdue},
        "tools": tool_rows,
        "agent_calls": agent_calls,
        "assist": assist,
        // F-121 對講（Rust 才有）
        "mailbox": crate::agentapi::mailbox::stats(spine_dir, &since),
    }))
}
