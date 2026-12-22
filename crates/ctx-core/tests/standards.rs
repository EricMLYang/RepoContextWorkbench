//! F-136 驗收標準：新增的把關、管哪裡、開場看得到、交接自驗的成績、停用、不混進給 agent 的最近事件。

use std::path::Path;

use ctx_core::agentapi::{self as api, Target};
use ctx_core::convo::Sources;
use ctx_core::registry::{add_group, add_repo, AddRepo};
use ctx_core::standards::{self, Checked, NewStandard, Reach, Standard};
use ctx_core::testkit::{make_git_repo, spine};
use ctx_core::{hooks, Error};
use serde_json::{json, Value};

fn add(d: &Path, reach: Reach, text: &str, check: Option<&str>) -> Standard {
    standards::add(
        d,
        &NewStandard {
            text,
            reach,
            quote: Some("以後都這樣"),
            check,
        },
        "agent",
    )
    .unwrap()
}

fn handoff(d: &Path, cwd: &Path, checked: &[Checked]) -> Value {
    let h = api::handoff(
        d,
        "做完一段",
        "接著做",
        &[] as &[&str],
        &Target::at(cwd),
        false,
        "agent",
    )
    .unwrap();
    let mut v = serde_json::to_value(h).unwrap();
    standards::attach(d, &mut v, checked);
    v
}

fn message(e: Error) -> String {
    match e {
        Error::Rejected { message, .. } => message,
        o => panic!("應該是 Rejected：{o:?}"),
    }
}

fn opening(d: &Path, cwd: &Path) -> String {
    hooks::session_start(d, &json!({"cwd": cwd.to_string_lossy()}), None)
}

#[test]
fn standards_reach_the_opening_and_keep_score() {
    let (_t, d) = spine();
    let tmp = tempfile::tempdir().unwrap();
    let (a, b) = (
        make_git_repo(tmp.path(), "ra", 1, 0, false),
        make_git_repo(tmp.path(), "rb", 1, 0, false),
    );
    add_repo(&d, "ra", &a, AddRepo::default()).unwrap();
    add_repo(&d, "rb", &b, AddRepo::default()).unwrap();
    add_group(&d, "g1", &["ra"]).unwrap();

    // 沒有標準：開場與交接一個字、一個鍵都不多
    assert!(!opening(&d, &a).contains("驗收標準"));
    assert!(handoff(&d, &a, &[]).get("standards").is_none());

    let s1 = add(
        &d,
        Reach::Repo("ra".into()),
        "簡報每頁只講一個重點",
        Some("逐頁數標題"),
    );
    let s2 = add(&d, Reach::Group("g1".into()), "文件先講結論", None);
    let s3 = add(&d, Reach::All, "不用破折號", None);
    let ids = |r: &str| -> Vec<String> {
        standards::for_repo(&d, r)
            .unwrap()
            .into_iter()
            .map(|s| s.id)
            .collect()
    };
    assert_eq!(ids("ra"), [&*s1.id, &*s2.id, &*s3.id], "越窄的越前面");
    assert_eq!(ids("rb"), [&*s3.id]);
    let o = opening(&d, &a);
    assert!(o.contains("簡報每頁只講一個重點｜驗法：逐頁數標題"), "{o}");
    assert!(!opening(&d, &b).contains("文件先講結論"));

    let check = |id: &str, pass, how: &str| Checked {
        id: id.into(),
        pass,
        how: how.into(),
    };
    let v = handoff(
        &d,
        &a,
        &[
            check(&s1.id, true, "12 頁都只有一個標題"),
            check(&s2.id, false, "第 3 節結論在最後"),
            check("2020-01-01-s9", true, "沒有這條"),
        ],
    );
    assert_eq!(v["standards"]["passed"], 1);
    assert_eq!(v["standards"]["failed"], 1);
    let left = v["standards"]["unreported"].as_array().unwrap();
    assert_eq!(left.len(), 1);
    assert!(left[0].as_str().unwrap().contains("不用破折號"));
    // 補報：同一筆交接
    let r = standards::report(
        &d,
        v["ref"].as_str().unwrap(),
        &[check(&s3.id, true, "搜過沒有")],
    )
    .unwrap();
    assert_eq!((r.passed, r.failed), (1, 0));

    let all = standards::list(&d).unwrap();
    let get = |id: &str| all.iter().find(|s| s.id == id).unwrap();
    assert_eq!((get(&s1.id).passed, get(&s1.id).failed), (1, 0));
    assert_eq!(get(&s2.id).last_fail.as_deref(), Some("第 3 節結論在最後"));
    assert_eq!(get(&s3.id).passed, 1);
    assert!(opening(&d, &a).contains("上次沒過：第 3 節結論在最後"));

    // 簿記不混進給 agent 的最近事件
    let ctx = api::context_for(&d, &Target::at(&a), true).unwrap();
    assert!(!ctx["card"].as_str().unwrap().contains("〔標準〕"));

    standards::retire(&d, &s1.id).unwrap();
    assert_eq!(ids("ra"), [&*s2.id, &*s3.id]);
    assert!(message(standards::retire(&d, &s1.id).unwrap_err()).contains("沒有這條"));
}

#[test]
fn an_agent_cannot_make_up_a_standard() {
    let (_t, d) = spine();
    let tmp = tempfile::tempdir().unwrap();
    let a = make_git_repo(tmp.path(), "ra", 1, 0, false);
    add_repo(&d, "ra", &a, AddRepo::default()).unwrap();
    let try_add = |text: &str, quote: Option<&str>, reach: Reach, source: &str| {
        standards::add(
            &d,
            &NewStandard {
                text,
                reach,
                quote,
                check: None,
            },
            source,
        )
    };
    let here = || Reach::Repo("ra".into());
    assert!(message(try_add("先講結論", None, here(), "agent").unwrap_err()).contains("原話"));
    assert!(
        message(try_add("先講結論", Some("  "), here(), "agent").unwrap_err()).contains("原話")
    );
    assert!(message(try_add(" ", Some("x"), here(), "agent").unwrap_err()).contains("空的"));
    assert!(
        message(try_add(&"長".repeat(121), Some("x"), here(), "agent").unwrap_err())
            .contains("120")
    );
    assert!(
        message(try_add("a", Some("x"), Reach::Repo("nope".into()), "agent").unwrap_err())
            .contains("沒登記")
    );
    assert!(
        message(try_add("a", Some("x"), Reach::Group("nope".into()), "agent").unwrap_err())
            .contains("沒有這個組")
    );
    // 人自己在終端下的不用附原話；同範圍一模一樣的不重複
    try_add("先講結論", None, here(), "cli").unwrap();
    assert!(message(try_add("先講結論", None, here(), "cli").unwrap_err()).contains("已經有"));
    try_add("先講結論", None, Reach::All, "cli").unwrap();
}

/// F-145：驗法是指令時，說過了還要會話紀錄裡真的跑過、沒失敗才算；找不到紀錄就照說的記。
#[test]
fn a_claimed_pass_needs_the_command_in_the_transcript() {
    let (_t, d) = spine();
    let tmp = tempfile::tempdir().unwrap();
    let a = std::fs::canonicalize(make_git_repo(tmp.path(), "ra", 1, 0, false)).unwrap();
    add_repo(&d, "ra", &a, AddRepo::default()).unwrap();
    let s = add(
        &d,
        Reach::Repo("ra".into()),
        "收尾前檢查全過",
        Some("跑 `bash scripts/check.sh`"),
    );
    let root = tmp.path().join("projects");
    let dir = root.join(ctx_core::convo::claude::project_dir_name(&a));
    std::fs::create_dir_all(&dir).unwrap();
    let src = Sources::claude_only(&root);
    let claim = || {
        let r = handoff(&d, &a, &[])["ref"].as_str().unwrap().to_string();
        let c = [Checked {
            id: s.id.clone(),
            pass: true,
            how: "都過".into(),
        }];
        standards::after_handoff(&d, "ra", &r, &c, &src)
            .unwrap()
            .unwrap()
    };
    let session = |runs: &[(&str, bool)]| {
        let cwd = a.to_string_lossy();
        let mut l = vec![
            json!({"type":"user","cwd":cwd,"sessionId":"sess-0001","timestamp":"2026-12-23T00:00:00Z",
            "message":{"role":"user","content":"收尾"}}),
        ];
        for (i, (cmd, err)) in runs.iter().enumerate() {
            let (id, at) = (format!("t{i}"), format!("2026-12-23T00:0{}:00Z", i + 1));
            l.push(json!({"type":"assistant","cwd":cwd,"timestamp":at,"message":{"role":"assistant","content":[
                {"type":"tool_use","id":id,"name":"Bash","input":{"command":cmd}}]}}));
            l.push(
                json!({"type":"user","cwd":cwd,"timestamp":at,"message":{"role":"user","content":[
                {"type":"tool_result","tool_use_id":id,"content":"…","is_error":err}]}}),
            );
        }
        let t: String = l.iter().map(|v| format!("{v}\n")).collect();
        std::fs::write(dir.join("sess-0001.jsonl"), t).unwrap();
    };
    let score = || {
        let s = &standards::list(&d).unwrap()[0];
        (s.passed, s.verified)
    };

    // 沒有會話紀錄：無從判斷，照說的記
    let r = claim();
    assert_eq!((r.passed, r.unproven.len()), (1, 0));
    assert_eq!(score(), (1, 0));

    session(&[("ls", false)]);
    let r = claim();
    assert_eq!(r.passed, 0);
    assert!(r.unproven[0].contains("沒看到跑過 `bash scripts/check.sh`"));
    assert!(r.unreported.is_empty(), "已經列在 unproven，不重複");
    assert!(r.hint.unwrap().contains("單獨跑一次"));

    session(&[
        ("bash scripts/check.sh", false),
        ("cd x &&  bash scripts/check.sh", true),
    ]);
    assert!(
        claim().unproven[0].contains("是失敗的"),
        "看最後一次，不是有過就好"
    );
    assert_eq!(score(), (1, 0), "沒查到的都沒記成過");

    session(&[
        ("bash scripts/check.sh", true),
        ("bash scripts/check.sh", false),
    ]);
    assert_eq!(claim().passed, 1);
    assert_eq!(score(), (2, 1));
    let h = ctx_core::health::health(&d, 14, None).unwrap();
    let st = &h["judgement"]["standards"];
    assert_eq!((&st["count"], &st["verified"]), (&json!(1), &json!(1)));
}
