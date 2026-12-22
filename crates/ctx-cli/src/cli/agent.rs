//! Agent 介面（2026-09-25 Agent 友善輪）：agentapi 的 CLI 入口，--json 回結構化結果。
//! 對應 `repo_context/cli/agent.py`。

use std::path::{Path, PathBuf};
use std::process::Command;

use clap::{Args, ValueEnum};
use ctx_core::agentapi::{self, SearchOpts, Target};
use ctx_core::repocard::{self, ProcProbe};
use ctx_core::ruminate::{self, Link};
use ctx_core::{backfill, crossref, pystr, Error};
use serde_json::{json, Map, Value};

use super::common::{fail, split_opt, CmdResult, Ctx, Exit, EXIT_FINDINGS, EXIT_REJECTED};
use crate::{py_float, truthy};

// ── 共用 ────────────────────────────────────────────────────────────────

#[derive(Args, Debug, Clone)]
pub struct Scoped {
    /// 用哪個目錄推主場（預設目前目錄）
    #[arg(long)]
    pub cwd: Option<String>,
    /// 組名（省略＝主場）
    #[arg(long)]
    pub group: Option<String>,
    /// 逗號分隔 repo id（臨時組合）
    #[arg(long)]
    pub repos: Option<String>,
}

#[derive(Args, Debug, Clone)]
pub struct WriteOpts {
    /// 寫入主場以外（使用者同意後才用）
    #[arg(long = "cross-scope-ok")]
    pub cross_scope_ok: bool,
    /// 留痕來源（預設 agent；人手動記用 manual）
    #[arg(long, default_value = "agent")]
    pub source: String,
}

impl WriteOpts {
    /// `_agent_call` 會丟掉空字串參數 → 用函式預設值 "agent"。
    fn source(&self) -> &str {
        if self.source.is_empty() {
            "agent"
        } else {
            &self.source
        }
    }
}

/// Python `_agent_call` 只轉交非 None、非 "" 的參數。
fn nz(s: &Option<String>) -> Option<&str> {
    s.as_deref().filter(|x| !x.is_empty())
}

fn cwd_path(s: &Option<String>) -> Option<PathBuf> {
    nz(s).map(PathBuf::from)
}

impl Scoped {
    pub(super) fn target(&self) -> Target {
        Target {
            cwd: cwd_path(&self.cwd),
            group: nz(&self.group).map(str::to_string),
            repos: split_opt(nz(&self.repos)),
        }
    }
}

/// `_agent_call` 的錯誤出口：AgentError → (code, message, hint)；ValueError → bad_request。
pub(super) fn agent_err(e: Error) -> Exit {
    match e {
        Error::Rejected {
            code,
            message,
            hint,
        } => fail(code.as_str(), message, hint, EXIT_REJECTED),
        Error::Invalid(m) | Error::Validation(m) => fail("bad_request", m, None, EXIT_REJECTED),
        other => Exit::Core(other),
    }
}

/// 對應 `_agent_call`：跑 agentapi，錯誤轉結構化，成功印人話或 JSON。
fn agent_call<T: serde::Serialize>(
    ctx: &Ctx,
    f: impl FnOnce(&Path) -> ctx_core::Result<T>,
    human: impl FnOnce(&Value) -> String,
) -> CmdResult {
    let d = ctx.spine_dir()?;
    let res = f(&d)
        .and_then(|v| Ok(serde_json::to_value(v)?))
        .map_err(agent_err)?;
    ctx.emit(&res, human);
    Ok(())
}

/// Value 欄位當字串（Python f-string 的 `{r['x']}`；缺＝空字串）。
pub(super) fn s(v: &Value, k: &str) -> String {
    match v.get(k) {
        None => String::new(),
        Some(x) => pystr::py_str(x),
    }
}

/// `r.get(k)` 的真值。
fn has(v: &Value, k: &str) -> bool {
    v.get(k).is_some_and(truthy)
}

pub(super) fn arr<'a>(v: &'a Value, k: &str) -> &'a [Value] {
    v.get(k)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

/// `a or b or c or ""`
fn first_truthy(v: &Value, keys: &[&str]) -> String {
    keys.iter()
        .find(|k| has(v, k))
        .map(|k| s(v, k))
        .unwrap_or_default()
}

// ── 人話格式 ────────────────────────────────────────────────────────────

fn h_where(r: &Value) -> String {
    let mut out = if has(r, "repo") {
        let groups: Vec<String> = arr(r, "groups").iter().map(pystr::py_str).collect();
        let g = if groups.is_empty() {
            "（不在任何組）".to_string()
        } else {
            groups.join("、")
        };
        format!(
            "repo：{}（{}）\n組：{g}",
            s(&r["repo"], "id"),
            s(&r["repo"], "path")
        )
    } else {
        format!(
            "這個目錄沒有登記{}",
            if has(r, "in_spine") {
                "（在 spine 裡）"
            } else {
                ""
            }
        )
    };
    for k in ["note", "hint"] {
        if has(r, k) {
            out.push('\n');
            out.push_str(&s(r, k));
        }
    }
    out
}

fn h_next(r: &Value) -> String {
    let mut out = vec![format!("# 下一步（{}）", s(&r["scope"], "label"))];
    if has(r, "goal") {
        out.push(format!("目標：{}", s(r, "goal")));
    }
    for (i, it) in arr(r, "items").iter().enumerate() {
        let tag = first_truthy(it, &["id", "ref", "repo"]);
        out.push(
            format!("{}. [{}] {tag} {}", i + 1, s(it, "kind"), s(it, "text")).replace("  ", " "),
        );
        out.push(format!("   為什麼：{}", s(it, "why")));
    }
    if has(r, "note") {
        out.push(s(r, "note"));
    }
    out.join("\n")
}

fn snippet_lines(out: &mut Vec<String>, f: &Value) {
    for sn in arr(f, "snippets") {
        out.push(format!("    L{}: {}", s(sn, "line"), s(sn, "text")));
    }
}

fn h_search(r: &Value) -> String {
    let q: String = s(r, "query").chars().take(40).collect();
    let indexed = r
        .get("indexed_files")
        .map(pystr::py_str)
        .unwrap_or_else(|| "0".into());
    let mut out = vec![format!(
        "# 相關度（{}，索引 {indexed} 檔）：{q}",
        s(r, "scope")
    )];
    if has(r, "note") {
        out.push(s(r, "note"));
    }
    let repos = arr(r, "repos");
    if !repos.is_empty() {
        let xs: Vec<String> = repos
            .iter()
            .take(6)
            .map(|x| format!("{}({})", s(x, "repo"), s(x, "score")))
            .collect();
        out.push(format!("repo 排名：{}", xs.join("、")));
    }
    for f in arr(r, "files") {
        let why: Vec<String> = arr(f, "why").iter().map(pystr::py_str).collect();
        let why = if has(f, "why") {
            format!("（{}）", why.join("；"))
        } else {
            String::new()
        };
        out.push(format!(
            "- {}/{}  {}{why}",
            s(f, "repo"),
            s(f, "file"),
            s(f, "score")
        ));
        snippet_lines(&mut out, f);
    }
    let decisions = arr(r, "decisions");
    if !decisions.is_empty() {
        out.push("過去的判斷：".into());
        for d in decisions {
            let mut tail = String::new();
            if has(d, "superseded_by") {
                tail.push_str(&format!("（已被 {} 取代）", s(d, "superseded_by")));
            }
            for o in arr(d, "outcomes") {
                tail.push_str(&format!("（結果 {}：{}）", s(o, "at"), s(o, "text")));
            }
            out.push(format!(
                "- {} {} {}{tail}",
                s(d, "at"),
                s(d, "ref"),
                s(d, "text")
            ));
            if has(d, "hit") {
                out.push(format!("    {}", s(d, "hit")));
            }
        }
    }
    out.join("\n")
}

fn h_search_full(r: &Value) -> String {
    let mut out = vec![h_search(r)];
    if has(r, "code") {
        out.push("程式碼：".into());
        for c in arr(r, "code") {
            let why: Vec<String> = arr(c, "why").iter().map(pystr::py_str).collect();
            out.push(format!(
                "- {}/{}  （{}）",
                s(c, "repo"),
                s(c, "file"),
                why.join("；")
            ));
            snippet_lines(&mut out, c);
        }
    }
    out.join("\n")
}

fn h_resolve(r: &Value) -> String {
    let mut out = format!(
        "{}{}",
        s(r, "path"),
        if has(r, "exists") {
            ""
        } else {
            "（不存在）"
        }
    );
    if has(r, "export") {
        out.push_str(&format!("\n= {}:{}", s(r, "repo"), s(r, "export")));
        if has(r, "desc") {
            out.push_str(&format!("（{}）", s(r, "desc")));
        }
    }
    if has(r, "hint") {
        out.push_str(&format!("\n{}", s(r, "hint")));
    }
    out
}

fn h_read(r: &Value) -> String {
    let commit = {
        let c = first_truthy(r, &["file_commit", "commit"]);
        if c.is_empty() {
            "-".to_string()
        } else {
            c
        }
    };
    let head = format!("# {}:{}（commit {commit}）", s(r, "repo"), s(r, "rel"));
    if s(r, "kind") == "dir" {
        let mut lines = vec![head];
        let entries = arr(r, "entries");
        for e in entries {
            let files = if has(e, "files") {
                format!("（{} 檔）", s(e, "files"))
            } else {
                String::new()
            };
            lines.push(format!("- {}{files}", s(e, "name")));
        }
        let total = r.get("total_entries").and_then(Value::as_u64).unwrap_or(0);
        if total as usize > entries.len() {
            lines.push(format!("- …共 {total} 項"));
        }
        return lines.join("\n");
    }
    let tail = if has(r, "hint") {
        format!("\n\n（{}）", s(r, "hint"))
    } else {
        String::new()
    };
    format!("{head}\n{}{tail}", s(r, "content"))
}

fn h_ask(r: &Value) -> String {
    let commit = if has(r, "commit") {
        s(r, "commit")
    } else {
        "-".into()
    };
    let mut out = vec![
        format!(
            "# {} 的回答（{}，commit {commit}）",
            s(r, "repo"),
            s(r, "provider")
        ),
        s(r, "answer"),
    ];
    if has(r, "citations") {
        out.push("\n引用：".into());
        for c in arr(r, "citations") {
            let mut line = format!("- {}:{}", s(r, "repo"), s(c, "file"));
            if has(c, "lines") {
                line.push_str(&format!(" L{}", s(c, "lines")));
            }
            if has(c, "why") {
                line.push_str(&format!("——{}", s(c, "why")));
            }
            out.push(line);
        }
    }
    if has(r, "note") {
        out.push(format!("\n（{}）", s(r, "note")));
    }
    out.join("\n")
}

fn h_written(r: &Value) -> String {
    let ev = r.get("event").cloned().unwrap_or(Value::Null);
    let mut bits = vec![first_truthy(r, &["ref", "id"])];
    if has(r, "todos") {
        let todos: Vec<String> = arr(r, "todos").iter().map(pystr::py_str).collect();
        bits.push(format!("新未結 {}", todos.join(" ")));
    }
    if has(&ev, "text") {
        bits.push(s(&ev, "text"));
    }
    let bits: Vec<String> = bits.into_iter().filter(|b| !b.is_empty()).collect();
    format!("已寫入：{}", bits.join("｜"))
}

// ── 子命令 ──────────────────────────────────────────────────────────────

pub fn cmd_where(ctx: &Ctx, cwd: &Option<String>) -> CmdResult {
    let c = cwd_path(cwd);
    agent_call(
        ctx,
        |d| {
            Ok(serde_json::to_value(agentapi::where_am_i(
                d,
                c.as_deref(),
            )?)?)
        },
        h_where,
    )
}

pub fn cmd_context(ctx: &Ctx, sc: &Scoped) -> CmdResult {
    let t = sc.target();
    agent_call(
        ctx,
        |d| agentapi::context_for(d, &t, true),
        |r| {
            r.get("card")
                .filter(|c| truthy(c))
                .map(pystr::py_str)
                .unwrap_or_default()
        },
    )
}

pub fn cmd_next(ctx: &Ctx, sc: &Scoped, limit: i64) -> CmdResult {
    let t = sc.target();
    agent_call(
        ctx,
        |d| agentapi::next_work(d, &t, limit.max(0) as usize),
        h_next,
    )
}

pub fn cmd_sessions(ctx: &Ctx, sc: &Scoped, limit: i64, query: Option<&str>) -> CmdResult {
    let t = sc.target();
    agent_call(
        ctx,
        |d| agentapi::past_sessions(d, &t, limit.max(0) as usize, query),
        h_sessions,
    )
}

/// `ctx sessions --grep <文字>`（F-134，Rust 才有）：會話內容的全文搜尋，範圍同 `ctx sessions`。
pub fn cmd_sessions_grep(ctx: &Ctx, sc: &Scoped, limit: i64, query: &str) -> CmdResult {
    let t = sc.target();
    agent_call(
        ctx,
        |d| {
            agentapi::grep_sessions(
                d,
                &t,
                limit.max(0) as usize,
                query,
                &ctx_core::convo::Sources::default_homes(),
            )
        },
        h_grep,
    )
}

fn h_grep(r: &Value) -> String {
    let mut out = vec![format!("# 會話內容搜尋（{}）", s(&r["scope"], "label"))];
    let list = arr(r, "hits");
    if list.is_empty() {
        out.push("（沒有找到）".into());
    }
    for it in list {
        out.push(format!(
            "- {}  {}{} · {}（{} 則）",
            s(it, "updated"),
            s(it, "repo"),
            match s(it, "agent").as_str() {
                "" | "claude" => String::new(),
                a => format!("（{a}）"),
            },
            s(it, "title"),
            s(it, "hits"),
        ));
        out.push(format!("  {}：{}", s(it, "role"), s(it, "snippet")));
        out.push(format!("  接續：{}", s(it, "resume")));
    }
    out.join("\n")
}

/// `ctx sessions --digest <id>`（F-103，Rust 才有）：跟 App「整理成交接包」同一份內容，只印不寫檔。
pub fn cmd_session_digest(ctx: &Ctx, id: &str) -> CmdResult {
    agent_call(
        ctx,
        |_d| {
            // F-134：Claude Code 先找、再找 Codex
            let tl = ctx_core::timeline::find(id, None, None)?;
            let now = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
            let (text, hidden) = ctx_core::timeline::digest(&tl, id, None, &now);
            Ok(
                serde_json::json!({"id": id, "path": tl.path, "hidden": hidden, "text": text,
                                  "agent": tl.agent}),
            )
        },
        |r| s(r, "text"),
    )
}

/// `ctx worktrees <repo> [--remove <path>]`（F-107，Rust 才有）：跟 App 右側欄同一套規則。
pub fn cmd_screen(ctx: &Ctx, cwd: &Option<String>) -> CmdResult {
    let c = cwd_path(cwd);
    agent_call(
        ctx,
        |d| {
            Ok(serde_json::to_value(ctx_core::screen::what_user_sees(
                d,
                c.as_deref(),
            )?)?)
        },
        h_screen,
    )
}

fn h_screen(r: &Value) -> String {
    let mut out = vec![s(r, "summary")];
    if has(r, "abs") {
        out.push(format!("檔案：{}", s(r, "abs")));
    }
    if has(r, "hint") {
        out.push(s(r, "hint"));
    }
    out.join("\n")
}

pub fn cmd_worktrees(ctx: &Ctx, repo: &str, remove: Option<&str>) -> CmdResult {
    agent_call(
        ctx,
        |d| {
            let root = ctx_core::registry::get_repo(d, repo)?.path();
            if let Some(p) = remove {
                ctx_core::worktrees::remove(&root, p)?;
            }
            let list: Vec<Value> = ctx_core::worktrees::list(&root)?
                .into_iter()
                .map(|w| {
                    let removable = w.removable();
                    let mut v = serde_json::to_value(w).unwrap_or_default();
                    v["removable"] = Value::Bool(removable);
                    v
                })
                .collect();
            Ok(serde_json::json!({"repo": repo, "removed": remove, "worktrees": list}))
        },
        h_worktrees,
    )
}

fn h_worktrees(r: &Value) -> String {
    let mut out = Vec::new();
    if has(r, "removed") {
        out.push(format!("已移除：{}（分支留著）", s(r, "removed")));
    }
    out.push(format!("# {} 的 worktree", s(r, "repo")));
    for w in arr(r, "worktrees") {
        if w["main"] == true {
            continue;
        }
        let mut state = Vec::new();
        match w["dirty"].as_u64() {
            None => state.push("目錄已不在".to_string()),
            Some(0) => state.push("乾淨".to_string()),
            Some(n) => state.push(format!("{n} 檔沒 commit")),
        }
        if let Some(n) = w["unique"].as_u64().filter(|n| *n > 0) {
            state.push(format!("{n} 個 commit 只在這裡"));
        }
        if w["locked"] == true {
            state.push("鎖住".into());
        }
        let branch = if has(w, "branch") {
            s(w, "branch")
        } else {
            format!("（detached {}）", s(w, "head"))
        };
        out.push(format!(
            "- {branch}：{}{}",
            state.join("、"),
            if w["removable"] == true {
                "（可移除）"
            } else {
                ""
            }
        ));
        out.push(format!("  {}", s(w, "path")));
    }
    if out.len() == 1 || (out.len() == 2 && has(r, "removed")) {
        out.push("（沒有掛出去的 worktree）".into());
    }
    out.join("\n")
}

fn h_sessions(r: &Value) -> String {
    let mut out = vec![format!("# 過去的會話（{}）", s(&r["scope"], "label"))];
    let list = arr(r, "sessions");
    if list.is_empty() {
        out.push("（沒有找到 Claude Code 或 Codex 的互動會話）".into());
    }
    for it in list {
        let live = if it["live"] == true {
            "（可能還開著）"
        } else {
            ""
        };
        out.push(format!(
            "- {}  {}{} · {}{live}",
            s(it, "updated"),
            s(it, "repo"),
            // 哪一家的會話：Claude Code 是多數，只標不是它的
            match s(it, "agent").as_str() {
                "" | "claude" => String::new(),
                a => format!("（{a}）"),
            },
            s(it, "title")
        ));
        if has(it, "reply") {
            out.push(format!("  最後回覆：{}", s(it, "reply")));
        }
        out.push(format!("  接續：{}", s(it, "resume")));
    }
    out.join("\n")
}

#[derive(Args, Debug)]
pub struct LogArgs {
    pub text: String,
    /// 相關事件 ref，例 decision:2026-09-25-d1
    #[arg(long = "ref")]
    pub reference: Option<String>,
    /// 這筆取代哪一筆判斷（decision:<id>；Rust 才有）
    #[arg(long)]
    pub supersedes: Option<String>,
    /// 什麼情況要重看（寫日期 YYYY-MM-DD 會在到期時提醒；Rust 才有）
    #[arg(long)]
    pub reopen_when: Option<String>,
    /// 這段文字是哪一筆判斷後來的結果（decision:<id>；寫成 outcome；Rust 才有）
    #[arg(long)]
    pub outcome_of: Option<String>,
    /// 判斷或結果是使用者以外的誰給的（同事、客戶、測試者；Rust 才有）
    #[arg(long, value_name = "誰")]
    pub judged_by: Option<String>,
    #[command(flatten)]
    pub scope: Scoped,
    #[command(flatten)]
    pub w: WriteOpts,
}

pub fn cmd_log(ctx: &Ctx, a: &LogArgs) -> CmdResult {
    let t = a.scope.target();
    let extra = agentapi::DecisionExtra {
        supersedes: a.supersedes.clone(),
        reopen_when: a.reopen_when.clone(),
        outcome_of: a.outcome_of.clone(),
        judged_by: a.judged_by.clone(),
    };
    agent_call(
        ctx,
        |d| {
            agentapi::log_decision_ext(
                d,
                &a.text,
                &t,
                nz(&a.reference),
                &extra,
                a.w.cross_scope_ok,
                a.w.source(),
            )
        },
        h_written,
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum TodoAction {
    Add,
    Close,
    /// 範圍內全部未結（該先處理的在前，擱置的最後）；沒掛 MCP 時代替 next_work 看完整清單
    List,
    /// 體檢：哪些可能已處理（附證據）、哪些擱置太久（Rust 才有）
    Review,
    /// 任務包：把一項未結組成給全新會話的 markdown（目標／背景／輸入／限制／完成條件；Rust 才有）
    Brief,
    /// 清理：分成可能已做完／擱置太久／等你決定／還在進行；--close 整類關掉（Rust 才有）
    Tidy,
}

#[derive(Args, Debug)]
pub struct TodoArgs {
    pub action: TodoAction,
    /// add：要做的事；close／brief：編號（#3 或 3）；list／review／tidy：不用
    #[arg(default_value = "")]
    pub text: String,
    /// close：再多幾個編號，一次關一批（`ctx todo close 68 72 128`；Rust 才有）
    pub more: Vec<String>,
    /// tidy 時：把這幾類整批關掉（逗號分隔：done＝可能已做完、shelved＝擱置太久、ask＝等你決定）
    #[arg(long, value_delimiter = ',')]
    pub close: Vec<String>,
    /// YYYY-MM-DD
    #[arg(long)]
    pub due: Option<String>,
    /// close 時：怎麼結的
    #[arg(long)]
    pub note: Option<String>,
    /// review 時：連進行中的也完整列出（含證據）；預設進行中的只給編號、文字、理由
    #[arg(long)]
    pub all: bool,
    #[command(flatten)]
    pub scope: Scoped,
    #[command(flatten)]
    pub w: WriteOpts,
}

pub fn cmd_todo(ctx: &Ctx, a: &TodoArgs) -> CmdResult {
    if a.text.is_empty()
        && !matches!(
            a.action,
            TodoAction::Review | TodoAction::List | TodoAction::Tidy
        )
    {
        return Err(fail(
            "bad_request",
            "todo add／close／brief 需要 <TEXT>（add：要做的事；close／brief：編號）",
            None,
            2,
        ));
    }
    match a.action {
        TodoAction::List => {
            let t = a.scope.target();
            agent_call(ctx, |d| agentapi::list_todos(d, &t), h_list)
        }
        TodoAction::Review => {
            let t = a.scope.target();
            let all = a.all;
            agent_call(
                ctx,
                |d| {
                    let mut v = agentapi::review_todos(d, &t)?;
                    if !all {
                        trim_quiet_items(&mut v);
                    }
                    Ok(v)
                },
                h_review,
            )
        }
        TodoAction::Brief => {
            let t = a.scope.target();
            agent_call(
                ctx,
                |d| agentapi::todo_brief(d, &a.text, &t),
                |r| s(r, "markdown"),
            )
        }
        TodoAction::Add => {
            let t = a.scope.target();
            agent_call(
                ctx,
                |d| {
                    agentapi::add_todo(d, &a.text, nz(&a.due), &t, a.w.cross_scope_ok, a.w.source())
                },
                h_written,
            )
        }
        TodoAction::Tidy => {
            let t = a.scope.target();
            if a.close.is_empty() {
                return agent_call(ctx, |d| agentapi::tidy_todos(d, &t), h_tidy);
            }
            let mut buckets = Vec::new();
            for name in &a.close {
                match agentapi::TidyBucket::parse(name) {
                    Some(b) if b != agentapi::TidyBucket::Live => buckets.push(b),
                    _ => {
                        return Err(fail(
                            "bad_request",
                            format!(
                                "--close 只收 done／shelved／ask（逗號分隔），看不懂「{name}」"
                            ),
                            None,
                            2,
                        ))
                    }
                }
            }
            agent_call(
                ctx,
                |d| agentapi::close_buckets(d, &buckets, &t, a.w.cross_scope_ok, a.w.source()),
                h_closed_many,
            )
        }
        TodoAction::Close if !a.more.is_empty() => {
            let c = cwd_path(&a.scope.cwd);
            let ids: Vec<&str> = std::iter::once(a.text.as_str())
                .chain(a.more.iter().map(String::as_str))
                .collect();
            agent_call(
                ctx,
                |d| {
                    agentapi::close_todos(
                        d,
                        &ids,
                        nz(&a.note),
                        c.as_deref(),
                        a.w.cross_scope_ok,
                        a.w.source(),
                    )
                },
                h_closed_many,
            )
        }
        TodoAction::Close => {
            let c = cwd_path(&a.scope.cwd);
            agent_call(
                ctx,
                |d| {
                    agentapi::close_todo(
                        d,
                        &a.text,
                        nz(&a.note),
                        c.as_deref(),
                        a.w.cross_scope_ok,
                        a.w.source(),
                    )
                },
                |r| format!("已關閉 {}：{}", s(r, "id"), s(r, "closed")),
            )
        }
    }
}

/// `todo review` 預設最多完整列幾項「可能已處理／擱置」（其餘給數量；`--all` 全給）。
const REVIEW_CAP: usize = 20;

/// `todo review` 預設的精簡（N-26）：進行中的只留編號、文字、理由（`active`），證據只給
/// 「可能已處理」與「擱置」的——那才是要 agent 處理的；`--all` 才全給。
fn trim_quiet_items(v: &mut Value) {
    let Some(items) = v["items"].as_array().cloned() else {
        return;
    };
    let (active, mut flagged): (Vec<Value>, Vec<Value>) =
        items.into_iter().partition(|it| it["verdict"] == "active");
    if flagged.len() > REVIEW_CAP {
        v["items_more"] = json!(flagged.len() - REVIEW_CAP);
        flagged.truncate(REVIEW_CAP);
    }
    v["items"] = Value::Array(flagged);
    v["active"] = Value::Array(
        active
            .iter()
            .map(|it| json!({"id": it["id"], "text": it["text"], "why": it["why"]}))
            .collect(),
    );
}

/// `todo review` 的人話：可能已處理（附證據）→ 擱置太久 → 其餘只算數量。
fn h_list(r: &Value) -> String {
    let mut out = vec![format!(
        "未結（{}）：{} 項，逾期 {}",
        s(&r["scope"], "label"),
        s(r, "count"),
        s(r, "overdue")
    )];
    for lp in arr(r, "loops") {
        let due = match lp["due"].as_str() {
            Some(d) if lp["overdue"] == true => format!("（due {d}，已逾期）"),
            Some(d) => format!("（due {d}）"),
            None => String::new(),
        };
        out.push(format!("- {} {}{}", s(lp, "id"), s(lp, "text"), due));
    }
    out.join("\n")
}

/// 批次關閉的結果：關了哪些、哪些沒關成（附原因）。
fn h_closed_many(r: &Value) -> String {
    let mut out = vec![format!("已關閉 {} 項", arr(r, "closed").len())];
    for c in arr(r, "closed") {
        out.push(format!(
            "- {} {}",
            s(c, "id"),
            pystr::take_chars(&s(c, "closed"), 60)
        ));
    }
    let failed = arr(r, "failed");
    if !failed.is_empty() {
        out.push(format!("沒關成 {} 項：", failed.len()));
        for f in failed {
            out.push(format!("- {} {}", s(f, "id"), s(f, "error")));
        }
    }
    out.join("\n")
}

/// 清理清單：一類一段，每段最後附整批關掉的指令；還在進行的只給數字。
fn h_tidy(r: &Value) -> String {
    let c = &r["counts"];
    let mut out = vec![format!(
        "未結清理（{}）：共 {} 項——可能已做完 {}、擱置太久 {}、等你決定 {}、還在進行 {}",
        s(&r["scope"], "label"),
        s(c, "total"),
        s(c, "done"),
        s(c, "shelved"),
        s(c, "ask"),
        s(c, "live")
    )];
    for b in agentapi::TidyBucket::ALL {
        if b == agentapi::TidyBucket::Live {
            continue;
        }
        let items: Vec<&Value> = arr(r, "items")
            .iter()
            .filter(|it| it["bucket"] == b.as_str())
            .collect();
        if items.is_empty() {
            continue;
        }
        out.push(String::new());
        out.push(format!("## {}（{}）", b.label(), items.len()));
        for it in &items {
            out.push(format!(
                "- {} {}",
                s(it, "id"),
                pystr::take_chars(&s(it, "text"), 80)
            ));
            if let Some(e) = arr(it, "evidence").first() {
                out.push(format!(
                    "    · {} {}",
                    s(e, "ref"),
                    pystr::take_chars(&s(e, "text"), 60)
                ));
            }
        }
        out.push(format!(
            "  整類關掉：ctx todo tidy --close {}　｜　只關幾項：ctx todo close <編號> <編號> … --note \"怎麼結的\"",
            b.as_str()
        ));
    }
    if s(c, "done") == "0" && s(c, "shelved") == "0" && s(c, "ask") == "0" {
        out.push("沒有可以直接清掉的。".into());
    }
    out.join("\n")
}

fn h_review(r: &Value) -> String {
    let c = &r["counts"];
    let mut out = vec![format!(
        "未結體檢（{}）：可能已處理 {}、擱置太久 {}、進行中 {}",
        s(&r["scope"], "label"),
        s(c, "maybe_done"),
        s(c, "stale"),
        s(c, "active")
    )];
    for it in arr(r, "items") {
        let tag = match it["verdict"].as_str() {
            Some("maybe_done") => "可能已處理",
            Some("stale") => "擱置太久",
            _ => continue,
        };
        let bf = if it["backfilled"] == true {
            "（回填）"
        } else {
            ""
        };
        out.push(format!("- {} [{tag}] {}{bf}", s(it, "id"), s(it, "text")));
        out.push(format!("    {}", s(it, "why")));
        for e in arr(it, "evidence") {
            let shared: Vec<String> = arr(e, "shared").iter().map(pystr::py_str).collect();
            out.push(format!(
                "    · {} {} {}——蓋住 {}%：{}",
                s(e, "at"),
                s(e, "ref"),
                pystr::take_chars(&s(e, "text"), 60),
                (e["cover"].as_f64().unwrap_or(0.0) * 100.0).round(),
                shared.join("、")
            ));
        }
    }
    if let Some(n) = r.get("items_more").and_then(Value::as_u64) {
        out.push(format!("…另 {n} 項（ctx todo review --all 看全部）"));
    }
    if out.len() == 1 {
        out.push("沒有看起來已處理或擱置太久的項目。".into());
    } else {
        out.push("確認後：ctx todo close <#N> --note \"怎麼結的\"；還要做就 ctx todo add 重開一筆新的 due。".into());
    }
    out.join("\n")
}

#[derive(Args, Debug)]
pub struct StatusArgs {
    #[arg(value_parser = agentapi::STATUSES)]
    pub status: String,
    #[arg(default_value = "")]
    pub text: String,
    #[command(flatten)]
    pub scope: Scoped,
}

pub fn cmd_status(ctx: &Ctx, a: &StatusArgs) -> CmdResult {
    let t = a.scope.target();
    agent_call(
        ctx,
        |d| agentapi::report_status(d, &a.status, &a.text, &t),
        |r| {
            format!(
                "狀態：{}（{}）",
                s(&r["status"], "status"),
                s(&r["status"], "scope")
            )
        },
    )
}

#[derive(Args, Debug)]
pub struct HandoffArgs {
    #[arg(long, required = true)]
    pub done: String,
    #[arg(long = "next", required = true)]
    pub next_step: String,
    /// 沒做完的事（可重複；只寫進交接文字，不開未結）
    #[arg(long)]
    pub remaining: Vec<String>,
    #[command(flatten)]
    pub ask: HandoffAskArgs,
    #[command(flatten)]
    pub scope: Scoped,
    #[command(flatten)]
    pub w: WriteOpts,
}

/// 交接的提問欄位（F-123）：下一步在等使用者決定／確認／驗收時才給；使用者用 `ctx decide` 回答。
#[derive(Args, Debug, Clone, Default)]
pub struct HandoffAskArgs {
    /// 要使用者決定的問題（一句不看程式也答得出來的話）；以下旗標都要搭配它
    #[arg(long = "ask", value_name = "問題")]
    pub question: Option<String>,
    /// 提問的類別
    #[arg(long, requires = "question", value_parser = ctx_core::ask::AskKind::NAMES)]
    pub kind: Option<String>,
    /// 選項（可重複；使用者用 1 起算的編號回答）
    #[arg(long = "option", requires = "question", value_name = "選項")]
    pub options: Vec<String>,
    /// 你建議哪個（選項文字或編號）
    #[arg(long, requires = "question")]
    pub recommend: Option<String>,
    /// 這件事做了收不回來（預設可逆）
    #[arg(long, requires = "question")]
    pub irreversible: bool,
    /// 要看的檔（可重複；repo 內相對路徑或 <repo>:<路徑>）
    #[arg(long, requires = "question", value_name = "路徑")]
    pub evidence: Vec<String>,
}

impl HandoffAskArgs {
    pub(super) fn input(&self) -> Option<ctx_core::ask::AskInput> {
        let q = self.question.as_ref()?;
        Some(ctx_core::ask::AskInput {
            question: q.clone(),
            kind: self.kind.clone(),
            options: self.options.clone(),
            recommend: self.recommend.clone(),
            reversible: self.irreversible.then_some(false),
            evidence: self.evidence.clone(),
        })
    }
}

pub fn cmd_handoff(ctx: &Ctx, a: &HandoffArgs) -> CmdResult {
    let t = a.scope.target();
    let ask = a.ask.input();
    agent_call(
        ctx,
        |d| {
            agentapi::handoff_with_ask(
                d,
                &a.done,
                &a.next_step,
                &a.remaining,
                ask.as_ref(),
                &t,
                a.w.cross_scope_ok,
                a.w.source(),
            )
        },
        |r| {
            let mut out = h_written(r);
            if let Some(a) = r.get("auto").filter(|a| a.is_object()) {
                out.push_str(&format!(
                    "\n已自動放行（{}）：{}　推翻：ctx decide overturn {}",
                    s(a, "rule"),
                    s(a, "answer"),
                    s(a, "ref")
                ));
            }
            out
        },
    )
}

#[derive(Args, Debug)]
pub struct SearchArgs {
    pub query: Vec<String>,
    /// 拿一個檔的內容當查詢（例：一張新卡片）
    #[arg(long)]
    pub file: Option<String>,
    /// 只搜主場範圍（預設搜全部 repo）
    #[arg(long)]
    pub here: bool,
    /// 不搜程式碼（只搜 md）
    #[arg(long = "no-code")]
    pub no_code: bool,
    #[arg(long, default_value_t = 8)]
    pub limit: i64,
    /// 精簡模式：先回答「誰有、為什麼」——最該去的 repo、最多 3 個起點、2 筆判斷、下一步（≤ 1500 字；不搜程式碼）
    #[arg(long)]
    pub brief: bool,
    #[command(flatten)]
    pub scope: Scoped,
}

pub fn cmd_search(ctx: &Ctx, a: &SearchArgs) -> CmdResult {
    let query = if !a.query.is_empty() {
        a.query.join(" ")
    } else if let Some(f) = nz(&a.file) {
        std::fs::read_to_string(f)?
    } else {
        String::new()
    };
    let t = a.scope.target();
    let opts = SearchOpts {
        everywhere: !a.here,
        limit: a.limit.max(0) as usize,
        exclude_paths: nz(&a.file).map(PathBuf::from).into_iter().collect(),
        code: !a.no_code,
    };
    if a.brief {
        return agent_call(
            ctx,
            |d| agentapi::search_brief(d, &query, &t, &opts),
            h_search_brief,
        );
    }
    agent_call(
        ctx,
        |d| agentapi::search_knowledge(d, &query, &t, &opts),
        h_search_full,
    )
}

/// 精簡模式的人話。
fn h_search_brief(r: &Value) -> String {
    let mut out = Vec::new();
    match r.get("answer_repo").filter(|a| a.is_object()) {
        Some(a) => {
            let mut head = format!("最該去：{}（{}）", s(a, "repo"), s(a, "path"));
            if has(a, "about") {
                head.push_str(&format!("——{}", s(a, "about")));
            }
            out.push(head);
            for w in arr(a, "why") {
                out.push(format!("  · {}", pystr::py_str(w)));
            }
        }
        None => out.push(s(r, "note")),
    }
    let also: Vec<String> = arr(r, "also")
        .iter()
        .map(|x| format!("{}（{}）", s(x, "repo"), s(x, "why")))
        .collect();
    if !also.is_empty() {
        out.push(format!("其次：{}", also.join("、")));
    }
    for x in arr(r, "refs") {
        let line = x["line"]
            .as_u64()
            .map(|l| format!(" L{l}"))
            .unwrap_or_default();
        out.push(format!("- {}{line}：{}", s(x, "ref"), s(x, "text")));
    }
    for x in arr(r, "decisions") {
        let about = if has(x, "about_repo") {
            format!("（講的是 {}）", s(x, "about_repo"))
        } else {
            String::new()
        };
        out.push(format!(
            "- 判斷 {} {}：{}{about}",
            s(x, "ref"),
            s(x, "at"),
            s(x, "text")
        ));
    }
    out.push(format!("下一步：{}", s(r, "next")));
    out.join("\n")
}

#[derive(Args, Debug)]
pub struct FreshArgs {
    #[command(flatten)]
    pub scope: Scoped,
    /// 現在跑一輪反芻（排程任務 ruminate 做同一件事）
    #[arg(long)]
    pub run: bool,
    /// 配 --run：回看幾天（預設＝上次反芻之後）
    #[arg(long)]
    pub days: Option<i64>,
    /// 連用過／略過的也列
    #[arg(long)]
    pub all: bool,
    /// 略過一筆推薦，例 r3
    #[arg(long, value_name = "ID")]
    pub dismiss: Option<String>,
    /// 拿來試：在推薦所屬的組開一個帶出處的待辦，推薦標成用上了（Rust 才有）
    #[arg(long = "try", value_name = "ID")]
    pub try_id: Option<String>,
    /// 命中率：推薦後來有多少被讀了
    #[arg(long)]
    pub stats: bool,
}

fn h_fresh(r: &Value) -> String {
    if has(r, "note") {
        return s(r, "note");
    }
    let last = if has(r, "last_run") {
        s(r, "last_run")
    } else {
        "從未".into()
    };
    let head = format!("# 反芻推薦（{}；上次反芻 {last}）", s(r, "scope"));
    let links = arr(r, "links");
    if links.is_empty() {
        return format!(
            "{head}\n目前沒有新推薦。{}",
            if has(r, "last_run") {
                ""
            } else {
                "先跑 `ctx fresh --run`。"
            }
        );
    }
    let mut out = vec![head];
    for lv in links {
        let status = s(lv, "status");
        let tag = match status.as_str() {
            "new" => String::new(),
            "used" => "〔用上了〕".into(),
            "dismissed" => "〔已略過〕".into(),
            other => format!("〔{other}〕"),
        };
        let id = s(lv, "id");
        let lines = match serde_json::from_value::<Link>(lv.clone()) {
            Ok(l) => ruminate::link_lines(&[l], 1),
            Err(_) => Vec::new(),
        };
        for (i, ln) in lines.into_iter().enumerate() {
            out.push(if i == 0 {
                ln.replacen(&format!("[{id}]"), &format!("[{id}]{tag}"), 1)
            } else {
                ln
            });
        }
        let basis: Vec<String> = arr(lv, "basis").iter().map(pystr::py_str).collect();
        out.push(format!(
            "    依據：{}；分數 {}",
            basis.join("、"),
            s(lv, "score")
        ));
    }
    out.join("\n")
}

pub fn cmd_fresh(ctx: &Ctx, a: &FreshArgs) -> CmdResult {
    if let Some(id) = a.try_id.as_deref() {
        let source = if ctx.json { "agent" } else { "manual" };
        return agent_call(
            ctx,
            |d| agentapi::try_fresh(d, id, source),
            |r| {
                format!(
                    "已開待辦 {}（{}）：{}",
                    s(r, "todo"),
                    s(r, "group"),
                    s(r, "text")
                )
            },
        );
    }
    let d = ctx.spine_dir()?;
    if a.run {
        let res = ruminate::run(&d, None, a.days)?;
        // 順便重算「一直在重講的話」（F-141）；失敗不影響反芻
        let src = ctx_core::convo::Sources::default_homes();
        if let Err(e) = ctx_core::repeats::refresh(&d, &src, chrono::Local::now().naive_local()) {
            eprintln!("重複講的話沒算成：{e}");
        }
        let n: usize = res.groups.iter().map(|(_, v)| v.len()).sum();
        ctx.emit(&res, |r| {
            let mut out = format!(
                "反芻完成：自 {} 起 {} 個新／改過的檔，{n} 筆新推薦",
                r.since, r.candidates
            );
            for (g, v) in &r.groups {
                out.push_str(&format!("\n  {g}：{}", v.len()));
            }
            out
        });
        return Ok(());
    }
    if a.stats {
        let st = ruminate::stats(&d)?;
        ctx.emit(&st, |s| {
            format!(
                "推薦 {} 筆：未處理 {}、用上了 {}、略過 {}；命中率 {}（上次反芻 {}）",
                s.total,
                s.new,
                s.used,
                s.dismissed,
                s.hit_rate.map(py_float).unwrap_or_else(|| "—".into()),
                s.last_run
                    .as_deref()
                    .filter(|x| !x.is_empty())
                    .unwrap_or("從未")
            )
        });
        return Ok(());
    }
    if let Some(id) = nz(&a.dismiss) {
        let l = ruminate::dismiss(&d, id).map_err(|e| match e {
            Error::Invalid(m) | Error::Validation(m) => fail("not_found", m, None, EXIT_REJECTED),
            other => Exit::Core(other),
        })?;
        let out = json!({"ok": true, "dismissed": l});
        ctx.emit(&out, |_| {
            format!(
                "已略過 {} {}",
                l.id.clone().unwrap_or_else(|| "None".into()),
                l.reference
            )
        });
        return Ok(());
    }
    let t = a.scope.target();
    agent_call(ctx, |d| agentapi::fresh_links(d, &t, a.all), h_fresh)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum BackfillAction {
    Scan,
    Run,
    Review,
    Accept,
}

#[derive(Args, Debug)]
pub struct BackfillArgs {
    pub action: BackfillAction,
    /// accept：<repo> 後接候選編號（d1 t2 h）或 all
    pub ids: Vec<String>,
    /// 只處理這個 repo
    #[arg(long)]
    pub repo: Option<String>,
    /// run：這次最多抽幾場
    #[arg(long)]
    pub limit: Option<i64>,
    /// run：claude 模型（預設 sonnet）
    #[arg(long, default_value = "sonnet")]
    pub model: String,
    /// run：同時跑幾個模型呼叫（預設 4）
    #[arg(long, default_value_t = 4)]
    pub jobs: i64,
}

pub fn cmd_backfill(ctx: &Ctx, a: &BackfillArgs) -> CmdResult {
    let d = ctx.spine_dir()?;
    match a.action {
        BackfillAction::Scan => {
            let recs = backfill::scan(&d, None, None)?;
            let sum = backfill::summarize(&recs);
            let mut counts = Map::new();
            for (k, n) in &sum.by_status {
                counts.insert(k.as_str().into(), json!(n));
            }
            let out = json!({"sessions": recs, "counts": counts});
            ctx.emit(&out, |_| {
                // 人話照場次多到少（同數維持第一次出現的順序）
                let mut by_status = sum.by_status.clone();
                by_status.sort_by_key(|x| std::cmp::Reverse(x.1));
                let mut lines = vec![format!(
                    "會話 {} 場：{}",
                    recs.len(),
                    by_status
                        .iter()
                        .map(|(k, v)| format!("{} {v}", k.as_str()))
                        .collect::<Vec<_>>()
                        .join("、")
                )];
                lines.extend(
                    sum.by_repo
                        .iter()
                        .map(|(rid, n)| format!("  {rid}：{n} 場")),
                );
                lines.extend(
                    sum.unmapped_cwds
                        .iter()
                        .map(|cwd| format!("對不到 repo 的 cwd：{cwd}")),
                );
                lines.join("\n")
            });
            Ok(())
        }
        BackfillAction::Run => {
            let call = backfill::claude_caller(&d, &a.model);
            let opts = backfill::RunOpts {
                root: None,
                codex: None,
                limit: a.limit.filter(|x| *x > 0).map(|x| x as usize),
                repo: nz(&a.repo).map(str::to_string),
                jobs: a.jobs.max(1) as usize,
            };
            let quiet = ctx.json;
            let log = move |m: &str| {
                if !quiet {
                    println!("{m}");
                }
            };
            let res = backfill::run(&d, &call, &opts, &log)?;
            ctx.emit(&res, |r| {
                format!(
                    "抽取 {} 場、彙整 {} 個 repo、失敗 {}；看結果：ctx backfill review",
                    r.extracted,
                    r.consolidated.len(),
                    r.failed.len()
                )
            });
            if !res.failed.is_empty() {
                return Err(Exit::Code(EXIT_FINDINGS));
            }
            Ok(())
        }
        BackfillAction::Review => {
            let repo = nz(&a.repo);
            let cands = backfill::candidates(&d, repo)?;
            if ctx.json {
                ctx.emit_json(&cands);
            } else {
                let text = backfill::review_text(&d, repo)?;
                if !text.is_empty() {
                    println!("{text}");
                }
            }
            Ok(())
        }
        BackfillAction::Accept => {
            let mut repo = nz(&a.repo).map(str::to_string);
            let mut ids = a.ids.clone();
            if repo.is_none() && !ids.is_empty() {
                // ctx backfill accept <repo> d1 t2 h（--repo 寫在最後也可以）
                repo = Some(ids.remove(0));
            }
            let (Some(repo), false) = (repo.filter(|r| !r.is_empty()), ids.is_empty()) else {
                return Err(fail(
                    "bad_request",
                    "用法：ctx backfill accept <repo> <d1 t2 h …|all>",
                    None,
                    EXIT_REJECTED,
                ));
            };
            let refs = backfill::accept(&d, &repo, &ids).map_err(|e| match e {
                Error::Invalid(m) | Error::Validation(m) => {
                    fail("bad_request", m, None, EXIT_REJECTED)
                }
                Error::Rejected { message, .. } => {
                    fail("bad_request", message, None, EXIT_REJECTED)
                }
                other => Exit::Core(other),
            })?;
            let out = json!({"ok": true, "written": refs});
            ctx.emit(&out, |_| {
                if refs.is_empty() {
                    "都收過了".into()
                } else {
                    format!("寫進 spine {} 筆：{}", refs.len(), refs.join(" "))
                }
            });
            Ok(())
        }
    }
}

pub fn cmd_resolve(ctx: &Ctx, reference: &str) -> CmdResult {
    agent_call(ctx, |d| agentapi::resolve_ref(d, reference), h_resolve)
}

#[derive(Args, Debug)]
pub struct ReadArgs {
    #[arg(value_name = "REF")]
    pub reference: String,
    /// 只讀某段，例 120-180
    #[arg(long)]
    pub lines: Option<String>,
    /// 引用方目錄（預設目前目錄）
    #[arg(long)]
    pub cwd: Option<String>,
}

pub fn cmd_read(ctx: &Ctx, a: &ReadArgs) -> CmdResult {
    let c = cwd_path(&a.cwd);
    agent_call(
        ctx,
        |d| agentapi::read_from(d, &a.reference, nz(&a.lines), c.as_deref()),
        h_read,
    )
}

#[derive(Args, Debug)]
pub struct SkillArgs {
    /// skill 名稱（省略＝列出這個 repo 用得到的工作台 skill）
    pub name: Option<String>,
    /// skill 資料夾裡的附檔（省略＝SKILL.md）
    #[arg(long)]
    pub file: Option<String>,
    /// 用哪個目錄判斷是不是納管的 repo（預設目前目錄）
    #[arg(long)]
    pub cwd: Option<String>,
}

/// F-133：工作台 skill（只在納管 repo 回應）。
pub fn cmd_skill(ctx: &Ctx, a: &SkillArgs) -> CmdResult {
    let c = cwd_path(&a.cwd);
    agent_call(
        ctx,
        |d| agentapi::skill_get(d, nz(&a.name), nz(&a.file), c.as_deref()),
        h_skill,
    )
}

fn h_skill(r: &Value) -> String {
    if r.get("text").is_some() {
        return s(r, "text");
    }
    let skills = arr(r, "skills");
    if skills.is_empty() {
        return s(r, "hint");
    }
    let mut lines: Vec<String> = skills
        .iter()
        .map(|k| {
            let d = s(k, "description");
            if d.is_empty() || d == "None" {
                format!("- {}", s(k, "name"))
            } else {
                format!("- {}：{d}", s(k, "name"))
            }
        })
        .collect();
    lines.push(String::new());
    lines.push("`ctx skill <名稱>` 讀全文；附檔用 `--file <路徑>`。".into());
    lines.join("\n")
}

#[derive(Args, Debug)]
pub struct AskArgs {
    pub repo: String,
    #[arg(required = true, num_args = 1..)]
    pub question: Vec<String>,
    /// claude（預設看 config provider.ask）或 mock
    #[arg(long)]
    pub provider: Option<String>,
    #[arg(long)]
    pub cwd: Option<String>,
}

pub fn cmd_ask(ctx: &Ctx, a: &AskArgs) -> CmdResult {
    let c = cwd_path(&a.cwd);
    let q = a.question.join(" ");
    agent_call(
        ctx,
        |d| agentapi::ask_repo(d, &a.repo, &q, c.as_deref(), nz(&a.provider)),
        h_ask,
    )
}

#[derive(Args, Debug)]
pub struct RepoArgs {
    /// repo id（省略＝目前目錄所在 repo）；`entry <id>`＝入口卡（是什麼、從哪讀起、最近判斷、最後交接、現在怎樣）
    pub id: Option<String>,
    /// 配 `entry`：要看入口卡的 repo id
    #[arg(value_name = "ENTRY_ID")]
    pub entry_id: Option<String>,
    /// 7d／30d／commit hash；省略＝你上次看過之後
    #[arg(long)]
    pub since: Option<String>,
    /// 看但不記已讀（下次仍從同一點列）
    #[arg(long)]
    pub peek: bool,
    #[arg(long)]
    pub cwd: Option<String>,
}

/// 狀態卡。人看（不帶 --peek、不是 --json）才推已讀水位線。
pub fn cmd_repo(ctx: &Ctx, a: &RepoArgs) -> CmdResult {
    let d = ctx.spine_dir()?;
    // F-126：`ctx repo entry <id>`＝入口卡（狀態卡是 `ctx repo <id>`，兩張卡分開）
    if let (Some("entry"), Some(target)) = (nz(&a.id), nz(&a.entry_id)) {
        let target = target.to_string();
        return agent_call(ctx, |d| agentapi::repo_entry(d, &target), h_repo_entry);
    }
    if let Some(extra) = nz(&a.entry_id) {
        return Err(fail(
            "bad_request",
            format!("看不懂第二個參數「{extra}」"),
            Some("入口卡：ctx repo entry <id>；狀態卡：ctx repo [<id>]".into()),
            EXIT_REJECTED,
        ));
    }
    let rid = match nz(&a.id) {
        Some(r) => r.to_string(),
        None => {
            let c = cwd_path(&a.cwd);
            let w = agentapi::where_am_i(&d, c.as_deref()).map_err(agent_err)?;
            match w.repo {
                Some(r) => r.id,
                None => {
                    let hint = w.hint.clone().or(w.note.clone());
                    return Err(fail(
                        "bad_request",
                        "目前目錄不在已登記的 repo 裡，請指定 repo id",
                        hint,
                        EXIT_REJECTED,
                    ));
                }
            }
        }
    };
    let card = repocard::build(
        &d,
        &rid,
        a.since.as_deref(),
        !(a.peek || ctx.json),
        None,
        ProcProbe::default(),
    )
    .map_err(|e| match e {
        Error::Invalid(m) | Error::Validation(m) => fail("bad_request", m, None, EXIT_REJECTED),
        Error::Rejected { message, .. } => fail("bad_request", message, None, EXIT_REJECTED),
        other => Exit::Core(other),
    })?;
    ctx.emit(&card, repocard::render);
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum RefsAction {
    Check,
    Drift,
    Suggest,
    Cite,
}

#[derive(Args, Debug)]
pub struct RefsArgs {
    pub action: RefsAction,
    /// cite：被引用的 <repo>:<路徑>
    #[arg(value_name = "REF")]
    pub reference: Option<String>,
    /// 只看這個 repo（check／drift）；cite 時＝引用方
    #[arg(long)]
    pub repo: Option<String>,
    /// cite：說明（例：複製進 20_reference/）
    #[arg(long)]
    pub note: Option<String>,
    #[arg(long)]
    pub cwd: Option<String>,
    /// suggest：被引用幾次以上才建議
    #[arg(long, default_value_t = 3)]
    pub min: i64,
}

pub fn cmd_refs(ctx: &Ctx, a: &RefsArgs) -> CmdResult {
    let d = ctx.spine_dir()?;
    let repo = nz(&a.repo);
    let min = a.min.max(0) as usize;
    match a.action {
        RefsAction::Check => {
            let crossref::RefsCheck {
                broken,
                drift: dr,
                suggest: sug,
            } = crossref::check(&d, repo, min)?;
            let res = json!({"ok": true, "broken": broken, "drift": dr, "suggest": sug});
            ctx.emit(&res, |_| {
                let mut out: Vec<String> = Vec::new();
                if !broken.is_empty() {
                    out.push(format!(
                        "## agent 文件裡失效的跨 repo 路徑（{}）",
                        broken.len()
                    ));
                    out.extend(broken.iter().map(|b| {
                        format!(
                            "- {}/{}:{} `{}`\n  → {}",
                            b.repo, b.doc, b.line, b.reference, b.fix
                        )
                    }));
                }
                if !dr.is_empty() {
                    out.push(format!("## 引用過的上游有變（{}）", dr.len()));
                    out.extend(crossref::drift_lines(&dr, 50));
                }
                if !sug.is_empty() {
                    out.push("## 常被引用、建議宣告成 export".into());
                    out.extend(sug.iter().map(|x| {
                        format!(
                            "- {}:{} 被引用 {} 次（{}）\n  → {}",
                            x.repo,
                            x.path,
                            x.cites,
                            x.consumers.join(", "),
                            x.command
                        )
                    }));
                }
                if out.is_empty() {
                    "跨 repo 參考零紅字 OK".into()
                } else {
                    out.join("\n")
                }
            });
            if (!broken.is_empty() || !dr.is_empty()) && !ctx.json {
                return Err(Exit::Code(EXIT_FINDINGS));
            }
            Ok(())
        }
        RefsAction::Drift => {
            let dr = crossref::drift(&d, repo, None)?;
            ctx.emit(&dr, |x| {
                let lines = crossref::drift_lines(x, 100);
                if lines.is_empty() {
                    "引用過的上游都沒變".into()
                } else {
                    lines.join("\n")
                }
            });
            Ok(())
        }
        RefsAction::Suggest => {
            let sug = crossref::suggest_exports(&d, min, 1)?;
            ctx.emit(&sug, |xs| {
                if xs.is_empty() {
                    format!("沒有被引用 ≥{} 次卻沒宣告的目錄", a.min)
                } else {
                    xs.iter()
                        .map(|x| {
                            format!(
                                "{}:{} 被引用 {} 次 → {}",
                                x.repo, x.path, x.cites, x.command
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                }
            });
            Ok(())
        }
        RefsAction::Cite => {
            // 手動記一筆引用：例如把上游檔複製進本 repo 時，記下當時的版本（之後上游改了會提醒）
            let Some(reference) = nz(&a.reference) else {
                return Err(Exit::Msg(
                    "用法：refs cite <repo>:<路徑> [--note 說明] [--cwd 引用方 repo 目錄]".into(),
                ));
            };
            let r = crossref::resolve(&d, reference).map_err(agent_err)?;
            let c = cwd_path(&a.cwd);
            let w = agentapi::where_am_i(&d, c.as_deref()).map_err(agent_err)?;
            let consumer = repo
                .map(str::to_string)
                .or_else(|| w.repo.as_ref().map(|x| x.id.clone()));
            let Some(consumer) = consumer else {
                return Err(fail(
                    "bad_request",
                    "認不出引用方 repo：在該 repo 目錄下執行，或帶 --repo",
                    None,
                    EXIT_REJECTED,
                ));
            };
            let commit = Command::new("git")
                .args(["-C", &r.root, "rev-parse", "--short", "HEAD"])
                .output()
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .filter(|s| !s.is_empty());
            let rec = crossref::record_cite(
                &d,
                Some(&consumer),
                &r.repo,
                &r.rel,
                commit.as_deref(),
                "manual",
                nz(&a.note),
                None,
            )?;
            let out = json!({"ok": true, "cite": rec});
            ctx.emit(&out, |x| {
                if truthy(&x["cite"]) {
                    format!(
                        "已記引用：{consumer} ← {}:{}（{}）",
                        r.repo,
                        r.rel,
                        s(&x["cite"], "commit")
                    )
                } else {
                    "今天已經記過這筆引用".into()
                }
            });
            Ok(())
        }
    }
}

#[derive(clap::Subcommand, Debug)]
pub enum DecisionsCmd {
    /// 寫成 AgDR md：<dir>/AgDR-<id>.md（被取代的標 superseded；帶何時重看與結果；沒變的不重寫）
    Export {
        /// 輸出目錄（例：docs/agdr）
        dir: String,
        #[command(flatten)]
        scope: Scoped,
    },
}

/// 判斷匯出（Rust 才有，F-40）。
pub fn cmd_decisions(ctx: &Ctx, cmd: &DecisionsCmd) -> CmdResult {
    match cmd {
        DecisionsCmd::Export { dir, scope } => {
            let t = scope.target();
            let dir = PathBuf::from(dir);
            agent_call(
                ctx,
                |d| agentapi::export_agdr(d, &t, &dir),
                |r| {
                    format!(
                        "匯出到 {}：寫了 {} 份、沒變 {} 份（範圍 {}）",
                        s(r, "dir"),
                        arr(r, "written").len(),
                        s(r, "unchanged"),
                        s(&r["scope"], "label")
                    )
                },
            )
        }
    }
}

// ── assist（F-63，Rust 才有）─────────────────────────────────────────

#[derive(clap::Args, Debug)]
pub struct AssistArgs {
    /// 要改什麼（一句話；例「切到 PM Group」「VMS_PM 加標籤 規格」「把 a 加進 MI3.0」）
    pub text: String,
    /// 不問就執行（預設先印計畫、問 y/N）
    #[arg(long)]
    pub yes: bool,
}

/// `ctx assist "<一句話>"`：跟 App 的 ⌘K「?」、MCP 的 workbench_apply 同一份白名單與驗證。
/// 先印計畫；`--json` 只回計畫不執行（給腳本先看）；確認後走 App 按鈕用的同一組 action。
/// 畫面動作（換範圍、切分頁）只在 App 做，這裡略過。人在終端裡自己下的指令，不受主場限制。
pub fn cmd_assist(ctx: &Ctx, a: &AssistArgs) -> CmdResult {
    let d = ctx.spine_dir()?;
    let plan = ctx_core::assist::plan(&d, &a.text, &ctx_core::assist::Scope::default())?;
    if ctx.json && !a.yes {
        ctx.emit(&plan, |_| String::new());
        return Ok(());
    }
    let ui_only = |s: &ctx_core::assist::Step| agentapi::UI_ONLY.contains(&s.op.as_str());
    let runnable: Vec<&ctx_core::assist::Step> = plan
        .steps
        .iter()
        .filter(|s| s.error.is_none() && !ui_only(s))
        .collect();
    if !ctx.json {
        let mut out = vec![format!(
            "# 助手（{}）：{}",
            if plan.source == "rules" {
                "本機規則"
            } else {
                "agent 規劃"
            },
            if plan.summary.is_empty() {
                &a.text
            } else {
                &plan.summary
            }
        )];
        for (i, s) in plan.steps.iter().enumerate() {
            out.push(match &s.error {
                Some(e) => format!("{}. ✗ {}（不能執行：{e}）", i + 1, s.text),
                None if ui_only(s) => format!("{}. － {}（畫面動作，只在 App 做）", i + 1, s.text),
                None => format!("{}. {}{}", i + 1, if s.danger { "⚠ " } else { "" }, s.text),
            });
        }
        println!("{}", out.join("\n"));
    }
    if runnable.is_empty() {
        if !ctx.json {
            println!("沒有能做的步驟。");
        }
        return Ok(());
    }
    if !a.yes {
        use std::io::Write;
        print!("執行 {} 步？[y/N] ", runnable.len());
        std::io::stdout().flush().ok();
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).ok();
        if !matches!(line.trim(), "y" | "Y" | "yes") {
            println!("沒有執行。");
            return Ok(());
        }
    }
    let steps: Vec<Value> = runnable
        .iter()
        .map(|s| json!({"op": s.op, "args": s.args}))
        .collect();
    let cwd = std::env::current_dir().ok();
    let r = ctx_core::agentapi::workbench_apply(
        &d,
        &Value::Array(steps),
        true,
        cwd.as_deref(),
        true,
        "cli",
    )?;
    ctx.emit(&r, |r| {
        let mut out = Vec::new();
        for t in arr(r, "done") {
            out.push(format!("✓ {}", t.as_str().unwrap_or("")));
        }
        for t in arr(r, "skipped") {
            out.push(format!("－ 略過：{}", t.as_str().unwrap_or("")));
        }
        if let Some(f) = r["failed"].as_str() {
            out.push(format!("✗ 失敗停下：{f}"));
        }
        out.join("\n")
    });
    Ok(())
}

/// 對講（F-121，Rust 才有）：跟同組另一個 repo 的 agent 互傳訊息。
#[derive(clap::Subcommand, Debug)]
pub enum MsgCmd {
    /// 傳話給另一個 repo 的 agent：send <repo id> <文字>；回覆：send --re <編號> <文字>
    Send {
        /// 收件 repo id（回覆時可省略，直接寫文字）
        to: Option<String>,
        /// 要說的話
        text: Option<String>,
        /// 回覆哪一則（訊息編號）
        #[arg(long)]
        re: Option<String>,
        /// 跨組（使用者同意後才用）
        #[arg(long = "cross-scope-ok")]
        cross_scope_ok: bool,
        /// 用哪個目錄推所在 repo（預設目前目錄）
        #[arg(long)]
        cwd: Option<String>,
    },
    /// 最近的往來（新的這次算收到）＋同組現在在跑的 agent
    List {
        #[arg(long, default_value_t = 10)]
        limit: usize,
        #[arg(long)]
        cwd: Option<String>,
    },
}

pub fn cmd_msg(ctx: &Ctx, cmd: &MsgCmd) -> CmdResult {
    use ctx_core::agentapi::mailbox;
    let sid = mailbox::sid_from_env();
    match cmd {
        MsgCmd::Send {
            to,
            text,
            re,
            cross_scope_ok,
            cwd,
        } => {
            // 只給一個位置參數又帶 --re：那個是文字，不是收件 repo
            let (to, text) = match (to, text, re) {
                (Some(t), None, Some(_)) => (None, t.clone()),
                (to, Some(x), _) => (to.clone(), x.clone()),
                (Some(t), None, None) => (None, t.clone()),
                (None, None, _) => (None, String::new()),
            };
            let t = Target {
                cwd: cwd.as_ref().map(PathBuf::from),
                ..Default::default()
            };
            let out = mailbox::Outgoing {
                to: to.as_deref(),
                text: &text,
                re: re.as_deref(),
                from_sid: sid.as_deref(),
            };
            agent_call(
                ctx,
                |d| mailbox::send_message(d, &out, &t, *cross_scope_ok, None),
                |r| {
                    format!(
                        "已送出 {} → {}：{}",
                        s(r, "id"),
                        s(r, "to"),
                        s(r, "delivery")
                    )
                },
            )
        }
        MsgCmd::List { limit, cwd } => {
            let t = Target {
                cwd: cwd.as_ref().map(PathBuf::from),
                ..Default::default()
            };
            agent_call(
                ctx,
                |d| mailbox::messages(d, &t, sid.as_deref(), *limit),
                |r| {
                    let mut lines = Vec::new();
                    for m in r["messages"].as_array().into_iter().flatten() {
                        let arrow = if m["direction"] == "in" { "收" } else { "送" };
                        let new = if m["new"] == true { "（新）" } else { "" };
                        lines.push(format!(
                            "{arrow} [{}] {} → {}{new}：{}",
                            s(m, "id"),
                            s(m, "from"),
                            s(m, "to"),
                            s(m, "text")
                        ));
                    }
                    if lines.is_empty() {
                        lines.push("沒有往來的訊息。".into());
                    }
                    let peers = r["peers"].as_array().cloned().unwrap_or_default();
                    if !peers.is_empty() {
                        lines.push("同組在跑的 agent：".into());
                        for p in peers {
                            lines.push(format!(
                                "- {}：{}{}",
                                s(&p, "repo"),
                                s(&p, "state"),
                                p["title"]
                                    .as_str()
                                    .map(|t| format!("｜{t}"))
                                    .unwrap_or_default()
                            ));
                        }
                    }
                    lines.join("\n")
                },
            )
        }
    }
}

/// 入口卡的人話（F-126）。
fn h_repo_entry(r: &Value) -> String {
    let mut head = format!("# {}（{}）", s(r, "repo"), s(r, "path"));
    let bits: Vec<String> = ["about", "role", "class"]
        .iter()
        .filter(|k| has(r, k))
        .map(|k| s(r, k))
        .collect();
    if !bits.is_empty() {
        head.push_str(&format!("\n{}", bits.join("｜")));
    }
    let mut out = vec![head];
    if !arr(r, "read_first").is_empty() {
        out.push("從哪讀起：".into());
        for f in arr(r, "read_first") {
            out.push(format!("- {}：{}", s(f, "path"), s(f, "title")));
        }
    }
    for x in arr(r, "decisions") {
        out.push(format!(
            "最近判斷 {} {}：{}",
            s(x, "ref"),
            s(x, "at"),
            s(x, "text")
        ));
    }
    if let Some(h) = r.get("last_handoff").filter(|h| h.is_object()) {
        out.push(format!("最後交接 {}（{}）", s(h, "at"), s(h, "ref")));
        if has(h, "next_step") {
            out.push(format!("  下一步：{}", s(h, "next_step")));
        }
        if let Some(a) = h.get("ask").filter(|a| a.is_object()) {
            match a.get("answer").and_then(Value::as_str) {
                Some(ans) => out.push(format!("  使用者已決定「{}」：{ans}", s(a, "question"))),
                None => out.push(format!("  在等使用者決定：{}", s(a, "question"))),
            }
        } else if h["waits_on_you"] == true {
            out.push("  看起來在等使用者".into());
        }
        if has(h, "done") {
            out.push(format!("  完成：{}", s(h, "done")));
        }
    }
    let n = &r["now"];
    let dirty = n["dirty"]
        .as_u64()
        .map(|x| format!("、{x} 個檔沒 commit"))
        .unwrap_or_default();
    out.push(format!("現在：{}{dirty}", s(n, "session")));
    out.push(s(r, "next"));
    out.join("\n")
}
