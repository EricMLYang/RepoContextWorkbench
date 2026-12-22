//! Claude Code hooks（2026-09-25 Agent 友善輪）——留痕從「prompt 拜託」變成機制。對應 `repo_context/hooks.py`。
//!
//! ROLE_PROMPT 寫「沒留痕＝沒回報」，但 agent 做完事常常忘了留；工作台的會話回報、交接草稿、
//! 「接續上次工作」就全空。這裡用 hooks 補兩端：
//!
//! - SessionStart：依 cwd 找出主場，把精簡版情境（目標／上次交接／下一步／未結／工具約定）注入
//!   開場脈絡；順手記下會話開始時間與 HEAD。cwd 沒登記＝什麼都不輸出（不打擾非本工具的 repo）。
//! - SessionEnd：會話期間若沒有交接，但有 commit／未提交檔／留痕，就落一筆 suggestion [hook]——
//!   「這次會話沒交接就結束了」，只陳述採得到的事實，不替 agent 編成果。
//!   （Rust 才有）之後補一次 spine 批次 commit（[`spine::autocommit`]），判斷不會只躺在工作目錄裡。
//!
//! hook 的輸入是 Claude Code 從 stdin 給的 JSON（session_id／cwd／hook_event_name…）。
//! 任何錯誤都吞掉並回空字串／None：hook 壞掉不能擋住使用者開 agent。

use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{Local, NaiveDateTime};
use regex::Regex;
use serde_json::{json, Value};
use std::sync::LazyLock;

use crate::agentapi::{self, ContextFor, Target};
use crate::config::AgentKind;
use crate::fsutil::expanduser;
use crate::pyjson::dumps as py_dumps;
use crate::pystr::py_str;
use crate::spine::{self, EventType};
use crate::{crossref, ruminate, Result};

/// 開場最多列幾項未結、每項最多幾個字（其餘與全文用 next_work 看）。
const OPENING_LOOPS: usize = 5;
const OPENING_LOOP_CHARS: usize = 90;

/// 開場注入的組筆記那一行，最新那則最多印幾個字元。
const NOTE_LINE_CHARS: usize = 60;
/// 開場名冊最多列幾個成員。
const ROSTER_LINES: usize = 20;
/// Rust 才有（N-28，2026-10-18）：開場注入的字元預算。超過就照 [`START_TRIMS`] 一層一層收，
/// 收到最後一層還超過就照最後一層給（不砍未結、提醒與工作約定）。
pub const START_BUDGET: usize = 3000;
/// 開場「上次交接」最多印幾個字（完整的「完成」段；超過補「…」）。
const HANDOFF_DONE_CHARS: usize = 160;

/// 開場注入收斂的一層：名冊介紹最多幾個字元（None＝不截）。
#[derive(Debug, Clone, Copy)]
struct Trim {
    desc_chars: Option<usize>,
}

/// 由寬到緊。
const START_TRIMS: [Trim; 3] = [
    Trim { desc_chars: None },
    Trim {
        desc_chars: Some(40),
    },
    Trim {
        desc_chars: Some(24),
    },
];

/// 名冊一列：`- **id**（你在這）｜角色｜路徑 — 介紹（推測）｜N 個會話在跑，K 個檔還沒 commit`。
fn roster_line(r: &Value, desc_chars: Option<usize>) -> String {
    let mut line = format!("- **{}**", s(r, "id"));
    if r["you"] == true {
        line.push_str("（你在這）");
    }
    if let Some(role) = r["role"].as_str() {
        line.push_str(&format!("｜{role}"));
    }
    // 類別（2026-10-18）：別的組員帶短規則（「參考：只讀」）；自己的完整規則在開頭那行
    if let Some(label) = r["class"]["label"].as_str() {
        match r["class"]["short"].as_str().filter(|_| r["you"] != true) {
            Some(short) => line.push_str(&format!("｜{label}：{short}")),
            None => line.push_str(&format!("｜{label}")),
        }
    }
    line.push_str(&format!("｜{}", s(r, "path")));
    if let Some(d) = r["description"].as_str() {
        let d = match desc_chars {
            Some(n) => crate::pystr::clip(d, n),
            None => d.to_string(),
        };
        line.push_str(&format!(" — {d}"));
        if r["description_source"] == "readme" {
            line.push_str("（推測自 README）");
        }
    }
    // F-121：同組的 agent 在做什麼（App 開的會話；要動同一處先 send_message 打聲招呼）
    if let Some(w) = r["working_on"].as_array().filter(|w| !w.is_empty()) {
        let list: Vec<&str> = w.iter().filter_map(Value::as_str).collect();
        let who = if r["you"] == true {
            "同 repo 另有 agent 在做"
        } else {
            "agent 在做"
        };
        line.push_str(&format!("｜{who}：{}", list.join("；")));
    }
    let n = r["sessions"].as_u64().unwrap_or(0);
    if n > 0 && r["you"] != true {
        line.push_str(&format!("｜{n} 個會話在跑"));
        // 別的 agent 可能正在改：先別動、要改先問
        match r["uncommitted"].as_u64() {
            Some(0) | None => {}
            Some(k) => line.push_str(&format!("，{k} 個檔還沒 commit（可能正在被改）")),
        }
    }
    line
}

fn marker_dir(spine_dir: &Path) -> PathBuf {
    spine_dir.join(".state").join("hook_sessions")
}

/// Rust 才有（2026-10-13，組員名冊）：每個 repo 現在開著幾個 agent 會話——讀開場標記（SessionEnd 會刪、
/// 超過 [`STALE_MARKER_DAYS`] 天的開場時清掉）。讀不到就是空的。
pub fn open_sessions_by_repo(spine_dir: &Path) -> std::collections::HashMap<String, usize> {
    let mut out = std::collections::HashMap::new();
    let Ok(rd) = std::fs::read_dir(marker_dir(spine_dir)) else {
        return out;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().is_none_or(|x| x != "json") {
            continue;
        }
        let repo = std::fs::read_to_string(&p)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| v["repo"].as_str().map(String::from));
        if let Some(r) = repo {
            *out.entry(r).or_insert(0) += 1;
        }
    }
    out
}

static BACKFILL_TAIL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s*[（(]回填自[^）)]*[）)]").expect("固定 regex"));

static SAFE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\w\-]").expect("固定 regex"));

/// 對應 `hooks._safe`：session_id → 檔名（非字元換 `_`，最多 80 字）。空／缺＝`unknown`。
fn safe(sid: Option<&Value>) -> String {
    let raw = match sid {
        None | Some(Value::Null) | Some(Value::Bool(false)) => "unknown".to_string(),
        Some(Value::String(s)) if s.is_empty() => "unknown".to_string(),
        Some(Value::Number(n)) if n.as_f64() == Some(0.0) => "unknown".to_string(),
        Some(v) => py_str(v),
    };
    SAFE_RE.replace_all(&raw, "_").chars().take(80).collect()
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

/// 對應 `hooks.render_start`：context_for 的結果 → 開場注入文字（精簡，一屏內）。
/// Rust 才有（N-28）：超過 [`START_BUDGET`] 字元就收斂（見 [`START_TRIMS`]）。
pub fn render_start(c: &ContextFor) -> String {
    let mut text = String::new();
    for t in START_TRIMS {
        text = render_start_with(c, t);
        if text.chars().count() <= START_BUDGET {
            break;
        }
    }
    text
}

fn render_start_with(c: &ContextFor, trim: Trim) -> String {
    let ctx = &c.value;
    let w = &ctx["where"];
    let sc = &ctx["scope"];
    let where_ = w["repo"]
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("（未登記的目錄）");
    let label = s(sc, "label");
    let repos: Vec<&str> = sc["repos"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let mut head = format!("# repo-context：你在 {where_}，工作範圍「{label}」");
    let has_roster = ctx["roster"].as_array().is_some_and(|a| !a.is_empty());
    if has_roster {
        // 下面的「同組成員」段會一個一個列，標題不再重複名單（2026-11-10 R6）
        head.push_str(&format!("（{} 個 repo）", repos.len()));
    } else if !repos.is_empty() {
        head.push_str(&format!(
            "（{} 個 repo：{}）",
            repos.len(),
            repos.join("、")
        ));
    }
    let mut out = vec![head];
    if let Some(n) = w
        .get("note")
        .and_then(Value::as_str)
        .filter(|x| !x.is_empty())
    {
        out.push(format!("註：{n}"));
    }
    // 2026-11-10：沒登記目標就不印——「請寫一句話目標」是對人說的，不該每場會話唸給 agent 聽
    if let Some(g) = ctx["goal"].get("text").and_then(Value::as_str) {
        out.push(format!("目標：{g}"));
    }
    // Rust 才有（2026-10-18）：所在 repo 的類別與規則（未分類不印）
    if let (Some(label), Some(rule)) = (
        ctx["repo_class"]["label"].as_str(),
        ctx["repo_class"]["rule"].as_str(),
    ) {
        out.push(format!("這個 repo 是「{label}」類：{rule}。"));
    }
    let ho = &ctx["last_handoff"];
    let lp = &ctx["last_progress"];
    if ho.is_object() {
        // 「交接：」那行寫入時就截在 80 字（資料合約，跟 Python 同），常常切在路徑中間；
        // 開場給人／agent 看的改用完整的「完成」段，太長才截並補「…」
        let done = s(ho, "done");
        let shown = if done.trim().is_empty() {
            s(ho, "summary").to_string()
        } else {
            crate::pystr::clip(done.trim(), HANDOFF_DONE_CHARS)
        };
        // 同組別的 repo 留的交接（2026-11-10 R11）：標出是誰的，接續點是那邊的事，不是你的
        let here = w["repo"]["id"].as_str().unwrap_or("");
        let other = ho["repo"]
            .as_str()
            .filter(|r| !r.is_empty() && *r != here && !here.is_empty());
        match other {
            Some(r) => {
                out.push(format!(
                    "同組上次交接（在 {r}，{}，{}）：{shown}",
                    s(ho, "at"),
                    s(ho, "source")
                ));
                if let Some(ns) = ho["next_step"].as_str().filter(|x| !x.is_empty()) {
                    out.push(format!(
                        "  {r} 那邊下一步：{ns}（不是這個 repo 的事，除非使用者要你接）"
                    ));
                }
            }
            None => {
                out.push(format!(
                    "上次交接（{}，{}）：{shown}",
                    s(ho, "at"),
                    s(ho, "source")
                ));
                if let Some(ns) = ho["next_step"].as_str().filter(|x| !x.is_empty()) {
                    out.push(format!("  下次從這裡接：{ns}"));
                }
                if let Some(a) = ho["answered"]["answer"].as_str() {
                    let who = if ho["answered"]["by"] == "human" {
                        "使用者之後已經回覆"
                    } else {
                        "已照使用者設的規則放行"
                    };
                    out.push(format!(
                        "  {who}（{}）：「{a}」——照這個接，不要再問一次",
                        s(&ho["answered"], "at")
                    ));
                }
            }
        }
    } else if lp.is_object() {
        out.push(format!(
            "上次進度（{}，{}）：{}",
            py_str(&lp["at"]),
            s(lp, "source"),
            s(lp, "text")
        ));
    }
    // 下一步就是交接留下的那一步時不重複印（2026-11-10）
    let next_is_handoff = ho["next_step"]
        .as_str()
        .is_some_and(|ns| !ns.is_empty() && ctx["next"]["text"].as_str() == Some(ns));
    if ctx["next"].is_object() && !next_is_handoff {
        out.push(format!(
            "建議下一步：{}（依據：{}）",
            BACKFILL_TAIL.replace_all(s(&ctx["next"], "text"), ""),
            s(&ctx["next"], "source")
        ));
    }
    // 未結（2026-11-10 重寫）：agent 的作業是主軸，開場只列它現在能動手的——
    // ctx 的 open_loops 已經只剩最近 7 天有動靜的（agentapi::live_loops）；這裡再拿掉「等使用者決定」的，
    // 照該先處理的排、列前 OPENING_LOOPS 項、每項截到 OPENING_LOOP_CHARS 字（全文 next_work 看）。
    let loops = ctx["open_loops"].as_array().cloned().unwrap_or_default();
    let listed_total = ctx["open_loops_more"]["total"]
        .as_u64()
        .map(|n| n as usize)
        .unwrap_or(loops.len());
    let td = crate::agentapi::today();
    let mut actionable: Vec<Value> = loops
        .iter()
        .filter(|lp| !crate::agentapi::needs_person(s(lp, "text")))
        .cloned()
        .collect();
    let asks = loops.len() - actionable.len();
    crate::agentapi::sort_loops_for_reading(&mut actionable, &td);
    let total = listed_total - asks;
    if !actionable.is_empty() {
        out.push(format!("未結（{total}）："));
        for lp in actionable.iter().take(OPENING_LOOPS) {
            let flag = if lp["overdue"] == true {
                "，已逾期"
            } else {
                ""
            };
            let due = match lp["due"].as_str().filter(|d| !d.is_empty()) {
                Some(d) => format!("（due {d}{flag}）"),
                None => String::new(),
            };
            // Rust 才有（N-22）：回填來源的尾巴（「（回填自 … 會話 …）」）對 agent 沒用，開場不印（資料不動）
            let text = BACKFILL_TAIL.replace_all(s(lp, "text"), "");
            out.push(format!(
                "- {} {}{due}",
                py_str(&lp["id"]),
                crate::pystr::clip(text.trim_end(), OPENING_LOOP_CHARS)
            ));
        }
        let more = total.saturating_sub(actionable.len().min(OPENING_LOOPS));
        if more > 0 {
            out.push(format!("- …另 {more} 項（next_work 看）"));
        }
    }
    // 不列的只給數字：agent 知道有、使用者點名時查得到，但不佔脈絡
    let dormant = ctx["open_loops_dormant"]["count"].as_u64().unwrap_or(0) as usize;
    if asks + dormant > 0 {
        let mut parts = Vec::new();
        if asks > 0 {
            parts.push(format!("{asks} 項等使用者決定"));
        }
        if dormant > 0 {
            parts.push(format!(
                "{dormant} 項超過 {} 天沒動靜",
                crate::spine::LOOP_ACTIVE_DAYS
            ));
        }
        out.push(format!(
            "（另有未結不列：{}；使用者提到才查 `ctx todo list`）",
            parts.join("、")
        ));
    }
    // 2026-11-10：原本這裡有「## 提醒」一段（未結體檢、判斷回顧、關係建議…）——都是要人判斷的事，改由人在
    // `ctx health`／App 看，不再每場會話塞給 agent
    // 注意（2026-11-10）：只講 agent 所在這個 repo、而且它能處理的（沒提交的檔、採集失敗）。
    // 別的 repo 的狀況、「還算進行中嗎」這種分層問題是問人的，留在 App 收件匣，不進 agent 的開場。
    let here_repo = w["repo"]["id"].as_str().unwrap_or("");
    for a in ctx["attention"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|a| {
            a["repo"].as_str() == Some(here_repo)
                && a["kind"].as_str() != Some(crate::brief::QKind::Inactive.name())
        })
        .take(3)
    {
        // 收件匣的文案是問人的（「本週要處理嗎？」）；給 agent 的只講事實
        let text = s(a, "text");
        let text = text.strip_suffix("，本週要處理嗎？").unwrap_or(text);
        out.push(format!("注意：{text}（跟這次任務無關就別動）"));
    }
    let st = &ctx["agent_status"];
    if matches!(st["status"].as_str(), Some("waiting") | Some("blocked")) {
        out.push(format!(
            "上一個 agent 的狀態：{}（{}）{}",
            s(st, "status"),
            py_str(&st["at"]),
            st.get("text").map(py_str).unwrap_or_default()
        ));
    }
    // Rust 才有（2026-10-14）：牌組筆記——只一行（最新那則的開頭＋檔案位置），要看全文自己讀
    if let Some(n) = ctx["notes"]["items"].as_array().and_then(|a| a.first()) {
        let first = crate::pystr::splitlines(s(n, "text"))
            .first()
            .copied()
            .unwrap_or("")
            .to_string();
        out.push(format!(
            "組筆記（{} 則，最新 {}）：{}——全文：{}",
            py_str(&ctx["notes"]["total"]),
            s(n, "at"),
            crate::pystr::clip(&first, NOTE_LINE_CHARS),
            s(&ctx["notes"], "path")
        ));
    }
    // Rust 才有（2026-10-13）：組員名冊（context_for 的 roster）
    let roster: Vec<&Value> = ctx["roster"].as_array().into_iter().flatten().collect();
    if !roster.is_empty() {
        out.push(String::new());
        out.push(format!(
            "## 同組成員（{} 個；路徑可直接讀，要留引用就用 read_from）",
            roster.len()
        ));
        out.extend(
            roster
                .iter()
                .take(ROSTER_LINES)
                .map(|r| roster_line(r, trim.desc_chars)),
        );
        if roster.len() > ROSTER_LINES {
            out.push(format!(
                "- …另 {} 個（context_for 的 roster 有完整清單）",
                roster.len() - ROSTER_LINES
            ));
        }
        let you_missing = roster
            .iter()
            .any(|r| r["you"] == true && r["description_source"] != "registry");
        if you_missing {
            out.push(
                "你所在的 repo 還沒寫介紹：手上的事做完，可用 describe_repo 補一句介紹與角色（存在 spine，不動 repo）。"
                    .into(),
            );
        }
    }
    if !c.neighbors.is_empty() {
        out.push(String::new());
        out.push(
            "## 鄰居 repo（有關係的；要它們的東西用 read_from `<repo>:<export>/子路徑`，不要寫死路徑）"
                .into(),
        );
        out.extend(crossref::neighbor_lines(&c.neighbors, 4));
    }
    // 2026-11-10 R7：只給一行數字——跟這次任務有關時 agent 才需要細節（`ctx refs drift`），原本每場列 3～4 行
    if !c.drift.is_empty() {
        out.push(format!(
            "你之前引用過的上游檔有 {} 份之後又改了；這次要用到那些結論時先 `ctx refs drift` 看是哪些。",
            c.drift.len()
        ));
    }
    out.extend([
        String::new(),
        "## 工作約定（repo-context）".into(),
        format!("- 範圍＝「{label}」。寫入其他組會被工具拒絕；要跨組先問使用者。"),
        // 2026-11-10 R6：工具名單 agent 自己的工具清單就看得到，只留沒掛 MCP 時的退路；
        // supersedes／outcome_of／workbench_apply 這些用法寫在各工具的說明裡，不在每場開場重講
        "- 沒掛 MCP repo-context 時，同名功能用 `ctx <where|context|next|log|todo|status|handoff|search> --json`。".into(),
        "- 做了判斷→log_decision；發現待辦→add_todo；等使用者或卡住→report_status；使用者說以後都要這樣→add_standard（照抄原話）。".into(),
        // F-126 漸進揭露：先問誰有、再看入口卡、之後自己讀（字數不比原本多）
        "- 要別的 repo 的資料：search_knowledge 問誰有 → repo_entry 看從哪讀起 → 自己讀；要歸納才 ask_repo（慢）。"
            .into(),
        // F-121 對講（Rust 才有）
        "- 要同組另一個 repo 的 agent 做事、或告訴它你改了它會用到的東西→send_message（它在跑就直接送到，回覆會送回你）；收到〔對講〕就處理並帶 re 回覆；messages 看往來與誰在跑。".into(),
        "- 收尾一定呼叫 handoff（完成了什麼、下次從哪接）；沒交接的會話會被記成未交接。".into(),
    ]);
    out.join("\n")
}

/// 對應 `hooks._git_lines`：`git -C <path> ...` 的非空行；失敗＝空。
fn git_lines(path: &str, args: &[&str]) -> Vec<String> {
    let p = expanduser(path);
    let (rc, out) = crossref::git(&p, args, Duration::from_secs(10));
    if rc != 0 {
        return Vec::new();
    }
    out.lines()
        .filter(|l| !l.trim().is_empty())
        .map(str::to_string)
        .collect()
}

/// 對應 `hooks.session_start`：回傳要印到 stdout 的字串（SessionStart hook 的 JSON 輸出）；不適用就回空字串。
pub fn session_start(spine_dir: &Path, payload: &Value, now: Option<NaiveDateTime>) -> String {
    session_start_inner(spine_dir, payload, now).unwrap_or_default()
}

fn session_start_inner(
    spine_dir: &Path,
    payload: &Value,
    now: Option<NaiveDateTime>,
) -> Result<String> {
    let cwd = match payload
        .get("cwd")
        .and_then(Value::as_str)
        .filter(|c| !c.is_empty())
    {
        Some(c) => c.to_string(),
        None => std::env::current_dir()?.to_string_lossy().into_owned(),
    };
    let cwd_p = PathBuf::from(&cwd);
    let w = agentapi::where_am_i(spine_dir, Some(&cwd_p))?;
    let Some(repo) = w.repo.clone() else {
        // F-125：在 spine 裡開的會話＝總管——注入總管簡報＋作業規則。不記 marker：總管不交接，
        // SessionEnd 找不到 marker 就什麼都不記（不會被當成「沒交接就結束」，別的 repo 的事件也算不到它頭上）。
        if w.in_spine {
            return steward_start(spine_dir, payload, now);
        }
        return Ok(String::new());
    };
    let ctx = agentapi::context_for_full(spine_dir, &Target::at(&cwd_p), false)?;
    if ruminate::is_stale(spine_dir, now) {
        // 背景補跑；這次開場用上一輪的結果
        let _ = ruminate::spawn_detached(spine_dir);
    }
    let now = now.unwrap_or_else(|| Local::now().naive_local());
    let mut text = render_start(&ctx);
    // F-136 驗收標準：使用者說過「以後都要這樣」的（不算進開場預算——最多 6 條，沒有就一個字都不多）
    for l in crate::standards::opening_lines(spine_dir, &repo.id) {
        text.push('\n');
        text.push_str(&l);
    }
    // F-133 工作台 skill 第 1 層：只有納管 repo 的會話看得到（不算進開場預算——有上限，見 shared_skills::opening）
    if let Some(skills) = crate::shared_skills::opening(spine_dir) {
        text.push_str("\n\n");
        text.push_str(&skills);
    }
    // F-144：等人驗收的積太多了
    if let Some(l) = crate::spine::iter_events(spine_dir)
        .ok()
        .and_then(|ev| agentapi::check_load_of(&ev, &repo.id, now))
    {
        text.push_str("\n\n");
        text.push_str(&l.opening());
    }
    // F-142：遠端有沒有比較新——已經知道的現在就說，同時背景抓最新的、有變再由之後的 hook 說。
    // 參考 repo 不看；失敗不影響開場
    if crate::registry::get_repo(spine_dir, &repo.id).is_ok_and(|r| !r.is_reference()) {
        if let Some(l) = crate::remote_watch::start(spine_dir, &cwd_p, payload) {
            text.push_str("\n\n");
            text.push_str(&l);
        }
    }
    // F-121 對講：別的 repo 的 agent 留給這個 repo 的話（不算進開場預算——是點名給你的）
    let mail = agentapi::mailbox::take_for(
        spine_dir,
        &cwd_p,
        agentapi::mailbox::sid_from_env().as_deref(),
        agentapi::mailbox::Via::Start,
        Some(now),
    );
    if !mail.is_empty() {
        text.push_str("\n\n");
        text.push_str(&agentapi::mailbox::render(&mail));
    }
    let output = py_dumps(&json!({"hookSpecificOutput": {
        "hookEventName": "SessionStart",
        "additionalContext": text,
    }}));
    if !has_session_id(payload) {
        // 刻意差異（N-14）：沒有 session_id 的不是 Claude Code 開的會話（手動試跑、量測、誤觸）——
        // 照樣輸出注入內容，但不記 marker：Python 會寫成 `unknown.json`，之後被當成一場會話、
        // 下一個同樣沒 id 的 session-end 還會把它記成「未交接」。
        return Ok(output);
    }
    let d = marker_dir(spine_dir);
    std::fs::create_dir_all(&d)?;
    let head = git_lines(&repo.path, &["rev-parse", "HEAD"])
        .into_iter()
        .next();
    let marker = json!({
        "session_id": payload.get("session_id").cloned().unwrap_or(Value::Null),
        "cwd": cwd,
        "started": now.format("%Y-%m-%d %H:%M").to_string(),
        "started_iso": now.format("%Y-%m-%dT%H:%M:%S").to_string(),
        "repo": repo.id, "repo_path": repo.path,
        // 記下開場時的 HEAD：結束時只算這之後的 commit（用時間窗會把既有 commit 算進來）
        "head": head,
        "group": ctx.value["scope"]["group"], "repos": ctx.value["scope"]["repos"],
    });
    // 哪一家開的：只有不是 Claude Code 時才記（Claude Code 的標記檔跟 Python 版一字不差；沒這個鍵＝Claude Code）
    let mut marker = marker;
    let kind = agent_of(payload, AGENT_KEY);
    if kind != AgentKind::ClaudeCode {
        marker["agent"] = json!(kind.name());
    }
    std::fs::write(
        d.join(format!("{}.json", safe(payload.get("session_id")))),
        py_dumps(&marker),
    )?;
    let _ = sweep_stale_markers(spine_dir, now);
    Ok(output)
}

/// 總管會話的開場（F-125）：簡報＋作業規則；真的會話（有 session_id）才記「總管看過了」，
/// 下次簡報的 registry 變更從這裡算。
fn steward_start(spine_dir: &Path, payload: &Value, now: Option<NaiveDateTime>) -> Result<String> {
    let now = now.unwrap_or_else(|| Local::now().naive_local());
    let b = crate::steward::brief(spine_dir, now)?;
    if has_session_id(payload) {
        crate::steward::mark_seen(spine_dir, now)?;
    }
    Ok(py_dumps(&json!({"hookSpecificOutput": {
        "hookEventName": "SessionStart",
        "additionalContext": format!("{}\n\n{}", b.text, crate::steward::RULES_MD.trim_end()),
    }})))
}

/// Rust 才有（N-16）：會話被直接關掉（沒走 SessionEnd）時 marker 會一直留著。開場時把開了超過
/// [`STALE_MARKER_DAYS`] 天的當成已結束：照 SessionEnd 的規則判斷（有事發生又沒交接才記一筆），然後清掉。
/// 門檻保守——會話可能一開好幾天。
pub const STALE_MARKER_DAYS: i64 = 7;

fn sweep_stale_markers(spine_dir: &Path, now: NaiveDateTime) -> Result<usize> {
    let mut n = 0;
    for ent in std::fs::read_dir(marker_dir(spine_dir))?.flatten() {
        let p = ent.path();
        let Ok(text) = std::fs::read_to_string(&p) else {
            continue;
        };
        let Ok(m) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let started = m["started_iso"]
            .as_str()
            .and_then(|t| NaiveDateTime::parse_from_str(t, "%Y-%m-%dT%H:%M:%S").ok());
        if !started.is_some_and(|t| now - t > chrono::Duration::days(STALE_MARKER_DAYS)) {
            continue;
        }
        let sid = p
            .file_stem()
            .map(|x| x.to_string_lossy().into_owned())
            .unwrap_or_default();
        let payload = json!({
            "session_id": sid,
            "reason": format!("超過 {STALE_MARKER_DAYS} 天沒有收到結束訊號，會話可能被直接關掉"),
        });
        session_end(spine_dir, &payload, Some(now));
        let _ = std::fs::remove_file(&p); // session_end 沒處理到（例如壞檔）也要清
        n += 1;
    }
    Ok(n)
}

/// hook 輸入有沒有可用的 session_id（[`safe`] 會換成 `unknown` 的那些都算沒有）。
fn has_session_id(payload: &Value) -> bool {
    safe(payload.get("session_id")) != "unknown"
}

/// 對應 `hooks.session_end`：會話結束——沒交接但有事發生 → suggestion [hook]。回傳寫入的事件 dict 或 None。
/// 「沒交接就結束」事件裡接回那場會話的一行：`接續：claude --resume <id>（目錄 <cwd>）`；
/// Codex 的會話是 `接續：codex resume <id>（目錄 <cwd>）`（2026-11-14）。
pub const RESUME_PREFIX: &str = "接續：claude --resume ";
/// 那一行的開頭（後面接那一家的接續指令）。
const RESUME_LINE: &str = "接續：";

/// hook 指令帶的 `--agent`（`ctx setup --codex` 掛的 hook 會帶）塞進 payload 的鍵：這場會話是哪一家開的。
const AGENT_KEY: &str = "ctx_agent";

/// payload／開場標記裡記的是哪一家；沒記（舊標記、Claude Code 的 hook 不帶）＝Claude Code。
fn agent_of(v: &Value, key: &str) -> AgentKind {
    v.get(key)
        .and_then(Value::as_str)
        .and_then(AgentKind::parse)
        .unwrap_or(AgentKind::ClaudeCode)
}

/// 從事件內文找回 (會話 id, 目錄, 哪一家)。格式見 [`RESUME_PREFIX`]；id 不合格＝None。
pub fn resume_line(body: &str) -> Option<(String, String, AgentKind)> {
    let rest = body.lines().find_map(|l| l.strip_prefix(RESUME_LINE))?;
    let (cmd, dir) = rest.split_once("（目錄 ")?;
    let dir = dir.strip_suffix('）')?;
    [AgentKind::ClaudeCode, AgentKind::Codex]
        .into_iter()
        .find_map(|kind| {
            let id = cmd.rsplit(' ').next()?;
            (crate::history::valid_session_id(id)
                && kind.resume_command(id).as_deref() == Some(cmd))
            .then(|| (id.to_string(), dir.to_string(), kind))
        })
}

pub fn session_end(spine_dir: &Path, payload: &Value, now: Option<NaiveDateTime>) -> Option<Value> {
    session_end_inner(spine_dir, payload, now).ok().flatten()
}

fn session_end_inner(
    spine_dir: &Path,
    payload: &Value,
    now: Option<NaiveDateTime>,
) -> Result<Option<Value>> {
    if !has_session_id(payload) {
        return Ok(None); // 同 session_start：沒 id 的不是一場會話
    }
    let p = marker_dir(spine_dir).join(format!("{}.json", safe(payload.get("session_id"))));
    if !p.exists() {
        return Ok(None);
    }
    let m: Value = serde_json::from_str(&std::fs::read_to_string(&p)?)?;
    std::fs::remove_file(&p)?;
    let group = m["group"]
        .as_str()
        .filter(|g| !g.is_empty())
        .map(str::to_string);
    let repos: Option<Vec<String>> = m["repos"].as_array().map(|a| {
        a.iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect()
    });
    let started = m["started"]
        .as_str()
        .ok_or_else(|| crate::Error::invalid("marker 缺 started"))?
        .to_string();
    let (mut traces, mut handed_off) = (0usize, false);
    for ev in spine::iter_events(spine_dir)? {
        // 人在終端回答決策卡的留痕（F-123）不是這場會話的工作
        if ev.stamp() < started
            || ev.source == "hook"
            || ev.source == "monitor"
            || spine::is_decide_record(&ev)
            || spine::is_standard_record(&ev)
        {
            continue;
        }
        if !agentapi::in_scope_of(&ev, group.as_deref(), repos.as_deref()) {
            continue;
        }
        traces += 1;
        if ev.etype == EventType::Decision && ev.body.starts_with("交接") {
            handed_off = true;
        }
    }
    if handed_off {
        return Ok(None);
    }
    let repo_path = s(&m, "repo_path");
    let commits = match m["head"].as_str().filter(|h| !h.is_empty()) {
        Some(h) => git_lines(repo_path, &["log", &format!("{h}..HEAD"), "--format=%h %s"]),
        None => git_lines(
            repo_path,
            &[
                "log",
                &format!("--since={}", s(&m, "started_iso")),
                "--format=%h %s",
            ],
        ),
    };
    let dirty = git_lines(repo_path, &["--no-optional-locks", "status", "--porcelain"]);
    if commits.is_empty() && dirty.is_empty() && traces == 0 {
        return Ok(None); // 無事不報：什麼都沒發生的會話不留痕
    }
    let mut first_fact = format!("期間 {} 個 commit", commits.len());
    if !commits.is_empty() {
        let subjects: Vec<&str> = commits
            .iter()
            .take(3)
            .map(|c| c.split_once(' ').map(|(_, s)| s).unwrap_or(c))
            .collect();
        first_fact.push_str(&format!(
            "（{}{}）",
            subjects.join("；"),
            if commits.len() > 3 { "…" } else { "" }
        ));
    }
    let facts = [
        first_fact,
        format!("{} 目前未提交 {} 個檔", s(&m, "repo"), dirty.len()),
        format!("範圍內留痕 {traces} 筆"),
    ];
    let toks = agentapi::tokens_of(group.as_deref(), repos.as_deref(), Some(s(&m, "repo")));
    let reason = payload
        .get("reason")
        .filter(|r| !r.is_null() && r.as_str() != Some(""))
        .map(py_str)
        .unwrap_or_else(|| "結束".into());
    let mut body = format!(
        "agent 會話結束但沒有交接（{started} 開始，{reason}）\n{}\n下次開場先補交接：做到哪、剩什麼、下次從哪接。",
        facts.join("；")
    );
    // F-77（Rust 才有）：記下怎麼接回那場會話——收件匣卡片據此給「接續補交接」，人也能自己貼到終端
    let sid = payload
        .get("session_id")
        .and_then(Value::as_str)
        .unwrap_or("");
    let dir = payload
        .get("cwd")
        .and_then(Value::as_str)
        .filter(|c| !c.is_empty())
        .unwrap_or(repo_path);
    if crate::history::valid_session_id(sid) && !dir.is_empty() {
        if let Some(cmd) = agent_of(&m, "agent").resume_command(sid) {
            body.push_str(&format!("\n{RESUME_LINE}{cmd}（目錄 {dir}）"));
        }
    }
    let ev = spine::append_event(spine_dir, "suggestion", "hook", &toks, &body, now)?;
    Ok(Some(agentapi::event_dict(&ev)))
}

/// 對應 `ctx hook <event>` 的引擎部分（Python `cli/setup.cmd_hook`）：stdin 是 hook JSON（壞的或空的＝`{}`），
/// event＝`session-start`｜`session-end`。回傳要印到 stdout 的字串（空＝不印）。永遠不失敗。
pub fn run_hook(spine_dir: &Path, event: &str, stdin: &str) -> String {
    run_hook_for(spine_dir, event, stdin, None)
}

/// 同 [`run_hook`]，`agent`＝hook 指令帶的 `--agent`（哪一家的 CLI 叫的；None＝Claude Code）。
pub fn run_hook_for(
    spine_dir: &Path,
    event: &str,
    stdin: &str,
    agent: Option<AgentKind>,
) -> String {
    let mut payload = parse_payload(stdin);
    if let (Some(a), Some(m)) = (agent, payload.as_object_mut()) {
        m.insert(AGENT_KEY.into(), json!(a.name()));
    }
    if event == "session-start" {
        session_start(spine_dir, &payload, None)
    } else {
        session_end(spine_dir, &payload, None);
        let _ = spine::autocommit(spine_dir, None);
        String::new()
    }
}

/// hook stdin → JSON（Python `json.loads(sys.stdin.read() or "{}")`，壞的＝`{}`）。
pub fn parse_payload(stdin: &str) -> Value {
    let text = if stdin.is_empty() { "{}" } else { stdin };
    serde_json::from_str(text).unwrap_or_else(|_| json!({}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(members: usize) -> ContextFor {
        let long = "很長的介紹".repeat(30);
        let roster: Vec<Value> = (0..members)
            .map(
                |i| json!({"id": format!("r{i}"), "path": format!("/x/r{i}"), "description": long}),
            )
            .collect();
        ContextFor {
            value: json!({"where": {"repo": {"id": "r0"}}, "scope": {"label": "g", "repos": ["r0"]},
                          "goal": {"text": "目標"}, "roster": roster}),
            neighbors: vec![],
            drift: vec![],
        }
    }

    #[test]
    fn small_context_is_not_trimmed() {
        let t = render_start(&ctx(2));
        assert!(t.chars().count() <= START_BUDGET);
        assert!(t.contains(&"很長的介紹".repeat(30)));
    }

    #[test]
    fn over_budget_clips_roster_keeps_conventions() {
        let t = render_start(&ctx(20));
        assert!(t.chars().count() <= START_BUDGET, "{}", t.chars().count());
        assert!(!t.contains(&"很長的介紹".repeat(30)));
        assert!(t.contains("## 工作約定"));
    }

    #[test]
    fn opening_has_no_fresh_section() {
        // 反芻新料不進 agent 的脈絡（2026-11-10：推 253 用上 1）
        assert!(!render_start(&ctx(2)).contains("新料"));
    }
}
