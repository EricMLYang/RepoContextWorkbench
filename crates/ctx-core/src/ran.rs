//! 說「驗過了」的那條指令，會話紀錄裡有沒有真的跑過（F-145，2026-12-23，Rust 才有）。
//!
//! 引擎**不執行**標準裡寫的指令（一行寫進 spine 的字不該變成到處會跑的指令），只查 agent 自己跑的紀錄：
//! 逐字稿裡有這條指令、最後一次沒失敗，才算驗過。防的是忘了跑或憑印象說過了，不防存心造假。
//! 兩家的逐字稿都走 [`crate::convo`]。

use std::path::Path;
use std::time::{Duration, SystemTime};

use crate::convo::{self, Items, Role, Sources, Start, ToolAction};

/// 只看最近這段時間還在寫的會話。
const WINDOW: Duration = Duration::from_secs(12 * 3600);
/// 每份逐字稿只讀尾巴這麼多。
const TAIL: u64 = 32 * 1024 * 1024;

/// 查的結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ran {
    /// 跑過，最後一次沒失敗。
    Ok,
    /// 跑過，最後一次失敗。
    Failed,
    /// 這個 repo 最近的會話裡沒看到。
    NotSeen,
    /// 找不到會話紀錄，無從判斷。
    Unknown,
}

/// 「檢查」裡用反引號包起來的指令；沒有＝做法是文字，不查。
pub fn command_in(check: &str) -> Option<&str> {
    let (_, rest) = check.split_once('`')?;
    let (cmd, _) = rest.split_once('`')?;
    Some(cmd.trim()).filter(|c| !c.is_empty())
}

fn flat(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `repo` 底下最近的會話有沒有跑過這幾條指令（順序同 `commands`；逐字稿只讀一遍）。
pub fn look(src: &Sources, repo: &Path, commands: &[&str], now: SystemTime) -> Vec<Ran> {
    let want: Vec<String> = commands.iter().map(|c| flat(c)).collect();
    // 每條指令：最後一次的（時間, 成功沒）
    let mut last: Vec<Option<(String, bool)>> = vec![None; want.len()];
    let mut read_any = false;
    let roots = [repo.to_path_buf()];
    for sc in src.all() {
        for f in sc.files(&roots) {
            let fresh = std::fs::metadata(&f)
                .and_then(|m| m.modified())
                .is_ok_and(|t| now.duration_since(t).unwrap_or_default() <= WINDOW);
            if !fresh
                || !sc
                    .probe(&f)
                    .is_some_and(|s| Path::new(&s.cwd).starts_with(repo))
            {
                continue;
            }
            let Ok(items) = Items::open(sc, &f, Start::Tail(TAIL)) else {
                continue;
            };
            read_any = true;
            for p in convo::pair(items).0 {
                let shell = p.message.role == Role::Tool
                    && p.message
                        .tool
                        .as_ref()
                        .is_some_and(|t| t.action == ToolAction::Shell);
                // 還沒有結果＝還在跑，不算跑過
                if !shell || p.result.is_none() {
                    continue;
                }
                let (text, at) = (flat(&p.message.text), p.message.at.unwrap_or_default());
                for (w, l) in want.iter().zip(last.iter_mut()) {
                    if text.contains(w.as_str()) && l.as_ref().is_none_or(|(t, _)| *t <= at) {
                        *l = Some((at.clone(), !p.error));
                    }
                }
            }
        }
    }
    last.into_iter()
        .map(|l| match l {
            Some((_, true)) => Ran::Ok,
            Some((_, false)) => Ran::Failed,
            None if read_any => Ran::NotSeen,
            None => Ran::Unknown,
        })
        .collect()
}
