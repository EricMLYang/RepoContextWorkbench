//! F-138 公開前把關：名單從 registry 來，分「還沒推的」與「已經有的」。

use std::fs;

use ctx_core::leak;
use ctx_core::testkit::{git, spine};

#[test]
fn finds_other_repo_names_in_unpushed_commits_and_files() {
    let (_t, d) = spine();
    let tmp = tempfile::tempdir().unwrap();
    let dir = |n: &str| {
        let p = tmp.path().join(n);
        fs::create_dir_all(&p).unwrap();
        p
    };
    let (open, secret, reference) = (dir("open"), dir("secret"), dir("reference"));
    fs::write(
        d.join("registry.yaml"),
        format!(
            "groups:\n  - name: 客戶組\n    repos: [secretproj]\nrepos:\n  - id: openproj\n    path: {}\n  - id: secretproj\n    path: {}\n  - id: refproj\n    path: {}\n    class: reference\n",
            open.display(),
            secret.display(),
            reference.display()
        ),
    )
    .unwrap();
    let commit = |name: &str, text: &str, msg: &str| {
        fs::write(open.join(name), text).unwrap();
        git(&open, &["add", "-A"], &[]);
        git(&open, &["commit", "-q", "-m", msg], &[]);
    };
    git(&open, &["init", "-q", "-b", "main"], &[]);
    commit("a.md", "openproj refproj\n舊的 secretproj\n", "first");
    let bare = dir("bare");
    git(&bare, &["init", "-q", "--bare"], &[]);
    git(
        &open,
        &["remote", "add", "origin", bare.to_str().unwrap()],
        &[],
    );
    git(&open, &["push", "-q", "-u", "origin", "main"], &[]);

    // 已經推出去的只算「檔案裡已經有的」
    let r = leak::scan(&d, &open).unwrap();
    assert!(r.pending.is_empty(), "{r:?}");
    assert_eq!(r.files.len(), 1, "{r:?}");
    assert_eq!(r.files[0].word, "secretproj");
    assert_eq!(r.files[0].places, ["a.md:2"]);

    // 還沒推的：新增的行、commit 訊息都看；後來刪掉的也算（歷史推得出去）
    commit("b.md", "++ 客戶組 的事\n", "跟 secretproj 有關");
    commit("b.md", "清掉了\n", "clean");
    let r = leak::scan(&d, &open).unwrap();
    let words: Vec<&str> = r.pending.iter().map(|h| h.word.as_str()).collect();
    assert_eq!(r.commits, 2);
    assert!(
        words.contains(&"客戶組") && words.contains(&"secretproj"),
        "{r:?}"
    );
    assert!(leak::render(&r).starts_with('✗'));

    // 排除與加字
    fs::write(d.join(leak::WORDS_FILE), "!客戶組\n!secretproj\n清掉了\n").unwrap();
    let r = leak::scan(&d, &open).unwrap();
    assert_eq!(r.pending.len(), 1);
    assert_eq!(r.pending[0].word, "清掉了");

    // 掃不了＝錯誤，不是「沒有命中」
    assert!(leak::scan(&d, &secret).is_err());
}
