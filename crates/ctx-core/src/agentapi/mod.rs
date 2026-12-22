//! Agent 介面（2026-09-25 Agent 友善輪）——agent 是主要使用者，不是被請進工作台的客人。
//! 對應 `repo_context/agentapi.py`。
//!
//! 之前的問題：agent 只有從工作台開、cwd 在 spine 時才拿得到脈絡；MCP 工具照規格編號切，不照
//! agent 的工作切；輸出是給人看的中文表格，沒有可引用的 id；範圍只是 prompt 裡的約定。
//!
//! 這一層把「agent 一次工作」需要的動作收成幾個函數，全部回 JSON（`serde_json::Value`，鍵序同 Python）：
//! where_am_i → context_for → next_work → log_decision／add_todo／close_todo → report_status → handoff；
//! 另有 search_knowledge、resolve_ref／read_from／ask_repo／repo_status（跨 repo 參考）。
//! MCP 工作層、CLI（--json）、Claude Code hooks 都呼叫這裡——同一份邏輯，三個入口。
//!
//! 範圍紀律（從約定變成機制）：沒指定範圍＝依 cwd 推出「主場」；查詢預設只回主場範圍；
//! 寫入主場以外的範圍會被拒（`Error::Rejected{code:"cross_scope"}`），要先問使用者、
//! 確認後帶 `cross_scope_ok=true` 才寫得進去。
//!
//! 錯誤：Python `AgentError(code, message, hint)` → [`Error::Rejected`]；
//! 入口用 [`error_dict`] 轉成 `{ok:false,error,message,hint}`。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use chrono::Local;
use regex::Regex;
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::sync::LazyLock;

use crate::ask::{Ask, AskInput};
use crate::crossref::{self, Drift, Neighbor, RunText, MAX_READ_CHARS};
use crate::fsutil::{expanduser, resolve as py_resolve};
use crate::knowledge;
use crate::pack::RepoRef;
use crate::pystr::{repr, splitlines};
use crate::registry::{self, Repo};
use crate::repocard::{self, ProcProbe};
use crate::ruminate;
use crate::spine::{self, Event, EventType};
use crate::status::{self, AgentStatus, StatusRecord};
use crate::{brief, collect, config, context, summary, Error, Result};

pub use crate::status::{get_status, STATUSES};

/// 對應 `AgentError(code, message, hint)` 的建構。
pub fn agent_error(
    code: crate::RejectCode,
    message: impl Into<String>,
    hint: Option<&str>,
) -> Error {
    Error::rejected(code, message, hint.map(str::to_string))
}

/// 對應 `AgentError.to_dict`：`{ok:false, error, message, hint?}`。
/// 非 Rejected 的錯誤（Python 會冒成一般例外）以 `error` 依種類標示：Invalid／Validation＝bad_request，其餘＝internal。
pub fn error_dict(e: &Error) -> Value {
    let (code, message, hint) = match e {
        Error::Rejected {
            code,
            message,
            hint,
        } => (code.as_str(), message.clone(), hint.clone()),
        Error::Invalid(m) | Error::Validation(m) => ("bad_request", m.clone(), None),
        other => ("internal", other.to_string(), None),
    };
    let mut out = Map::new();
    out.insert("ok".into(), Value::Bool(false));
    out.insert("error".into(), Value::String(code.into()));
    out.insert("message".into(), Value::String(message));
    if let Some(h) = hint.filter(|h| !h.is_empty()) {
        out.insert("hint".into(), Value::String(h));
    }
    Value::Object(out)
}

/// 呼叫端指定的範圍：cwd（推主場）＋可選的 group／repos（明確範圍）。
/// 對應 Python 各函數的 `cwd=None, group=None, repos=None` 參數。
#[derive(Debug, Clone, Default)]
pub struct Target {
    /// None＝行程目前目錄。
    pub cwd: Option<PathBuf>,
    pub group: Option<String>,
    /// Python 也收逗號字串——呼叫端用 [`registry::split_ids`] 先拆；空字串項會被略過。
    pub repos: Option<Vec<String>>,
}

impl Target {
    /// 只給 cwd（主場範圍）。
    pub fn at(cwd: impl Into<PathBuf>) -> Self {
        Target {
            cwd: Some(cwd.into()),
            ..Default::default()
        }
    }
    pub fn with_group(mut self, g: impl Into<String>) -> Self {
        self.group = Some(g.into());
        self
    }
    pub fn with_repos<S: AsRef<str>>(mut self, ids: &[S]) -> Self {
        self.repos = Some(ids.iter().map(|s| s.as_ref().to_string()).collect());
        self
    }
}

// ---------------------------------------------------------------- 定位與範圍

fn resolve_path(p: &Path) -> PathBuf {
    py_resolve(&expanduser(p))
}

/// where_am_i 裡的 repo 摘要。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WhereRepo {
    pub id: String,
    /// registry 裡登記的原字串
    pub path: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub tier: String,
}

/// 對應 `where_am_i` 回傳的 dict（鍵序同 Python）。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Where {
    pub cwd: String,
    pub spine: String,
    pub registered: bool,
    pub in_spine: bool,
    pub repo: Option<WhereRepo>,
    pub groups: Vec<String>,
    pub group: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

impl Where {
    fn repo_id(&self) -> Option<&str> {
        self.repo.as_ref().map(|r| r.id.as_str())
    }
}

/// 對應 `agentapi.where_am_i`：cwd → 所在 repo、所屬組、主場範圍。認不出來也回結果（registered=false＋hint）。
/// App 開 agent 會話時放進環境的牌組名（見 `term::create_agent`）：會話裡的 hook 與 MCP 都拿它當主場的組。
pub const HOME_GROUP_ENV: &str = "CTX_HOME_GROUP";

/// 屬於多個組的 repo 這次用了哪個組、為什麼。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HomeGroupWhy {
    /// 沒有別的線索：第一個（或只有一個、沒有）。
    First,
    /// App 開這場會話時指定的。
    Session,
    /// 使用者在 App 正看著的牌組。
    Screen,
}

fn pick_home_group(spine_dir: &Path, groups: &[String]) -> (Option<String>, HomeGroupWhy) {
    if groups.len() > 1 {
        let has = |g: &str| groups.iter().any(|x| x == g);
        if let Some(g) = std::env::var(HOME_GROUP_ENV).ok().filter(|g| has(g)) {
            return (Some(g), HomeGroupWhy::Session);
        }
        if let Some(g) = crate::screen::read(spine_dir)
            .and_then(|sc| sc.input.group)
            .filter(|g| has(g))
        {
            return (Some(g), HomeGroupWhy::Screen);
        }
    }
    (groups.first().cloned(), HomeGroupWhy::First)
}

pub fn where_am_i(spine_dir: &Path, cwd: Option<&Path>) -> Result<Where> {
    let here = match cwd {
        Some(c) => resolve_path(c),
        None => resolve_path(&std::env::current_dir()?),
    };
    let data = registry::load(spine_dir)?;
    let mut best: Option<(&Repo, usize)> = None;
    for r in &data.repos {
        let root = resolve_path(Path::new(&r.path_str()));
        if here.starts_with(&root) {
            let len = root.to_string_lossy().len();
            if best.is_none_or(|(_, l)| len > l) {
                best = Some((r, len));
            }
        }
    }
    let best = best.map(|(r, _)| r);
    let groups: Vec<String> = match best {
        Some(b) => {
            let id = b.id();
            data.groups
                .iter()
                .filter(|g| g.members().contains(&id))
                .map(|g| g.name())
                .collect()
        }
        None => Vec::new(),
    };
    let sp = resolve_path(spine_dir);
    let in_spine = here.starts_with(&sp);
    let mut out = Where {
        cwd: here.to_string_lossy().into_owned(),
        spine: sp.to_string_lossy().into_owned(),
        registered: best.is_some(),
        in_spine,
        repo: None,
        group: None,
        groups,
        note: None,
        hint: None,
    };
    // 屬於多個組時用哪一個（2026-11-10，Rust 才有）：App 開會話時指定的組 → 使用者在 App 正看著的牌組 → 第一個。
    // 之前一律第一個：在 MI3.0 工作時開 RD-ontology 的會話，拿到的卻是 Knowledge 的未結與名冊。
    let (picked, why) = pick_home_group(spine_dir, &out.groups);
    out.group = picked;
    if let Some(b) = best {
        out.repo = Some(WhereRepo {
            id: b.id(),
            path: b.path_str(),
            kind: b.kind().unwrap_or_else(|| "mine".into()),
            tier: b.tier_str().unwrap_or_else(|| "active".into()),
        });
        if out.groups.len() > 1 {
            out.note = Some(match why {
                HomeGroupWhy::First => format!(
                    "此 repo 屬於多個組（{}），預設用第一個；要換組就在呼叫時帶 group。",
                    out.groups.join("、")
                ),
                HomeGroupWhy::Session => format!(
                    "此 repo 屬於多個組（{}），這場會話是從「{}」開的，就用它；要換組就在呼叫時帶 group。",
                    out.groups.join("、"),
                    out.group.as_deref().unwrap_or("")
                ),
                HomeGroupWhy::Screen => format!(
                    "此 repo 屬於多個組（{}），使用者在工作台正看著「{}」，就用它；要換組就在呼叫時帶 group。",
                    out.groups.join("、"),
                    out.group.as_deref().unwrap_or("")
                ),
            });
        } else if out.groups.is_empty() {
            out.note = Some("此 repo 還沒編進任何組，範圍只有它自己。".into());
        }
    } else if in_spine {
        out.note = Some("cwd 在 spine repo 裡：沒有主場範圍，查詢預設是全部 repo。".into());
    } else {
        out.hint = Some(format!(
            "這個目錄沒登記在 registry。可請使用者跑 `ctx registry add <id> {}`，或在工作台首頁掃描登記。",
            out.cwd
        ));
    }
    Ok(out)
}

/// 範圍（對應 Python `_scope_of` 回傳的 dict）。`repos=None`＝全部。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Scope {
    pub group: Option<String>,
    pub repos: Option<Vec<String>>,
    pub label: String,
    #[serde(skip)]
    pub explicit: bool,
}

impl Scope {
    fn ids(&self) -> &[String] {
        self.repos.as_deref().unwrap_or(&[])
    }
    /// 對應 Python `_in`：group 與 repos 都沒有＝全部。
    fn contains(&self, ev: &Event) -> bool {
        if self.group.is_none() && self.repos.is_none() {
            return true;
        }
        spine::in_scope(ev, self.group.as_deref(), self.ids())
    }
}

fn scope_of(spine_dir: &Path, w: &Where, t: &Target) -> Result<Scope> {
    let repos: Vec<String> = t
        .repos
        .iter()
        .flatten()
        .map(|r| r.trim().to_string())
        .filter(|r| !r.is_empty())
        .collect();
    if !repos.is_empty() {
        let (gname, entries) = registry::resolve_group(spine_dir, None, Some(&repos))?;
        return Ok(Scope {
            group: None,
            repos: Some(entries.iter().map(Repo::id).collect()),
            label: gname,
            explicit: true,
        });
    }
    if let Some(g) = t.group.as_deref().filter(|g| !g.is_empty()) {
        let (_, entries) = registry::resolve_group(spine_dir, Some(g), None)?;
        return Ok(Scope {
            group: Some(g.into()),
            repos: Some(entries.iter().map(Repo::id).collect()),
            label: g.into(),
            explicit: true,
        });
    }
    if let Some(g) = &w.group {
        let (_, entries) = registry::resolve_group(spine_dir, Some(g), None)?;
        return Ok(Scope {
            group: Some(g.clone()),
            repos: Some(entries.iter().map(Repo::id).collect()),
            label: g.clone(),
            explicit: false,
        });
    }
    if let Some(rid) = w.repo_id() {
        return Ok(Scope {
            group: None,
            repos: Some(vec![rid.to_string()]),
            label: rid.to_string(),
            explicit: false,
        });
    }
    Ok(Scope {
        group: None,
        repos: None,
        label: "全部".into(),
        explicit: false,
    })
}

/// 對應 `_home_ids`：主場涵蓋的 repo id（所在 repo 所屬全部組的成員；沒組＝它自己）。
fn home_ids(spine_dir: &Path, w: &Where) -> Result<Option<HashSet<String>>> {
    let Some(rid) = w.repo_id() else {
        return Ok(None);
    };
    let mut ids: HashSet<String> = HashSet::from([rid.to_string()]);
    for g in registry::load(spine_dir)?.groups {
        if w.groups.contains(&g.name()) {
            ids.extend(g.members());
        }
    }
    Ok(Some(ids))
}

/// 對應 `_check_write_scope`：寫入主場以外＝拒寫（除非使用者已確認）。主場不明時不擋。
fn check_write_scope(spine_dir: &Path, w: &Where, s: &Scope, cross_scope_ok: bool) -> Result<()> {
    if cross_scope_ok || !s.explicit {
        return Ok(());
    }
    let Some(home) = home_ids(spine_dir, w)? else {
        return Ok(());
    };
    if s.group.as_ref().is_some_and(|g| w.groups.contains(g)) {
        return Ok(());
    }
    if let Some(r) = &s.repos {
        if !r.is_empty() && r.iter().all(|x| home.contains(x)) {
            return Ok(());
        }
    }
    let groups = if w.groups.is_empty() {
        "無組".to_string()
    } else {
        w.groups.join("、")
    };
    Err(agent_error(
        crate::RejectCode::CrossScope,
        format!(
            "要寫入的範圍「{}」不在你的主場（{}／{groups}）。",
            s.label,
            w.repo_id().unwrap_or_default()
        ),
        Some("先問使用者是否要跨組留痕；使用者同意後再帶 cross_scope_ok=true 重試。"),
    ))
}

/// 對應 `_tokens_for`：寫入事件的範圍 token。
fn tokens_for(s: &Scope, repo_id: Option<&str>) -> Vec<String> {
    let mut toks = Vec::new();
    if let Some(g) = &s.group {
        toks.push(format!("group:{g}"));
    }
    match repo_id {
        Some(rid) if s.repos.is_none() || s.ids().iter().any(|x| x == rid) => {
            toks.push(format!("repo:{rid}"))
        }
        _ => {
            if let Some([only]) = s.repos.as_deref() {
                toks.push(format!("repo:{only}"));
            }
        }
    }
    toks
}

fn entries_of(spine_dir: &Path, s: &Scope) -> Result<Vec<Repo>> {
    match &s.repos {
        None => Ok(registry::load(spine_dir)?.repos),
        Some(ids) => ids
            .iter()
            .map(|i| registry::get_repo(spine_dir, i))
            .collect(),
    }
}

fn scope_json(s: &Scope) -> Value {
    json!({"group": s.group, "repos": s.repos, "label": s.label})
}

// ---------------------------------------------------------------- 事件的 JSON 形狀

/// 對應 `_first`：body 第一行；沒有 body＝tokens 以空白串。
fn first(ev: &Event) -> String {
    if ev.body.is_empty() {
        ev.tokens.join(" ")
    } else {
        splitlines(&ev.body)
            .first()
            .map(|s| s.to_string())
            .unwrap_or_default()
    }
}

fn kv_opt(ev: &Event, k: &str) -> Option<String> {
    ev.kv(k).map(str::to_string)
}

/// 對應 `agentapi.event_ref`：可放進 `ref:` token 的鍵——有 id 用 id，沒有用 HH:MM。
pub fn event_ref(ev: &Event) -> String {
    ev.reference()
}

/// 對應 `agentapi.event_dict`。
pub fn event_dict(ev: &Event) -> Value {
    json!({
        "ref": event_ref(ev), "date": ev.date, "time": ev.time,
        "type": ev.etype.as_str(), "source": ev.source, "group": kv_opt(ev, "group"),
        "repo": kv_opt(ev, "repo"), "text": first(ev), "body": ev.body,
    })
}

/// context_for 的最近事件（2026-11-10 夜間檢討 R3，Rust 才改）：同一份資料 agent 每場都要付 token，所以——
/// 上次交接那筆不重複（已在 `last_handoff`）；未結的開／關與 hook 的提醒不列（未結在 `open_loops`，R11）；
/// 連續、同類型、同一句話的併成一筆帶 `count`；
/// `body` 只在比 `text` 多東西時才給。
fn recent_compact<'a>(
    newest_first: impl Iterator<Item = &'a Event>,
    skip_ref: Option<&str>,
    max: usize,
) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    for e in newest_first {
        let r = event_ref(e);
        if skip_ref == Some(r.as_str()) {
            continue;
        }
        let text = first(e);
        if let Some(last) = out.last_mut() {
            if last["type"] == e.etype.as_str() && last["text"] == text.as_str() {
                let n = last["count"].as_u64().unwrap_or(1) + 1;
                last["count"] = json!(n);
                continue;
            }
        }
        if out.len() == max {
            break;
        }
        let mut d = event_dict(e);
        if e.body.trim() == text.trim() {
            if let Some(m) = d.as_object_mut() {
                m.remove("body");
            }
        }
        out.push(d);
    }
    out
}

pub(crate) fn today() -> String {
    Local::now().format("%Y-%m-%d").to_string()
}

/// 對應 `agentapi.loop_dict`。`today` 預設今天。
pub fn loop_dict(ev: &Event, today_s: Option<&str>) -> Value {
    let t = today_s.map(str::to_string).unwrap_or_else(today);
    let due = ev.kv("due").filter(|d| !d.is_empty());
    json!({
        "id": ev.num(), "text": first(ev), "due": due,
        "overdue": due.is_some_and(|d| d < t.as_str()), "group": kv_opt(ev, "group"),
        "repo": kv_opt(ev, "repo"), "opened": ev.stamp(),
        "source": ev.source,
    })
}

/// 逾期超過這麼多天還沒結＝擱置：排到清單最後、開場不逐項列（2026-11-10）。
pub const STALE_OVERDUE_DAYS: i64 = 14;

/// 這項未結是不是擱置（到期日比 `today` 早超過 [`STALE_OVERDUE_DAYS`] 天）。日期看不懂就當不是。
pub fn loop_stale(due: Option<&str>, today: &str) -> bool {
    let parse = |d: &str| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok();
    match (due.and_then(parse), parse(today)) {
        (Some(d), Some(t)) => (t - d).num_days() > STALE_OVERDUE_DAYS,
        _ => false,
    }
}

fn open_loops(spine_dir: &Path, s: &Scope) -> Result<Vec<Event>> {
    Ok(spine::open_loops(spine_dir)?
        .into_iter()
        .filter(|ev| s.contains(ev))
        .collect())
}

/// agent 脈絡用的未結：範圍內、最近 [`spine::LOOP_ACTIVE_DAYS`] 天有動靜的；另回沒動靜的數量。
/// 完整清單走 `list_todos`／`tidy_todos`（人要看、或使用者點名時才查）。
fn live_loops(events: &[Event], s: &Scope, today: &str) -> (Vec<Event>, usize) {
    let scoped: Vec<Event> = spine::open_loops_of(events)
        .into_iter()
        .filter(|ev| s.contains(ev))
        .collect();
    spine::split_active_loops(events, scoped, today)
}

/// 沒動靜的未結怎麼跟 agent 交代（只給數量與查法）。
fn dormant_note(count: usize) -> Value {
    json!({
        "count": count,
        "hint": format!(
            "超過 {} 天沒動靜的未結不列（不佔你的脈絡）；使用者提到才用 ctx todo list 查，要清理用 tidy_todos",
            spine::LOOP_ACTIVE_DAYS
        ),
    })
}

/// 這筆事件是不是收尾交接（decision，第一行「交接：…」）。
pub fn is_handoff(ev: &Event) -> bool {
    ev.etype == EventType::Decision && ev.body.starts_with("交接")
}

/// 一筆交接拆出來的欄位（`handoff` 寫的「完成／剩下／下次從這裡接」）。
/// `last_handoff`（context_for）與 `relay`（接力）共用同一份解析。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Handoff {
    #[serde(rename = "ref")]
    pub reference: String,
    /// `YYYY-MM-DD HH:MM`
    pub at: String,
    pub source: String,
    pub summary: String,
    pub done: Option<String>,
    pub remaining: Option<String>,
    pub next_step: Option<String>,
    /// 交接是哪個 repo 留的（事件的 `repo:` token）
    pub repo: Option<String>,
    /// 要人決定的提問（F-123；交接沒寫提問欄位＝None，JSON 不出現這個鍵）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ask: Option<Ask>,
}

/// 把一筆交接事件拆成欄位（同一個鍵出現多次取最後一次，同 Python）。
pub fn parse_handoff(ev: &Event) -> Handoff {
    let mut fields: Vec<(String, String)> = Vec::new();
    for ln in splitlines(&ev.body).into_iter().skip(1) {
        if let Some((k, v)) = ln.split_once('：') {
            let k = k.trim().to_string();
            let v = v.trim().to_string();
            match fields.iter_mut().find(|(kk, _)| *kk == k) {
                Some(slot) => slot.1 = v,
                None => fields.push((k, v)),
            }
        }
    }
    let field = |k: &str| {
        fields
            .iter()
            .find(|(kk, _)| kk == k)
            .map(|(_, v)| v.clone())
    };
    let summary: String = first(ev).chars().skip(3).collect();
    Handoff {
        reference: event_ref(ev),
        at: format!("{} {}", ev.date, ev.time),
        source: ev.source.clone(),
        summary: summary.trim().to_string(),
        done: field("完成"),
        remaining: field("剩下"),
        next_step: field("下次從這裡接"),
        repo: kv_opt(ev, "repo"),
        ask: Ask::from_fields(field),
    }
}

/// 對應 `_last_handoff`：範圍內最後一筆「交接：…」decision 的欄位。
fn last_handoff(events: &[Event], s: &Scope) -> Option<Value> {
    let best = events.iter().rfind(|ev| is_handoff(ev) && s.contains(ev))?;
    let h = parse_handoff(best);
    let history = crate::decision_log::history_of(events);
    let mut out = json!({
        "ref": h.reference, "at": h.at,
        "source": h.source, "summary": h.summary,
        "done": h.done, "remaining": h.remaining,
        "next_step": h.next_step,
        // Rust 才有（2026-11-10 R11）：交接是哪個 repo 留的——同組別的 repo 開場要講清楚那是別人的接續點
        "repo": h.repo,
    });
    // Rust 才有（F-147）：交接寫著「等使用者」、之後他已經回答或處理掉了——不說的話下一場會再問一次
    if let Some(a) = h
        .repo
        .as_deref()
        .and_then(|r| crate::decision_log::answer_of(&history, r, &h.reference, &h.at))
    {
        out["answered"] = json!({"at": a.at, "answer": a.answer, "by": a.by});
    }
    Some(out)
}

// ---------------------------------------------------------------- 讀

/// [`context_for_full`] 的結果：JSON（給 MCP／CLI）＋開場注入要用的型別化片段。
#[derive(Debug, Clone)]
pub struct ContextFor {
    pub value: Value,
    pub neighbors: Vec<Neighbor>,
    pub drift: Vec<Drift>,
}

/// 對應 `agentapi.context_for`：開場一次拿齊——我在哪、範圍、目標、上次交接、下一步、未結、
/// 最近事件、agent 狀態。
pub fn context_for(spine_dir: &Path, t: &Target, card: bool) -> Result<Value> {
    Ok(context_for_full(spine_dir, t, card)?.value)
}

/// 同 [`context_for`]，另外回傳型別化的 neighbors／drift（hooks 渲染用）。
pub fn context_for_full(spine_dir: &Path, t: &Target, card: bool) -> Result<ContextFor> {
    let w = where_am_i(spine_dir, t.cwd.as_deref())?;
    let s = scope_of(spine_dir, &w, t)?;
    let entries = entries_of(spine_dir, &s)?;
    let specs: Vec<collect::RepoSpec> = entries.iter().map(collect::RepoSpec::from).collect();
    let states = collect::collect_group(&specs, Some(spine_dir));
    let snoozed = brief::snoozed(spine_dir, None)?;
    let th = config::load(spine_dir)?.thresholds();
    let cards: Vec<brief::QuestionCard> = brief::build_question_cards(&states, &th)
        .into_iter()
        .filter(|c| !snoozed.contains(&(c.repo.clone(), c.qkind.as_str().to_string())))
        .collect();
    let summ = summary::build_summary(
        spine_dir,
        s.group.as_deref(),
        if s.group.is_some() {
            None
        } else {
            s.repos.as_deref()
        },
        Some(states.clone()),
        Some(cards.clone()),
        None,
    )?;
    let all = spine::iter_events(spine_dir)?;
    let evs: Vec<&Event> = all
        .iter()
        .filter(|ev| ev.etype != EventType::Presented && s.contains(ev))
        .collect();
    // Rust 才有（F-07）：被取代的判斷不列進最近事件（要看沿革用 query）；帶重看條件的有效判斷另列
    let superseded = superseded_map(&all);
    let handoff = last_handoff(&all, &s);
    let recent = recent_compact(
        evs.iter()
            .rev()
            .copied()
            .filter(|e| e.etype != EventType::Decision || !superseded.contains_key(&event_ref(e)))
            .filter(|e| !context::is_bookkeeping(e)),
        handoff
            .as_ref()
            .and_then(|h| h.get("ref"))
            .and_then(Value::as_str),
        8,
    );
    // 帶重看條件的判斷（`reopen`）2026-11-10 R10 起不進 context_for：「何時重看」是人的判斷，
    // 只給 `ctx health`／App（[`reopen_items`]）；agent 要找前例用 search_knowledge 的 decisions 段
    let ids: Vec<String> = entries.iter().map(Repo::id).collect();
    let rid = w.repo_id().map(str::to_string);
    let neighbors = match &rid {
        Some(r) => crossref::neighbors(spine_dir, r)?,
        None => Vec::new(),
    };
    let drift = match &rid {
        Some(r) => crossref::drift(spine_dir, Some(r), None)?,
        None => Vec::new(),
    };
    // 反芻新料（N-20）不進 agent 的脈絡（2026-11-10）：開場推了 253 筆、agent 用上 1 筆——
    // 每場會話都付 token、幾乎沒人用。推薦照算，給人在 App 收件匣／`ctx fresh` 看。
    let attention: Vec<Value> = cards
        .iter()
        .map(|c| json!({"repo": c.repo, "kind": c.qkind.name(), "text": c.title}))
        .collect();
    // 2026-11-10：只帶最近有動靜的未結——舊項要人判斷還做不做，不該每場會話都花 agent 的 token
    let (live, dormant) = live_loops(&all, &s, &today());
    let mut out = json!({
        "ok": true,
        "where": w,
        "scope": scope_json(&s),
        "goal": summ.goal, "goal_gap": summ.goal_gap,
        "last_progress": summ.progress,
        "last_handoff": handoff,
        "next": summ.next, "next_gap": summ.next_gap,
        "changes": summ.changes,
        "open_loops": live.iter().map(|e| loop_dict(e, None)).collect::<Vec<_>>(),
        "recent_events": recent,
        "relations": registry::relation_lines(spine_dir, &ids)?,
        "pulse": collect::pulse_line(&collect::group_pulse(&states)),
        "agent_status": status::get_status(spine_dir, s.group.as_deref(), s.repos.as_deref()),
        "attention": attention,
        "neighbors": neighbors,
        "drift": drift,
    });
    // Rust 才有（2026-10-13）：組員名冊——同組有誰、在哪、什麼角色、有沒有會話在跑；只有一個 repo 就不給這個鍵
    let roster = roster_of(spine_dir, &entries, &w);
    if !roster.is_empty() {
        out["roster"] = serde_json::to_value(&roster)?;
    }
    // Rust 才有（2026-10-18）：所在 repo 的類別與規則（registry::RepoClass）；未分類就不給這個鍵
    if let Some(c) = w
        .repo_id()
        .and_then(|id| registry::get_repo(spine_dir, id).ok())
        .and_then(|r| r.class())
    {
        out["repo_class"] = serde_json::to_value(registry::ClassInfo::from(c))?;
    }
    // Rust 才有（2026-10-14）：牌組筆記（人在 App 隨手記的、不屬於任何 repo 的事）——agent 開場也要看得到；
    // 沒有筆記就不給這個鍵。只給最新幾則、每則截短，全文在 path
    if let Some(g) = s.group.as_deref() {
        if let Ok(notes) = crate::notes::list(spine_dir, g) {
            if !notes.is_empty() {
                out["notes"] = json!({
                    "path": crate::notes::path(spine_dir, g).to_string_lossy(),
                    "total": notes.len(),
                    "items": notes.iter().take(CONTEXT_NOTES_CAP).map(|n| json!({
                        "at": n.at, "text": crate::pystr::clip(n.text.trim(), CONTEXT_NOTE_CHARS)
                    })).collect::<Vec<_>>(),
                });
            }
        }
    }
    // Rust 才有（N-26）：未結太多時只給最該處理的 CONTEXT_LOOP_CAP 項（逾期 → 到期近 → 沒期限），
    // 其餘只給數量——規模大時 context_for 曾到 51KB（約 1.5 萬 token），agent 每次開工都要吞
    cap_open_loops(&mut out);
    if dormant > 0 {
        out["open_loops_dormant"] = dormant_note(dormant);
    }
    // 2026-11-10：「提醒」（未結體檢、判斷回顧、關係建議、何時重看）都是要人判斷的事，不再塞進 agent 的脈絡
    // （原本 hook 開場與 context_for 各帶一份）；人從 `ctx health`／App 看，見 [`human_hints`]。
    if card {
        let text = context::build_context(
            spine_dir,
            s.group.as_deref(),
            if s.group.is_some() {
                None
            } else {
                s.repos.as_deref()
            },
            Some(states),
            None,
        )?;
        out["card"] = Value::String(text);
    }
    Ok(ContextFor {
        value: out,
        neighbors,
        drift,
    })
}

/// 範圍內帶「何時重看」條件的有效判斷（新到舊，最多 5 筆）：`{ref, text, when, due}`。
/// 給人看的提醒（[`human_hints`]）用；2026-11-10 R10 起不再放進 context_for。
pub(crate) fn reopen_items(spine_dir: &Path, t: &Target) -> Result<Vec<Value>> {
    let w = where_am_i(spine_dir, t.cwd.as_deref())?;
    let s = scope_of(spine_dir, &w, t)?;
    let all = spine::iter_events(spine_dir)?;
    let superseded = superseded_map(&all);
    let td = today();
    let snoozes = reopen_snoozes(spine_dir);
    Ok(all
        .iter()
        .rev()
        .filter(|e| e.etype == EventType::Decision && s.contains(e))
        .filter(|e| !superseded.contains_key(&event_ref(e)))
        .filter_map(|e| {
            let cond = reopen_when(e)?;
            let due = reopen_is_due(&cond, &event_ref(e), &td, &snoozes);
            Some(json!({"ref": event_ref(e), "text": first(e), "when": cond, "due": due}))
        })
        .take(5)
        .collect())
}

/// 對應 `agentapi.next_work`：接下來值得做的事，依序：逾期未結 → 上次交接的下一步 → 有 due 的未結 →
/// 其他未結 → 需要注意的 repo。每項都帶 why。Python 預設 `limit=5`。
/// 範圍內過去的互動會話（F-72，Rust 才有；Claude Code 與 Codex）：`{scope, sessions:[…], resume}`。
/// 接續＝在該會話的 cwd 跑 `claude --resume <id>`。
pub fn past_sessions(
    spine_dir: &Path,
    t: &Target,
    limit: usize,
    query: Option<&str>,
) -> Result<Value> {
    let w = where_am_i(spine_dir, t.cwd.as_deref())?;
    let s = scope_of(spine_dir, &w, t)?;
    let list = match &s.group {
        Some(g) => crate::history::search_sessions(spine_dir, Some(g), None, query, limit)?,
        None => crate::history::search_sessions(spine_dir, None, s.repos.as_deref(), query, limit)?,
    };
    Ok(json!({"scope": s, "sessions": list,
              "resume": "在會話的 cwd 跑 claude --resume <id>"}))
}

/// 會話全文搜尋（F-134，Rust 才有）：`{scope, hits:[…], index:{…}}`。範圍規則同 [`past_sessions`]；
/// 查之前增量更新 `.state/sessions.db`（[`crate::convo::index`]）。
pub fn grep_sessions(
    spine_dir: &Path,
    t: &Target,
    limit: usize,
    query: &str,
    src: &crate::convo::Sources,
) -> Result<Value> {
    let w = where_am_i(spine_dir, t.cwd.as_deref())?;
    let s = scope_of(spine_dir, &w, t)?;
    let found = match &s.group {
        Some(g) => crate::convo::index::search(spine_dir, src, Some(g), None, query, limit)?,
        None => {
            crate::convo::index::search(spine_dir, src, None, s.repos.as_deref(), query, limit)?
        }
    };
    Ok(json!({"scope": s, "hits": found.hits, "index": found.index}))
}

/// 範圍內全部未結（`ctx todo list`；沒掛 MCP 的 agent 用，跟 `next_work` 同一份資料但不截）。
/// 排序：逾期在前（最早到期的先）、再來有 due 的照 due、最後沒 due 的照開啟順序。
pub fn list_todos(spine_dir: &Path, t: &Target) -> Result<Value> {
    let w = where_am_i(spine_dir, t.cwd.as_deref())?;
    let s = scope_of(spine_dir, &w, t)?;
    let td = today();
    let mut loops: Vec<Value> = open_loops(spine_dir, &s)?
        .iter()
        .map(|e| loop_dict(e, Some(&td)))
        .collect();
    sort_loops_for_reading(&mut loops, &td);
    let overdue = loops.iter().filter(|lp| lp["overdue"] == true).count();
    Ok(json!({"ok": true, "scope": s, "count": loops.len(), "overdue": overdue, "loops": loops}))
}

pub fn next_work(spine_dir: &Path, t: &Target, limit: usize) -> Result<Value> {
    let w = where_am_i(spine_dir, t.cwd.as_deref())?;
    let s = scope_of(spine_dir, &w, t)?;
    let td = today();
    let all = spine::iter_events(spine_dir)?;
    // 只排最近有動靜的未結（同 context_for）
    let (live, dormant) = live_loops(&all, &s, &td);
    let loops: Vec<Value> = live.iter().map(|e| loop_dict(e, Some(&td))).collect();
    let due_of = |lp: &Value| lp["due"].as_str().map(str::to_string);
    let todo_item = |lp: &Value, why: String| json!({"kind": "todo", "id": lp["id"], "text": lp["text"], "due": lp["due"], "why": why});
    // 順序（2026-11-10，刻意跟 Python 不同）：切回來最先要看到的是「上次留下的接續點」，不是最舊的逾期項——
    // 交接之後才到期的逾期項（寫交接時還不知道會拖過）→ 交接的下一步 → 其他逾期 → 還沒到期 → 擱置（逾期太久）
    let ho = last_handoff(&all, &s);
    let ho_date = ho
        .as_ref()
        .and_then(|h| h["at"].as_str())
        .and_then(|at| at.split(' ').next())
        .map(str::to_string);
    let stale = |lp: &Value| loop_stale(lp["due"].as_str(), &td);
    let since_handoff = |lp: &Value| match (&ho_date, lp["due"].as_str()) {
        (Some(h), Some(d)) => d >= h.as_str(),
        _ => false,
    };
    let overdue_why =
        |lp: &Value| format!("未結事項已逾期（due {}）", due_of(lp).unwrap_or_default());
    let mut items: Vec<Value> = Vec::new();
    let mut overdue: Vec<&Value> = loops
        .iter()
        .filter(|lp| lp["overdue"] == true && !stale(lp))
        .collect();
    overdue.sort_by_key(|lp| due_of(lp));
    for lp in overdue.iter().filter(|lp| since_handoff(lp)) {
        items.push(todo_item(lp, overdue_why(lp)));
    }
    if let Some(ho) = &ho {
        if let Some(ns) = ho["next_step"].as_str().filter(|x| !x.is_empty()) {
            // 同組別的 repo 留的交接（R11）：講出是誰的，別讓這個 repo 的 agent 以為是自己的接續點
            let here = w.repo_id().unwrap_or("");
            let whose = ho["repo"]
                .as_str()
                .filter(|r| !r.is_empty() && *r != here && !here.is_empty())
                .map(|r| format!("{r} 的"))
                .unwrap_or_default();
            items.push(json!({
                "kind": "handoff", "ref": ho["ref"], "text": ns,
                "why": format!("{whose}上次交接（{}，{}）留下的下一步",
                               ho["at"].as_str().unwrap_or(""), ho["source"].as_str().unwrap_or("")),
            }));
        }
    }
    for lp in overdue.iter().filter(|lp| !since_handoff(lp)) {
        items.push(todo_item(lp, overdue_why(lp)));
    }
    let mut rest: Vec<&Value> = loops.iter().filter(|lp| lp["overdue"] != true).collect();
    rest.sort_by_key(|lp| {
        let d = due_of(lp);
        (d.is_none(), d.unwrap_or_default())
    });
    for lp in rest {
        let why = match due_of(lp) {
            Some(d) => format!("未結事項，due {d}"),
            None => "未結事項（沒有 due）".to_string(),
        };
        items.push(todo_item(lp, why));
    }
    // 擱置的排最後、最近到期的先：留在清單裡查得到，但不擋住真正要接的事
    let mut shelved: Vec<&Value> = loops.iter().filter(|lp| stale(lp)).collect();
    shelved.sort_by_key(|lp| std::cmp::Reverse(due_of(lp)));
    for lp in shelved {
        let why = format!(
            "逾期超過 {STALE_OVERDUE_DAYS} 天沒結（due {}）——還要做就給新的 due，不做就 close（ctx todo review 看證據）",
            due_of(lp).unwrap_or_default()
        );
        items.push(todo_item(lp, why));
    }
    if items.len() < limit {
        let specs: Vec<collect::RepoSpec> = entries_of(spine_dir, &s)?
            .iter()
            .map(collect::RepoSpec::from)
            .collect();
        let states = collect::collect_group(&specs, Some(spine_dir));
        let snoozed = brief::snoozed(spine_dir, None)?;
        let th = config::load(spine_dir)?.thresholds();
        for c in brief::build_question_cards(&states, &th) {
            if snoozed.contains(&(c.repo.clone(), c.qkind.as_str().to_string())) {
                continue;
            }
            items.push(json!({
                "kind": "attention", "repo": c.repo, "text": c.title,
                "why": format!("採集閾值：{}", c.qkind.name()),
            }));
        }
    }
    let goal = match &s.group {
        Some(g) => registry::get_group(spine_dir, g)
            .ok()
            .and_then(|gr| gr.goal()),
        None => None,
    };
    let empty = items.is_empty();
    items.truncate(limit);
    let mut out = json!({"ok": true, "scope": scope_json(&s), "goal": goal, "items": items});
    if empty {
        out["note"] = "沒有逾期或未結事項，也沒有觸發提醒的 repo；下一步由使用者決定。".into();
    }
    if dormant > 0 {
        out["dormant"] = dormant_note(dormant);
    }
    Ok(out)
}

/// 對應 `agentapi.fresh_links`：反芻推薦——上次反芻後別組新進的知識／判斷，跟主場手上工作強相關的。
pub fn fresh_links(spine_dir: &Path, t: &Target, include_seen: bool) -> Result<Value> {
    let w = where_am_i(spine_dir, t.cwd.as_deref())?;
    let s = scope_of(spine_dir, &w, t)?;
    let Some(g) = &s.group else {
        return Ok(json!({
            "ok": true, "scope": s.label, "links": [],
            "note": "反芻以組為單位；所在 repo 不屬於任何組（或是臨時範圍）。",
        }));
    };
    Ok(json!({
        "ok": true, "scope": s.label,
        "links": ruminate::fresh(spine_dir, g, include_seen)?,
        "last_run": ruminate::load_state(spine_dir).last_run,
    }))
}

/// [`search_knowledge`] 的選項（Python 預設 everywhere=true, limit=8, exclude_paths=(), code=true）。
#[derive(Debug, Clone)]
pub struct SearchOpts {
    pub everywhere: bool,
    pub limit: usize,
    pub exclude_paths: Vec<PathBuf>,
    pub code: bool,
}

impl Default for SearchOpts {
    fn default() -> Self {
        SearchOpts {
            everywhere: true,
            limit: 8,
            exclude_paths: Vec::new(),
            code: true,
        }
    }
}

/// 對應 `agentapi.search_knowledge`：知識 ↔ repo 相關度（L1 定位）。預設搜全部已登記 repo；
/// everywhere=false 只搜主場。md 走 BM25，程式碼走 git grep（code=false 可關）。結果都附 ref。
/// 精簡版（先回答「誰有」）見 [`search_brief`]；兩個用同一份搜尋（`search_parts`）。
pub fn search_knowledge(
    spine_dir: &Path,
    query: &str,
    t: &Target,
    opts: &SearchOpts,
) -> Result<Value> {
    let p = search_parts(spine_dir, query, t, opts)?;
    let mut out = Map::new();
    out.insert("ok".into(), Value::Bool(true));
    out.insert("scope".into(), Value::String(p.label));
    if let Value::Object(m) = serde_json::to_value(&p.res)? {
        out.extend(m);
    }
    add_refs(out.get_mut("files"));
    // Rust 才有（2026-10-13）：先回答「是哪個 repo」——依名片（介紹／角色／關鍵字／tag／名稱）排；沒有命中就不放這個鍵
    if !p.profiles.is_empty() {
        out.insert("repo_profiles".into(), serde_json::to_value(&p.profiles)?);
    }
    // Rust 才有（F-22）：過去的判斷也搜得到（留痕了要找得回來）；沒有命中就不放這個鍵
    if !p.decisions.is_empty() {
        out.insert("decisions".into(), Value::Array(p.decisions));
    }
    if let Some(hits) = p.code {
        let mut v = serde_json::to_value(hits)?;
        add_refs(Some(&mut v));
        out.insert("code".into(), v);
    }
    Ok(Value::Object(out))
}

fn add_refs(v: Option<&mut Value>) {
    if let Some(Value::Array(a)) = v {
        for f in a {
            let r = format!(
                "{}:{}",
                f["repo"].as_str().unwrap_or(""),
                f["file"].as_str().unwrap_or("")
            );
            f["ref"] = Value::String(r);
        }
    }
}

/// 對應 `_ref_call`：RefError 原樣（已是 Rejected）、其他 ValueError → bad_request。
fn ref_call<T: Serialize>(r: Result<T>) -> Result<Value> {
    match r {
        Ok(v) => Ok(serde_json::to_value(v)?),
        Err(e @ Error::Rejected { .. }) => Err(e),
        Err(Error::Invalid(m)) | Err(Error::Validation(m)) => {
            Err(agent_error(crate::RejectCode::BadRequest, m, None))
        }
        Err(e) => Err(e),
    }
}

/// 對應 `agentapi.resolve_ref`：名字 → 實際路徑。不記引用。
pub fn resolve_ref(spine_dir: &Path, reference: &str) -> Result<Value> {
    ref_call(crossref::resolve(spine_dir, reference))
}

/// 對應 `agentapi.read_from`：讀別的 repo 的檔案或目錄（L2），讀了會記一筆引用（主場 repo → 對方）。
pub fn read_from(
    spine_dir: &Path,
    reference: &str,
    lines: Option<&str>,
    cwd: Option<&Path>,
) -> Result<Value> {
    let w = where_am_i(spine_dir, cwd)?;
    let mut v = ref_call(crossref::read(
        spine_dir,
        reference,
        w.repo_id(),
        lines,
        MAX_READ_CHARS,
    ))?;
    add_linked_from(spine_dir, &mut v);
    Ok(v)
}

/// 工作台 skill（F-133，Rust 才有）：name 省略＝清單（漸進揭露第 1 層的全部），給了就讀 SKILL.md 或 file 指的附檔。
/// **只在納管的 repo 裡回應**：不在任何登記的 repo（含 spine 本身之外的地方）就拒絕——repo 沒納管就用不到。
pub fn skill_get(
    spine_dir: &Path,
    name: Option<&str>,
    file: Option<&str>,
    cwd: Option<&Path>,
) -> Result<Value> {
    let w = where_am_i(spine_dir, cwd)?;
    if w.repo.is_none() {
        return Err(agent_error(
            crate::RejectCode::NotFound,
            format!(
                "這裡（{}）不在 repo-context 納管的 repo 裡，沒有工作台 skill",
                w.cwd
            ),
            Some("工作台 skill 只在登記進 registry 的 repo 裡用得到。"),
        ));
    }
    match name.map(str::trim).filter(|n| !n.is_empty()) {
        None => {
            let idx = crate::shared_skills::index(spine_dir)?;
            Ok(json!({
                "skills": idx.skills,
                "hint": if idx.skills.is_empty() {
                    "spine 裡還沒有工作台 skill（spine/skills/<名稱>/SKILL.md）。"
                } else {
                    "帶 name 讀 SKILL.md；SKILL.md 提到的附檔再帶 file 讀。"
                },
            }))
        }
        Some(n) => Ok(serde_json::to_value(crate::shared_skills::read(
            spine_dir, n, file,
        )?)?),
    }
}

/// `read_from` 讀到的是 md 時，附上「repo 裡哪些 md 連到這份」（前幾則；跟 App 的反向連結同一個引擎，F-69）。
/// 沒有就不加這個鍵；找不到 repo 或讀失敗也不擋讀檔。Rust 才有（2026-10-15）。
fn add_linked_from(spine_dir: &Path, v: &mut Value) {
    const SHOWN: usize = 5;
    let (Some(repo), Some(rel)) = (v["repo"].as_str(), v["rel"].as_str()) else {
        return;
    };
    let low = rel.to_lowercase();
    if v["kind"] != "file" || !(low.ends_with(".md") || low.ends_with(".markdown")) {
        return;
    }
    let Ok(r) = registry::get_repo(spine_dir, repo) else {
        return;
    };
    let Ok((hits, more)) = crate::filetree::backlinks(&r.path(), rel) else {
        return;
    };
    if hits.is_empty() {
        return;
    }
    let total = hits.len() + more;
    let items: Vec<Value> = hits
        .iter()
        .take(SHOWN)
        .map(|h| json!({"path": h.rel, "line": h.line, "text": h.text}))
        .collect();
    if let Some(o) = v.as_object_mut() {
        o.insert("linked_from".into(), json!(items));
        if total > SHOWN {
            o.insert("linked_from_total".into(), json!(total));
        }
    }
}

/// 對應 `agentapi.ask_repo`：在對方 repo 開一個唯讀 agent 回答（L3）。provider＝agent provider 名。
pub fn ask_repo(
    spine_dir: &Path,
    repo: &str,
    question: &str,
    cwd: Option<&Path>,
    provider: Option<&str>,
) -> Result<Value> {
    ask_repo_with(
        spine_dir,
        repo,
        question,
        cwd,
        provider,
        &crate::agents::run_text,
    )
}

/// [`ask_repo`] 的本體，文字 agent 由呼叫端注入（測試不打真網路）。
pub fn ask_repo_with(
    spine_dir: &Path,
    repo: &str,
    question: &str,
    cwd: Option<&Path>,
    provider: Option<&str>,
    run_text: &RunText<'_>,
) -> Result<Value> {
    let w = where_am_i(spine_dir, cwd)?;
    ref_call(crossref::ask_repo_with(
        spine_dir,
        repo,
        question,
        w.repo_id(),
        provider,
        None,
        run_text,
    ))
}

/// 對應 `agentapi.repo_status`：repo 狀態卡（agent 版：不推水位線）。repo 省略＝cwd 所在 repo。
pub fn repo_status(
    spine_dir: &Path,
    repo: Option<&str>,
    cwd: Option<&Path>,
    since: Option<&str>,
) -> Result<Value> {
    let repo = match repo.filter(|r| !r.is_empty()) {
        Some(r) => r.to_string(),
        None => {
            let w = where_am_i(spine_dir, cwd)?;
            match w.repo_id() {
                Some(r) => r.to_string(),
                None => {
                    return Err(Error::rejected(
                        crate::RejectCode::BadRequest,
                        "cwd 不在已登記的 repo 裡，請指定 repo",
                        w.hint.or(w.note),
                    ))
                }
            }
        }
    };
    let since = since.filter(|s| !s.is_empty()).unwrap_or("recent");
    ref_call(repocard::build(
        spine_dir,
        &repo,
        Some(since),
        false,
        None,
        ProcProbe::default(),
    ))
}

// ---------------------------------------------------------------- 寫

fn next_id(events: &[Event], date_str: &str, prefix: &str) -> String {
    spine::next_event_id(events, date_str, prefix)
}

static LOOP_NUM_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^#\d+$").expect("固定 regex"));
static REF_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z-]+:\S+$").expect("固定 regex"));
static DATE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\d{4}-\d{2}-\d{2}$").expect("固定 regex"));

fn next_loop_num(events: &[Event]) -> String {
    let max = events
        .iter()
        .filter(|e| e.etype == EventType::OpenLoop)
        .flat_map(|e| e.tokens.iter())
        .filter(|t| LOOP_NUM_RE.is_match(t))
        .filter_map(|t| t[1..].parse::<u64>().ok())
        .max()
        .unwrap_or(0);
    format!("#{}", max + 1)
}

/// 對應 `_clean`：去頭尾空白，空的拒；內文裡的 `## ` 標題降一級（事件邊界是 `## ` 開頭行）。
fn clean(text: &str, field: &str) -> Result<String> {
    let text = text.trim();
    if text.is_empty() {
        return Err(agent_error(
            crate::RejectCode::BadRequest,
            format!("{field} 不能是空的"),
            None,
        ));
    }
    Ok(splitlines(text)
        .into_iter()
        .map(|ln| {
            if ln.starts_with("## ") {
                format!("#{ln}")
            } else {
                ln.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n"))
}

fn append(
    spine_dir: &Path,
    etype: &str,
    source: &str,
    tokens: &[String],
    body: &str,
) -> Result<Event> {
    spine::append_event(spine_dir, etype, source, tokens, body, None).map_err(|e| match e {
        Error::Validation(m) => {
            agent_error(crate::RejectCode::InvalidEvent, m, Some("修正內容後重試。"))
        }
        other => other,
    })
}

// ── 寫入工具的回傳（MCP／CLI --json 的合約：欄位順序與名稱不能改）──

/// `log_decision`（含 outcome）的回傳。
#[derive(Debug, Clone, Serialize)]
pub struct Logged {
    pub ok: bool,
    #[serde(rename = "ref")]
    pub reference: String,
    pub event: Value,
}

/// `add_todo` 的回傳；`id` 是 `#N`。
#[derive(Debug, Clone, Serialize)]
pub struct TodoAdded {
    pub ok: bool,
    pub id: String,
    pub todo: Value,
    /// Rust 才有（F-144）：這件要人驗、而這個 repo 等人驗的已經積很多——請併件的提醒
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

/// `close_todo` 的回傳；`closed` 是被關掉那一項的第一行。
#[derive(Debug, Clone, Serialize)]
pub struct TodoClosed {
    pub ok: bool,
    pub id: String,
    pub closed: String,
    pub event: Value,
}

/// `report_status` 的回傳；waiting／blocked 才有 `event`（留給收件匣的 suggestion）。
#[derive(Debug, Clone, Serialize)]
pub struct StatusReported {
    pub ok: bool,
    pub status: StatusRecord,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub event: Option<Value>,
}

/// `handoff` 的回傳；`todos` 留著是為了介面不變，現在一律是空的（remaining 不再開未結）。
#[derive(Debug, Clone, Serialize)]
pub struct HandedOff {
    pub ok: bool,
    #[serde(rename = "ref")]
    pub reference: String,
    pub todos: Vec<String>,
    pub event: Value,
    /// 寫進交接的提問（正規化過：建議已換成選項文字）；沒帶提問＝不出現這個鍵（F-123）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ask: Option<Ask>,
    /// 提問被放行規則自動放行了（F-124）：照 `answer` 接著做。沒放行＝不出現這個鍵
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto: Option<crate::policy::AutoApproved>,
}

/// 對應 `agentapi.log_decision`：記一筆判斷（decision）。回傳 ref，之後可以用它引用這筆。
/// Python 預設 `source="agent"`。
pub fn log_decision(
    spine_dir: &Path,
    text: &str,
    t: &Target,
    reference: Option<&str>,
    cross_scope_ok: bool,
    source: &str,
) -> Result<Logged> {
    log_decision_ext(
        spine_dir,
        text,
        t,
        reference,
        &DecisionExtra::default(),
        cross_scope_ok,
        source,
    )
}

/// Rust 才有（F-07）：判斷的取代與重看條件。寫進 body 的結構化行（標頭 token 不變，Python 讀得回）：
/// `取代：decision:<id>`、`何時重看：<條件>`。
#[derive(Debug, Clone, Default)]
pub struct DecisionExtra {
    /// 這筆取代哪一筆判斷（`decision:<id>`）；沒給 ref 時也寫成 `ref:` token
    pub supersedes: Option<String>,
    /// 什麼情況要重看這個判斷（自由文字；寫了日期 `YYYY-MM-DD`，到期時開場會提醒）
    pub reopen_when: Option<String>,
    /// Rust 才有（F-23）：這段文字是哪一筆判斷「後來的結果」——寫成 outcome 事件、`ref:` 指回它
    pub outcome_of: Option<String>,
    /// Rust 才有（F-139）：判斷是使用者以外的人下的——誰（同事、客戶、測試者）。寫成一行 `誰判的：<人>`
    pub judged_by: Option<String>,
}

static SUPERSEDE_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^取代：\s*(decision:\S+)").expect("寫死的 regex"));
static REOPEN_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^何時重看：\s*(.+?)\s*$").expect("寫死的 regex"));
static JUDGE_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^誰判的：\s*(.+?)\s*$").expect("寫死的 regex"));
static ANY_DATE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\d{4}-\d{2}-\d{2}").expect("寫死的 regex"));

/// 被取代的判斷 → 取代它的判斷（ref → ref）。
pub fn superseded_map(events: &[Event]) -> std::collections::HashMap<String, String> {
    events
        .iter()
        .filter(|ev| ev.etype == EventType::Decision)
        .flat_map(|ev| {
            let new = event_ref(ev);
            SUPERSEDE_LINE
                .captures_iter(&ev.body)
                .map(move |c| (c[1].to_string(), new.clone()))
                .collect::<Vec<_>>()
        })
        .collect()
}

fn reopen_snooze_path(spine_dir: &Path) -> PathBuf {
    spine_dir.join(".state").join("reopen_snooze.json")
}

/// 「該重看」延後到哪天（ref → YYYY-MM-DD）。Rust 才有（F-46）。
pub fn reopen_snoozes(spine_dir: &Path) -> Map<String, Value> {
    std::fs::read_to_string(reopen_snooze_path(spine_dir))
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
}

/// 把一筆「該重看」延後 `days` 天（人看過、決定先維持）。回傳延到哪天。
pub fn snooze_reopen(spine_dir: &Path, reference: &str, days: i64) -> Result<String> {
    let until = (Local::now() + chrono::Duration::days(days.max(1)))
        .format("%Y-%m-%d")
        .to_string();
    crate::locking::update_json_locked(
        spine_dir,
        &reopen_snooze_path(spine_dir),
        |m: &mut Map<String, Value>| {
            m.insert(reference.to_string(), json!(until));
        },
    )?;
    Ok(until)
}

/// 判斷的重看條件是否到期：條件裡最早的日期已到，且沒有延後到今天之後。
pub fn reopen_is_due(
    cond: &str,
    reference: &str,
    today: &str,
    snoozes: &Map<String, Value>,
) -> bool {
    let date_due = ANY_DATE
        .find_iter(cond)
        .map(|m| m.as_str())
        .min()
        .is_some_and(|d| d <= today);
    let snoozed = snoozes
        .get(reference)
        .and_then(Value::as_str)
        .is_some_and(|u| u > today);
    date_due && !snoozed
}

/// 判斷的重看條件（`何時重看：` 行）。
pub fn reopen_when(ev: &Event) -> Option<String> {
    REOPEN_LINE.captures(&ev.body).map(|c| c[1].to_string())
}

/// 使用者以外的誰下的判斷（`誰判的：` 行；F-139）。
pub fn judged_by(ev: &Event) -> Option<String> {
    JUDGE_LINE.captures(&ev.body).map(|c| c[1].to_string())
}

/// 同 [`log_decision`]，可帶取代與重看條件（F-07）。
pub fn log_decision_ext(
    spine_dir: &Path,
    text: &str,
    t: &Target,
    reference: Option<&str>,
    extra: &DecisionExtra,
    cross_scope_ok: bool,
    source: &str,
) -> Result<Logged> {
    let supersedes = extra
        .supersedes
        .as_deref()
        .map(str::trim)
        .filter(|x| !x.is_empty());
    let reopen = extra
        .reopen_when
        .as_deref()
        .map(|x| x.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|x| !x.is_empty());
    let with_judge = |body: String| {
        let who = extra.judged_by.as_deref().unwrap_or("");
        let who = who.split_whitespace().collect::<Vec<_>>().join(" ");
        if who.is_empty() {
            body
        } else {
            format!("{body}\n誰判的：{who}")
        }
    };
    if let Some(of) = extra
        .outcome_of
        .as_deref()
        .map(str::trim)
        .filter(|x| !x.is_empty())
    {
        let exists = spine::iter_events(spine_dir)?.iter().any(|ev| {
            // 人的選擇（〔決定〕，F-137）也記得了結果
            (ev.etype == EventType::Decision || spine::is_decide_record(ev)) && event_ref(ev) == of
        });
        if !(of.starts_with("decision:") || of.starts_with("chosen:")) || !exists {
            return Err(agent_error(
                crate::RejectCode::BadRequest,
                format!("找不到這個結果所屬的判斷：{}", repr(of)),
                Some("用判斷的 ref，例如 decision:2026-09-25-d1（search_knowledge 的 decisions 段有）。"),
            ));
        }
        return write_event_body(
            spine_dir,
            "outcome",
            "o",
            &with_judge(clean(text, "text")?),
            t,
            Some(of),
            cross_scope_ok,
            source,
        );
    }
    let mut body = clean(text, "text")?;
    if let Some(old) = supersedes {
        let exists = spine::iter_events(spine_dir)?
            .iter()
            .any(|ev| ev.etype == EventType::Decision && event_ref(ev) == old);
        if !old.starts_with("decision:") || !exists {
            return Err(agent_error(
                crate::RejectCode::BadRequest,
                format!("找不到要取代的判斷：{}", repr(old)),
                Some("用 log_decision 回傳的 ref，例如 decision:2026-09-25-d1。"),
            ));
        }
        body.push_str(&format!("\n取代：{old}"));
    }
    if let Some(r) = &reopen {
        body.push_str(&format!("\n何時重看：{r}"));
    }
    let body = with_judge(body);
    log_decision_body(
        spine_dir,
        &body,
        t,
        reference.filter(|r| !r.is_empty()).or(supersedes),
        cross_scope_ok,
        source,
    )
}

fn log_decision_body(
    spine_dir: &Path,
    text: &str,
    t: &Target,
    reference: Option<&str>,
    cross_scope_ok: bool,
    source: &str,
) -> Result<Logged> {
    write_event_body(
        spine_dir,
        "decision",
        "d",
        text,
        t,
        reference,
        cross_scope_ok,
        source,
    )
}

/// 判斷（decision）與結果（outcome，Rust 才有的入口）共用的寫入：id、範圍 token、ref。
#[allow(clippy::too_many_arguments)]
fn write_event_body(
    spine_dir: &Path,
    etype: &str,
    id_prefix: &str,
    text: &str,
    t: &Target,
    reference: Option<&str>,
    cross_scope_ok: bool,
    source: &str,
) -> Result<Logged> {
    let w = where_am_i(spine_dir, t.cwd.as_deref())?;
    let s = scope_of(spine_dir, &w, t)?;
    check_write_scope(spine_dir, &w, &s, cross_scope_ok)?;
    let events = spine::iter_events(spine_dir)?;
    let eid = next_id(&events, &today(), id_prefix);
    let mut toks = vec![format!("id:{eid}")];
    toks.extend(tokens_for(&s, w.repo_id()));
    if let Some(r) = reference.filter(|r| !r.is_empty()) {
        if !REF_RE.is_match(r) {
            return Err(agent_error(
                crate::RejectCode::BadRequest,
                format!("ref 格式不對：{}", repr(r)),
                Some(
                    "用其他工具回傳的 ref，例如 decision:2026-09-25-d1 或 collision:2026-09-25-a。",
                ),
            ));
        }
        toks.push(format!("ref:{r}"));
    }
    let ev = append(spine_dir, etype, source, &toks, &clean(text, "text")?)?;
    Ok(Logged {
        ok: true,
        reference: event_ref(&ev),
        event: event_dict(&ev),
    })
}

/// 對應 `agentapi.add_todo`：開一個未結事項（open-loop）。編號自動配。
/// 沒給 due 就沒有期限（刻意差異：Python 會補 config 的預設天數，結果兩週後整批「逾期」，逾期失去意義）。
pub fn add_todo(
    spine_dir: &Path,
    text: &str,
    due: Option<&str>,
    t: &Target,
    cross_scope_ok: bool,
    source: &str,
) -> Result<TodoAdded> {
    add_todo_with(spine_dir, text, due, t, cross_scope_ok, source, false)
}

/// 回補舊會話專用：沒給 due 照 Python 補 config 的預設天數。這條路只在匯入時跑、量很少，
/// 不值得為它讓對拍分岔。
pub(crate) fn add_todo_default_due(
    spine_dir: &Path,
    text: &str,
    t: &Target,
    source: &str,
) -> Result<TodoAdded> {
    add_todo_with(spine_dir, text, None, t, false, source, true)
}

fn add_todo_with(
    spine_dir: &Path,
    text: &str,
    due: Option<&str>,
    t: &Target,
    cross_scope_ok: bool,
    source: &str,
    default_due: bool,
) -> Result<TodoAdded> {
    let w = where_am_i(spine_dir, t.cwd.as_deref())?;
    let s = scope_of(spine_dir, &w, t)?;
    check_write_scope(spine_dir, &w, &s, cross_scope_ok)?;
    let due = due.filter(|d| !d.is_empty());
    if let Some(d) = due {
        if !DATE_RE.is_match(d) {
            return Err(agent_error(
                crate::RejectCode::BadRequest,
                format!("due 需為 YYYY-MM-DD：{}", repr(d)),
                None,
            ));
        }
    }
    let num = next_loop_num(&spine::iter_events(spine_dir)?);
    let mut toks = vec![num.clone()];
    if let Some(d) = due {
        toks.push(format!("due:{d}"));
    }
    toks.extend(tokens_for(&s, w.repo_id()));
    let body = clean(text, "text")?;
    let toks = if default_due {
        let days = config::load(spine_dir)?
            .thresholds()
            .openloop_default_due_days;
        spine::default_due_tokens(&toks, &body, days, None)
    } else {
        toks
    };
    let ev = append(spine_dir, "open-loop", source, &toks, &body)?;
    Ok(TodoAdded {
        ok: true,
        id: num,
        todo: loop_dict(&ev, None),
        hint: checkload::hint_on_add(spine_dir, &ev),
    })
}

/// 對應 `agentapi.close_todo`：關掉一個未結事項。只能關主場範圍內的（跨範圍要使用者確認）。
/// `id` 可帶或不帶 `#`。
pub fn close_todo(
    spine_dir: &Path,
    id: &str,
    note: Option<&str>,
    cwd: Option<&Path>,
    cross_scope_ok: bool,
    source: &str,
) -> Result<TodoClosed> {
    let id = if id.starts_with('#') {
        id.to_string()
    } else {
        format!("#{id}")
    };
    let Some(cur) = spine::open_loops(spine_dir)?
        .into_iter()
        .find(|ev| ev.tokens.contains(&id))
    else {
        return Err(agent_error(
            crate::RejectCode::NotFound,
            format!("找不到未結事項 {id}（不存在或已關）"),
            Some("用 next_work 或 context_for 看目前的未結清單。"),
        ));
    };
    let w = where_am_i(spine_dir, cwd)?;
    if let Some(home) = home_ids(spine_dir, &w)? {
        if !cross_scope_ok {
            let g = cur.kv("group").filter(|x| !x.is_empty());
            let r = cur.kv("repo").filter(|x| !x.is_empty());
            let ok = g.is_some_and(|g| w.groups.iter().any(|x| spine::same_token(g, x)))
                || r.is_some_and(|r| home.iter().any(|h| spine::same_token(r, h)));
            if !ok {
                return Err(agent_error(
                    crate::RejectCode::CrossScope,
                    format!("{id} 屬於「{}」，不在你的主場。", g.or(r).unwrap_or("全域")),
                    Some("先問使用者；同意後帶 cross_scope_ok=true 重試。"),
                ));
            }
        }
    }
    let mut toks = vec![id.clone()];
    toks.extend(
        cur.tokens
            .iter()
            .filter(|t| t.starts_with("repo:") || t.starts_with("group:"))
            .cloned(),
    );
    let body = match note.filter(|n| !n.is_empty()) {
        Some(n) => format!("closed → {}", clean(n, "note")?),
        None => "closed → 完成".to_string(),
    };
    let ev = append(spine_dir, "open-loop", source, &toks, &body)?;
    Ok(TodoClosed {
        ok: true,
        id,
        closed: first(&cur),
        event: event_dict(&ev),
    })
}

/// 對應 `agentapi.report_status`：回報目前階段（working／waiting／blocked／done）。
/// 現況檔一直被覆寫（見 [`crate::status`]）；waiting 與 blocked 另留一筆 suggestion 讓使用者在收件匣看到。
pub fn report_status(
    spine_dir: &Path,
    status_s: &str,
    text: &str,
    t: &Target,
) -> Result<StatusReported> {
    let st = status::parse_status(status_s)?;
    let w = where_am_i(spine_dir, t.cwd.as_deref())?;
    let s = scope_of(spine_dir, &w, t)?;
    let rec = StatusRecord {
        status: st.as_str().into(),
        text: text.trim().into(),
        at: Local::now().format("%Y-%m-%d %H:%M").to_string(),
        scope: s.label.clone(),
        group: s.group.clone(),
        repos: s.repos.clone(),
        repo: w.repo_id().map(str::to_string),
    };
    status::save_status(spine_dir, &rec)?;
    let mut out = StatusReported {
        ok: true,
        status: rec,
        event: None,
    };
    if matches!(st, AgentStatus::Waiting | AgentStatus::Blocked) {
        let label = if st == AgentStatus::Waiting {
            "等你回應"
        } else {
            "卡住了"
        };
        let msg = if text.is_empty() { label } else { text };
        let ev = append(
            spine_dir,
            "suggestion",
            "agent",
            &tokens_for(&s, w.repo_id()),
            &format!("agent {label}：{}", clean(msg, "text")?),
        )?;
        out.event = Some(event_dict(&ev));
    }
    Ok(out)
}

/// 對應 `agentapi.handoff`：收尾交接——完成了什麼、下次從哪接。
/// 落一筆 decision（第一行「交接：…」），並把現況設成 done。
/// remaining 只寫進交接的「剩下」那一行給下一場看，**不開未結**（刻意差異：Python 每項各開一個，
/// 實測九成的未結是這樣來的，沒人回來關）。要追蹤的事另外明確呼叫 `add_todo`。
pub fn handoff<S: AsRef<str>>(
    spine_dir: &Path,
    done: &str,
    next_step: &str,
    remaining: &[S],
    t: &Target,
    cross_scope_ok: bool,
    source: &str,
) -> Result<HandedOff> {
    handoff_with_ask(
        spine_dir,
        done,
        next_step,
        remaining,
        None,
        t,
        cross_scope_ok,
        source,
    )
}

/// 同 [`handoff`]，另帶要人決定的提問（F-123）：驗過才寫，提問幾行接在「下次從這裡接：」之後
/// （格式見 [`crate::ask`]）。`ask`＝None 時寫出的 body 跟 [`handoff`] 一個位元組都不差。
#[allow(clippy::too_many_arguments)]
pub fn handoff_with_ask<S: AsRef<str>>(
    spine_dir: &Path,
    done: &str,
    next_step: &str,
    remaining: &[S],
    ask: Option<&AskInput>,
    t: &Target,
    cross_scope_ok: bool,
    source: &str,
) -> Result<HandedOff> {
    let w = where_am_i(spine_dir, t.cwd.as_deref())?;
    let s = scope_of(spine_dir, &w, t)?;
    check_write_scope(spine_dir, &w, &s, cross_scope_ok)?;
    let done = clean(done, "done")?;
    let next_step = clean(next_step, "next_step")?;
    let ask = ask.map(AskInput::validate).transpose()?;
    let remaining: Vec<&str> = remaining
        .iter()
        .map(AsRef::as_ref)
        .filter(|r| !r.trim().is_empty())
        .collect();
    let eid = next_id(&spine::iter_events(spine_dir)?, &today(), "d");
    let done_lines = splitlines(&done);
    let head: String = done_lines
        .first()
        .copied()
        .unwrap_or("")
        .chars()
        .take(80)
        .collect();
    let rem = if remaining.is_empty() {
        "無".to_string()
    } else {
        remaining
            .iter()
            .map(|r| r.trim())
            .collect::<Vec<_>>()
            .join("；")
    };
    let mut lines = vec![
        format!("交接：{head}"),
        format!("完成：{}", done_lines.join(" ")),
        format!("剩下：{rem}"),
        format!("下次從這裡接：{}", splitlines(&next_step).join(" ")),
    ];
    if let Some(a) = &ask {
        lines.extend(a.body_lines());
    }
    let body = lines.join("\n");
    let mut toks = vec![format!("id:{eid}")];
    toks.extend(tokens_for(&s, w.repo_id()));
    let ev = append(spine_dir, "decision", source, &toks, &body)?;
    // 帶提問的交接也走放行判定（F-124）：放行就緊接著留一筆指向這筆交接的放行（交接因此算已回答）。
    // 交接已經寫了，放行這一步出錯不能讓整個呼叫失敗（agent 會重試、交接重複），當成沒放行。
    let auto = match (&ask, ev.kv("repo")) {
        (Some(a), Some(repo)) => {
            match crate::policy::approve(
                spine_dir,
                repo,
                a,
                Some(&event_ref(&ev)),
                Local::now().naive_local(),
            ) {
                Ok(crate::policy::Decision::Auto(x)) => Some(x),
                _ => None,
            }
        }
        _ => None,
    };
    report_status(spine_dir, "done", &head, t)?;
    Ok(HandedOff {
        ok: true,
        reference: event_ref(&ev),
        todos: Vec::new(),
        event: event_dict(&ev),
        ask,
        auto,
    })
}

/// 寫入工具的範圍檢查＋這筆會記在哪個 repo（事件的 `repo:` token；範圍不是單一 repo＝None）。
/// `request_decision`（F-124）用：跟其他寫入工具同一套跨組規則。
pub fn write_repo(spine_dir: &Path, t: &Target, cross_scope_ok: bool) -> Result<Option<String>> {
    let w = where_am_i(spine_dir, t.cwd.as_deref())?;
    let s = scope_of(spine_dir, &w, t)?;
    check_write_scope(spine_dir, &w, &s, cross_scope_ok)?;
    Ok(tokens_for(&s, w.repo_id())
        .into_iter()
        .find_map(|t| t.strip_prefix("repo:").map(str::to_string)))
}

/// 對應 `agentapi.all_statuses`。
pub fn all_statuses(spine_dir: &Path) -> Vec<Value> {
    status::all_statuses(spine_dir)
}

/// hooks 用：範圍判定（對應 Python hooks 直接呼叫 `_api._in`）。
pub(crate) fn in_scope_of(ev: &Event, group: Option<&str>, repos: Option<&[String]>) -> bool {
    let s = Scope {
        group: group.map(str::to_string),
        repos: repos.map(<[String]>::to_vec),
        label: String::new(),
        explicit: false,
    };
    s.contains(ev)
}

/// hooks 用：寫入事件的範圍 token（對應 Python hooks 直接呼叫 `_api._tokens_for`）。
pub(crate) fn tokens_of(
    group: Option<&str>,
    repos: Option<&[String]>,
    repo_id: Option<&str>,
) -> Vec<String> {
    let s = Scope {
        group: group.map(str::to_string),
        repos: repos.map(<[String]>::to_vec),
        label: String::new(),
        explicit: false,
    };
    tokens_for(&s, repo_id)
}

/// context_for 給幾則牌組筆記（新的在前）、每則最多幾個字元。
const CONTEXT_NOTES_CAP: usize = 5;
const CONTEXT_NOTE_CHARS: usize = 300;
/// `context_for` 一次最多給幾項未結（N-26）。
pub const CONTEXT_LOOP_CAP: usize = 30;

/// 給人／agent 讀的順序：逾期的先、再依到期日（沒期限的在後），擱置的（逾期太久）排最後、最近到期的先。穩定排序。
pub fn sort_loops_for_reading(loops: &mut [Value], today: &str) {
    let due_of = |lp: &Value| lp["due"].as_str().map(str::to_string);
    let stale = |lp: &Value| loop_stale(lp["due"].as_str(), today);
    // 先把擱置的照「最近到期的先」排好，再用穩定排序把它們整批推到最後
    loops.sort_by_key(|lp| std::cmp::Reverse(if stale(lp) { due_of(lp) } else { None }));
    loops.sort_by_key(|lp| {
        let due = due_of(lp);
        if stale(lp) {
            (3u8, String::new())
        } else if lp["overdue"] == true {
            (0, due.unwrap_or_default())
        } else if let Some(d) = due {
            (1, d)
        } else {
            (2, String::new())
        }
    });
}

fn cap_open_loops(out: &mut Value) {
    let Some(loops) = out["open_loops"].as_array_mut() else {
        return;
    };
    if loops.len() <= CONTEXT_LOOP_CAP {
        return;
    }
    let total = loops.len();
    // 穩定排序：逾期的先、再依到期日（沒期限的最後），同類保留原順序
    sort_loops_for_reading(loops, &today());
    loops.truncate(CONTEXT_LOOP_CAP);
    out["open_loops_more"] = json!({
        "count": total - CONTEXT_LOOP_CAP, "total": total,
        "hint": "只列最該處理的幾項；完整清單用 next_work（或 ctx next --limit 100）",
    });
}

// ---------------------------------------------------------------- Rust 才有的功能（各自一個子模組）

mod review;
pub use review::*;
mod tidy;
pub use tidy::*;
mod checkload;
pub use checkload::*;
mod decision_search;
use decision_search::*;
mod fresh_try;
pub use fresh_try::*;
mod task_brief;
pub use task_brief::*;
mod retro;
pub use retro::*;
mod hints;
pub use hints::human_hints;
mod agdr;
pub use agdr::*;
mod profile;
pub use profile::*;
mod apply;
pub use apply::*;
mod search_brief;
pub use search_brief::*;
mod repo_entry;
pub use repo_entry::*;
pub mod mailbox;
