//! 安裝與掛載：Claude Code hook 入口、給 agent 的使用說明、ctx setup。對應 `repo_context/cli/setup.py`。

use std::io::Read;

use clap::{Args, ValueEnum};
use ctx_core::agentsetup::{self, AgentCli, SetupEnv};
use ctx_core::session_status::StatusHook;
use ctx_core::{config, fsutil, hooks};

use super::common::{fail, CmdResult, Ctx, Exit, EXIT_FINDINGS, EXIT_NO_SPINE};

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum HookEvent {
    SessionStart,
    SessionEnd,
    /// Rust 才有：App 開的會話這一輪做完（Claude Code `Stop`）→ 會話狀態「等你」
    Stop,
    /// Rust 才有：要你允許工具或閒著等輸入（Claude Code `Notification`）→「等你」＋訊息
    Notification,
    /// Rust 才有：你送出訊息（Claude Code `UserPromptSubmit`）→「處理中」
    Prompt,
    /// Rust 才有：要你允許工具或回答（Notification 的 permission_prompt／elicitation_*／agent_needs_input）→「卡住了」
    Permission,
    /// Rust 才有（F-81）：要你允許哪個工具、做什麼（Claude Code `PermissionRequest`）→「卡住了：Bash：cargo test」；只記錄、不回決定
    PermissionRequest,
    /// Rust 才有（F-83）：Claude Code 的 statusLine 指令——把 rate_limits（5h／7d 額度）寫到 .state/usage.json；不印東西
    Statusline,
    /// Rust 才有（F-82）：開始用某個工具（Claude Code `PreToolUse`）→「處理中：Bash：cargo test」；不印東西＝不擋
    ToolStart,
    /// Rust 才有（F-82）：工具結束（Claude Code `PostToolUse`）→「處理中」
    ToolEnd,
    /// Rust 才有（F-99）：這一輪因 API 錯誤中斷（Claude Code `StopFailure`）→「等你：這一輪出錯中斷」
    StopFailure,
    /// Rust 才有（F-102）：開了子 agent（Claude Code `SubagentStart`）→ 記標記，不動狀態
    SubagentStart,
    /// Rust 才有（F-102）：子 agent 結束（Claude Code `SubagentStop`）
    SubagentStop,
}

impl HookEvent {
    /// 開場／收尾 hook（`hooks::run_hook` 認的名字）。
    fn as_str(self) -> &'static str {
        match self {
            HookEvent::SessionStart => "session-start",
            HookEvent::SessionEnd => "session-end",
            other => other.status_hook().map(StatusHook::arg).unwrap_or_default(),
        }
    }

    /// App 會話的狀態／額度 hook（引擎的 [`StatusHook`]，字串在那邊）；開場／收尾 hook 回 None。
    fn status_hook(self) -> Option<StatusHook> {
        Some(match self {
            HookEvent::SessionStart | HookEvent::SessionEnd => return None,
            HookEvent::Stop => StatusHook::Stop,
            HookEvent::Notification => StatusHook::Notification,
            HookEvent::Prompt => StatusHook::Prompt,
            HookEvent::Permission => StatusHook::Permission,
            HookEvent::PermissionRequest => StatusHook::PermissionRequest,
            HookEvent::Statusline => StatusHook::Statusline,
            HookEvent::ToolStart => StatusHook::ToolStart,
            HookEvent::ToolEnd => StatusHook::ToolEnd,
            HookEvent::StopFailure => StatusHook::StopFailure,
            HookEvent::SubagentStart => StatusHook::SubagentStart,
            HookEvent::SubagentStop => StatusHook::SubagentStop,
        })
    }
}

/// agent CLI（Claude Code／Codex）的 hook 入口：stdin 是 hook JSON。永遠 exit 0——hook 壞掉不能擋住開 agent。
pub fn cmd_hook(ctx: &Ctx, event: HookEvent, agent: Option<&str>) -> CmdResult {
    // 不認得的名字當沒給（hook 不能因為參數擋住開 agent）
    let agent = agent.and_then(ctx_core::config::AgentKind::parse);
    let mut buf = Vec::new();
    let _ = std::io::stdin().read_to_end(&mut buf);
    let stdin = String::from_utf8_lossy(&buf);
    if let Some(h) = event.status_hook() {
        // App 開的會話才有：照環境變數給的路徑寫，不找 spine、不印任何東西（不是 App 開的會話就什麼都不做）
        let target = std::env::var(ctx_core::session_status::ENV).ok();
        match h {
            // 額度餘光（F-83）
            StatusHook::Statusline => {
                ctx_core::usage::record(&stdin, target.as_deref(), None);
            }
            // 會話狀態（做完／等你／處理中／要你允許）
            h => {
                ctx_core::session_status::record_hook_for(
                    h,
                    &stdin,
                    target.as_deref(),
                    None,
                    agent,
                );
                // F-121 對講：用完工具／你送出訊息時，把別的 repo 的 agent 傳來的話塞進這場會話的脈絡
                let name = match h {
                    StatusHook::ToolEnd => Some("PostToolUse"),
                    StatusHook::Prompt => Some("UserPromptSubmit"),
                    _ => None,
                };
                if let Some(name) = name {
                    let payload = hooks::parse_payload(&stdin);
                    // F-135：你在會話裡做的選擇順手留成〔決定〕（不印東西）
                    ctx_core::decide::capture::on_hook(name, &payload, target.as_deref());
                    let out = ctx_core::agentapi::mailbox::deliver_on_hook(
                        name,
                        &payload,
                        target.as_deref(),
                    );
                    // F-142：開場時背景抓的遠端，有比較新就說一聲
                    let out =
                        ctx_core::remote_watch::on_hook(name, &payload, target.as_deref(), out);
                    if !out.is_empty() {
                        println!("{out}");
                    }
                }
            }
        }
        return Ok(());
    }
    let Some(d) = config::find_spine(ctx.spine.as_deref()) else {
        return Ok(());
    };
    let out = hooks::run_hook_for(&d, event.as_str(), &stdin, agent);
    if !out.is_empty() {
        println!("{out}");
    }
    Ok(())
}

/// 給 agent 的使用說明（skill 本體）——可貼進 AGENTS.md／GEMINI.md 給沒有 skill 機制的 agent。
pub fn cmd_instructions() -> CmdResult {
    println!("{}", agentsetup::skill_text(false));
    Ok(())
}

#[derive(Args, Debug)]
pub struct SetupArgs {
    /// spine repo 路徑
    #[arg(long = "spine")]
    pub spine_path: Option<String>,
    /// 註冊 Claude Code：MCP server、SessionStart/SessionEnd hooks、skill
    #[arg(long)]
    pub claude: bool,
    /// 註冊 Codex CLI：MCP server（~/.codex/config.toml）、hooks（~/.codex/hooks.json，要在 codex 的 /hooks 信任）、skill
    #[arg(long)]
    pub codex: bool,
    /// 只列出會做什麼
    #[arg(long)]
    pub dry_run: bool,
}

pub fn cmd_setup(ctx: &Ctx, a: &SetupArgs) -> CmdResult {
    let spine_arg = a
        .spine_path
        .as_deref()
        .filter(|s| !s.is_empty())
        .or(ctx.spine.as_deref().filter(|s| !s.is_empty()));
    let d = match spine_arg {
        Some(s) => {
            let d = fsutil::resolve(&fsutil::expanduser(s));
            if !config::is_spine(&d) {
                return Err(fail(
                    "no_spine",
                    format!(
                        "{} 不是 spine repo（先跑 `ctx init {}`）",
                        d.display(),
                        d.display()
                    ),
                    None,
                    EXIT_NO_SPINE,
                ));
            }
            d
        }
        None => ctx.spine_dir()?,
    };
    let env = SetupEnv::detect(&d)?;
    let mut failed = false;
    let clis: Vec<AgentCli> = [(a.claude, AgentCli::Claude), (a.codex, AgentCli::Codex)]
        .into_iter()
        .filter_map(|(on, cli)| on.then_some(cli))
        .collect();
    // 這次沒點名、但之前掛過的那幾家：skill 順手換成這版（重裝後只跑 `--claude`，Codex 讀到的不會留在舊版）；
    // 舊版發到使用者層的工作台 skill 副本還在才多「收回」那步（F-133）
    let steps = agentsetup::setup_plan(&env, &clis, &agentsetup::installed_clis());
    for st in steps {
        println!(
            "{}{}",
            if a.dry_run { "（試跑）" } else { "" },
            st.desc(&env)
        );
        if !a.dry_run {
            match st.run(&env) {
                Ok(r) => {
                    if !r.message.is_empty() {
                        println!("  → {}", r.message);
                    }
                    failed = failed || !r.ok;
                }
                Err(e) => {
                    println!("  → 失敗：{e}");
                    failed = true;
                }
            }
        }
    }
    if a.dry_run {
        println!("加上不帶 --dry-run 再跑一次才會真的寫入。");
    } else {
        // F-132（Rust 才有）：spine 的靜態入口（AGENTS.md、CLAUDE.md、groups/*/REPOS.md）照 registry 重生。
        // 不印在 stdout（setup 的輸出跟 Python 對拍）；失敗寫 stderr，衝突由 `ctx health` 提醒
        ctx_core::home::sync_quiet(&d);
    }
    if failed {
        // 有一步沒成就不能回 0：呼叫的人（或 agent）會以為掛好了
        return Err(Exit::Code(EXIT_FINDINGS));
    }
    Ok(())
}
