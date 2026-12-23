//! 驗收標準（F-136，2026-12-23，Rust 才有）：人說過「以後都要這樣」的話收成一條一條的標準，
//! agent 開場就看到、交接時逐條自驗，一路數得出哪幾條已經不用人盯。
//!
//! 為什麼要有：人在會話裡給的糾正，下一場、下一個 repo 就不見了，同一件事要重講。只存成記憶不夠——
//! agent 記得卻照樣違反；要變成收尾前一定得回答的檢查（過／沒過、怎麼驗的）才有約束力。
//!
//! 三種紀錄都是 spine 的 `chosen` 事件，第一行以 [`spine::STANDARD_TAG`] 開頭、最後一行是機器行：
//! ```text
//! 〔標準〕<標準>                        chosen [agent|cli] id:<日>-s<N> [repo:<id>｜group:<組>]
//! 原話：<使用者怎麼說的>
//! 檢查：<怎麼驗：指令或做法>             ← 沒有＝還要人看
//! standard add
//!
//! 〔標準〕停用：<標準>                   ref:<那條的 ref>
//! standard retire
//!
//! 〔標準〕交接自驗：過 2、沒過 1          ref:<交接>
//! 過 <id>：<怎麼驗的>
//! 沒過 <id>：<哪裡沒過>
//! standard check
//! ```
//! 範圍看 token：`repo:`＝只管那個 repo、`group:`＝整組、都沒有＝全部。
//! 「檢查」只是文字，引擎**不執行**它：由 agent 在自己的權限底下跑，免得一行寫進 spine 的字變成到處會跑的指令。
//! 「檢查」裡有反引號包起來的指令時，agent 說過了還要會話紀錄裡真的有跑、沒失敗才記成過（[`crate::ran`]，F-145）。

use std::collections::HashSet;
use std::path::Path;

use chrono::{Local, NaiveDateTime};
use serde::Serialize;

use crate::convo::Sources;
use crate::ran::{self, Ran};
use crate::spine::{self, Event, EventType, STANDARD_TAG};
use crate::{agentapi, registry, Error, RejectCode, Result};

const ID_PREFIX: &str = "s";
const ADD: &str = "standard add";
const RETIRE: &str = "standard retire";
const CHECK: &str = "standard check";
const PASS: &str = "過 ";
const FAIL: &str = "沒過 ";
/// 自驗說明的結尾：會話紀錄裡查得到真的跑過。
const SEEN: &str = "（會話紀錄裡有跑）";
/// 一條標準最多幾個字元：一句話講得完才驗得了。
const TEXT_MAX: usize = 120;
/// 開場最多列幾條（其餘給數字）。
pub const OPENING_MAX: usize = 6;

/// 管哪裡。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "name", rename_all = "snake_case")]
pub enum Reach {
    Repo(String),
    Group(String),
    All,
}

impl Reach {
    pub fn label(&self) -> String {
        match self {
            Reach::Repo(r) => r.clone(),
            Reach::Group(g) => format!("整組 {g}"),
            Reach::All => "全部".into(),
        }
    }
    fn token(&self) -> Option<String> {
        match self {
            Reach::Repo(r) => Some(format!("repo:{r}")),
            Reach::Group(g) => Some(format!("group:{g}")),
            Reach::All => None,
        }
    }
    fn covers(&self, repo: &str, groups: &[String]) -> bool {
        match self {
            Reach::Repo(r) => spine::same_token(r, repo),
            Reach::Group(g) => groups.iter().any(|x| spine::same_token(g, x)),
            Reach::All => true,
        }
    }
}

/// 一條還在用的標準與它的成績。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Standard {
    /// `<日>-s<N>`
    pub id: String,
    #[serde(rename = "ref")]
    pub reference: String,
    pub at: String,
    pub reach: Reach,
    pub text: String,
    pub quote: Option<String>,
    pub check: Option<String>,
    /// 交接時自驗過／沒過幾次
    pub passed: usize,
    pub failed: usize,
    /// 過的裡面，有幾次在會話紀錄裡查得到真的跑過（F-145）
    pub verified: usize,
    /// 管得到的交接裡，有幾次沒回報這條
    pub skipped: usize,
    /// 最近一次沒過的說明
    pub last_fail: Option<String>,
}

/// 要新增的標準。
#[derive(Debug, Clone)]
pub struct NewStandard<'a> {
    pub text: &'a str,
    pub reach: Reach,
    /// 使用者的原話。agent 寫的一定要有：標準是人定的，不是 agent 自己訂的
    pub quote: Option<&'a str>,
    pub check: Option<&'a str>,
}

/// 交接時一條標準的自驗結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    pub id: String,
    pub pass: bool,
    pub how: String,
}

/// 交接後回給 agent 的：記了什麼、還有哪幾條沒回報。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AfterHandoff {
    pub passed: usize,
    pub failed: usize,
    /// 沒回報的（`<id> <標準>`）
    pub unreported: Vec<String>,
    /// 說過了，但會話紀錄裡沒跑過或跑失敗：不算過（`<id> <原因>`）
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unproven: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn bad(msg: impl Into<String>, hint: &str) -> Error {
    Error::rejected(RejectCode::BadRequest, msg, Some(hint.to_string()))
}

fn machine(ev: &Event) -> &str {
    ev.body.lines().last().unwrap_or("").trim()
}

fn value<'a>(ev: &'a Event, key: &str) -> Option<&'a str> {
    ev.body
        .lines()
        .find_map(|l| l.strip_prefix(key))
        .map(str::trim)
        .filter(|v| !v.is_empty())
}

fn reach_of(ev: &Event) -> Reach {
    let tok = |k: &str| ev.kv(k).filter(|v| !v.is_empty()).map(str::to_string);
    match (tok("repo"), tok("group")) {
        (Some(r), _) => Reach::Repo(r),
        (None, Some(g)) => Reach::Group(g),
        (None, None) => Reach::All,
    }
}

/// 自驗紀錄的一行 → (id, 過了沒, 說明)。
fn result_line(line: &str) -> Option<(&str, bool, &str)> {
    let (pass, rest) = match line.strip_prefix(FAIL) {
        Some(r) => (false, r),
        None => (true, line.strip_prefix(PASS)?),
    };
    let (id, how) = rest.split_once('：')?;
    Some((id.trim(), pass, how.trim()))
}

/// `repo`／`group`／`all`（省略＝repo）→ 管哪裡；repo 與組從 `cwd` 推。
pub fn reach_at(spine_dir: &Path, cwd: &Path, kind: Option<&str>) -> Result<Reach> {
    let w = agentapi::where_am_i(spine_dir, Some(cwd))?;
    let need = |what: &str| {
        bad(
            format!("從 {} 推不出{what}", cwd.display()),
            "在登記過的 repo 裡用，或改 reach",
        )
    };
    match kind.map(str::trim).filter(|k| !k.is_empty()) {
        None | Some("repo") => w
            .repo
            .map(|r| Reach::Repo(r.id))
            .ok_or_else(|| need("是哪個 repo")),
        Some("group") => w
            .group
            .or_else(|| w.groups.into_iter().next())
            .map(Reach::Group)
            .ok_or_else(|| need("是哪一組")),
        Some("all") => Ok(Reach::All),
        Some(k) => Err(bad(format!("reach 看不懂：{k}"), "用 repo、group 或 all")),
    }
}

/// 還在用的標準（舊到新），帶成績。
pub fn list(spine_dir: &Path) -> Result<Vec<Standard>> {
    let events = spine::iter_events(spine_dir)?;
    let data = registry::load(spine_dir)?;
    Ok(list_of(&events, &data))
}

fn list_of(events: &[Event], data: &registry::RegistryData) -> Vec<Standard> {
    let records: Vec<&Event> = events
        .iter()
        .filter(|e| spine::is_standard_record(e))
        .collect();
    let retired: Vec<&str> = records
        .iter()
        .filter(|e| machine(e) == RETIRE)
        .filter_map(|e| e.kv("ref"))
        .collect();
    let mut out: Vec<Standard> = records
        .iter()
        .filter(|e| machine(e) == ADD)
        .filter_map(|e| {
            let reference = e.reference();
            Some(Standard {
                id: e.kv("id")?.to_string(),
                at: e.stamp(),
                reach: reach_of(e),
                text: e
                    .body
                    .lines()
                    .next()?
                    .strip_prefix(STANDARD_TAG)?
                    .trim()
                    .into(),
                quote: value(e, "原話：").map(str::to_string),
                check: value(e, "檢查：").map(str::to_string),
                reference,
                passed: 0,
                failed: 0,
                verified: 0,
                skipped: 0,
                last_fail: None,
            })
        })
        .filter(|s| !retired.contains(&s.reference.as_str()))
        .collect();
    if out.is_empty() {
        return out;
    }
    let mut reported: HashSet<(&str, &str)> = HashSet::new();
    for e in records.iter().filter(|e| machine(e) == CHECK) {
        for (id, pass, how) in e.body.lines().filter_map(result_line) {
            reported.insert((id, e.kv("ref").unwrap_or("")));
            if let Some(s) = out.iter_mut().find(|s| s.id == id) {
                if pass {
                    s.passed += 1;
                    s.verified += usize::from(how.ends_with(SEEN));
                } else {
                    s.failed += 1;
                    s.last_fail = Some(how.to_string());
                }
            }
        }
    }
    for e in events.iter().filter(|e| agentapi::is_handoff(e)) {
        let (Some(repo), at, r) = (e.kv("repo"), e.stamp(), e.reference()) else {
            continue;
        };
        let groups = groups_of(data, repo);
        for s in out.iter_mut().filter(|s| at > s.at) {
            if s.reach.covers(repo, &groups) && !reported.contains(&(s.id.as_str(), r.as_str())) {
                s.skipped += 1;
            }
        }
    }
    out
}

fn groups_of(data: &registry::RegistryData, repo: &str) -> Vec<String> {
    data.groups
        .iter()
        .filter(|g| g.members().iter().any(|r| r == repo))
        .map(|g| g.name())
        .collect()
}

/// 管得到這個 repo 的標準：越窄的越前面（repo → 組 → 全部），同級新的在前。
pub fn for_repo(spine_dir: &Path, repo: &str) -> Result<Vec<Standard>> {
    let events = spine::iter_events(spine_dir)?;
    // 大部分 repo 沒有標準：不必讀 registry
    if !events.iter().any(spine::is_standard_record) {
        return Ok(Vec::new());
    }
    let data = registry::load(spine_dir)?;
    let groups = groups_of(&data, repo);
    let mut v: Vec<Standard> = list_of(&events, &data)
        .into_iter()
        .filter(|s| s.reach.covers(repo, &groups))
        .collect();
    v.reverse();
    v.sort_by_key(|s| match s.reach {
        Reach::Repo(_) => 0,
        Reach::Group(_) => 1,
        Reach::All => 2,
    });
    Ok(v)
}

fn write(
    spine_dir: &Path,
    source: &str,
    tokens: Vec<String>,
    body: &str,
    now: NaiveDateTime,
) -> Result<Event> {
    let events = spine::iter_events(spine_dir)?;
    let id = spine::next_event_id(
        spine_dir,
        &events,
        &now.format("%Y-%m-%d").to_string(),
        ID_PREFIX,
    )?;
    let mut toks = vec![format!("id:{id}")];
    toks.extend(tokens);
    spine::append_event(
        spine_dir,
        EventType::Chosen.as_str(),
        source,
        &toks,
        body,
        Some(now),
    )
}

/// 新增一條。同範圍已有一模一樣的文字＝拒絕並指出是哪條。
pub fn add(spine_dir: &Path, n: &NewStandard, source: &str) -> Result<Standard> {
    let text = one_line(n.text);
    if text.is_empty() {
        return Err(bad("標準是空的", "寫一句驗得出過或沒過的話"));
    }
    if text.chars().count() > TEXT_MAX {
        return Err(bad(
            format!("標準超過 {TEXT_MAX} 個字"),
            "一條只講一件事，驗得出過或沒過；要講兩件就拆成兩條",
        ));
    }
    let quote = n.quote.map(one_line).filter(|q| !q.is_empty());
    if quote.is_none() && source == "agent" {
        return Err(bad(
            "少了 quote（使用者的原話）",
            "標準是使用者定的：照抄他說的那句；他沒說過就不要替他訂",
        ));
    }
    let data = registry::load(spine_dir)?;
    match &n.reach {
        Reach::Repo(r) if data.repo(r).is_none() => {
            return Err(Error::rejected(
                RejectCode::NotFound,
                format!("repo 沒登記：{r}"),
                None,
            ))
        }
        Reach::Group(g) if !data.groups.iter().any(|x| x.name() == *g) => {
            return Err(Error::rejected(
                RejectCode::NotFound,
                format!("沒有這個組：{g}"),
                None,
            ))
        }
        _ => {}
    }
    if let Some(s) = list(spine_dir)?
        .into_iter()
        .find(|s| s.text == text && s.reach == n.reach)
    {
        return Err(bad(
            format!("已經有這條了：{}", s.id),
            "要改內容就先停用舊的再加",
        ));
    }
    let mut body = vec![format!("{STANDARD_TAG}{text}")];
    if let Some(q) = quote {
        body.push(format!("原話：{q}"));
    }
    if let Some(c) = n.check.map(one_line).filter(|c| !c.is_empty()) {
        body.push(format!("檢查：{c}"));
    }
    body.push(ADD.into());
    let ev = write(
        spine_dir,
        source,
        n.reach.token().into_iter().collect(),
        &body.join("\n"),
        Local::now().naive_local(),
    )?;
    let id = ev.kv("id").unwrap_or("").to_string();
    list(spine_dir)?
        .into_iter()
        .find(|s| s.id == id)
        .ok_or_else(|| Error::invalid("標準寫入後讀不回來"))
}

/// 停用一條（留痕，不刪）。
pub fn retire(spine_dir: &Path, id: &str) -> Result<Standard> {
    let id = id.trim().trim_start_matches("chosen:");
    let Some(s) = list(spine_dir)?.into_iter().find(|s| s.id == id) else {
        return Err(Error::rejected(
            RejectCode::NotFound,
            format!("沒有這條標準：{id}"),
            Some("ctx standard list 看還在用的".into()),
        ));
    };
    let mut toks: Vec<String> = s.reach.token().into_iter().collect();
    toks.push(format!("ref:{}", s.reference));
    write(
        spine_dir,
        "cli",
        toks,
        &format!("{STANDARD_TAG}停用：{}\n{RETIRE}", s.text),
        Local::now().naive_local(),
    )?;
    Ok(s)
}

/// 交接之後：記下自驗結果，回報哪幾條沒回。管不到任何標準＝None（回傳的 JSON 不多一個鍵）。
/// `checked` 裡認不得的 id 略過（標準可能剛停用）。
pub fn after_handoff(
    spine_dir: &Path,
    repo: &str,
    handoff_ref: &str,
    checked: &[Checked],
    src: &Sources,
) -> Result<Option<AfterHandoff>> {
    let mine = for_repo(spine_dir, repo)?;
    if mine.is_empty() {
        return Ok(None);
    }
    let mut known: Vec<Checked> = checked
        .iter()
        .filter(|c| mine.iter().any(|s| s.id == c.id))
        .cloned()
        .collect();
    let unproven = prove(spine_dir, repo, &mine, &mut known, src)?;
    let passed = known.iter().filter(|c| c.pass).count();
    let failed = known.len() - passed;
    if !known.is_empty() {
        let mut body = vec![format!(
            "{STANDARD_TAG}交接自驗：過 {passed}、沒過 {failed}"
        )];
        body.extend(known.iter().map(|c| {
            let how = one_line(&c.how);
            format!(
                "{}{}：{}",
                if c.pass { PASS } else { FAIL },
                c.id,
                if how.is_empty() {
                    "沒說怎麼驗的"
                } else {
                    &how
                }
            )
        }));
        body.push(CHECK.into());
        write(
            spine_dir,
            "agent",
            vec![format!("repo:{repo}"), format!("ref:{handoff_ref}")],
            &body.join("\n"),
            Local::now().naive_local(),
        )?;
    }
    let unreported: Vec<String> = mine
        .iter()
        .filter(|s| !known.iter().any(|c| c.id == s.id))
        .filter(|s| !unproven.iter().any(|u| u.starts_with(&s.id)))
        .map(|s| format!("{} {}", s.id, s.text))
        .collect();
    let mut hint = Vec::new();
    if !unproven.is_empty() {
        hint.push("unproven 的沒有記成過：把那條指令單獨跑一次，再用 report_standards 補");
    }
    if !unreported.is_empty() {
        hint.push(
            "這幾條使用者定的標準沒回報：跟這次無關就算了；有關就驗過，再用 report_standards 補",
        );
    }
    Ok(Some(AfterHandoff {
        passed,
        failed,
        hint: (!hint.is_empty()).then(|| hint.join("。")),
        unproven,
        unreported,
    }))
}

/// 說「過」、驗法又是指令的，對照會話紀錄：查得到就在說明後面註明；沒跑過或跑失敗的從 `known` 拿掉並回報。
/// 找不到會話紀錄＝照 agent 說的記，不註明。
fn prove(
    spine_dir: &Path,
    repo: &str,
    mine: &[Standard],
    known: &mut Vec<Checked>,
    src: &Sources,
) -> Result<Vec<String>> {
    let cmds: Vec<(String, String)> = known
        .iter()
        .filter(|c| c.pass)
        .filter_map(|c| {
            let s = mine.iter().find(|s| s.id == c.id)?;
            Some((c.id.clone(), ran::command_in(s.check.as_deref()?)?.into()))
        })
        .collect();
    if cmds.is_empty() {
        return Ok(Vec::new());
    }
    let Some(path) = registry::load(spine_dir)?.repo(repo).map(|r| r.path()) else {
        return Ok(Vec::new());
    };
    let texts: Vec<&str> = cmds.iter().map(|(_, c)| c.as_str()).collect();
    let mut out = Vec::new();
    for ((id, cmd), got) in
        cmds.iter()
            .zip(ran::look(src, &path, &texts, std::time::SystemTime::now()))
    {
        let why = match got {
            Ran::Unknown => continue,
            Ran::Ok => {
                if let Some(c) = known.iter_mut().find(|c| c.id == *id) {
                    c.how = format!("{}{SEEN}", one_line(&c.how));
                }
                continue;
            }
            Ran::Failed => format!("最近一次跑 `{cmd}` 是失敗的"),
            Ran::NotSeen => format!("會話紀錄裡沒看到跑過 `{cmd}`"),
        };
        known.retain(|c| c.id != *id);
        out.push(format!("{id} {why}"));
    }
    Ok(out)
}

/// 開場那幾行（沒有標準＝空）。
pub fn opening_lines(spine_dir: &Path, repo: &str) -> Vec<String> {
    let v = for_repo(spine_dir, repo).unwrap_or_default();
    if v.is_empty() {
        return Vec::new();
    }
    let mut out = vec![
        String::new(),
        "## 驗收標準（使用者定的；跟這次有關的，交接前逐條驗，結果放 handoff 的 checked）".into(),
    ];
    for s in v.iter().take(OPENING_MAX) {
        let mut l = format!("- [{}] {}", s.id, s.text);
        if let Some(c) = &s.check {
            l.push_str(&format!("｜驗法：{c}"));
        }
        if let Some(f) = &s.last_fail {
            l.push_str(&format!("｜上次沒過：{}", crate::pystr::clip(f, 40)));
        }
        out.push(l);
    }
    if v.len() > OPENING_MAX {
        out.push(format!(
            "- …另 {} 條（ctx standard list）",
            v.len() - OPENING_MAX
        ));
    }
    out
}

/// 補報或交接時回報：從 `handoff` 的回傳接著記（MCP 與 CLI 共用），標準管得到才在 JSON 多一個 `standards`。
pub fn attach(spine_dir: &Path, handed: &mut serde_json::Value, checked: &[Checked]) {
    let repo = handed["event"]["repo"].as_str().map(str::to_string);
    let (Some(repo), Some(r)) = (repo, handed["ref"].as_str().map(str::to_string)) else {
        return;
    };
    // 交接已經寫好了：這一步出錯不能讓整個呼叫失敗（agent 會重試、交接重複）
    if let Ok(Some(a)) = after_handoff(spine_dir, &repo, &r, checked, &Sources::default_homes()) {
        handed["standards"] = serde_json::to_value(a).unwrap_or_default();
    }
}

/// 交接之後補報（`handoff` 回說有標準沒回報時用）。
pub fn report(spine_dir: &Path, handoff_ref: &str, checked: &[Checked]) -> Result<AfterHandoff> {
    let r = handoff_ref.trim();
    let events = spine::iter_events(spine_dir)?;
    let repo = events
        .iter()
        .rev()
        .find(|e| agentapi::is_handoff(e) && e.reference() == r)
        .and_then(|e| e.kv("repo"))
        .ok_or_else(|| {
            Error::rejected(
                RejectCode::NotFound,
                format!("找不到這筆交接：{r}"),
                Some("用 handoff 回傳的 ref".into()),
            )
        })?;
    let done = after_handoff(spine_dir, repo, r, checked, &Sources::default_homes())?;
    Ok(done.unwrap_or(AfterHandoff {
        passed: 0,
        failed: 0,
        unreported: Vec::new(),
        unproven: Vec::new(),
        hint: None,
    }))
}
