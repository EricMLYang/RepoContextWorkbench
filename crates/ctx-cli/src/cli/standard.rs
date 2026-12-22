//! `ctx standard`：驗收標準（F-136，Rust 才有）。判斷都在 `ctx_core::standards`；這裡只轉參數、排版。

use clap::Subcommand;
use ctx_core::repeats;
use ctx_core::standards::{self, AfterHandoff, Checked, NewStandard, Reach, Standard};

use super::agent::agent_err;
use super::common::{CmdResult, Ctx, Exit};

#[derive(Subcommand, Debug)]
pub enum StandardCmd {
    /// 還在用的標準與成績：自驗過幾次、沒過幾次、幾次交接沒回報、哪幾條還沒有驗法
    List {
        /// 只看管得到這個 repo 的
        #[arg(long)]
        repo: Option<String>,
    },
    /// 新增一條（一句驗得出過或沒過的話）
    Add {
        text: String,
        /// 使用者的原話（agent 代記時必填）
        #[arg(long)]
        quote: Option<String>,
        /// 怎麼驗：指令用反引號包起來，agent 說過了要會話紀錄裡真的跑過才算（引擎不會替你跑）；或寫做法
        #[arg(long)]
        check: Option<String>,
        /// 管哪裡：repo（目前目錄的 repo）、group（它的組）、all
        #[arg(long, default_value = "repo", value_parser = ["repo", "group", "all"])]
        reach: String,
    },
    /// 你在過去的會話裡一直重複講的話（可以變成標準的；只列出，不自動建立）
    Suggest {
        /// 往回看幾天
        #[arg(long, default_value_t = ctx_core::repeats::DAYS)]
        days: i64,
        /// 不要再建議這句（照抄列出來的那句）
        #[arg(long, value_name = "那句話")]
        dismiss: Option<String>,
    },
    /// 停用一條（留痕，不刪）
    Retire { id: String },
    /// 補報一筆交接的自驗結果（沒掛 MCP 時用；同 MCP report_standards）
    Report {
        /// 那筆交接的 ref
        #[arg(value_name = "REF")]
        reference: String,
        /// 過了的：<id>=<怎麼驗的>（可重複）
        #[arg(long, value_name = "ID=怎麼驗的")]
        pass: Vec<String>,
        /// 沒過的：<id>=<哪裡沒過>（可重複）
        #[arg(long, value_name = "ID=哪裡沒過")]
        fail: Vec<String>,
    },
}

pub fn cmd_standard(ctx: &Ctx, cmd: &StandardCmd) -> CmdResult {
    let d = ctx.spine_dir()?;
    match cmd {
        StandardCmd::List { repo } => {
            let v = match repo {
                Some(r) => standards::for_repo(&d, r),
                None => standards::list(&d),
            }
            .map_err(agent_err)?;
            ctx.emit(&v, |v| render_list(v));
        }
        StandardCmd::Add {
            text,
            quote,
            check,
            reach,
        } => {
            let cwd = std::env::current_dir()?;
            let reach = standards::reach_at(&d, &cwd, Some(reach)).map_err(agent_err)?;
            let source = if super::decide::in_agent_shell() {
                "agent"
            } else {
                "cli"
            };
            let s = standards::add(
                &d,
                &NewStandard {
                    text,
                    reach,
                    quote: quote.as_deref(),
                    check: check.as_deref(),
                },
                source,
            )
            .map_err(agent_err)?;
            ctx.emit(&s, |s| {
                format!("已記下 [{}]（{}）：{}", s.id, s.reach.label(), s.text)
            });
        }
        StandardCmd::Suggest { days, dismiss } => {
            let now = chrono::Local::now().naive_local();
            if let Some(t) = dismiss {
                repeats::dismiss(&d, t, now).map_err(agent_err)?;
            }
            let src = ctx_core::convo::Sources::default_homes();
            let r = repeats::find(&d, &src, *days, now).map_err(agent_err)?;
            ctx.emit(&r, render_repeats);
        }
        StandardCmd::Retire { id } => {
            let s = standards::retire(&d, id).map_err(agent_err)?;
            ctx.emit(&s, |s| format!("已停用 [{}]：{}", s.id, s.text));
        }
        StandardCmd::Report {
            reference,
            pass,
            fail,
        } => {
            let c = checked(pass, fail);
            let r = standards::report(&d, reference, &c).map_err(agent_err)?;
            ctx.emit(&r, render_after);
        }
    }
    Ok(())
}

/// `--pass`／`--fail` 的 `<id>=<說明>` → 自驗結果。
fn checked(pass: &[String], fail: &[String]) -> Vec<Checked> {
    let one = |pass: bool| {
        move |s: &String| {
            let (id, how) = s.split_once('=').unwrap_or((s.as_str(), ""));
            Checked {
                id: id.trim().to_string(),
                pass,
                how: how.trim().to_string(),
            }
        }
    };
    pass.iter()
        .map(one(true))
        .chain(fail.iter().map(one(false)))
        .collect()
}

fn render_after(a: &AfterHandoff) -> String {
    let mut out = vec![format!("已記下：過 {}、沒過 {}", a.passed, a.failed)];
    out.extend(a.unproven.iter().map(|u| format!("- 不算過：{u}")));
    out.extend(a.unreported.iter().map(|u| format!("- 沒回報：{u}")));
    out.join("\n")
}

fn render_repeats(r: &repeats::Report) -> String {
    let head = format!(
        "{} 之後 {} 場會話、你說了 {} 則",
        r.since, r.sessions, r.messages
    );
    if r.items.is_empty() {
        return format!("{head}：沒有一直重複、還沒變成標準的話。");
    }
    let mut out = vec![format!("{head}。這幾句你一直在重講：")];
    for x in &r.items {
        out.push(format!(
            "- {} 場、{} 個 repo：「{}」（最近 {}）",
            x.sessions,
            x.repos.len(),
            x.text,
            x.last
        ));
        if !x.variants.is_empty() {
            out.push(format!("  也說過：{}", x.variants.join("｜")));
        }
    }
    out.push("變成標準：ctx standard add \"…\" --reach all；不要再提：ctx standard suggest --dismiss \"…\"".into());
    out.join("\n")
}

fn render_list(v: &[Standard]) -> String {
    if v.is_empty() {
        return "還沒有驗收標準。跟 agent 說「以後都要這樣」，它會記下來；或 ctx standard add \"…\"".into();
    }
    let with_check = v.iter().filter(|s| s.check.is_some()).count();
    let mut out = vec![format!(
        "# 驗收標準（{} 條；{with_check} 條有驗法、{} 條還要你看）",
        v.len(),
        v.len() - with_check
    )];
    for reach in reaches(v) {
        out.push(String::new());
        out.push(format!("## {}", reach.label()));
        for s in v.iter().filter(|s| s.reach == reach) {
            out.push(format!("- [{}] {}", s.id, s.text));
            out.push(format!(
                "  {}｜過 {}（查得到真的跑過 {}）、沒過 {}、沒回報 {}",
                match &s.check {
                    Some(c) => format!("驗法：{c}"),
                    None => "還沒有驗法".into(),
                },
                s.passed,
                s.verified,
                s.failed,
                s.skipped
            ));
            if let Some(f) = &s.last_fail {
                out.push(format!("  上次沒過：{f}"));
            }
        }
    }
    out.join("\n")
}

fn reaches(v: &[Standard]) -> Vec<Reach> {
    let mut out: Vec<Reach> = Vec::new();
    for s in v {
        if !out.contains(&s.reach) {
            out.push(s.reach.clone());
        }
    }
    out
}

/// `ctx leak`（F-138）：有還沒推的命中就 exit 1，可以直接當驗收標準的檢查或 pre-push hook。
pub fn cmd_leak(ctx: &Ctx, dir: Option<&std::path::Path>) -> CmdResult {
    let cwd = std::env::current_dir()?;
    let r = ctx_core::leak::scan(&ctx.spine_dir()?, dir.unwrap_or(&cwd)).map_err(agent_err)?;
    ctx.emit(&r, ctx_core::leak::render);
    if r.pending.is_empty() {
        Ok(())
    } else {
        Err(Exit::Code(1))
    }
}
