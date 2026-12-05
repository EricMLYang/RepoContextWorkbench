//! 不讓機器睡。兩個來源、同一個子程序（macOS 系統內建的 `caffeinate`）：
//!
//! - **自動**（F-86，2026-10-16，抄 Orca 的 awake service）：引擎 `get_state` 的 `attention.working` > 0
//!   就開 `caffeinate -i`（只擋閒置睡眠，螢幕照樣可以暗），歸零就收掉——不用自己算 agent 狀態，殼只看引擎給的數字。
//!   使用者層設定 `keep_awake: false`（`~/.config/repo-context/config.json`）可以關掉。
//! - **手動**（狀態列「不休眠」，2026-12-05）：使用者按開就跑 `caffeinate -dims`（螢幕、系統、磁碟都不睡；
//!   `-s` 那一項只在接電源時有效），再按一次關。手動優先；關掉後還有會話在跑就退回自動那一級。
//!   手動狀態不存檔：App 重開就是關，免得忘了關、機器永遠不睡。不受 `keep_awake: false` 影響（那是管自動的）。
//!
//! 子程序一律帶 `-w <App 的 pid>`：App 被強制結束、來不及收的時候，caffeinate 自己跟著結束，不留孤兒。
//! 正常結束走 `RunEvent::ExitRequested` 收掉。
//! Windows／Linux 還沒做（`SetThreadExecutionState`／`systemd-inhibit`）：`sync` 什麼都不做、`set_manual(true)` 回錯誤。

use std::process::{Child, Command, Stdio};
use std::sync::Mutex;

/// 擋到哪一級。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    /// 只擋閒置睡眠，螢幕可以暗（自動）。
    Idle,
    /// 螢幕和系統都不睡（手動）。
    Full,
}

/// 給前端的現況（狀態列那顆按鈕）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Status {
    /// 這個平台有沒有做；沒做＝前端不顯示按鈕。
    pub supported: bool,
    /// 手動的「不休眠」現在開著（子程序活著）。
    pub on: bool,
}

struct Inner {
    running: Option<(Level, Child)>,
    /// 有會話在處理中（`sync` 給的）。
    auto: bool,
    /// 使用者按開了。
    manual: bool,
}

pub struct KeepAwake {
    inner: Mutex<Inner>,
    idle: Vec<String>,
    full: Vec<String>,
    /// 這個平台有沒有做（沒做＝永遠不開）。
    supported: bool,
}

/// macOS 的指令：`caffeinate <flags> -w <自己的 pid>`。
fn caffeinate(flags: &str) -> Vec<String> {
    vec![
        "caffeinate".into(),
        flags.into(),
        "-w".into(),
        std::process::id().to_string(),
    ]
}

impl Default for KeepAwake {
    fn default() -> Self {
        Self::with_commands(
            caffeinate("-i"),
            caffeinate("-dims"),
            cfg!(target_os = "macos"),
        )
    }
}

impl KeepAwake {
    /// 自訂兩級的指令（測試用假指令）；`supported`＝這個平台要不要真的開。
    pub fn with_commands(idle: Vec<String>, full: Vec<String>, supported: bool) -> Self {
        KeepAwake {
            inner: Mutex::new(Inner {
                running: None,
                auto: false,
                manual: false,
            }),
            idle,
            full,
            supported,
        }
    }

    /// 使用者層設定 `keep_awake`（預設 true）；只管自動那一級。
    pub fn enabled_by_user() -> bool {
        ctx_core::config::load_user_config()
            .get("keep_awake")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(true)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn spawn(&self, level: Level) -> Option<Child> {
        let command = match level {
            Level::Idle => &self.idle,
            Level::Full => &self.full,
        };
        let (bin, args) = command.split_first()?;
        Command::new(bin)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()
    }

    /// 讓子程序符合現在要的那一級（手動 ＞ 自動 ＞ 不擋）。回傳實際在擋的級別。
    fn apply(&self, inner: &mut Inner) -> Option<Level> {
        // 子程序自己死了（被殺、找不到指令）：當作沒在擋
        if let Some((_, c)) = inner.running.as_mut() {
            if matches!(c.try_wait(), Ok(Some(_)) | Err(_)) {
                inner.running = None;
            }
        }
        let want = match (self.supported, inner.manual, inner.auto) {
            (false, _, _) | (true, false, false) => None,
            (true, true, _) => Some(Level::Full),
            (true, false, true) => Some(Level::Idle),
        };
        if want != inner.running.as_ref().map(|(l, _)| *l) {
            // 先開新的再收舊的：換級中間不留空檔
            let next = want.and_then(|l| self.spawn(l).map(|c| (l, c)));
            Self::kill(std::mem::replace(&mut inner.running, next));
        }
        inner.running.as_ref().map(|(l, _)| *l)
    }

    /// 自動那一級：有會話在處理中就擋閒置睡眠，沒有就收掉（手動開著時不動它）。回傳現在有沒有在擋。
    pub fn sync(&self, want: bool) -> bool {
        let mut inner = self.lock();
        inner.auto = want;
        self.apply(&mut inner).is_some()
    }

    /// 手動開關。開不起來（平台沒做、找不到 caffeinate）回錯誤，狀態維持關。
    pub fn set_manual(&self, on: bool) -> Result<Status, String> {
        if on && !self.supported {
            return Err("這個平台還沒做「不休眠」（目前只有 macOS）".into());
        }
        let mut inner = self.lock();
        inner.manual = on;
        if on && self.apply(&mut inner) != Some(Level::Full) {
            inner.manual = false;
            self.apply(&mut inner);
            return Err("開不了 caffeinate，沒有擋住休眠".into());
        }
        if !on {
            self.apply(&mut inner);
        }
        Ok(self.status_of(&inner))
    }

    /// 現況。手動開著但子程序已經不在（被別人殺了）就補開；補不起來就當作關了，按鈕跟著暗掉。
    pub fn status(&self) -> Status {
        let mut inner = self.lock();
        if inner.manual && self.apply(&mut inner) != Some(Level::Full) {
            inner.manual = false;
            self.apply(&mut inner);
        }
        self.status_of(&inner)
    }

    fn status_of(&self, inner: &Inner) -> Status {
        Status {
            supported: self.supported,
            on: inner.manual,
        }
    }

    /// App 結束：收掉，兩個來源都歸零。
    pub fn stop(&self) {
        let mut inner = self.lock();
        inner.auto = false;
        inner.manual = false;
        Self::kill(inner.running.take());
    }

    fn kill(running: Option<(Level, Child)>) {
        if let Some((_, mut c)) = running {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    /// 現在實際在擋的級別（測試用）。
    pub fn level(&self) -> Option<Level> {
        let mut inner = self.lock();
        let (level, child) = inner.running.as_mut()?;
        matches!(child.try_wait(), Ok(None)).then_some(*level)
    }
}

impl Drop for KeepAwake {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmd(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|s| s.to_string()).collect()
    }

    fn fake() -> KeepAwake {
        KeepAwake::with_commands(cmd(&["sleep", "60"]), cmd(&["sleep", "61"]), true)
    }

    fn pid(k: &KeepAwake) -> Option<u32> {
        k.lock().running.as_ref().map(|(_, c)| c.id())
    }

    #[test]
    fn starts_once_keeps_while_wanted_and_stops_when_not() {
        let k = fake();
        assert_eq!(k.level(), None);
        assert!(k.sync(true));
        assert_eq!(k.level(), Some(Level::Idle));
        let first = pid(&k);
        // 再要一次：不重開
        assert!(k.sync(true));
        assert_eq!(pid(&k), first);
        // 不要了：收掉
        assert!(!k.sync(false));
        assert_eq!(k.level(), None);
        assert!(!k.sync(false));
    }

    #[test]
    fn manual_switch_turns_on_and_off() {
        let k = fake();
        assert_eq!(
            k.status(),
            Status {
                supported: true,
                on: false
            }
        );
        assert!(k.set_manual(true).unwrap().on);
        assert_eq!(k.level(), Some(Level::Full));
        let first = pid(&k);
        // 開著再問、再開：同一個子程序
        assert!(k.status().on);
        assert!(k.set_manual(true).unwrap().on);
        assert_eq!(pid(&k), first);
        assert!(!k.set_manual(false).unwrap().on);
        assert_eq!(k.level(), None);
        assert!(!k.status().on);
    }

    #[test]
    fn manual_wins_over_auto_and_falls_back_to_it_when_turned_off() {
        let k = fake();
        assert!(k.sync(true));
        let idle = pid(&k);
        k.set_manual(true).unwrap();
        assert_eq!(k.level(), Some(Level::Full));
        assert_ne!(pid(&k), idle);
        // 會話都做完了：手動開著就繼續擋
        assert!(k.sync(false));
        assert_eq!(k.level(), Some(Level::Full));
        // 又有會話在跑，這時關掉手動：退回只擋閒置睡眠
        assert!(k.sync(true));
        assert_eq!(k.level(), Some(Level::Full));
        assert!(!k.set_manual(false).unwrap().on);
        assert_eq!(k.level(), Some(Level::Idle));
        k.stop();
        assert_eq!(k.level(), None);
        assert!(!k.status().on);
    }

    #[test]
    fn manual_child_killed_from_outside_is_restarted_on_status() {
        let k = fake();
        k.set_manual(true).unwrap();
        let first = pid(&k);
        if let Some((_, c)) = k.lock().running.as_mut() {
            c.kill().unwrap();
            c.wait().unwrap();
        }
        assert!(k.status().on);
        assert_eq!(k.level(), Some(Level::Full));
        assert_ne!(pid(&k), first);
    }

    #[test]
    fn unsupported_platform_or_missing_binary_never_blocks() {
        let k = KeepAwake::with_commands(cmd(&["sleep", "60"]), cmd(&["sleep", "61"]), false);
        assert!(!k.sync(true));
        assert_eq!(k.level(), None);
        assert!(k.set_manual(true).is_err());
        assert!(!k.status().supported);
        assert!(!k.status().on);

        let missing = cmd(&["definitely-not-a-command-xyz"]);
        let k = KeepAwake::with_commands(missing.clone(), missing, true);
        assert!(!k.sync(true));
        assert_eq!(k.level(), None);
        k.stop();
    }

    #[test]
    fn manual_that_cannot_start_reports_error_and_stays_off_keeping_auto() {
        let k = KeepAwake::with_commands(
            cmd(&["sleep", "60"]),
            cmd(&["definitely-not-a-command-xyz"]),
            true,
        );
        assert!(k.sync(true));
        assert!(k.set_manual(true).is_err());
        assert!(!k.status().on);
        // 自動那一級沒被拖下水
        assert_eq!(k.level(), Some(Level::Idle));
    }

    #[test]
    fn real_command_watches_this_process() {
        assert_eq!(
            caffeinate("-dims"),
            cmd(&["caffeinate", "-dims", "-w", &std::process::id().to_string()])
        );
    }
}
