//! Rust 才有（F-144，2026-12-23）：等人驗收的積壓。
//!
//! 為什麼要有：真資料 73 件未結裡 56 件在同一個 repo，幾乎全是「請人試聽、看過、試用」——agent 每做一批就開一張，
//! 人兩週驗完一件。瓶頸是人的注意力，多開一張不會讓人驗得快，只會讓清單失去意義。
//! 所以在 agent 要再開一張的當下與開場時各說一句：併成一件、寫最要緊的幾項、能自己驗的先驗。
//! 不擋：使用者要新東西照做，待辦照寫。

use std::collections::HashMap;

use super::*;

/// 積到這麼多件才開口。
pub const LOAD_MIN: usize = 8;
/// 看幾天的進出。
pub const LOAD_DAYS: i64 = 14;

/// 要人親自看、聽、試的事（[`crate::relay::waits_on_you`] 之外的說法）。
static HANDS_ON: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"試聽|試玩|試讀|試用看看|陪[^，。；]{0,4}(?:讀|玩|看)|戴耳機|人工(?:看|聽|驗|檢查)|(?:要|等|請)[^，。；]{0,16}(?:看過|聽過|試過|過目|驗(?:收|過|：))|^\s*\[(?:使用者|人)\]",
    )
    .expect("寫死的 regex")
});

/// 這件未結要人親自驗收或決定，agent 自己關不掉。
pub fn needs_person(text: &str) -> bool {
    HANDS_ON.is_match(text) || crate::relay::waits_on_you(text)
}

/// 一個 repo 等人驗收的進出。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckLoad {
    pub repo: String,
    /// 現在有幾件在等人
    pub waiting: usize,
    /// 近 [`LOAD_DAYS`] 天新增、結掉幾件
    pub opened: usize,
    pub closed: usize,
}

impl CheckLoad {
    /// 積太多：件數夠多，而且結的比開的少。
    pub fn piling_up(&self) -> bool {
        self.waiting >= LOAD_MIN && self.closed < self.opened.max(1)
    }
    fn count(&self) -> String {
        format!(
            "{} 件在等人驗收（近 {LOAD_DAYS} 天新增 {}、結掉 {}）",
            self.waiting, self.opened, self.closed
        )
    }
    /// 開場給 agent 的一句。
    pub fn opening(&self) -> String {
        format!(
            "這個 repo 已有 {}，人驗不過來。使用者要新東西照做，但要人驗的不要一批開一件：\
             併進同一件、只寫最要緊的三項；程式驗得了的自己先驗完。",
            self.count()
        )
    }
    /// 又開了一件時的提醒。
    fn on_add(&self) -> String {
        format!(
            "已記下。但這個 repo 已有 {}：同類的請併成一件（close_todo 舊的，留一件寫最要緊的三項），不要一批開一件。",
            self.count()
        )
    }
}

/// 各 repo 的積壓（等最多的在前）；沒掛 repo 的未結不算。
pub fn check_loads(events: &[Event], now: chrono::NaiveDateTime) -> Vec<CheckLoad> {
    let since = (now - chrono::Duration::days(LOAD_DAYS))
        .format("%Y-%m-%d %H:%M")
        .to_string();
    let mut person: HashMap<&str, &str> = HashMap::new(); // 編號 → repo
    let mut out: std::collections::BTreeMap<&str, CheckLoad> = Default::default();
    for e in events.iter().filter(|e| e.etype == EventType::OpenLoop) {
        if e.body.starts_with("closed") {
            if let Some(l) = e
                .num()
                .and_then(|n| person.remove(n))
                .and_then(|r| out.get_mut(r))
            {
                l.waiting -= 1;
                l.closed += usize::from(e.stamp() >= since);
            }
            continue;
        }
        let (Some(n), Some(repo)) = (e.num(), e.kv("repo").filter(|r| !r.is_empty())) else {
            continue;
        };
        // 延期之類的後續事件用同一個編號，不重算
        if !needs_person(&e.body) || person.contains_key(n) {
            continue;
        }
        person.insert(n, repo);
        let l = out.entry(repo).or_insert_with(|| CheckLoad {
            repo: repo.to_string(),
            waiting: 0,
            opened: 0,
            closed: 0,
        });
        l.waiting += 1;
        l.opened += usize::from(e.stamp() >= since);
    }
    let mut v: Vec<CheckLoad> = out.into_values().collect();
    v.sort_by_key(|l| std::cmp::Reverse(l.waiting));
    v
}

/// 這個 repo 積太多時的狀況；沒有＝None。
pub fn check_load_of(
    events: &[Event],
    repo: &str,
    now: chrono::NaiveDateTime,
) -> Option<CheckLoad> {
    check_loads(events, now)
        .into_iter()
        .find(|l| spine::same_token(&l.repo, repo) && l.piling_up())
}

/// 剛開的這件要人驗、而且已經積很多：回給 agent 的提醒。
pub(super) fn hint_on_add(spine_dir: &Path, ev: &Event) -> Option<String> {
    if !needs_person(&ev.body) {
        return None;
    }
    let events = spine::iter_events(spine_dir).ok()?;
    check_load_of(&events, ev.kv("repo")?, Local::now().naive_local()).map(|l| l.on_add())
}
