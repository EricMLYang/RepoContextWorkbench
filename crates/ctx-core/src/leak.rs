//! 公開前把關（F-138，2026-12-23，Rust 才有）：這個 repo 裡有沒有提到你**別的** repo、組名或家目錄路徑。
//!
//! 為什麼由這個工具做：一般的 secret 掃描認得金鑰，認不得「這是你公司專案的名字」；registry 剛好有那份名單。
//! 名單從 registry 現算，不寫進被掃的 repo——寫進去本身就是外洩。
//!
//! - 名單：其他登記的 repo id（參考 repo 除外，那是別人的公開專案）、組名、家目錄路徑
//! - spine 的 `private_words.txt` 可以加字；一行 `!字` ＝這個字不算（例如剛好是常用字的組名）
//! - 分兩份：**還沒推的 commit 新增的**（現在擋還來得及）與檔案裡已經有的
//! - 只讀、不連網、不執行任何檔案內容；推不推由人決定

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

use serde::Serialize;

use crate::{registry, Error, Result};

/// 加字／排除字的檔名（放 spine，spine 是私有的）。
pub const WORDS_FILE: &str = "private_words.txt";
/// 每個字最多列幾個出處。
const MAX_PLACES: usize = 5;

/// 一個字的命中。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Hit {
    pub word: String,
    pub count: usize,
    /// `檔案:行` 或 `commit <短碼> <檔案｜訊息>`
    pub places: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Report {
    /// 名單有幾個字
    pub words: usize,
    /// 有沒有上游分支；沒有＝還沒推過，`pending` 看全部 commit
    pub upstream: Option<String>,
    /// 還沒推的 commit 數
    pub commits: usize,
    /// 還沒推的 commit 新增的行與訊息裡的
    pub pending: Vec<Hit>,
    /// 目前追蹤的檔案裡已經有的
    pub files: Vec<Hit>,
}

/// 要找的字：registry 推出來的＋`private_words.txt`。`own`＝被掃的 repo 自己。
pub fn words(spine_dir: &Path, own: &Path) -> Result<Vec<String>> {
    let data = registry::load(spine_dir)?;
    let own = own.canonicalize().unwrap_or_else(|_| own.to_path_buf());
    let mut out: BTreeSet<String> = BTreeSet::new();
    let mut mine = BTreeSet::new();
    for r in &data.repos {
        if r.path().canonicalize().is_ok_and(|p| p == own) {
            mine.insert(r.id());
        } else if !r.is_reference() {
            out.insert(r.id());
        }
    }
    out.extend(data.groups.iter().map(|g| g.name()));
    if let Some(home) = std::env::var_os("HOME") {
        out.insert(home.to_string_lossy().into_owned());
    }
    match std::fs::read_to_string(spine_dir.join(WORDS_FILE)) {
        Ok(text) => {
            for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
                match line.strip_prefix('!') {
                    Some(w) => drop(mine.insert(w.trim().to_string())),
                    None => drop(out.insert(line.to_string())),
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    // 一個字元的字到處都是，不找
    out.retain(|w| !mine.contains(w) && w.chars().count() > 1);
    Ok(out.into_iter().collect())
}

/// 前後不是英數字與底線才算（`foo` 不會中 `foobar`；中文字前後照算）。
fn count_in(line: &str, word: &str) -> usize {
    let part = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let (head, tail) = (
        word.chars().next().is_some_and(part),
        word.chars().last().is_some_and(part),
    );
    line.match_indices(word)
        .filter(|(i, w)| {
            let before = line[..*i].chars().next_back().is_some_and(part);
            let after = line[i + w.len()..].chars().next().is_some_and(part);
            !(head && before || tail && after)
        })
        .count()
}

#[derive(Default)]
struct Tally(BTreeMap<String, (usize, Vec<String>)>);

impl Tally {
    fn line(&mut self, words: &[String], line: &str, place: impl Fn() -> String) {
        for w in words {
            let n = count_in(line, w);
            if n == 0 {
                continue;
            }
            let (count, places) = self.0.entry(w.clone()).or_default();
            *count += n;
            let p = place();
            if places.len() < MAX_PLACES && !places.contains(&p) {
                places.push(p);
            }
        }
    }
    fn hits(self) -> Vec<Hit> {
        let mut v: Vec<Hit> = self
            .0
            .into_iter()
            .map(|(word, (count, places))| Hit {
                word,
                count,
                places,
            })
            .collect();
        v.sort_by_key(|h| std::cmp::Reverse(h.count));
        v
    }
}

fn git(repo: &Path, args: &[&str]) -> Result<std::process::Output> {
    Ok(Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["-c", "core.quotepath=off"])
        .args(args)
        .output()?)
}

/// 掃一個 repo。`git` 失敗就回錯誤——掃不了不能當成「沒有命中」。
pub fn scan(spine_dir: &Path, repo: &Path) -> Result<Report> {
    let must = |args: &[&str]| -> Result<String> {
        let o = git(repo, args)?;
        if !o.status.success() {
            return Err(Error::invalid(format!(
                "git {} 失敗：{}",
                args[0],
                String::from_utf8_lossy(&o.stderr).trim()
            )));
        }
        Ok(String::from_utf8_lossy(&o.stdout).into_owned())
    };
    let root = must(&["rev-parse", "--show-toplevel"])?;
    let words = words(spine_dir, Path::new(root.trim()))?;
    let up = git(repo, &["rev-parse", "--abbrev-ref", "@{upstream}"])?;
    let upstream = up
        .status
        .success()
        .then(|| String::from_utf8_lossy(&up.stdout).trim().to_string());
    let range = match &upstream {
        Some(u) => format!("{u}..HEAD"),
        None => "HEAD".into(),
    };

    let log = must(&[
        "log",
        &range,
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        "-m",
        "--first-parent",
        "-U0",
        "-p",
        "--format=%x00%h%n%B%x01",
    ])?;
    let mut pending = Tally::default();
    let mut commits = 0;
    for chunk in log.split('\0').skip(1) {
        commits += 1;
        let (msg, diff) = chunk.split_once('\u{1}').unwrap_or((chunk, ""));
        let (id, msg) = msg.split_once('\n').unwrap_or((msg, ""));
        for l in msg.lines() {
            pending.line(&words, l, || format!("commit {id} 訊息"));
        }
        let mut file = "";
        // `+++ ` 只有在檔頭才是檔名；內容行也可能以 `++ ` 開頭
        let mut header = false;
        for l in diff.lines() {
            if l.starts_with("diff --git ") {
                header = true;
            } else if l.starts_with("@@") {
                header = false;
            } else if header {
                if let Some(f) = l.strip_prefix("+++ b/") {
                    file = f;
                    pending.line(&words, f, || format!("commit {id} 檔名 {f}"));
                }
            } else if let Some(added) = l.strip_prefix('+') {
                pending.line(&words, added, || format!("commit {id} {file}"));
            }
        }
    }

    let mut files = Tally::default();
    for f in must(&["ls-files", "-z"])?
        .split('\0')
        .filter(|f| !f.is_empty())
    {
        files.line(&words, f, || format!("檔名 {f}"));
    }
    if !words.is_empty() {
        let mut args = vec!["grep", "-I", "-n", "-z", "-F", "--no-color"];
        for w in &words {
            args.extend(["-e", w]);
        }
        let o = git(Path::new(root.trim()), &args)?;
        // git grep：沒命中是 1，其他非 0 才是失敗
        if !matches!(o.status.code(), Some(0 | 1)) {
            return Err(Error::invalid(format!(
                "git grep 失敗：{}",
                String::from_utf8_lossy(&o.stderr).trim()
            )));
        }
        for l in String::from_utf8_lossy(&o.stdout).lines() {
            let mut it = l.splitn(3, '\0');
            if let (Some(f), Some(n), Some(text)) = (it.next(), it.next(), it.next()) {
                files.line(&words, text, || format!("{f}:{n}"));
            }
        }
    }
    Ok(Report {
        words: words.len(),
        upstream,
        commits,
        pending: pending.hits(),
        files: files.hits(),
    })
}

/// 人看的。
pub fn render(r: &Report) -> String {
    let list = |hits: &[Hit]| {
        hits.iter()
            .map(|h| format!("  {}　{} 處：{}", h.word, h.count, h.places.join("、")))
            .collect::<Vec<_>>()
    };
    let what = match &r.upstream {
        Some(u) => format!("還沒推到 {u} 的 {} 個 commit", r.commits),
        None => format!("全部 {} 個 commit（沒有上游分支）", r.commits),
    };
    let mut out = Vec::new();
    if r.pending.is_empty() {
        out.push(format!("✓ {what}：沒有私有名稱（比對 {} 個字）", r.words));
    } else {
        out.push(format!("✗ {what}裡有私有名稱，推之前先處理："));
        out.extend(list(&r.pending));
    }
    if !r.files.is_empty() {
        out.push("目前的檔案裡已經有的：".into());
        out.extend(list(&r.files));
    }
    if !r.pending.is_empty() || !r.files.is_empty() {
        out.push(format!(
            "不算私有的字：在 spine 的 {WORDS_FILE} 加一行「!字」；要多擋的字直接寫一行。"
        ));
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::count_in;

    #[test]
    fn whole_words_only() {
        assert_eq!(count_in("see acme-app and acme", "acme"), 2);
        assert_eq!(count_in("acmes macme acme_x", "acme"), 0);
        assert_eq!(count_in("在水利組裡", "水利"), 1);
        assert_eq!(count_in("p=/Users/me/x", "/Users/me"), 1);
        assert_eq!(count_in("/Users/meg", "/Users/me"), 0);
    }
}
