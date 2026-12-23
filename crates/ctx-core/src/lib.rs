//! repo-context 引擎（Rust 版）。
//!
//! 從 Python `repo_context` 逐模組搬來；資料格式（spine 事件 md、registry.yaml、config.yaml、
//! `.state/` 底下的 JSON）與 MCP 介面是合約，不隨語言改。搬遷規約見 `docs/RUST_PORTING.md`。

pub mod agentapi;
pub mod agentcmds;
pub mod agentmark;
pub mod agents;
pub mod agentsetup;
pub mod ask;
pub mod assist;
pub mod auto_continue;
pub mod backfill;
pub mod brief;
pub mod build;
pub mod collect;
pub mod collide;
pub mod config;
pub mod context;
pub mod convo;
pub mod crossref;
pub mod decide;
pub mod decision_log;
pub mod digest;
pub mod error;
pub mod exe;
pub mod filetree;
pub mod fsutil;
pub mod github;
pub mod gitlog;
pub mod hc;
pub mod health;
pub mod history;
pub mod home;
pub mod hooks;
pub mod init;
pub mod knowledge;
pub mod leak;
pub mod locking;
pub mod machine;
pub mod notes;
pub mod notify;
pub mod ops;
pub mod pack;
pub mod policy;
pub mod profile;
pub mod program_status;
pub mod prompts;
pub mod pyjson;
pub mod pystr;
pub mod ran;
pub mod redact;
pub mod registry;
pub mod registry_log;
pub mod relay;
pub mod relsuggest;
pub mod remote_watch;
pub mod repeats;
pub mod repocard;
pub mod route;
pub mod ruminate;
pub mod screen;
pub mod session;
pub mod session_status;
pub mod shared_skills;
pub mod spawn;
pub mod spine;
pub mod standards;
pub mod status;
pub mod steward;
pub mod summary;
pub mod term;
pub mod timeline;
pub mod timer;
/// Claude Code 逐字稿的頭尾（2026-11-18 收進 [`convo::claude`]；舊路徑留著給既有呼叫端）。
pub use convo::claude as transcript;
pub mod upstream;
pub mod usage;
pub mod workbench;
pub mod worktrees;
pub mod yamlout;

#[cfg(feature = "testkit")]
pub mod testkit;

pub use error::{Error, RejectCode, Result};
