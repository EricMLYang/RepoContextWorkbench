//! 你一直在重複講的話（F-141，2026-12-23，Rust 才有）。
//!
//! 驗收標準（[`crate::standards`]）原本等人說出「以後都要這樣」才記。真用時幾乎沒人這樣說——
//! 人是**每一場再講一次**（「做完 commit push」「不要開 sub-agent」）。所以換個方向：從過去的會話
//! 數出同一句話在幾場裡講過，建議變成標準；要不要由人按，這裡不自動建立。
//!
//! 來源是會話索引（Claude Code 與 Codex 都有、只有人開的會話），不呼叫模型。比對只看用字：
//! 英數字整個字一個單位、中文兩字一個單位，短的那句有六成出現在另一句就算同一件事。

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use chrono::NaiveDateTime;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::convo::{index, Sources};
use crate::standards::{NewStandard, Reach, Standard};
use crate::{standards, Error, Result};

/// 往回看幾天。
pub const DAYS: i64 = 60;
/// 至少在幾場講過。
pub const MIN_SESSIONS: usize = 4;
/// 至少跨幾天（同一天開很多場不算習慣）。
const MIN_DATES: usize = 3;
/// 最多建議幾條。
const MAX_ITEMS: usize = 8;
/// 比這長的訊息多半是貼上的資料或工具產生的任務，不看。
const MESSAGE_MAX: usize = 1500;
/// 一小句的長度範圍（字元）。
const CLAUSE: std::ops::RangeInclusive<usize> = 4..=40;
const SAME: f64 = 0.6;
/// 超過這個長度又一字不差，才當成範本。
const TEMPLATE_CHARS: usize = 60;

/// 一句你重複講的話。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Repeat {
    /// 最常出現的說法（原文）
    pub text: String,
    /// 在幾場會話裡講過
    pub sessions: usize,
    /// 哪些 repo（講最多的在前）
    pub repos: Vec<String>,
    /// 最近一次是哪天
    pub last: String,
    /// 別的說法（最多 3 個）
    pub variants: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub since: String,
    /// 看了幾場、你說了幾則
    pub sessions: usize,
    pub messages: usize,
    pub items: Vec<Repeat>,
}

static SPLIT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[。！？!?\n；;，,、：:]+").expect("寫死的 regex"));
/// 句首的連接詞與客套，不影響意思。
static LEAD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:完成後|做完後|做完|然後|並且|並|請|幫我|後續|最後|接著|再|都|後|\s)+")
        .expect("寫死的 regex")
});
static WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[a-z0-9][a-z0-9_-]*|\p{Han}+").expect("寫死的 regex"));
/// 「好」「繼續」之類的放行，不是要求。
static GO_AHEAD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:好|可以|繼續|確認|同意|沒問題|照(?:建議|表|做)|ok|yes|go)")
        .expect("寫死的 regex")
});

fn units(s: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for m in WORD.find_iter(&s.to_lowercase()) {
        let w = m.as_str();
        if w.starts_with(|c: char| c.is_ascii()) {
            out.insert(w.replace(['-', '_'], ""));
            continue;
        }
        let cs: Vec<char> = w.chars().collect();
        if cs.len() == 1 {
            out.insert(w.to_string());
        }
        out.extend(cs.windows(2).map(|p| p.iter().collect::<String>()));
    }
    out
}

fn same(a: &BTreeSet<String>, b: &BTreeSet<String>) -> bool {
    let shared = a.intersection(b).count();
    let short = a.len().min(b.len());
    // 兩個中文單位（「你的」「角色」）太容易撞；共用的有英數字（sub-agent、push）才放寬到兩個
    let word = || {
        a.intersection(b)
            .any(|u| u.starts_with(|c: char| c.is_ascii()))
    };
    let enough = shared >= 3 || (shared == 2 && word());
    a == b || (enough && shared as f64 >= SAME * short as f64)
}

/// 去掉工具自己加的開場（`情境卡…任務：<人打的>`）；整句是預設任務＝沒有人說的話。
fn typed(text: &str) -> &str {
    let t = text.trim();
    let t = if t.starts_with("情境卡") {
        t.split_once("任務：").map_or("", |(_, task)| task.trim())
    } else {
        t
    };
    if t.starts_with(crate::session::DEFAULT_TASK) {
        ""
    } else {
        t
    }
}

fn clauses(text: &str) -> Vec<String> {
    if text.chars().count() > MESSAGE_MAX {
        return Vec::new();
    }
    SPLIT
        .split(text)
        .map(|c| LEAD.replace(c.trim(), "").trim().to_string())
        .filter(|c| CLAUSE.contains(&c.chars().count()) && !GO_AHEAD.is_match(&c.to_lowercase()))
        .collect()
}

struct Cluster {
    units: BTreeSet<String>,
    said: BTreeMap<String, usize>,
    sessions: HashSet<i64>,
    dates: BTreeSet<String>,
    repos: BTreeMap<String, usize>,
}

fn dismissed_path(spine_dir: &Path) -> PathBuf {
    spine_dir.join(".state").join("repeats_dismissed.json")
}

fn dismissed(spine_dir: &Path) -> Vec<BTreeSet<String>> {
    std::fs::read_to_string(dismissed_path(spine_dir))
        .ok()
        .and_then(|t| serde_json::from_str::<Map<String, Value>>(&t).ok())
        .unwrap_or_default()
        .keys()
        .map(|k| units(k))
        .collect()
}

fn cache_path(spine_dir: &Path) -> PathBuf {
    spine_dir.join(".state").join("repeats.json")
}

/// 重算並存起來（每天跟反芻一起在背景跑）；畫面只讀 [`cached`]，不掃會話。
pub fn refresh(spine_dir: &Path, src: &Sources, now: NaiveDateTime) -> Result<Report> {
    let r = find(spine_dir, src, DAYS, now)?;
    crate::fsutil::write_atomic(
        &cache_path(spine_dir),
        serde_json::to_string_pretty(&r)?.as_bytes(),
    )?;
    Ok(r)
}

/// 上次算好的，去掉後來已經變成標準或說過不用的。沒算過＝空。
pub fn cached(spine_dir: &Path) -> Result<Vec<Repeat>> {
    let Some(r) = std::fs::read_to_string(cache_path(spine_dir))
        .ok()
        .and_then(|t| serde_json::from_str::<Report>(&t).ok())
    else {
        return Ok(Vec::new());
    };
    let known = known(spine_dir)?;
    Ok(r.items
        .into_iter()
        .filter(|x| !known.iter().any(|k| same(k, &units(&x.text))))
        .collect())
}

/// 已經是標準的、說過不用的。
fn known(spine_dir: &Path) -> Result<Vec<BTreeSet<String>>> {
    Ok(standards::list(spine_dir)?
        .iter()
        .flat_map(|s| [Some(units(&s.text)), s.quote.as_deref().map(units)])
        .flatten()
        .chain(dismissed(spine_dir))
        .collect())
}

/// 不要再建議這句。
pub fn dismiss(spine_dir: &Path, text: &str, now: NaiveDateTime) -> Result<()> {
    let text = text.trim();
    if text.is_empty() {
        return Err(Error::invalid("要給那句話"));
    }
    crate::locking::update_json_locked(
        spine_dir,
        &dismissed_path(spine_dir),
        |m: &mut Map<String, Value>| {
            m.insert(text.to_string(), json!(now.format("%Y-%m-%d").to_string()));
        },
    )?;
    Ok(())
}

/// 找出重複講的話；已經是標準的、說過不用的不列。
pub fn find(spine_dir: &Path, src: &Sources, days: i64, now: NaiveDateTime) -> Result<Report> {
    let since = (now - chrono::Duration::days(days))
        .format("%Y-%m-%d")
        .to_string();
    let said = index::user_said(spine_dir, src, &since)?;
    let known = known(spine_dir)?;

    // 先把一樣的收在一起，常見的說法先當代表，再併相近的
    let mut exact: BTreeMap<BTreeSet<String>, Vec<(&index::Said, String)>> = BTreeMap::new();
    let mut whole: BTreeMap<&str, HashSet<i64>> = BTreeMap::new();
    for m in &said {
        whole.entry(typed(&m.text)).or_default().insert(m.session);
    }
    for m in &said {
        let t = typed(&m.text);
        // 一長段一字不差出現在好幾場：是工具或範本產生的，不是人在重講
        if t.chars().count() > TEMPLATE_CHARS && whole[t].len() >= MIN_DATES {
            continue;
        }
        for c in clauses(t) {
            let u = units(&c);
            if !u.is_empty() {
                exact.entry(u).or_default().push((m, c));
            }
        }
    }
    let mut groups: Vec<_> = exact.into_iter().collect();
    groups.sort_by_key(|(_, v)| {
        let n: HashSet<i64> = v.iter().map(|(m, _)| m.session).collect();
        std::cmp::Reverse(n.len())
    });
    let mut clusters: Vec<Cluster> = Vec::new();
    for (u, v) in groups {
        let i = match clusters.iter().position(|c| same(&c.units, &u)) {
            Some(i) => i,
            None => {
                clusters.push(Cluster {
                    units: u,
                    said: BTreeMap::new(),
                    sessions: HashSet::new(),
                    dates: BTreeSet::new(),
                    repos: BTreeMap::new(),
                });
                clusters.len() - 1
            }
        };
        let c = &mut clusters[i];
        for (m, text) in v {
            *c.said.entry(text).or_default() += 1;
            if c.sessions.insert(m.session) {
                *c.repos.entry(m.repo.clone()).or_default() += 1;
            }
            c.dates.insert(m.date.clone());
        }
    }
    let mut items: Vec<Repeat> = clusters
        .into_iter()
        .filter(|c| c.sessions.len() >= MIN_SESSIONS && c.dates.len() >= MIN_DATES)
        .filter(|c| !known.iter().any(|k| same(k, &c.units)))
        .filter_map(|c| {
            let by_count = |m: BTreeMap<String, usize>| {
                let mut v: Vec<_> = m.into_iter().collect();
                v.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
                v.into_iter().map(|(k, _)| k).collect::<Vec<_>>()
            };
            let mut said = by_count(c.said).into_iter();
            Some(Repeat {
                text: said.next()?,
                sessions: c.sessions.len(),
                repos: by_count(c.repos),
                last: c.dates.last()?.clone(),
                variants: said.take(3).collect(),
            })
        })
        .collect();
    items.sort_by_key(|r| std::cmp::Reverse(r.sessions));
    items.truncate(MAX_ITEMS);
    Ok(Report {
        since,
        sessions: said.iter().map(|m| m.session).collect::<HashSet<_>>().len(),
        messages: said.len(),
        items,
    })
}

/// 把一句重複的話變成標準（人按的）。`text` 可以改寫；原話照留。只在一個 repo 講過就只管那個 repo。
pub fn adopt(spine_dir: &Path, said: &str, text: &str, repos: &[String]) -> Result<Standard> {
    let reach = match repos {
        [one] => Reach::Repo(one.clone()),
        _ => Reach::All,
    };
    standards::add(
        spine_dir,
        &NewStandard {
            text,
            reach,
            quote: Some(said),
            check: None,
        },
        "cli",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_request_in_different_words() {
        let s = |a: &str, b: &str| same(&units(a), &units(b));
        assert!(s("不要開 sub-agent", "不要再開這麼多 subagent"));
        assert!(s("git add commit push", "commit 並 push"));
        assert!(!s("你的角色", "但是是用我的角色"));
        assert!(!s("git pull", "git add commit push"));
        assert!(!s("不要開 sub-agent", "不要改這個檔"));
    }

    #[test]
    fn only_what_the_person_typed() {
        assert_eq!(
            typed("情境卡已備好：/x.md——先讀。任務：修登入頁"),
            "修登入頁"
        );
        assert_eq!(
            typed(&format!(
                "情境卡已備好。任務：{}",
                crate::session::DEFAULT_TASK
            )),
            ""
        );
        assert_eq!(typed("修登入頁"), "修登入頁");
    }

    #[test]
    fn clauses_drop_lead_ins_and_go_aheads() {
        assert_eq!(
            clauses("好，照建議做。完成後 git add commit push，然後不要開 sub-agent"),
            ["git add commit push", "不要開 sub-agent"]
        );
    }
}
