//! `ctx machine init／join／list`（Rust 才有）：多台電腦共用一份 spine 時，這台是誰、用哪個號段。
//! 邏輯在 `ctx_core::machine`，設計見 `docs/MULTI_MACHINE.md`。還在分階段做：真的 spine 先別啟用。

use clap::Subcommand;
use ctx_core::machine::{self, Machine};
use ctx_core::spine;
use serde_json::json;

use super::common::{CmdResult, Ctx, Exit};

#[derive(Subcommand, Debug)]
pub enum MachineCmd {
    /// 啟用多台共用：這台當主力機（編號與檔名都跟現在一樣）。先印會做什麼，--apply 才做
    Init {
        name: String,
        #[arg(long)]
        apply: bool,
    },
    /// 這台加入：領下一個號段。先 git pull，做完要 commit＋push 才算領到
    Join {
        name: String,
        /// 名單裡已經有這個名字，而且真的就是這台（重灌、設定檔不見了）
        #[arg(long)]
        reclaim: bool,
    },
    /// 有哪幾台、各編到幾號、這台是哪一台
    List,
}

fn line(m: &Machine, mark: &str) -> String {
    format!(
        "{}{mark}：待辦從 #{} 開始、寫 spine/events/{}",
        m.name,
        m.slot.base() + 1,
        m.event_file("<日>")
    )
}

pub fn cmd_machine(ctx: &Ctx, cmd: &MachineCmd) -> CmdResult {
    let d = ctx.spine_dir()?;
    match cmd {
        MachineCmd::Init { name, apply: false } => {
            let out = json!({"ok": true, "applied": false, "name": name, "enabled": machine::list(&d)?.is_some()});
            ctx.emit(&out, |_| {
                format!(
                    "會做的事（還沒做）：\n  1. 建 {}/{}，這台「{name}」當主力機；編號與檔名都跟現在一樣\n  \
                     2. 在使用者層設定記住這台是「{name}」\n之後：每台都要先升級 ctx、重開 agent 會話（舊版會寫錯號）。\n\
                     還在試用階段，建議先拿 spine 的副本試。要做就加 --apply。",
                    d.display(),
                    machine::FILE
                )
            });
        }
        MachineCmd::Init { name, apply: true } => done(ctx, &machine::init(&d, name)?),
        MachineCmd::Join { name, reclaim } => done(ctx, &machine::join(&d, name, *reclaim)?),
        MachineCmd::List => {
            let Some(ms) = machine::list(&d)? else {
                ctx.emit(
                    &json!({"ok": true, "enabled": false, "machines": []}),
                    |_| "單機：這份 spine 沒有啟用多台共用。".into(),
                );
                return Ok(());
            };
            let events = spine::iter_events(&d)?;
            // 這台沒報到也要列得出來
            let me = machine::here(&d).ok().flatten().map(|m| m.name);
            let rows: Vec<_> = ms
                .iter()
                .map(|m| {
                    let last = spine::max_loop_num(&events, Some(m.slot));
                    json!({"name": m.name, "slot": m.slot, "last_todo": last,
                           "here": me.as_deref() == Some(m.name.as_str())})
                })
                .collect();
            let out = json!({"ok": true, "enabled": true, "here": me, "machines": rows});
            ctx.emit(&out, |_| {
                let mut ls: Vec<String> = ms
                    .iter()
                    .map(|m| {
                        let mark = if me.as_deref() == Some(m.name.as_str()) {
                            "（這台）"
                        } else {
                            ""
                        };
                        format!(
                            "{}；目前到 #{}",
                            line(m, mark),
                            spine::max_loop_num(&events, Some(m.slot))
                        )
                    })
                    .collect();
                if me.is_none() {
                    ls.push("這台還沒報到，寫入會被擋：ctx machine join <名字>".into());
                }
                ls.join("\n")
            });
        }
    }
    Ok::<(), Exit>(())
}

fn done(ctx: &Ctx, m: &Machine) {
    let out = json!({"ok": true, "applied": true, "name": m.name, "slot": m.slot});
    ctx.emit(&out, |_| {
        format!(
            "{}\n接著把 {} commit 並 push，別台才看得到；開著的 agent 會話要重開。",
            line(m, ""),
            machine::FILE
        )
    });
}
