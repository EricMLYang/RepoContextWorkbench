//! F-142 開場看遠端：落後才說、照工作區狀態給不同的話、一場只說一次、設定可關、參考 repo 不看。

use std::path::Path;
use std::time::{Duration, Instant};

use ctx_core::registry::{add_repo, set_field, AddRepo};
use ctx_core::testkit::{git, spine};
use ctx_core::{hooks, remote_watch};
use serde_json::{json, Value};

fn commit(repo: &Path, name: &str, msg: &str) {
    std::fs::write(repo.join(name), msg).unwrap();
    git(repo, &["add", "-A"], &[]);
    git(repo, &["commit", "-q", "-m", msg], &[]);
}

/// 背景 fetch 抓完（最多等 20 秒）後 hook 說的話。
fn wait_line(d: &Path, payload: &Value) -> Option<String> {
    let end = Instant::now() + Duration::from_secs(20);
    let watch = d.join(".state/remote_watch/sess-0001.json");
    while Instant::now() < end {
        let got = remote_watch::take(d, payload);
        if got.is_some() || !watch.exists() {
            return got;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    panic!("背景 fetch 一直沒抓完");
}

#[test]
fn tells_the_agent_when_the_remote_is_ahead() {
    let (_t, d) = spine();
    // testkit 預設不起背景進程；這支就是要測它（這個執行檔只有這一個測試，不影響別人）
    std::env::remove_var("REPOCTX_NO_BACKGROUND");
    let tmp = tempfile::tempdir().unwrap();
    let p = |n: &str| tmp.path().join(n);
    std::fs::create_dir_all(p("bare")).unwrap();
    std::fs::create_dir_all(p("mine")).unwrap();
    git(&p("bare"), &["init", "-q", "--bare", "-b", "main"], &[]);
    let mine = p("mine");
    git(&mine, &["init", "-q", "-b", "main"], &[]);
    commit(&mine, "a", "first");
    git(
        &mine,
        &["remote", "add", "origin", p("bare").to_str().unwrap()],
        &[],
    );
    git(&mine, &["push", "-q", "-u", "origin", "main"], &[]);
    git(tmp.path(), &["clone", "-q", "bare", "other"], &[]);
    let other = p("other");
    let push = |name: &str, msg: &str| {
        commit(&other, name, msg);
        git(&other, &["push", "-q"], &[]);
    };
    add_repo(&d, "mine", &mine, AddRepo::default()).unwrap();
    let payload = json!({"session_id": "sess-0001", "cwd": mine.to_string_lossy()});

    // 一樣新：不說話，也不留檔
    assert_eq!(remote_watch::start(&d, &mine, &payload), None);
    assert_eq!(wait_line(&d, &payload), None);

    // 別台機器推了新的：抓完才知道；乾淨＝請它先快轉；一場只說一次
    push("b", "別台機器做的");
    std::fs::remove_file(mine.join(".git/FETCH_HEAD")).unwrap(); // 剛抓過會略過
    assert_eq!(remote_watch::start(&d, &mine, &payload), None);
    let l = wait_line(&d, &payload).unwrap();
    assert!(
        l.contains("新 1 個 commit（「別台機器做的」）") && l.contains("--ff-only"),
        "{l}"
    );
    assert_eq!(remote_watch::take(&d, &payload), None);

    // 已經知道落後：開場就說；抓完結果一樣就不重複
    let out = hooks::session_start(&d, &payload, None);
    assert!(out.contains("比本機新 1 個 commit"), "{out}");
    assert_eq!(wait_line(&d, &payload), None);

    // 有沒 commit 的改動、或兩邊分岔：先問人，不給 pull 指令
    std::fs::write(mine.join("a"), "改到一半").unwrap();
    let l = remote_watch::note(&mine).unwrap();
    assert!(
        l.contains("先告訴使用者") && !l.contains("--ff-only"),
        "{l}"
    );
    commit(&mine, "a", "本機也做了");
    let l = remote_watch::note(&mine).unwrap();
    assert!(l.contains("兩邊分岔") && !l.contains("--ff-only"), "{l}");

    assert_eq!(
        remote_watch::workspace(&mine).unwrap(),
        "工作區乾淨；1 個 commit 還沒 push、遠端也新 1 個（分岔）"
    );
    std::fs::write(mine.join("new"), "x").unwrap();
    assert!(remote_watch::workspace(&mine)
        .unwrap()
        .starts_with("1 個檔還沒 commit"));
    assert_eq!(
        remote_watch::workspace(&other).unwrap(),
        "工作區乾淨；commit 都推了"
    );
    assert_eq!(remote_watch::workspace(tmp.path()), None);

    // 併進別的 hook 輸出（對講）時兩段都在
    std::fs::remove_file(mine.join(".git/FETCH_HEAD")).unwrap();
    push("c", "又一個");
    remote_watch::start(&d, &mine, &payload);
    let target = d.join(".state/session_status/t1.json");
    let mail = json!({"hookSpecificOutput": {"hookEventName": "PostToolUse", "additionalContext": "對講的話"}}).to_string();
    let end = Instant::now() + Duration::from_secs(20);
    let merged = loop {
        let o = remote_watch::on_hook("PostToolUse", &payload, target.to_str(), mail.clone());
        if o != mail || Instant::now() > end {
            break o;
        }
        std::thread::sleep(Duration::from_millis(30));
    };
    assert!(
        merged.contains("對講的話") && merged.contains("新 2 個 commit"),
        "{merged}"
    );

    // 參考 repo 不看；設定可以關
    set_field(&d, "mine", "class", "reference").unwrap();
    assert!(!hooks::session_start(&d, &payload, None).contains("比本機新"));
    set_field(&d, "mine", "class", "code").unwrap();
    assert!(hooks::session_start(&d, &payload, None).contains("比本機新"));
    std::fs::write(d.join("config.yaml"), "session:\n  fetch_on_open: false\n").unwrap();
    assert!(!hooks::session_start(&d, &payload, None).contains("比本機新"));
}
