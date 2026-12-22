//! P13 通知——內容產生＋分類；殼只負責顯示（v2：通知以顯示為本分，第一出口＝tray/監控台）。
//! 對應 Python `repo_context/notify.py`。
//!
//! 分類規則（§3.4 interrupt 白名單）：
//! - system-unsure：引擎各處失敗事件的統一標記（P15 agent 失敗、P7 判定失敗、P12 任務失敗
//!   的 body 都以/含 'system-unsure'）→ 即時打斷
//! - irreversible-confirm / costly-anomaly：原型尚無產生者，規則先立在這裡等事件來
//!
//! 其餘一律未讀累積，儀式時刻集中呈現（打斷要掙得）。

use std::collections::HashMap;
use std::path::Path;

use chrono::{Duration, Local, NaiveDateTime};
use serde::Serialize;

use crate::spine::{self, Event};
use crate::Result;

/// 對應 `notify.classify`：未讀事件 → (interrupt, normal)。
pub fn classify(events: Vec<Event>) -> (Vec<Event>, Vec<Event>) {
    events.into_iter().partition(is_interrupt)
}

fn is_interrupt(e: &Event) -> bool {
    e.body.contains("system-unsure")
}

/// 自己會過期的未讀（F-137，2026-12-23，Rust 才有）：真用三個月，未讀從第一天累積到兩千多則、一次都沒清過——
/// 什麼都算未讀，等於沒有未讀。留下的只有「最近、而且還沒被總結」的：
/// - 超過 [`spine::LOOP_ACTIVE_DAYS`] 天的不算（跟未結「沒動靜」同一把尺）
/// - 同一個 repo 最後一筆交接之前的紀錄不算：交接就是那段工作的總結，看它就好
///
/// 例外照留：打斷類、對講（送到沒有另外判斷，見 `mailbox::settle_unread`）、碰撞回程（等人選落點）。
/// 只影響「算不算未讀」，spine 一筆不動，`ctx unread` 仍列全量。
fn settle_stale(events: &mut Vec<Event>, now: NaiveDateTime) {
    let since = (now - Duration::days(spine::LOOP_ACTIVE_DAYS))
        .format("%Y-%m-%d %H:%M")
        .to_string();
    let mut last_handoff: HashMap<String, usize> = HashMap::new();
    for (i, e) in events.iter().enumerate() {
        if crate::agentapi::is_handoff(e) {
            if let Some(r) = e.kv("repo") {
                last_handoff.insert(r.to_string(), i);
            }
        }
    }
    let mut i = 0;
    events.retain(|e| {
        let at = i;
        i += 1;
        if is_interrupt(e)
            || e.etype == spine::EventType::Collision
            || e.body.starts_with(crate::agentapi::mailbox::TAG)
        {
            return true;
        }
        let summarised = e
            .kv("repo")
            .and_then(|r| last_handoff.get(r))
            .is_some_and(|h| at < *h);
        !summarised && e.stamp() >= since
    });
}

/// `pending` 的結果（殼 poll 的單一來源）。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Pending {
    pub interrupt: Vec<Event>,
    pub normal: Vec<Event>,
    pub count: usize,
}

/// 對應 `notify.pending`：殼 poll 的單一來源 {interrupt, normal, count}。
pub fn pending(spine_dir: impl AsRef<Path>) -> Result<Pending> {
    pending_at(spine_dir, Local::now().naive_local())
}

/// 同 [`pending`]，指定「現在」（測試用）。
pub fn pending_at(spine_dir: impl AsRef<Path>, now: NaiveDateTime) -> Result<Pending> {
    let spine_dir = spine_dir.as_ref();
    let mut unread = spine::get_unread(spine_dir)?;
    // Rust 才有（F-121 對講）：已送到對方 agent 的請求與回覆不算未讀（徽章、收件匣一致）
    crate::agentapi::mailbox::settle_unread(spine_dir, &mut unread);
    settle_stale(&mut unread, now);
    let (interrupt, normal) = classify(unread);
    let count = interrupt.len() + normal.len();
    Ok(Pending {
        interrupt,
        normal,
        count,
    })
}

/// 對應 `notify.render`：CLI／殼可直接印的通知文字。
pub fn render(p: &Pending) -> String {
    let mut lines: Vec<String> = p
        .interrupt
        .iter()
        .map(|ev| {
            format!(
                "⚠ [打斷] {} {} {}：{}",
                ev.date,
                ev.time,
                ev.etype,
                ev.first_line()
            )
        })
        .collect();
    if !p.normal.is_empty() {
        lines.push(format!(
            "未讀 {} 則（儀式時刻集中看；`unread` 列全量）",
            p.normal.len()
        ));
    }
    if lines.is_empty() {
        lines.push("一切正常，無事不報。".into());
    }
    lines.join("\n")
}
