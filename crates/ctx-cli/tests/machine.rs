//! 多台電腦共用一份 spine（docs/MULTI_MACHINE.md 階段 1）：兩份 clone 各寫各的，git 合併後一筆不少、不撞號。

mod common;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use common::*;

const EACH: usize = 50;

fn g(d: &Path, args: &[&str]) {
    let o = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@t.invalid"])
        .args(args)
        .current_dir(d)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "git {args:?}：{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
}

/// 登記了一個 repo 的 spine，已 commit。回傳 (spine, repo)。
fn seed(t: &Path) -> (PathBuf, PathBuf) {
    let sp = t.join("mac-spine");
    let repo = make_git_repo(t, "demo", 1, 0, true);
    let c = ctx(t);
    c.ok(&["init", s(&sp)]);
    let c = c.spine(&sp).cwd(&repo);
    c.ok(&["registry", "add", "demo", s(&repo)]);
    c.ok(&["log", "啟用前的判斷"]);
    c.ok(&["todo", "add", "啟用前的待辦"]);
    (sp, repo)
}

fn event_files(sp: &Path) -> BTreeSet<String> {
    std::fs::read_dir(sp.join("spine/events"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect()
}

#[test]
fn two_machines_write_the_same_day_and_merge_cleanly() {
    let t = tempfile::tempdir().unwrap();
    let (mac, repo) = seed(t.path());
    // 每台有自己的使用者層設定
    let on = |sp: &Path, home: &str| {
        ctx(&t.path().join(home))
            .spine(sp)
            .cwd(&repo)
            .env("XDG_CONFIG_HOME", t.path().join(home))
    };
    let m = on(&mac, "h-mac");
    m.ok(&["machine", "init", "mac", "--apply"]);
    g(&mac, &["add", "-A"]);
    g(&mac, &["commit", "-qm", "seed"]);
    let wsl = t.path().join("wsl-spine");
    g(t.path(), &["clone", "-q", s(&mac), s(&wsl)]);
    let w = on(&wsl, "h-wsl");

    // 沒報到：讀得到、寫不進去，也不留半筆
    let before = event_files(&wsl);
    let o = w.run(&["log", "不該寫進去"]);
    assert_ne!(o.code, 0);
    assert!(o.all().contains("machine join"), "{}", o.all());
    assert!(w.ok(&["todo", "list"]).stdout.contains("啟用前的待辦"));
    assert_eq!(event_files(&wsl), before);

    w.ok(&["machine", "join", "wsl"]);
    for i in 0..EACH / 2 {
        for (c, who) in [(&m, "mac"), (&w, "wsl")] {
            c.ok(&["log", &format!("{who} 判斷 {i}")]);
            c.ok(&["todo", "add", &format!("{who} 待辦 {i}")]);
        }
    }
    for d in [&mac, &wsl] {
        g(d, &["add", "-A"]);
        g(d, &["commit", "-qm", "work"]);
    }
    g(&wsl, &["pull", "-q", "--no-rebase", "--no-edit"]);

    let events = ctx_core::spine::iter_events(&wsl).unwrap();
    let bodies: BTreeSet<&str> = events.iter().map(|e| e.first_line()).collect();
    for who in ["mac", "wsl"] {
        for i in 0..EACH / 2 {
            for kind in ["判斷", "待辦"] {
                let want = format!("{who} {kind} {i}");
                assert!(bodies.contains(want.as_str()), "少了：{want}");
            }
        }
    }
    let ids: Vec<&str> = events.iter().filter_map(|e| e.kv("id")).collect();
    assert_eq!(ids.len(), ids.iter().collect::<BTreeSet<_>>().len());
    let opened = ctx_core::spine::open_loops_of(&events);
    assert_eq!(opened.len(), EACH + 1, "待辦一筆都不能被蓋掉");
    // 主力機照舊接著編，另一台在自己的號段
    let nums: BTreeSet<&str> = opened.iter().filter_map(|e| e.num()).collect();
    assert!(nums.contains("#2") && nums.contains("#10001"));
    // 同一天好幾個檔：依時間排
    let stamps: Vec<String> = events.iter().map(|e| e.stamp()).collect();
    assert!(stamps.windows(2).all(|p| p[0] <= p[1]), "{stamps:?}");
    w.ok(&["lint"]);
    // 合併後主力機再寫，不會跳到別人的號段
    g(&mac, &["pull", "-q", "--no-rebase", s(&wsl), "HEAD"]);
    m.ok(&["todo", "add", "合併後"]);
    let after = ctx_core::spine::open_loops(&mac).unwrap();
    let last = after.iter().find(|e| e.body == "合併後").unwrap();
    assert_eq!(last.num(), Some(format!("#{}", EACH / 2 + 2).as_str()));
}

#[test]
fn main_machine_writes_exactly_what_a_single_machine_writes() {
    let t = tempfile::tempdir().unwrap();
    let (sp, repo) = seed(t.path());
    let c = ctx(t.path()).spine(&sp).cwd(&repo);
    let files = event_files(&sp);
    c.ok(&["machine", "init", "mac", "--apply"]);
    c.ok(&["log", "啟用後的判斷"]);
    c.ok(&["todo", "add", "啟用後的待辦"]);
    assert_eq!(event_files(&sp), files, "主力機不另開檔");
    let ev = ctx_core::spine::iter_events(&sp).unwrap();
    let find = |b: &str| ev.iter().find(|e| e.body == b).unwrap();
    assert!(find("啟用後的判斷").kv("id").unwrap().ends_with("-d2"));
    assert_eq!(find("啟用後的待辦").num(), Some("#2"));
}

#[test]
fn init_only_prints_a_plan_until_applied_and_join_needs_a_free_name() {
    let t = tempfile::tempdir().unwrap();
    let (sp, _) = seed(t.path());
    let c = ctx(t.path()).spine(&sp);
    assert_ne!(c.run(&["machine", "join", "wsl"]).code, 0, "還沒啟用");
    c.ok(&["machine", "init", "mac"]);
    assert!(!sp.join("machines.yaml").exists());
    c.ok(&["machine", "init", "mac", "--apply"]);
    assert_ne!(c.run(&["machine", "init", "mac", "--apply"]).code, 0);
    assert_ne!(c.run(&["machine", "join", "mac"]).code, 0, "名字用過了");
    c.ok(&["machine", "join", "mac", "--reclaim"]);
    assert_ne!(c.run(&["machine", "join", "../x"]).code, 0);
    let l = c.ok(&["machine", "list"]).stdout;
    assert!(l.contains("mac（這台）"), "{l}");
}

#[test]
fn lint_reports_numbers_used_twice_but_not_deferred_todos() {
    let t = tempfile::tempdir().unwrap();
    let (sp, _) = seed(t.path());
    let c = ctx(t.path()).spine(&sp);
    let day = std::fs::read_dir(sp.join("spine/events"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let add = |x: &str| {
        let old = std::fs::read_to_string(&day).unwrap();
        std::fs::write(&day, old + x).unwrap();
    };
    add("## 23:58 open-loop [monitor] #1 due:2099-01-01\n啟用前的待辦\n延期 7 天 → 從工作台\n");
    c.ok(&["lint"]);
    add("## 23:59 open-loop [agent] #1\n別台的另一件事\n");
    let o = c.run(&["lint"]);
    assert_ne!(o.code, 0);
    assert!(o.stdout.contains("[編號重複] open-loop #1"), "{}", o.stdout);
}

/// 同一台上好幾個 agent 同時寫：配號要跟寫入在同一把鎖裡（以前 24 個同時寫只拿到 8 個不同編號）。
#[test]
fn writers_at_the_same_moment_never_share_a_number() {
    let t = tempfile::tempdir().unwrap();
    let (sp, repo) = seed(t.path());
    let c = ctx(t.path()).spine(&sp).cwd(&repo);
    std::thread::scope(|sc| {
        for i in 0..12 {
            let c = &c;
            sc.spawn(move || c.ok(&["log", &format!("並行判斷 {i}")]));
            sc.spawn(move || c.ok(&["todo", "add", &format!("並行待辦 {i}")]));
        }
    });
    let ev = ctx_core::spine::iter_events(&sp).unwrap();
    let ids: Vec<&str> = ev.iter().filter_map(|e| e.kv("id")).collect();
    assert_eq!(ids.len(), 13);
    assert_eq!(ids.iter().collect::<BTreeSet<_>>().len(), 13, "{ids:?}");
    assert_eq!(ctx_core::spine::open_loops_of(&ev).len(), 13);
}
