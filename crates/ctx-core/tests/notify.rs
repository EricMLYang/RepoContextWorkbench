//! P13 通知：interrupt 白名單分類（system-unsure 打斷、其餘未讀累積）＋render 文字。對應 tests/test_notify.py。

use ctx_core::notify;
use ctx_core::spine::{self, NO_TOKENS};
use ctx_core::testkit::spine;

#[test]
fn test_classify_interrupt_vs_normal() {
    let (_t, d) = spine();
    spine::append_event(
        &d,
        "suggestion",
        "timer",
        NO_TOKENS,
        "system-unsure：排程任務掛了",
        None,
    )
    .unwrap();
    spine::append_event(&d, "decision", "manual", NO_TOKENS, "一般決策", None).unwrap();
    let p = notify::pending(&d).unwrap();
    assert!(p.interrupt.len() == 1 && p.normal.len() == 1 && p.count == 2);
    let text = notify::render(&p);
    assert!(text.contains('⚠') && text.contains("[打斷]") && text.contains("未讀 1 則"));
}

#[test]
fn test_all_clear_after_ack() {
    let (_t, d) = spine();
    spine::append_event(&d, "decision", "manual", NO_TOKENS, "x", None).unwrap();
    spine::ack_unread(&d, None).unwrap();
    let p = notify::pending(&d).unwrap();
    assert_eq!(p.count, 0);
    assert!(notify::render(&p).contains("一切正常")); // 無事不報：空狀態一行字
}

/// F-137：未讀自己會過期——太舊的、被交接總結過的不算；打斷、對講、碰撞照留。spine 一筆不動。
#[test]
fn unread_settles_itself() {
    let (_t, d) = spine();
    let now = chrono::NaiveDate::from_ymd_opt(2026, 1, 20)
        .unwrap()
        .and_hms_opt(12, 0, 0)
        .unwrap();
    let put = |days: i64, etype: &str, repo: &str, body: &str| {
        ctx_core::spine::append_event(
            &d,
            etype,
            "agent",
            &[format!("repo:{repo}")],
            body,
            Some(now - chrono::Duration::days(days)),
        )
        .unwrap();
    };
    put(30, "decision", "ra", "很久以前的判斷");
    put(30, "suggestion", "ra", "P12 失敗 system-unsure");
    put(3, "decision", "ra", "這段工作裡的判斷");
    put(
        2,
        "decision",
        "ra",
        "交接：做完\n完成：做完\n下次從這裡接：接著做",
    );
    put(2, "decision", "rb", "別的 repo 沒交接過");
    put(1, "decision", "ra", "後來又想到的");
    let p = ctx_core::notify::pending_at(&d, now).unwrap();
    let left: Vec<String> = p
        .normal
        .iter()
        .map(|e| e.first_line().to_string())
        .collect();
    assert_eq!(left, ["交接：做完", "別的 repo 沒交接過", "後來又想到的"]);
    assert_eq!(p.interrupt.len(), 1, "打斷類不會自己過期");
    assert_eq!(ctx_core::spine::get_unread(&d).unwrap().len(), 6);
}
