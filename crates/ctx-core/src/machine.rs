//! 多台電腦共用一份 spine：這台是誰、用哪個號段（Rust 才有；設計見 `docs/MULTI_MACHINE.md`）。
//!
//! 判斷 `<日>-d<N>` 與待辦 `#N` 都取「本機看到的下一號」，兩台各自寫就會撞號、撞同一個事件檔。
//! 啟用後（spine 根目錄有 [`FILE`]）每台一個號段、寫自己的事件檔；沒有這個檔＝單機，行為跟以前完全一樣。
//! 0 號機（主力機）的編號與檔名也跟單機一樣，舊資料不用搬。
//!
//! 「這台是誰」記在使用者層設定（`machines: {<spine 路徑>: <名字>}`），不放 `.state/`——那裡是隨時可以刪掉重算的快取。

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{config, Error, RejectCode, Result};

/// 有哪幾台（進 git）。存在＝啟用。
pub const FILE: &str = "machines.yaml";
/// 一個號段多大。用大數字而不用前綴（`#w12`）：待辦的文法只收 `#數字`，舊版遇到別的會整份 spine 讀不了。
pub const SLOT_SIZE: u64 = 10_000;
/// 測試用的 spine 副本：不寫設定檔，直接指定這台是誰。
pub const ENV: &str = "REPOCTX_MACHINE";
/// 使用者層設定裡的鍵。
const CONFIG_KEY: &str = "machines";

/// 會變成事件檔名的一部分（`<日>.<名字>.md`）。
static NAME_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z][a-z0-9-]{0,15}$").expect("固定 regex"));

/// 一台電腦的號段。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Slot(pub u64);

impl Slot {
    /// 號段的起點（第一號是它＋1）。0 號機＝0，跟單機一樣從 1 開始。
    pub fn base(self) -> u64 {
        self.0 * SLOT_SIZE
    }

    pub fn contains(self, n: u64) -> bool {
        n > self.base() && n < self.base() + SLOT_SIZE
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Machine {
    pub name: String,
    pub slot: Slot,
}

impl Machine {
    /// 這台寫哪個事件檔。0 號機照舊。
    pub fn event_file(&self, date: &str) -> String {
        if self.slot == Slot(0) {
            format!("{date}.md")
        } else {
            format!("{date}.{}.md", self.name)
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Book {
    #[serde(default)]
    machines: Vec<Machine>,
}

/// 有哪幾台；`None`＝沒啟用（單機）。
pub fn list(spine_dir: &Path) -> Result<Option<Vec<Machine>>> {
    let text = match std::fs::read_to_string(spine_dir.join(FILE)) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let book: Book = serde_yaml::from_str(&text)
        .map_err(|e| Error::invalid(format!("{FILE} 讀不懂：{e}（修好才能寫入）")))?;
    check(&book.machines)?;
    Ok(Some(book.machines))
}

fn check(ms: &[Machine]) -> Result<()> {
    let names: BTreeSet<&str> = ms.iter().map(|m| m.name.as_str()).collect();
    let slots: BTreeSet<Slot> = ms.iter().map(|m| m.slot).collect();
    if names.len() != ms.len() || slots.len() != ms.len() {
        return Err(Error::invalid(format!(
            "{FILE} 有兩台用同一個名字或號段：會撞號，改成不同的再寫"
        )));
    }
    ms.iter().try_for_each(|m| check_name(&m.name))
}

fn check_name(name: &str) -> Result<()> {
    if NAME_RE.is_match(name) {
        Ok(())
    } else {
        Err(Error::invalid(format!(
            "電腦名字「{name}」不行：小寫英文開頭，只能用小寫英數與 -，最多 16 個字"
        )))
    }
}

/// 這台是誰。`Ok(None)`＝沒啟用（單機）；啟用了但這台沒報到＝錯誤，**不默認當 0 號機**（會跟主力機撞號）。
pub fn here(spine_dir: &Path) -> Result<Option<Machine>> {
    let Some(ms) = list(spine_dir)? else {
        return Ok(None);
    };
    let env = std::env::var(ENV).ok().filter(|s| !s.is_empty());
    let name = env.or_else(|| name_in(&config::load_user_config(), spine_dir));
    find(ms, name.as_deref()).map(Some)
}

fn find(ms: Vec<Machine>, name: Option<&str>) -> Result<Machine> {
    let Some(name) = name else {
        return Err(not_joined("這份 spine 給好幾台電腦共用，但這台還沒報到"));
    };
    ms.into_iter()
        .find(|m| m.name == name)
        .ok_or_else(|| not_joined(&format!("{FILE} 裡沒有這台（{name}）")))
}

fn not_joined(what: &str) -> Error {
    Error::rejected(
        RejectCode::Failed,
        format!("{what}，先不寫入（會跟別台撞號）"),
        Some("請使用者在這台跑 `ctx machine join <名字>`；讀取不受影響。".into()),
    )
}

fn spine_key(spine_dir: &Path) -> String {
    crate::fsutil::resolve(spine_dir)
        .to_string_lossy()
        .into_owned()
}

fn name_in(user_cfg: &Value, spine_dir: &Path) -> Option<String> {
    user_cfg[CONFIG_KEY][spine_key(spine_dir)]
        .as_str()
        .map(str::to_string)
}

fn remember(spine_dir: &Path, name: &str) -> Result<()> {
    let mut cfg = config::load_user_config();
    if !cfg.is_object() {
        cfg = json!({});
    }
    if !cfg[CONFIG_KEY].is_object() {
        cfg[CONFIG_KEY] = json!({});
    }
    cfg[CONFIG_KEY][spine_key(spine_dir)] = json!(name);
    config::save_user_config(&cfg)?;
    Ok(())
}

fn save(spine_dir: &Path, ms: &[Machine]) -> Result<()> {
    let text = serde_yaml::to_string(&Book {
        machines: ms.to_vec(),
    })?;
    crate::fsutil::write_atomic(&spine_dir.join(FILE), text.as_bytes())?;
    Ok(())
}

/// 啟用：這台當 0 號機。既有的待辦編號要都在 0 號段裡（不然之後會撞第二台）。
pub fn init(spine_dir: &Path, name: &str) -> Result<Machine> {
    check_name(name)?;
    if list(spine_dir)?.is_some() {
        return Err(Error::invalid(format!(
            "已經啟用過了（{FILE} 在）：這台要加入用 `ctx machine join {name}`"
        )));
    }
    let max = crate::spine::max_loop_num(&crate::spine::iter_events(spine_dir)?, None);
    if max >= SLOT_SIZE {
        return Err(Error::invalid(format!(
            "待辦已經編到 #{max}，超過一個號段（{SLOT_SIZE}）"
        )));
    }
    let m = Machine {
        name: name.to_string(),
        slot: Slot(0),
    };
    // 先記這台是誰、再啟用：反過來中斷的話，這台會變成「沒報到」而寫不進去
    remember(spine_dir, name)?;
    crate::locking::with_spine_lock(spine_dir, || save(spine_dir, std::slice::from_ref(&m)))?;
    Ok(m)
}

/// 這台加入：領下一個沒人用過的號段。`reclaim`＝名單裡已經有這個名字、而且就是這台（設定檔不見了、重灌）。
pub fn join(spine_dir: &Path, name: &str, reclaim: bool) -> Result<Machine> {
    check_name(name)?;
    let m = crate::locking::with_spine_lock(spine_dir, || {
        let mut ms = list(spine_dir)?.ok_or_else(|| {
            Error::invalid(format!(
                "這份 spine 還沒啟用多台共用：先在主力機跑 `ctx machine init <名字>`，把 {FILE} 推上去，這台再 pull"
            ))
        })?;
        if let Some(m) = ms.iter().find(|m| m.name == name) {
            return if reclaim {
                Ok(m.clone())
            } else {
                Err(Error::invalid(format!(
                    "已經有一台叫 {name}：真的就是這台（重灌、設定檔不見了）才加 --reclaim，不是就換個名字"
                )))
            };
        }
        let slot = ms.iter().map(|m| m.slot.0 + 1).max().unwrap_or(0);
        let m = Machine {
            name: name.to_string(),
            slot: Slot(slot),
        };
        ms.push(m.clone());
        save(spine_dir, &ms)?;
        Ok(m)
    })?;
    remember(spine_dir, name)?;
    Ok(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(name: &str, slot: u64) -> Machine {
        Machine {
            name: name.into(),
            slot: Slot(slot),
        }
    }

    #[test]
    fn slot_zero_looks_like_single_machine() {
        assert_eq!(Slot(0).base(), 0);
        assert_eq!(m("mac", 0).event_file("2026-12-23"), "2026-12-23.md");
        assert_eq!(m("wsl", 1).event_file("2026-12-23"), "2026-12-23.wsl.md");
        assert!(Slot(0).contains(9_999) && !Slot(0).contains(10_000));
        assert!(Slot(1).contains(10_001) && !Slot(1).contains(9_999));
    }

    #[test]
    fn unknown_machine_is_refused_not_treated_as_main() {
        let ms = vec![m("mac", 0), m("wsl", 1)];
        assert_eq!(find(ms.clone(), Some("wsl")).unwrap().slot, Slot(1));
        assert!(find(ms.clone(), None).is_err());
        assert!(find(ms, Some("vdi")).is_err());
    }

    #[test]
    fn book_with_shared_slot_or_bad_name_is_rejected() {
        assert!(check(&[m("a", 0), m("b", 0)]).is_err());
        assert!(check(&[m("a", 0), m("a", 1)]).is_err());
        assert!(check(&[m("../x", 0)]).is_err());
        assert!(check(&[m("mac", 0), m("wsl", 1)]).is_ok());
    }
}
