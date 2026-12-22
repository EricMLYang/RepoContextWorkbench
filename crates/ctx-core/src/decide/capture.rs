//! 會話裡的選擇也是決定（F-135，2026-12-23，Rust 才有）：人在 agent 會話裡選了什麼，順手留成〔決定〕。
//!
//! 為什麼要有：決策佇列（F-123）只記得到「從卡片或 `ctx decide answer` 回答」的決定，但人多半直接在終端機裡答——
//! 真用一個半月，卡片回答 0 次、會話裡的選擇一筆也沒留下，放行規則與回顧因此都沒有資料可以長。
//! 這裡不要求人換地方回答，改成在他本來就在的地方接住。
//!
//! 只接兩種**確定是人的選擇**的訊號，猜的一律不記：
//! 1. Claude Code 的選項式提問（`AskUserQuestion` 的 `PostToolUse`）：題目、選項、建議、選了哪個都有。
//! 2. 對這個 repo 還沒回答的提問卡直接回話（`UserPromptSubmit`）：整句就是編號、選項原文，或「好／照建議」這種
//!    只有一個意思的話。其他自由文字不記（agent 自己會讀到；錯記一筆比漏記一筆糟）。
//!    而且要真的是在回那張卡：agent 剛交接完，或這場會話的第一句（[`replying_to`]）。會話中間 agent 問了別的事，
//!    你回「好」不是答應上一筆交接。
//!
//! 留痕格式同 [`crate::decision_log`]（只加不改）：來源 `session`，多一行「選項：」留下沒選的那些。
//! 沒有可逆與否的資訊時寫 `rev:no`——所以會話裡的選項式提問不會推動自動放行，只當回看的材料。

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use chrono::{DateTime, Local, NaiveDateTime};
use regex::Regex;
use serde::Serialize;
use serde_json::Value;

use crate::ask::{Ask, AskKind};
use crate::decision_log::{self as log, Answered, AnsweredBy, NewAnswer};
use crate::registry;
use crate::{agentapi, spine, Result};

/// 選項式提問的工具名（Claude Code）。
const QUESTION_TOOL: &str = "AskUserQuestion";
/// 對提問卡的直接回話最多幾個字元；再長就不是單純的回答。
const REPLY_MAX: usize = 40;
/// 同一題同一答，幾分鐘內算同一筆（hook 記過、之後又從逐字稿匯入）。
const SAME_WITHIN_MIN: i64 = 5;

/// 會話裡的一個選擇。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Choice {
    pub question: String,
    /// 去掉「(Recommended)」尾巴的選項
    pub options: Vec<String>,
    pub recommend: Option<String>,
    pub answer: String,
}

/// 選項尾巴的「(Recommended)」（agent 標建議的慣例寫法；有的寫中文）。
static REC_TAIL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\s*[（(](?:recommended|建議|推薦)[)）]\s*$").expect("寫死的 regex")
});

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn bare(s: &str) -> String {
    REC_TAIL.replace(&one_line(s), "").into_owned()
}

/// `AskUserQuestion` 的結果（`{questions:[…], answers:{題目: 答案}}`）→ 一題一個選擇。沒答的題略過。
pub fn choices_of(result: &Value) -> Vec<Choice> {
    let Some(answers) = result["answers"].as_object() else {
        return Vec::new();
    };
    result["questions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|q| {
            let raw = q["question"].as_str()?;
            let answer = answers.get(raw)?.as_str().map(bare)?;
            if answer.is_empty() {
                return None;
            }
            let labels: Vec<&str> = q["options"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|o| o["label"].as_str())
                .collect();
            // 可複選：答案是幾個選項併成一句，跟單一建議比沒有意義
            let recommend = (q["multiSelect"] != true)
                .then(|| labels.iter().find(|l| REC_TAIL.is_match(l)))
                .flatten()
                .map(|l| bare(l));
            Some(Choice {
                question: one_line(raw),
                options: labels.iter().map(|l| bare(l)).collect(),
                recommend,
                answer,
            })
        })
        .collect()
}

/// 只有「照你說的做」一個意思的話。「繼續」不算：它也可能是叫 agent 往下做別的。
const YES: [&str; 14] = [
    "好",
    "好的",
    "可以",
    "同意",
    "對",
    "是",
    "要",
    "ok",
    "okay",
    "yes",
    "y",
    "照建議",
    "照你建議",
    "就照建議",
];

static OPTION_NO: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:選|選項|第)?\s*(\d{1,2})\s*(?:個|號)?$").expect("寫死的 regex")
});

/// 對提問卡的一句話 → 選了哪個選項（或沒有選項時的建議）。不確定＝None。
pub fn match_reply(ask: &Ask, said: &str) -> Option<String> {
    let said = one_line(said);
    if said.is_empty() || said.chars().count() > REPLY_MAX {
        return None;
    }
    let said = said
        .trim_end_matches(['。', '.', '！', '!', '，', ',', ')', '）'])
        .trim();
    if let Some(n) = OPTION_NO
        .captures(said)
        .and_then(|c| c[1].parse::<usize>().ok())
    {
        return ask.options.get(n.checked_sub(1)?).cloned();
    }
    let low = said.to_lowercase();
    if let Some(o) = ask.options.iter().find(|o| o.trim().to_lowercase() == low) {
        return Some(o.clone());
    }
    if YES.contains(&low.as_str()) {
        return ask.recommend.clone();
    }
    None
}

/// cwd 屬於哪個登記的 repo（路徑最長的那個）。
fn repo_at(spine_dir: &Path, cwd: &str) -> Option<String> {
    let data = registry::load(spine_dir).ok()?;
    crate::convo::repo_of(&crate::convo::targets_of(&data.repos), cwd).map(str::to_string)
}

fn already(history: &[Answered], repo: &str, c: &Choice, at: NaiveDateTime) -> bool {
    history.iter().any(|a| {
        spine::same_token(&a.repo, repo)
            && a.question == c.question
            && a.answer == c.answer
            && NaiveDateTime::parse_from_str(&a.at, "%Y-%m-%d %H:%M")
                .is_ok_and(|t| (t - at).num_minutes().abs() <= SAME_WITHIN_MIN)
    })
}

/// 會話裡的選項式提問記成〔決定〕；記過的不重複。回傳這次新寫的。
pub fn record(
    spine_dir: &Path,
    repo: &str,
    choices: &[Choice],
    at: NaiveDateTime,
) -> Result<Vec<Answered>> {
    let history = log::history(spine_dir)?;
    let mut out = Vec::new();
    for c in choices.iter().filter(|c| !already(&history, repo, c, at)) {
        out.push(log::write_answer(
            spine_dir,
            &NewAnswer {
                repo,
                handoff_ref: None,
                question: &c.question,
                answer: &c.answer,
                recommend: c.recommend.as_deref(),
                kind: Some(AskKind::Choose),
                reversible: false,
                by: AnsweredBy::Human,
                in_session: true,
                options: &c.options,
            },
            at,
        )?);
    }
    Ok(out)
}

/// 逐字稿只看尾巴這麼多：夠找到你上一句話。
const LAST_TURN_BYTES: u64 = 4 * 1024 * 1024;

/// 這句話是不是在回 `handoff_at`（`YYYY-MM-DD HH:MM`）那筆交接：你上一句話之後 agent 才交接的，
/// 或這是會話的第一句（開場剛給過那筆交接）。看不出來＝不是。
fn replying_to(transcript: &Path, handoff_at: &str, said: &str) -> bool {
    use crate::convo::{claude, codex, Item, Items, Role, Scanner, Start};
    let is_codex = transcript
        .file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with("rollout-"));
    // 只用到逐行解析，根目錄用不到
    let scanner: Box<dyn Scanner> = if is_codex {
        Box::new(codex::CodexScanner::new(PathBuf::new()))
    } else {
        Box::new(claude::ClaudeScanner::new(PathBuf::new()))
    };
    let mut items = match Items::open(&*scanner, transcript, Start::Tail(LAST_TURN_BYTES)) {
        Ok(i) => i,
        // 會話第一句時檔案可能還沒寫出來
        Err(e) => return e.kind() == std::io::ErrorKind::NotFound,
    };
    let mut talk: Vec<(Role, Option<String>, bool)> = Vec::new();
    for it in items.by_ref() {
        if let Item::Message(m) = it {
            talk.push((m.role, m.at, m.text.trim() == said.trim()));
        }
    }
    // hook 跑的時候這句話可能已經寫進去了
    if talk
        .last()
        .is_some_and(|(r, _, same)| *r == Role::User && *same)
    {
        talk.pop();
    }
    match talk.iter().rev().find(|(r, ..)| *r == Role::User) {
        None => !items.lines.cut,
        Some((_, at, _)) => at
            .as_deref()
            .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
            .is_some_and(|t| {
                let t = t.with_timezone(&Local).format("%Y-%m-%d %H:%M").to_string();
                handoff_at >= t.as_str()
            }),
    }
}

/// 對這個 repo 還沒回答的提問卡直接回話 → 記成那張卡的回答（卡跟著離開佇列）。不是回答＝None。
pub fn record_reply(
    spine_dir: &Path,
    repo: &str,
    said: &str,
    transcript: &Path,
    at: NaiveDateTime,
) -> Result<Option<Answered>> {
    // 先用長度擋掉大部分訊息，不必每次都讀 spine
    if said.chars().count() > REPLY_MAX * 2 {
        return Ok(None);
    }
    let events = spine::iter_events(spine_dir)?;
    let Some(h) = events
        .iter()
        .rev()
        .find(|e| agentapi::is_handoff(e) && spine::same_token(e.kv("repo").unwrap_or(""), repo))
        .map(agentapi::parse_handoff)
    else {
        return Ok(None);
    };
    let Some(ask) = &h.ask else { return Ok(None) };
    let Some(answer) = match_reply(ask, said) else {
        return Ok(None);
    };
    if !replying_to(transcript, &h.at, said) {
        return Ok(None);
    }
    let history = log::history_of(&events);
    if log::answer_of(&history, repo, &h.reference, &h.at).is_some() {
        return Ok(None);
    }
    let answered = log::write_answer(
        spine_dir,
        &NewAnswer {
            repo,
            handoff_ref: Some(&h.reference),
            question: &ask.question,
            answer: &answer,
            recommend: ask.recommend.as_deref(),
            kind: Some(ask.kind),
            reversible: ask.reversible,
            by: AnsweredBy::Human,
            in_session: true,
            options: &ask.options,
        },
        at,
    )?;
    super::downgrade_if_differs(spine_dir, repo, &answered, at)?;
    Ok(Some(answered))
}

/// App 會話的 hook 順手記：`target`＝狀態檔路徑（spine 從它推）。永遠不失敗、不印東西。
pub fn on_hook(event_name: &str, payload: &Value, target: Option<&str>) {
    let Some(spine_dir) = target
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .and_then(|t| Path::new(t).ancestors().nth(3))
    else {
        return;
    };
    let now = Local::now().naive_local();
    let repo = || repo_at(spine_dir, payload["cwd"].as_str()?);
    match event_name {
        "PostToolUse" if payload["tool_name"] == QUESTION_TOOL => {
            let choices = choices_of(&payload["tool_response"]);
            if let (false, Some(r)) = (choices.is_empty(), repo()) {
                let _ = record(spine_dir, &r, &choices, now);
            }
        }
        "UserPromptSubmit" => {
            let said = payload["prompt"].as_str().unwrap_or("");
            if said.is_empty() || is_auto_line(spine_dir, target, said) {
                return;
            }
            let Some(tr) = payload["transcript_path"]
                .as_str()
                .filter(|t| !t.is_empty())
            else {
                return;
            };
            if let Some(r) = repo() {
                let _ = record_reply(spine_dir, &r, said, Path::new(tr), now);
            }
        }
        _ => {}
    }
}

/// 自動繼續（F-98）替你送的那句不是你的決定。
fn is_auto_line(spine_dir: &Path, target: Option<&str>, said: &str) -> bool {
    target
        .and_then(|t| agentapi::mailbox::sid_of_status_path(Path::new(t.trim())))
        .and_then(|sid| crate::auto_continue::get(spine_dir, &sid))
        .is_some_and(|a| a.prompt.trim() == said.trim())
}

// ---------------------------------------------------------------- 從過去的會話匯入

/// 逐字稿裡找到的一個選擇。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Found {
    pub repo: String,
    /// `YYYY-MM-DD HH:MM`
    pub at: String,
    #[serde(flatten)]
    pub choice: Choice,
    #[serde(skip)]
    when: NaiveDateTime,
}

/// `ctx decide import` 的結果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Imported {
    pub since: String,
    /// 還沒記過的（舊到新）
    pub found: Vec<Found>,
    /// 已經記過、略過的
    pub known: usize,
    /// 這次真的寫了幾筆（沒帶 apply＝0）
    pub written: usize,
}

fn found_in(text: &str, targets: &[(String, PathBuf)], since: NaiveDateTime) -> Vec<Found> {
    text.lines()
        // 逐字稿一行可能很大：先用字串擋，合的才解 JSON
        .filter(|l| l.contains("\"toolUseResult\"") && l.contains("\"answers\""))
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v["isSidechain"] != true)
        .flat_map(|v| {
            let when = v["timestamp"]
                .as_str()
                .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
                .map(|t| t.with_timezone(&Local).naive_local())
                .filter(|t| *t >= since);
            let repo = v["cwd"]
                .as_str()
                .and_then(|c| crate::convo::repo_of(targets, c))
                .map(str::to_string);
            let (Some(when), Some(repo)) = (when, repo) else {
                return Vec::new();
            };
            choices_of(&v["toolUseResult"])
                .into_iter()
                .map(|choice| Found {
                    repo: repo.clone(),
                    at: when.format("%Y-%m-%d %H:%M").to_string(),
                    choice,
                    when,
                })
                .collect()
        })
        .collect()
}

/// 從 Claude Code 逐字稿（`root`＝`~/.claude/projects`）撈近 `days` 天的選項式提問；`apply` 才寫進 spine
/// （時間照原本的，所以會落在當天的事件檔）。沒登記的目錄略過。
pub fn import(
    spine_dir: &Path,
    root: &Path,
    days: i64,
    apply: bool,
    now: NaiveDateTime,
) -> Result<Imported> {
    let since = now - chrono::Duration::days(days);
    let targets = crate::convo::targets_of(&registry::load(spine_dir)?.repos);
    let history = log::history(spine_dir)?;
    let cutoff = std::time::SystemTime::now()
        .checked_sub(std::time::Duration::from_secs(days.max(0) as u64 * 86_400));
    let mut all: Vec<Found> = crate::convo::claude::ClaudeScanner::new(root.to_path_buf())
        .all_files()
        .into_iter()
        .filter(|p| {
            // 檔案最後修改早於範圍：裡面不會有範圍內的事
            let m = std::fs::metadata(p).and_then(|m| m.modified()).ok();
            m.zip(cutoff).is_none_or(|(m, c)| m >= c)
        })
        .filter_map(|p| std::fs::read(p).ok())
        .flat_map(|b| found_in(&String::from_utf8_lossy(&b), &targets, since))
        .collect();
    all.sort_by_key(|f| f.when);
    // 接續、分岔的會話會把舊訊息抄進新檔：同一題同一刻只留一筆
    all.dedup_by(|a, b| a.when == b.when && a.repo == b.repo && a.choice == b.choice);
    let total = all.len();
    let found: Vec<Found> = all
        .into_iter()
        .filter(|f| !already(&history, &f.repo, &f.choice, f.when))
        .collect();
    let mut written = 0;
    if apply {
        for f in &found {
            written += record(spine_dir, &f.repo, std::slice::from_ref(&f.choice), f.when)?.len();
        }
    }
    Ok(Imported {
        since: since.format("%Y-%m-%d %H:%M").to_string(),
        known: total - found.len(),
        found,
        written,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ask() -> Ask {
        Ask {
            question: "要 push 嗎？".into(),
            kind: AskKind::Push,
            options: vec!["push".into(), "先不要".into()],
            recommend: Some("push".into()),
            reversible: true,
            evidence: vec![],
        }
    }

    #[test]
    fn replies_that_mean_one_thing() {
        let a = ask();
        for (said, want) in [
            ("1", Some("push")),
            ("選 2", Some("先不要")),
            ("2.", Some("先不要")),
            ("第2個", Some("先不要")),
            ("好", Some("push")),
            ("OK。", Some("push")),
            ("先不要", Some("先不要")),
            ("Push", Some("push")),
            // 不確定的都不記
            ("3", None),
            ("0", None),
            ("繼續", None),
            ("好，但先改標題", None),
            ("1. ok 2. 先不動", None),
            ("", None),
        ] {
            assert_eq!(match_reply(&a, said).as_deref(), want, "{said}");
        }
        let no_rec = Ask {
            recommend: None,
            ..ask()
        };
        assert_eq!(match_reply(&no_rec, "好"), None);
    }

    #[test]
    fn codex_context_rows_are_not_something_you_said() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("rollout-2026-12-23T01-00-00-x.jsonl");
        let user = |t: &str, at: &str| {
            json!({"timestamp": at, "type": "response_item", "payload": {"type": "message",
                   "role": "user", "content": [{"type": "input_text", "text": t}]}})
        };
        let env = user(
            "<environment_context>\n  <cwd>/r</cwd>\n</environment_context>",
            "2099-01-01T00:00:00Z",
        );
        let write = |rows: &[&Value]| {
            let t: String = rows.iter().map(|r| format!("{r}\n")).collect();
            std::fs::write(&p, t).unwrap();
        };
        write(&[&env]);
        assert!(replying_to(&p, "2026-12-23 00:30", "1"), "會話第一句");
        // 這句話已經寫進逐字稿了也一樣
        write(&[&env, &user("1", "2099-01-01T00:00:01Z")]);
        assert!(replying_to(&p, "2026-12-23 00:30", "1"));
        write(&[&env, &user("先看別的", "2099-01-01T00:00:01Z")]);
        assert!(!replying_to(&p, "2026-12-23 00:30", "1"));
    }

    #[test]
    fn choices_strip_the_recommended_mark() {
        let v = json!({
            "questions": [
                {"question": "放哪？", "multiSelect": false,
                 "options": [{"label": "A (Recommended)"}, {"label": "B"}]},
                {"question": "哪幾個？", "multiSelect": true,
                 "options": [{"label": "X (Recommended)"}, {"label": "Y"}]},
                {"question": "沒答的", "options": [{"label": "Z"}]}
            ],
            "answers": {"放哪？": "A (Recommended)", "哪幾個？": "X (Recommended), Y"}
        });
        let c = choices_of(&v);
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].answer, "A");
        assert_eq!(c[0].recommend.as_deref(), Some("A"));
        assert_eq!(c[0].options, ["A", "B"]);
        assert_eq!(c[1].recommend, None, "可複選不跟建議比");
        assert!(choices_of(&json!({"questions": []})).is_empty());
        assert!(choices_of(&json!("使用者拒絕回答")).is_empty());
    }
}
