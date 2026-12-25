# Python → Rust 搬遷規約

> 2026-10-06 起在 `rust-desktop` 分支把 `repo_context`（Python）整份搬成 Rust＋Tauri＋React。
> 方向見 `AGENTS.md`。Python 版在搬完、對拍通過前**不刪**——它是規格，也是使用者正在用的 `ctx`。

## 版面

```
Cargo.toml                 workspace
crates/ctx-core/           引擎 lib（對應 repo_context/*.py，不依賴 Tauri、不依賴 CLI 框架）
crates/ctx-cli/            bin `ctx`：CLI（clap）＋MCP server（stdio）＋hooks 入口
desktop/                   Tauri v2 殼（src-tauri，依賴 ctx-core）＋React（Vite＋TS）前端
```

模組一對一：`repo_context/spine.py` → `crates/ctx-core/src/spine.rs`（例外：`agentapi.py` → `src/agentapi/mod.rs`，
Rust 才有的功能放在 `agentapi/` 底下的子模組——review、decision_search、fresh_try、task_brief、retro、hints、agdr），`registry/` → `src/registry/`，
`webui/state.py`、`webui/actions.py` → `src/workbench/{state,actions}.rs`（給桌面 App 用，與 HTTP 無關）。

## 合約（不准改）

- spine 事件檔 `spine/events/YYYY-MM-DD.md` 的標頭文法、dead-letter 檔、`.engine.lock` 鎖檔協定（O_CREAT|O_EXCL＋stale 回收）。
- `registry.yaml`、`config.yaml` 的鍵與語意；寫回時**保留不認得的鍵**（Python 版寫什麼、Rust 版要讀得回，反之亦然）。
- `.state/` 底下各 JSON／txt 的路徑與欄位。
- 環境變數：`REPOENGINE_SPINE`、`REPOCTX_NO_BACKGROUND`、`XDG_CONFIG_HOME`；使用者設定檔 `~/.config/repo-context/config.json`。
- CLI 子命令、旗標、`--json` 輸出的欄位、exit code（0 成功／1 有紅字／2 用法錯或被拒／3 找不到 spine）。
- MCP 工具名、inputSchema、回傳 JSON 欄位、錯誤形狀 `{ok:false,error,message,hint}`。
- 給人看的中文訊息：測試有斷言的要逐字一致；其餘盡量照抄。

兩邊同時讀寫同一個 spine 是常態（搬遷期間全域 `ctx` 仍是 Python），所以「格式相容」比「Rust 寫法漂亮」優先。

## Rust 寫法

- 錯誤一律 `ctx_core::Result<T>`（`src/error.rs`）。Python 的 `ValueError` → `Error::Invalid`，
  `spine.ValidationError` → `Error::Validation`，`AgentUnsure` 之類外部失敗 → `Error::External`。
- 只有程式自己保證的不變式才 `unwrap`／`expect`；讀檔、解析、外部指令都要傳錯誤。
- 型別表達狀態（例：事件型別用 enum、tier 用 enum），但**資料檔的序列化字串與 Python 相同**。
- 可擴充的設定／registry 欄位用 typed struct＋`#[serde(flatten)] extra` 保留未知鍵；
  真的是自由形狀的才用 `serde_yaml::Value`／`serde_json::Value`。
- 時間：`chrono::Local`；凡是 Python 收 `when=`／`today=` 參數的函式，Rust 也收 `Option<NaiveDateTime>` 之類，方便測試。
- 外部指令（git／gh／claude）用 `std::process::Command`，參數與 Python 相同；不引入 git2。
- 依賴從嚴：要加 crate 先看 workspace `Cargo.toml` 有沒有；新增要有理由（寫在 commit message）。
- 介面由型別生成（N-52，2026-11-18）：MCP 工具的參數是 `#[derive(Deserialize, JsonSchema)]` 的 struct，`inputSchema`
  由新依賴 `schemars`（1.x，只開 `derive`＋`std`；workspace 早已因 Tauri 間接用到同一版）生成，再由 `ctx-cli/src/mcp/params.rs`
  整理成原本的形狀——tools/list 與改之前逐位元組相同。參數的寬鬆解析（非字串照 `str()` 轉、真值、數字字串）照舊，
  錯誤訊息（`handoff() missing 1 required positional argument: 'done'`、管理層的 `'dir'`）照舊。成本：`ctx` release
  執行檔 10.89 MB → 11.36 MB（+0.47 MB），乾淨 release 重編 `ctx-cli` 約 36 s → 36–38 s（CPU 177 s → 180–185 s，差異在雜訊邊緣）。
  介面快照與相容規則見 `DEVELOPMENT.md` §6「介面只增不改」。
- 每個 pub 函式第一行 doc comment 寫它對應哪個 Python 函式，例：`/// 對應 spine.append_event`。
- 保留 Python 檔頭 docstring 的「為什麼」（精簡成模組 `//!` 註解），不要只留「做什麼」。

## 測試

- 每個 `tests/test_<x>.py` 搬成 `crates/ctx-core/tests/<x>.rs`（CLI e2e 搬到 `crates/ctx-cli/tests/`），
  測試名稱照 Python 函式名，一個 Python 測試對一個 Rust 測試；搬不了的寫明原因（`// 未搬：…`）。
- 共用 fixture 在 `ctx_core::testkit`（feature `testkit`）：temp spine、假 git repo（照 `tests/conftest.py`）。
- 測試裡設 `REPOCTX_NO_BACKGROUND=1`，不碰使用者真的 `~/.config`（測試用 temp `XDG_CONFIG_HOME`）。
- 完成條件：`cargo test --workspace`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo fmt --all --check` 全過。
- CLI e2e（`crates/ctx-cli/tests/`）用 `env!("CARGO_BIN_EXE_ctx")` 跑真 binary；temp `XDG_CONFIG_HOME`、
  `REPOCTX_NO_BACKGROUND=1` 只設在子進程上，不改測試進程的全域環境。MCP 的單元測試在行程內呼叫
  `ctx_cli::mcp::handle_message`（ctx-cli 同時是 lib＋bin）。

## 對拍

`scripts/parity.sh`（bash 包一層，比較邏輯在 `scripts/parity.py`）：用 Python CLI 建一份 fixture
（init、3 個假 git repo、兩組、關係、export、決策／todo／handoff／碰撞、回填候選、一場 Claude Code 會話），
複製兩份，各跑 Python `python3 -m repo_context` 與 `target/debug/ctx` 的同一組指令，比較：

- exit code；
- stdout：`--json` 解析後比（浮點數容許小誤差——天數是現算的），人話逐字比；路徑換成 `<R>`、時間戳記
  （`YYYY-MM-DD HH:MM`、`HH:MM`、打包／dead-letter 檔名裡的時間）換成佔位符；
- 每個指令跑完後整個 spine 目錄（`.git` 除外）：事件檔、dead-letter、`registry.yaml`（解析成 YAML 物件比）、
  `.state/` 底下的 JSON（解析後比）、其他檔逐字比；
- MCP：同一串 JSON-RPC（initialize、notifications、tools/list、ping、未知 method／tool、工作層與管理層的
  tools/call，含錯誤）餵兩邊 stdin，逐則比回應（tool 回的 text 是 JSON 就解析後比）。

涵蓋所有不打外部網路／不呼叫真 claude 的子命令（provider 一律 mock；`upstream` 只測沒有 upstream 欄位的情形；
`ask`／`collide`／`digest` 走 mock）。沒涵蓋：`session`（不帶 `--print` 會開終端機）、`app`、`timer`（常駐）、
`backfill run`（呼叫 claude）、`ui`（已停用，Rust 測試另驗）。跨午夜跑可能因日期不同而失敗，重跑即可。

允許差異（表上列出、比較前只拿掉那一欄或那一檔，不是整個指令跳過）見下節。
2026-10-06 第一次跑：153 項（CLI 151＋MCP 工作層／管理層各一串）全過；用到的允許差異只有
`.agent_logs/`（provider 除錯 log）與 `.mcp.json`（MCP 指令改指 Rust ctx）。全過時自動刪 fixture，
要留著看設 `PARITY_KEEP=1`。
全部指令對拍通過才合併回 main、才把 hooks／MCP 改指向 Rust 版。

## 刻意差異（Rust 版與 Python 版行為不同之處）

引擎（ctx-core，各 agent 搬遷時回報）：

- **collect dirty_days 修正**：Python 版算 dirty 檔放了幾天時只看前幾個檔，會漏掉較舊的檔；Rust 看全部
  dirty 檔。對拍時 `collect --json` 的 `dirty_days` 列為允許差異（人話表格的「dirty N 天」也正規化後比）。
- **MockProvider 呼叫計數改成實例層**：Python 是類別屬性（整個行程共用，`REPOENGINE_MOCK_FAIL` 的計數跨呼叫累積）；
  Rust 每個 provider 實例自己算。`.agent_logs/` 底下的 provider 原始紀錄（除錯 log）不對拍。
- **agentsetup／session 掛的 MCP 與 hooks 指令改指 Rust ctx**：`ctx setup --claude` 註冊
  `claude mcp add … -- <ctx> mcp`、hooks 是 `<ctx> hook session-start|session-end`；`ctx session` 寫的
  `.mcp.json` 是 `<ctx> mcp`。已經有 `repo_context` 的 `.mcp.json` 不動（使用者可能還在用 Python 版）。
  `is_our_hook` 兩種都認，重跑 setup 不會重複掛。
- **collide.spawn_detached 尊重 `REPOCTX_NO_BACKGROUND`**：Python 版只有反芻的背景進程看這個變數；
  Rust 版碰撞判定的 detached 進程也不開（測試／對拍不會留下非同步寫入）。
- **timer.run_loop 睡到下一個排程點**（最多 300 秒重看一次 config），不是固定每 30 秒 tick，閒置不吃 CPU；
  可由 channel 停止。
- **term kill 先送 SIGHUP＋SIGTERM**（給 shell／agent 收尾的機會），逾時才 SIGKILL。
- **`.state` JSON 讀改寫持鎖**（2026-10-10，ideation N-05）：`locking::update_json_locked`（持 `.engine.lock`、
  暫存檔改名）。用在 `reopen_snooze.json`、`relation_suggest_dismissed.json`、`review.json`——舊寫法 20 條執行緒
  同時延後只留下 1 筆。
- **SessionEnd hook 補一次 spine 批次 commit**（2026-10-09，ideation N-01）：timer 住在桌面 App 裡，App 沒開時
  21:00 的排程 commit 不會跑。`spine::autocommit`：spine 已有 git 歷史、有變更、上次 commit 超過
  `thresholds.spine_autocommit_hours`（預設 6；0＝關）才 commit；分支有 upstream 就背景 `git push`。
  一個 commit 都沒有的 spine 不動（不替使用者開始 git 歷史）。`batch_commit` 改成持 `.engine.lock` 才 add＋commit。
- **陳舊會話 marker**（N-16）：開場時把開了超過 7 天、沒收到 SessionEnd 的 marker 當成已結束——照 SessionEnd 的規則
  判斷（有事發生又沒交接才記一筆，理由寫「超過 7 天沒有收到結束訊號」），然後清掉。門檻保守，會話可能一開好幾天。
- **hook 沒有 session_id 不記 marker**（N-14）：Python 寫成 `hook_sessions/unknown.json`；Rust 照樣輸出注入內容，
  但不記會話（手動試跑、量測不會留下假會話，之後也不會被記成「未交接」）。
- **知識索引快取**（N-02）：列檔與逐檔解析分給多條執行緒；程式碼搜尋（`git grep`）各 repo 同時跑。
  真資料 `ctx search` 2.1–3.0s → 約 0.55s，結果與舊版相同。（原本的「JSON 只解析用到的檔、沒新算就不重寫、
  常駐行程記住快取」已被下一條 N-51 取代。）
- **知識索引改存 SQLite `.state/knowledge.db`**（N-51，2026-11-18；Rust 才有）：Rust 不再讀寫
  `.state/knowledge_index.json`（Python 的格式；第一次建好 db 後刪掉），這是 `.state/` 合約裡唯一換掉的檔。
  SQLite 只當倒排索引的儲存：`docs`（repo、絕對路徑、rel、mtime、secret、len、hlen、該檔的 (詞 id, tf) 清單）、
  `terms`、`body`／`head` posting（主鍵 (term, doc)），`PRAGMA user_version`＝`knowledge::DB_SCHEMA_VERSION`，不符整個重建。
  斷詞、BM25、htf 加權、boosts、片段全照舊（不用 FTS5 的 bm25()），`search` 的輸出跟在記憶體裡從頭建逐位元組相同
  （`tests/knowledge_store.rs` 拿 `search(.., None, ..)` 當對照組證明）。依 mtime 增量：只重讀新增／變動的檔，
  刪掉的檔與 registry 已移除的 repo 的列一併清掉；沒變動不寫。多行程：WAL、busy timeout 3 秒、寫入交易裡逐列重查，
  拿不到寫入鎖就不寫（這次查詢用記憶體裡剛算的）；壞掉刪掉重建，再不行退回記憶體從頭建，搜尋不失敗（細節在
  `knowledge/store.rs` 檔頭）。查詢只撈查詢詞的 posting，真資料（8 千份 md）索引本身約 25ms，剩下是 `git ls-files` 與
  程式碼搜尋。代價：庫比 JSON 大（真資料 97 MB → 172 MB）、冷建 2–3s → 5s、要整份 doc 的反芻／相關 repo 建議約慢 0.6s。
  新依賴 `rusqlite`（`bundled`，自帶 SQLite 原始碼；`ctx` release 執行檔 8.9 MB → 10.7 MB）。
  對拍時兩個檔列為允許差異（Python 寫 JSON、Rust 寫 db；search 的結果照比）。
- **程式碼搜尋不把圖片交給 git grep**（N-51 後續，2026-11-18；Rust 才有）：pathspec 多排除 `*.png／jpg／jpeg／gif／webp／ico`
  （不分大小寫）。`-I` 本來就不比對二進位檔，但 git 要先讀進來才知道——card_notes 1 萬多張圖讓它的 git grep 從 10 ms 變 180 ms。
  正常的圖檔頭一定有 NUL，結果不變；只有副檔名是圖、內容是純文字的檔以前搜得到、現在搜不到（登記的 repo 裡沒有這種檔）。
  真資料暖查詢約 500 → 290 ms。對拍劇本沒有圖檔，照過。
- **repo 名片排名的 why 順序固定**（2026-11-18）：`profile::rank` 原本把查詢詞放 `HashSet` 走訪，同一個查詢連跑兩次
  `repo_profiles[].why` 的順序（與分數的累加順序）可能不同；改成照查詢詞第一次出現的順序。名片是 Rust 才有的，對拍本來就拿掉。
- **反芻推送降噪**（N-03）：共同詞不收純數字／日期；中文 bigram 要「像一個詞」——含它的文件數 ÷ 含其中較少見
  那個字的文件數 ≥ 0.08（`CharStats::word_like`），擋掉「者決」「用後」這類跨詞邊界切出來的假詞；
  同一組同一份料還有沒處理的或被打掉過的推薦，檔案改了也不重推。
  2026-10-10 第二步：共同詞不收「幾乎每個 repo 都有」的一般用語（repo 數 ≥6 時，出現在超過三分之二的 repo；
  `CharStats::generic`——真資料「尚未」「交付」「等待」在 15 個 repo 裡出現在 14–15 個）；寫入前持鎖重看一次狀態、
  背景反芻先佔 `.state/ruminate.running`（並行開場曾寫出兩份一模一樣的推薦）；`fresh` 同一份料只列最新一筆。
  2026-10-10 第三步（N-20）：推薦多 `rules`（規則版本，目前 3；一般用語門檻收緊到「超過一半的 repo」，
  repo 分布只用 repo 裡的檔算）。開場（`context_for.fresh`）只推目前規則、`PUSH_DAYS`（7）天內找到的
  （`ruminate::push_links`）；舊規則的推薦視為被取代——不推、不擋新規則重推、資料保留（`ctx fresh --all` 看得到）。
  對拍時比對前拿掉推薦的 `rules` 鍵，記為允許差異。
- **repo 類別**（2026-10-18，`docs/REPO_CLASSES.md`）：registry 多一個 `class` 欄（新欄位，Python 讀得回、不懂意思）；
  CLI `ctx registry class`、App `repo_class`、op `registry_class`。`context_for` 多 `repo_class`（未分類不給；對拍時拿掉）、
  名冊／名片多 `class`；開場注入在目標下一行印所在 repo 的類別規則（未分類不印）。參考類（或沒寫 class 的
  `type: external`）採集時當 external、不進程式碼搜尋；`type: mine` 但類別是參考時，採集的 note 寫「參考 repo：不採集 git 狀態」。
- **程式碼搜尋**（N-43，2026-10-18）：`crossref::code_search` 的 git grep 每個 repo 只給 `--threads=2`（23 個 repo 同時跑時
  預設執行緒互搶，sys 17 秒、牆上 1.7 秒 → 0.9 秒）；英文詞要出現在詞首（前一字元不是英文字母）才算命中，
  擋掉 `Rust` 中 `TRUST_PROBE`／`TrustBoundary`。Python 版是純子字串。
- **開場注入預算**（N-28，2026-10-18）：`hooks::render_start` 超過 `START_BUDGET`（3,000 字元）就一層層收——
  先把同組成員的介紹截到 40 字，再把新料從 3 筆減到 1 筆，最後新料只留一行「另有 N 筆，`ctx fresh` 看」、介紹截到 24 字。
  未結、提醒、工作約定不砍。Python 版不收斂；對拍夾具的注入在預算內，輸出不變。

- **事件文字寫入前遮蔽秘密**（2026-10-16，ideation N-39；Python 沒有）：`spine::write_event`（與 dead-letter）在落地前
  跑 `redact::redact_secrets`——私鑰區塊、`sk-ant-`／`sk-`／`ghp_`／`github_pat_`／`xox?-` 類 token、AWS `AKIA…`、
  `Authorization: Bearer …`、`*api_key=`／`*_token=`／`secret`／`password`／`cookie` 後面 6 字元以上的 ASCII 值，換成
  `[REDACTED…]`。標頭不動；只影響含秘密的內文（對拍 fixture 沒有，不需要允許差異）。

- **「沒交接就結束」記下怎麼接回**（2026-10-16，ideation F-77；Python 沒有）：SessionEnd hook 寫的 suggestion 內文最後多一行
  `接續：claude --resume <id>（目錄 <cwd>）`（id 要是英數與 `-`、8–64 字；對拍用的 `abc` 不合格所以不寫，不需要允許差異）。
  收件匣卡片據此多「接續補交接」（`session_resume`：App 在原目錄開 `claude --resume <id> "<請補交接>"`）。

- **未結事項體檢 `ctx todo review`**（2026-10-10，ideation F-21；Python 沒有）：每項看 opened 之後範圍內的 commit 與
  判斷／交接的「完成：」行，算證據蓋住事項文字的比例（中文用連續命中的片段，不數零散 bigram）；≥45%＝可能已處理，
  逾期或開了 14 天以上、期間沒人提到 `#N` 也沒相關動靜＝擱置。提到 `#N` 的只算「有人提到」不算證據，開出這項的交接
  （同一分鐘）也不算。只提議不自動關。SessionStart 注入在「未結」段尾多一行「體檢：…」（有可清的才出現）。
  例外（2026-10-18）：**做事的 commit**（標題 `feat`／`fix`／`perf`／`refactor` 開頭）點名 `#N`＝可能已處理，證據直接列那個
  commit（`cover` 1.0）；`docs`／`chore` 提到仍只算有人提到。起因：#72 的修正 commit 寫了「（#72）」卻一直被當成進行中。
- **判斷取代＋何時重看**（2026-10-10，ideation F-07；Python 沒有）：`log_decision` 可帶 `supersedes`（`decision:<id>`，要存在）
  與 `reopen_when`。寫進 body 的結構化行 `取代：decision:<id>`、`何時重看：<條件>`，被取代的同時寫成 `ref:` token——
  標頭文法不變，Python 讀得回（只是不懂它的意思）。被取代的判斷不再出現在 `context_for` 的最近事件、反芻的手上工作
  與推給別組的判斷候選；帶重看條件的有效判斷列在 `context_for.reopen`（只在有的時候出現；2026-11-10 R10 起不再列，見下方瘦身），開場注入「該重看」（條件裡
  的日期已到）／「有條件的判斷」各一行。MCP `log_decision` 多兩個選填參數（對拍時拿掉後比，記為允許差異）。
  App（F-46）：重看條件日期已到的有效判斷在收件匣成卡 `reopen`（「該重看的判斷」一段），出口＝開會話重看（任務帶好
  supersedes 的做法）／延 14 天（`reopen_defer`，記在 `.state/reopen_snooze.json`；agent 開場的「該重看」也一起延後）。
- **桌面 App 收件匣帶體檢結果**（2026-10-10，ideation F-46）：`review_todos` 每次算完併進 `.state/review.json`；
  `build_scan`（本來就跑 git 的重層）順便逐組更新；`build_state` 只讀這個檔（仍是純檔案讀），把「可能已處理」「擱置沒動靜」
  掛到未結卡的 `verdict`（卡片標籤）與 `lines`（描述＋證據），進行中的不加註。前端不用改。對拍時 `.state/review.json` 列為允許差異。
- **相關 repo 建議 `ctx registry suggest`**（2026-10-10，ideation F-33；Python 沒有，新模組 `relsuggest`）：
  主要訊號＝A 的 md 提到 B 的 repo id 或目錄名（≥3 份）；引用紀錄（≥2 筆）；只出現在這兩個 repo 的主題詞只當佐證。
  一個 repo 當主要提到者的建議 ≥4 筆＝推測它是 PM（`pm-of`）。只建議不寫入；已有關係的不列。
  反芻跑完順便算進 `.state/relation_suggest.json`，開場只讀檔、跟主場有關的提一行。對拍時這個快取列為允許差異。
  App（F-47）：`build_state` 多一個 `relation_suggestions`（碰到目前範圍、還沒設關係的；沒有建議時不給這個鍵），
  「關係」分頁列建議＋理由＋依據，有推測的「套用」、沒推測的「設定…」開預填表單、「不相關」＝新動作
  `relation_dismiss`（記在 `.state/relation_suggest_dismissed.json`，ctx `registry suggest --dismiss A B` 同一份）。
- **判斷可搜尋**（2026-10-10，ideation F-22；Python 沒有）：`search_knowledge`／`ctx search` 多一段 `decisions`
  （有命中才給）：範圍內的 decision（含交接）BM25，查詢詞先去含虛字的 bigram；被取代的打五折並標 `superseded_by`、
  帶 `reopen_when` 與之後的 `outcomes`（`ref:` 指回它的結果事件）；只留分數 ≥ 最高分 30% 的。
  對拍時比對前拿掉 `decisions` 鍵／終端機輸出的「過去的判斷」段。
- **反芻推薦拿來試＋App 可見**（2026-10-10，ideation F-26／F-48；Python 沒有）：`ctx fresh --try <id>`／
  `agentapi::try_fresh` 在推薦所屬的組開待辦「試用：<檔名>（<ref>，反芻 <id>）」並把推薦標成 used（`used_at`）。
  App 收件匣多一種卡 `fresh`（`push_links` 那一批＝跟 agent 開場看到的同一批），動作 `fresh_try`／`fresh_dismiss`。
- **`.mcp.json` 的 command 不見了就重寫**（2026-10-21；Python 永遠不動既有檔）：App 開會話用的 `<spine>/.mcp.json` 曾指向
  build 目錄的 bundle，`install-app.sh` 裝完刪掉那份後，10-18 起 App 開的每場會話 MCP 都 ENOENT、agent 靜靜退回 CLI。
  現在 command 不是存在的檔就重寫成目前的 ctx；指到別處但存在的照舊不動。
  `ctx health` 的 setup 段與 `registry audit`（App 側欄「登記檢查」）都會把這種情況標成紅字。
- **MCP 呼叫紀錄帶錯誤碼**（2026-10-21；N-07 延伸）：`.state/metrics.jsonl` 失敗那行多 `error`（`cross_scope`／`bad_request`／`failed`…），
  `ctx health` 工具用量印「失敗 3（cross_scope 2、bad_request 1）」；之前只有失敗數，查不出 agent 為什麼交接失敗。
- **收件匣卡片上人直接寫判斷**（2026-10-20；Python 沒有）：判斷回顧卡「記結果…」＝action `decision_outcome`（log_decision 帶
  outcome_of）、該重看卡「改判斷…」＝`decision_supersede`（帶 supersedes），都是 source=manual、範圍照卡片的組／repo，
  且是主按鈕；之前只能開會話或延期，判斷結果記錄率一直 0%。
- **下一步與未結的排序**（2026-11-10；真資料 230 項未結、151 項逾期，開場的「建議下一步」指到兩個月前的回填項）：
  `next_work`／`ctx next` 與 summary 的「可接續的一步」改成：交接之後才到期的逾期項 → **上次交接的下一步** → 其他逾期 →
  還沒到期 → **擱置**（逾期超過 `STALE_OVERDUE_DAYS`＝14 天，最近到期的先，理由寫「還做不做」）。Python 是逾期一律最前。
  開場注入的未結照同一順序列前 6 項，擱置的不逐項列、只給一行數字＋`ctx todo review`；`context_for` 超過 30 項時的截斷也用
  同一順序（`agentapi::sort_loops_for_reading`）。對拍：`next --json`／`context --json` 不比順序與 `next`。
- **agent 的脈絡瘦身**（2026-11-10，使用者定：agent 的作業是主軸，不為人的判斷付 token；準則見 `DEVELOPMENT.md` §6）：
  - 未結從源頭少開（2026-11-10，使用者定；實測歷來約 290 項未結，約九成是交接的 `remaining` 開的、沒人回來關）：
    `handoff` 的 `remaining` 不再各開一個未結，只寫進交接的「剩下」那一行（回傳的 `todos` 一律空陣列，欄位留著）；
    `add_todo`、`ctx append --type open-loop`、MCP `spine_append` 沒給 due 就沒有期限，不補 `openloop_default_due_days`
    （這個設定只剩回補舊會話 `backfill` 在用，那條路維持 Python 的行為）；開場約定的收尾那句拿掉「剩什麼」。
    對拍劇本改成一律明給 due、交接不帶 `--remaining`，由 Rust 測試把關（`parity.py` 的 `TODO_SOURCE_WHY`）。
  - 未結超過 7 天沒動靜（`spine::LOOP_ACTIVE_DAYS`：這段期間沒開、也沒有事件提到 `#N`）不進 `context_for.open_loops`、`next_work`、
    summary 的下一步、情境卡、開場注入，只給數量（`open_loops_dormant`／`dormant`）。`ctx todo list`／`tidy`／`review` 照舊是全部。
  - 開場注入：再拿掉「等使用者決定」的未結（`agentapi::asks_user`）、每項截 90 字、列 5 項；沒登記目標不印；下一步跟交接的接續點相同不重印；
    「注意」只留所在 repo 且 agent 能處理的（別的 repo、「還算進行中嗎」不印）。
  - 「## 提醒」段與 `context_for.hints` 拿掉（未結體檢、該重看、判斷回顧、關係建議）；改在 `ctx health` 的「要你判斷的」（`agentapi::human_hints`）。
  - 實測（真 spine 副本，RepoContextWorkbench）：開場 3,325 → 2,674 字（其中未結與提醒 2,076 → 約 900）；`context_for` 約 27,000 → 20,000 字。
  - 對拍：`hook session-start` 拿掉目標提示、建議下一步、不列的數字三種行再比。
  - 反芻新料不進 agent 的脈絡（2026-11-10 夜間檢討 R2；`ctx fresh --stats`：推了 253 筆、用上 1 筆）：`context_for` 拿掉 `fresh` 鍵、
    開場注入拿掉「自上次以來…新料」段（開場預算的收斂層只剩名冊介紹的長度）、skill 拿掉「反芻推薦」那節。
    反芻照排程算，App 收件匣與 `ctx fresh` 照舊看得到。對拍見 `parity.py` 的 `FRESH_WHY`。
  - 情境卡的最近事件：連續、同類型、同一句話的事件併成一行標「×N」；交接標題（寫入時截 80 字）被截斷時補「…」。
  - `context_for` 瘦身（R3）：最近事件不重複 `last_handoff` 那筆、連續同類型同一句話併成一筆帶 `count`、`body` 跟 `text` 一樣就不給；
    MCP 的 `card` 預設改 false（markdown 卡跟其他欄位是同一份資料；CLI `ctx context` 照舊印卡）；工具說明、MCP instructions、skill 開工那步
    改成「開場注入已給摘要，要細節才呼叫」——原本每場會話開場注入之後又整包拿一次。實測 MCP 回傳 16.1K → 10.9K 字。對拍見 `SLIM_CONTEXT_WHY`。
  - 會話料的角色說明（R4）：`ROLE_PROMPT_SOLO`／`ROLE_PROMPT_SESSION_GROUP` 收成一段「約定」——有交代任務就直接做（原本不管任務都要先講三件事）、
    先問的動作改成刪除／任務沒交代到的改檔／動其他 repo／對外送出；拿掉「各階段的責任」（給人看的設計說明）與跟開場注入重複的工具清單。
    單一 repo 的卡不再印脈動段（跟「這個 repo」那行同一件事）。`group context`／MCP `group_context` 照舊用 `ROLE_PROMPT`（對拍）。實測情境卡 6.5K → 5.6K 字。
  - 會話料的文件地圖（R5）：`pack::session_map` 取代 `pack_index`（後者照舊給 Python 對拍）——入口文件（README／AGENTS／CLAUDE／docs/README）在前、
    其餘照最近修改排並標日期；每個 repo 列 `session_map_cap`（1 個 repo 40、2～3 個 15、更多 10），超過的只給數量並指向 `search_knowledge`；
    只有一行字的轉址檔與 `_template*` 不列。實測：MyProjects 組卡 22.7K → 7.9K 字、Knowledge 組卡 58K → 11.9K 字。
  - 開場注入的工作約定（R6）：工具名單那行（agent 自己的工具清單就有）改成只講沒掛 MCP 時的 `ctx … --json` 退路；
    「改掉舊判斷→supersedes／outcome_of／todo brief／workbench_apply」那行拿掉（用法在各工具說明）；有同組成員段時標題只寫「N 個 repo」不重列名單。
    `hooks::TOOLS_LINE` 刪除。實測 RepoContextWorkbench 開場 2,592 → 約 1,550 字（含 R2 拿掉新料）。
  - 開場注入的雜訊（R7）：上游檔變動（drift）從 3～4 行細節收成一行數字＋`ctx refs drift`；名冊的「agent 在做」不列做完這一輪、閒著的會話；
    「注意」行拿掉問人的「本週要處理嗎？」改成「跟這次任務無關就別動」。採集（`collect`）不把 `.DS_Store`／`Thumbs.db`／`desktop.ini`
    算成未提交（追蹤中被 Finder 改了的也不算）——card_notes 唯一的「未提交檔案」就是它，開場與收件匣天天提醒。
  - `context_for.reopen` 拿掉（R10）：「何時重看」是人的判斷（上一輪已把開場的「該重看」移到 `ctx health`，這個鍵漏了）；
    `ctx health` 的提醒改由 `agentapi::reopen_items` 自己算。agent 要找前例用 `search_knowledge` 的 `decisions` 段。
  - 別人的交接與簿記（R11）：`context_for.last_handoff` 多一個 `repo`（哪個 repo 留的）；開場遇到同組別的 repo 留的交接，寫成
    「同組上次交接（在 X…）」＋「X 那邊下一步：…（不是這個 repo 的事，除非使用者要你接）」，原本寫「下次從這裡接」，draftagent 開場會以為要去測工作台 App。
    會話料與 `context_for` 的最近事件不列未結的開／關（還開著的在未結段；早就關掉的「opened」會被當成還開著）與 hook 記給人看的提醒
    （`context::is_bookkeeping`）。`group context` 照舊（對拍）。
- **屬於多個組的 repo 用哪個組當主場**（2026-11-10）：`where_am_i` 依序看——App 開這場會話時的牌組（環境變數
  `CTX_HOME_GROUP`，`term::create_agent` 放的）→ 使用者在 App 正看著的牌組（`.state/screen.json` 的 `group`）→ 第一個。
  只在 repo 屬於兩個以上的組時才看；`note` 會說用了哪個、為什麼。Python 一律第一個。
- **App 切牌組**（2026-11-10，只有前端）：每個牌組記住自己的檔案分頁、正在看的檔、右側欄、工作區分頁、目前會話
  （`localStorage` 的 `view:<鍵>`，鍵＝`scopeMemoryKey`：牌組各一份、所有 repo 一份、臨時範圍共用一份；沒存的分頁不丟）；
  切回採集過的範圍先顯示上次的結果再背景更新（store 的 `scanCache`，只放記憶體）；⌘1～⌘9 切第 n 個牌組、⌘0 回所有 repo。
- **App 開會話不重複掛 MCP**（2026-11-10）：`ctx setup --claude` 已在使用者層掛 `repo-context`、而且指向同一份 spine
  （參數的 `--spine`，沒有就看 `ctx setup` 記住的）時，`session::build` 不再加 `--mcp-config`（`session::global_mcp_covers`）。
  之前每場 App 會話同時連上 `repo-context` 與 `repo_context`：工具定義兩份、多一個 `ctx mcp` 行程。指令不見或 spine 不同照舊掛。
- **未結清理**（2026-11-10；Python 沒有）：`agentapi::tidy`——`tidy_todos` 把範圍內的未結分成 done／shelved／ask／live
  （用體檢的證據、到期日、文字，不叫模型），`close_todos` 一次關一批（個別失敗不擋其他項），`close_buckets` 整類關。
  入口：`ctx todo tidy [--close done,shelved,ask]`、`ctx todo close 68 72 128`（多個編號）、MCP `tidy_todos`（帶 `close` 才關）、
  App 的「清理未結…」（收件匣底部、⌘K；action `todo_tidy`／`close_loops`／`todo_tidy_brief`）。
  緣由：230 項未結裡 226 項是 agent 開的、202 項的期限是自動加的 14 天，App 裡又沒有清單可看可關，所以只增不減。
- **接力 `ctx relay`**（2026-11-14，F-122；Python 沒有）：`relay::plan` 依每個 repo 最後一筆交接（`agentapi::parse_handoff`，跟 `context_for` 同一份解析）、
  App 會話狀態（`mailbox::peers`）、hook 的「會話結束但沒有交接」、git 狀態，把範圍內的 repo 分成 ready／needs_you／unhandoffed／stale／busy／no_handoff／missing
  （優先序與「在等你」的通用詞見 `relay.rs`；參考類、暫停、封存不列）；`relay::report` 看 `--since` 之後的 handoff、commit（`gitlog::since`）、會話，結論 done／waiting／running／no_handoff／idle。
  第 1 輪只有 CLI（`ctx relay plan|report`，`--json`），純讀取；沒有 MCP 工具，`parity` 不涉及。
  第 2 輪：`relay::answer`（`ctx relay answer <repo> "<回覆>"`）純計算——任務文字＋送達方式 `Delivery`（existing_session／resume／new_session）。
  resume 只在逐字稿（`history::past_sessions`）的時間涵蓋交接、而且內容裡真的有這筆交接的 ref 時才給；會話正在處理中回新的 `RejectCode::Busy`（`"busy"`，只加不改）。
- **提問欄位與決策佇列**（2026-11-14，F-123 第 1 輪；Python 沒有）：
  - **交接的提問欄位**（`ask.rs`）：`handoff` 多選填 `ask`（question 必填；kind、options、recommend、reversible 預設 true、evidence）。
    寫成交接 body 在「下次從這裡接：」之後的幾行：`要你決定：…`、`類別：<kind>`、`選項：A｜B｜C`（沒選項不寫）、`建議：<選項文字>`（沒建議不寫；
    給編號會換成選項文字）、`可逆：是｜否`、`證據：p1；p2`（沒證據不寫）。類別 snake_case 字串是合約：`commit`、`content_review`、`config_change`、
    `choose`、`visual_check`、`manual_test`、`push`、`publish`、`delete`、`send_external`、`other`；`AskKind::auto_approvable` 寫死
    push／publish／delete／send_external／visual_check／manual_test／other 不能自動放行（第 2 輪用）。分隔字元出現在值裡＝`bad_request` 拒寫
    （不跳脫）；建議不在選項裡、類別看不懂、證據是絕對路徑也拒。**沒帶 ask 時 body 跟以前一個位元組都不差**。讀回（`parse_handoff` 的 `ask`）寬鬆：
    看不懂的類別＝other、「可逆」不是「是」＝否。`Handoff`、`HandedOff`、`relay::PlanRow` 多 `ask`（沒有就不出現這個鍵）。
    入口：MCP `handoff` 的 `ask` 物件（也收包成 JSON 字串的物件；`parity.py` 記為 Rust 才有的選填參數）、
    CLI `ctx handoff --ask <問題> [--kind K] [--option A …] [--recommend 1] [--irreversible] [--evidence 路徑 …]`。
  - **接力**：交接有 ask 就算「在等你」（不再只靠 regex；優先序不變；`report` 的 waiting 同一套）；`relay::answer` 的任務文字改寫「使用者對「<問題>」的回答是：<答案>」。
    已經 `decide answer` 過的交接不再算等你：plan 那列變 ready（太舊的仍是 stale），任務＝帶著回答的任務文字，備註「已回答（<留痕 ref>）：<答案>」。
    人看的 plan 在等你的列，回覆指令改提示 `ctx decide answer`（會留痕）；會話開著但沒在等你的照舊 `ctx relay answer`。
  - **決策佇列**（`decide.rs`）：`ctx decide list [--group G｜--all] [--json]`——每個 repo 最後一筆交接、還沒回答、而且帶 ask 或接力判斷在等你
    （`PlanRow::waits_on_you`）的出一張卡（名片介紹與角色、問題、編號選項、建議、可逆、證據在不在、放了幾天／幾小時、接力的備註）；
    帶 ask 的在前、同段交接新的在前；路徑不存在、會話處理中的不列。`ctx decide answer <repo> <編號｜一句話…> [--json]`——純數字且有選項＝那個選項，
    超出範圍 `bad_request` 列出選項；先跑 `relay::answer_with`（送不出去就停，**不留痕**），再留痕、回傳留痕＋送達方式。
  - **回答留痕**：`chosen [cli] id:<日>-q<N> repo:<id> ref:<交接 ref>`，body 第一行 `〔決定〕<repo>：<問題> → <回答>`（`spine::DECIDE_TAG`），
    接著 `問題：`、`回答：`、`建議：`（有才寫），最後一行給程式讀：`decide kind:<kind|none> follow:<followed|differed|no_recommendation>`（第 2 輪起多 `by:`、`rev:`、`rule:`，見下一條）。
    類別與照不照建議放 body 而不是標頭 token：標頭的 token 文法是跟 Python 與舊版 `ctx` 共用的合約，多一種鍵會讓它們讀整份 spine 失敗。
    `decide::history` 讀回（`Answered`），第 2 輪從這裡算「同一個 repo＋類別連續幾次照建議」。「已回答」＝有留痕的 ref 指向那筆交接、而且時間不早於它
    （沒 id 的 ref 只有時間，不同天會撞）；新的交接自然蓋掉舊的。留痕不進 context_for 的最近事件與情境卡、開場注入、SessionEnd 的留痕計數
    （`context::is_bookkeeping`、`spine::is_decide_record`）；型別是 chosen，所以判斷回顧、工作摘要的上次進度、反芻、交接判定、收件匣本來就不收。
- **放行規則**（2026-11-14，F-124 第 2 輪；Python 沒有）：
  - **`policy.yaml`**（spine 根目錄，`policy.rs`）：`rules:` 清單，每筆 `{repo, kind, level: ask|auto, since: "YYYY-MM-DD HH:MM", paths?: [前綴…]}`；
    同一個（repo、kind）一筆、沒有通配。檔不存在＝沒規則。整份讀不懂、level 看不懂、repo 沒登記、kind 看不懂、不能自動的 kind 寫成 auto、since 看不懂、
    paths 不是相對路徑、同一對寫兩筆＝**那筆不生效**並進 `Policy::problems`（`decide rules`、`ctx health` 會列）。寫：持引擎鎖、`write_atomic`；
    檔頭三行註解＋`serde_yaml` 輸出，同一份資料位元組相同；沒動到的條目（含寫壞的）原樣保留；整份讀不懂時 `trust`／`untrust` 拒寫（`failed`）。
  - **放行判定** `policy::gate`（回 `Gate::Auto{answer, rule}` 或 `Gate::Wait(WaitReason)`），依序：類別可自動（`kind_not_automatable`）→ 可逆（`irreversible`）
    → 有建議（`no_recommendation`）→ repo 有登記（`unknown_repo`）→ 有生效規則（`no_rule`，寫壞時訊息帶哪裡壞）→ 是 auto（`rule_is_ask`）
    → 規則有 paths 時 `gitlog::dirty_files`（`git status --porcelain -z --untracked-files=all`，改名新舊都算）全在前綴底下（`repo_missing`／`git_unavailable`／`outside_paths`）
    → 不是抽查：since 起這對（repo、kind）的放行＋人的回答算第 N 次，N 是 10 的倍數＝`spot_check`（決定性，沒人答之前一直是抽查）。`code` 字串是合約。
  - **入口**：MCP 新工具 `request_decision`（參數＝ask 的六個欄位攤平＋cwd＋cross_scope_ok；`parity.py` 記為 Rust 才有的工具）與
    `ctx decide request --ask … [ask 旗標同 handoff] [--cwd/--group/--repos] [--cross-scope-ok]`，回 `{decision:"auto", answer, rule, ref}` 或
    `{decision:"wait", reason:{code, message}}`（`policy::Decision`），wait 不留痕；範圍檢查沿用寫入工具（`agentapi::write_repo`）。
    帶 ask 的 `handoff` 寫完交接後跑同一個判定，放行就緊接著留放行痕指向那筆交接，`HandedOff` 多 `auto: {answer, rule, ref}`（沒放行不出現）；放行這一步出錯不讓交接失敗。
  - **機器行新欄位**：`decide kind:<k|none> follow:<…> by:<human|rule> rev:<yes|no>[ rule:<repo>/<kind>]`。人的回答來源 `cli`，規則放行來源 `policy`
    （第一行加「（自動放行：<repo>/<kind>）」，agent 做到一半問的沒有 `ref:`）；推翻是 `chosen [cli] … ref:<放行的 ref>`，第一行 `〔決定〕<repo>：推翻自動放行「…」`、
    `理由：`、機器行 `decide overturn kind:<k> rule:<repo>/<kind>`。舊紀錄缺 `by:`＝人、缺 `rev:`＝不可逆（不算連續）。被推翻的放行不算回答（那筆交接回到佇列）。
    讀寫都在 `decision_log.rs`（只依賴 spine、ask），`relay`、`agentapi`、`policy`、`decide` 共用、互不依賴。**合約變更**：第 1 輪的
    `Answered.handoff_ref` 從 `String` 改成 `Option<String>`，並多 `by`、`reversible`、`rule`、`overturned_by`（第 1 輪還沒對外發佈）。
  - **連續與升級建議**：人的回答、規則 since 之後（嚴格晚於；沒規則＝全部）、可逆且有建議的連續 `followed`，`differed` 歸零；≥ 3、類別可自動、不是 auto
    → `TrustHint`（`decide answer` 的 `suggestion`、`decide list` 的 `suggestions`、`decide rules`），附 `ctx decide trust <repo> <kind>`。
    時間只到分鐘：跟 since 同一分鐘的回答不算（寧可少算）。人回答時這對有 auto 規則、答案跟建議不同 → 降回 ask（`Decided.downgraded`，paths 保留）。
  - **新的 decide 子命令**：`trust <repo> <kind> [--paths a,b]`（不能自動的 kind 拒絕；印這類過去照建議／不同幾次）、`untrust <repo> <kind>`、
    `overturn <ref> [--why]`（留痕＋降級）、`rules [--json]`（每條規則＋since 之後放行與被推翻次數＋升級建議＋問題）、`list --auto [--since]`（近 7 天的放行，附推翻指令）。
  - **使用者本人才做的指令**：`ctx decide trust` 與 `ctx decide answer` 在環境變數 `CLAUDECODE` 有值（Claude Code 的 Bash 工具會設）時拒絕，
    新的 `RejectCode::HumanOnly`（`"human_only"`，exit 2，只加不改）；只擋在 CLI（`cli/decide.rs` 的 `refuse_agent_shell`，一個函式），App 的 IPC 直接呼叫引擎不受影響。
    擋的是「順手就做」不是防惡意（unset 擋不住，但有留痕）；沒有繞過的旗標。`untrust`、`overturn`、`request`、`list`、`rules` 不擋。
    `decide rules` 的文字：規則是 ask 時不印「since 之後放行 N」（since 只到分鐘，數到的是降級前那筆），被推翻過就印「被推翻 M 次後降回（自 since 起每次都問）」。
  - **接力的件數**：`Plan.waiting_on_you` 改用 `PlanRow::is_decision_card`（`decide list` 同一個算法），文字「要你決定的共 N 件（卡片：ctx decide list）」；
    `PlanRow` 多 `answered`（回答留痕的 ref，沒有不出現）。
  - **`ctx health`** 多 `decide` 鍵（`decide::health_stats`）：要你決定幾件、期間人回答幾次、有建議幾次、照建議幾次與比例、自動放行與被推翻幾次、
    交接到回答的中位小時（沒資料＝null，文字寫「沒資料」）、policy 的問題。
- **總管**（2026-11-14，F-125 第 3 輪；Python 沒有）：
  - **`ctx registry changes [--since "YYYY-MM-DD HH:MM"] [--json]`**（`registry_log.rs`，預設近 7 天，`--since` 同 `relay::parse_since`）：從 `ADMIN_TAG` 的 decision
    （`ops::call` 各操作 `audit` 寫死的句子）合成**結果**：`added`／`removed`／`changed`（`RegChange{area: repo|group|relation|export, name, details, at, events}`），
    同一個對象只留最後的樣子（同面向後蓋前；tier 留最早的舊值；tag 把增減併起來），期間內登記又移出的不列。用現在的 registry 對帳：
    留痕說移出、現在還在的改列「變更」（或「新增」）並說明是登記回來那一步沒留痕；變更過、現在不在的標出來。另附 `missing_paths`（封存的不算）與 `unrecognized`。
    **沒留 ADMIN 痕的寫入**（沒補，原因：會改 Python 對拍的 spine 輸出或要動 App 的 action）：`registry scan --register`（`registry::scan_register`，CLI 與 MCP admin 都走它，完全不留痕）、
    App 的「加入資料夾」（`a_group_add_folder`）與「登記 repo」（`a_register_repos`，留的是沒有 ADMIN_TAG 的 decision）、`ctx spawn` 的出生登記。
  - **`ctx steward [--json]`**（`steward.rs`）：簡報 ≤ `BRIEF_MAX_CHARS`（2000 字元），段落依序：要你決定（前 5 張：repo｜問題｜類別或「舊交接」｜放了多久｜有沒有總管建議）、
    自動放行（近 7 天筆數，0 不印）、放行規則（升級建議＋policy 問題，沒有不印）、registry 變更（自上次總管開場，第一次 7 天；沒有不印）、各組（等你／在跑／可接／最後交接；沿用 relay plan 的列）、
    異常（路徑不存在、近 7 天沒交接就結束；沒有不印）。每段標題帶下一步的指令。超過上限從最後一段的最後一項砍起，最後一行「還有 N 項：<指令>」。plan 只跑一次（`decide::queue_of`）。
    `--json` 是 `Brief`（`text` 是裁切後的文字，其他欄位是全部）。人在終端看不記「看過了」。
  - **spine 裡的開場**：`hooks::session_start` 在 cwd 在 spine 裡、又不在任何登記 repo 時注入「總管簡報＋`assets/STEWARD.md` 的作業規則」（之前是 0 位元組）；
    有 session_id 才記 `.state/steward.json` 的 `seen`。**不寫 marker**，所以 SessionEnd 什麼都不記（不會變成「沒交接就結束」，別的 repo 的事件也算不到它頭上）。
    未登記目錄仍 0 位元組；一般 repo 的開場不變。副本上 release 約 0.45 秒（第一次 0.9 秒）。
  - **總管建議 `ctx decide suggest <repo> <選項編號｜一句話…> [--why]`**（agent 可以下，沒有 MCP 工具）：留痕 `chosen [steward] id:<日>-q<N> repo:<id> ref:<交接 ref>`，
    第一行 `〔決定〕<repo>：總管建議「…」`、`建議：`、`理由：`、機器行 `decide suggest[ option:<n>]`。不是回答（`history` 不收）：不算連續、不算抽查、不讓卡消失。
    `Card.steward`（`StewardNote{ref, at, repo, handoff_ref, text, option, why}`，最新一筆、時間不早於交接；新交接自然失效）；`Decided.steward_differs`（總管建議跟你答的不同才有）。沒有卡＝`not_found`。
  - **`ctx session --steward [--task …] [--print]`**：`session::SessionScope { Work(SessionOpts), Steward{task, agent} }`＋`session::plan`（第 5 輪前端走這個入口），
    `build_steward`：cwd＝spine，`pack_path`＝`.state/steward-brief.md`（簡報＋規則，給沒有 hook 的 agent 讀），MCP 照一般規則掛，沒任務不帶 prompt；跟 `--group／--repos／--repo` 互斥。
    既有的 `SessionOpts`／`build` 不動。
  - `ctx decide list` 卡片 ≥ 5 張時頁尾一句「讓總管先整理：ctx session --steward」。`relay::is_no_handoff` 改成 pub。
- **漸進揭露**（2026-11-14，F-126 第 4 輪；Python 沒有）：
  - **`search_knowledge` 精簡模式**（`agentapi::search_brief` → `SearchBrief`，序列化後 ≤ `BRIEF_MAX_CHARS` 1500 字元）：
    `{ok, query, scope, answer_repo?{repo, path, about?, role?, why[]}, note?, also[{repo, why}], refs[{ref, line, text, why}]（≤3，保證含 answer_repo 的）,
    decisions[{ref, at, repo, text, reopen_when?, about_repo?}]（≤2，沒有歸屬疑慮的優先）, next}`。不跑程式碼搜尋。
    answer_repo＝四個訊號各除以最大值後加總：命中檔分數加總（`repos`）＋最高分那份檔（`RepoHit::best_score`，不序列化）＋0.5×名片命中＋0.3×相關判斷
    （判斷算給它講的那個 repo）；全部都沒有＝None、`note`「沒找到明顯相關的 repo」。超過上限依序砍判斷、非 answer_repo 的起點、其他候選、再縮字句。
    **MCP 預設 `detail=brief`**（`full`＝原本的完整結果）、說明改一句；**CLI `ctx search` 預設照舊（完整，對拍合約）**，`--brief` 才是精簡。
    `parity.py`：MCP 那一呼叫帶 `detail=full`（Python 不認 detail，照樣回完整），說明不比（`SEARCH_BRIEF_WHY`）。
    為了加 `repo_entry` 後 tools/list 總字數不增加（12407 → 12391），`read_from`／`ask_repo` 的說明也縮短，parity 同樣不比這兩段說明。
  - **排序修正（完整與精簡都生效）**：repo 內路徑的**資料夾**任一段是 `archive`／`archived`／`retired`／`deprecated`，或底線／連字號切開後有一節是
    （`_archive`、`01_inbox_retired_20261104`）→ 分數 ×`ARCHIVE_FACTOR`（0.3），why「在封存路徑」（檔名不算，`workspace-archive-sort.md` 不受影響）。
    「標題命中」改成查詢詞（去重）至少 `TITLE_HIT_RATIO`（一半）出現在標題索引才標，分數算法不變。fixture 沒踩到，parity 照過。
  - **判斷的歸屬**：`decisions` 每筆多 `about_repo`——第一行（去掉「交接：」與〔…〕）明確以某個登記 repo 的 id 開頭、id 後接邊界字元，且不是記錄它的 repo 時才標。
    限定範圍搜尋時這些排到後面。
  - **入口卡 `repo_entry`**（MCP 新工具；CLI `ctx repo entry <id>`——第一個位置參數是 `entry` 而且有第二個參數才是入口卡，否則照舊是狀態卡；
    `RepoEntry` 序列化後 ≤ `ENTRY_MAX_CHARS` 1000 字元）：`{ok, repo, path, about?, role?, class?, read_first[{path, title}]（AGENTS.md／CLAUDE.md／README.md／docs 的索引一份／exports，≤5）,
    decisions[{ref, at, text}]（最近 2 筆，非交接、非〔…〕工具留痕）, last_handoff?{ref, at, done}, now{session, dirty}, next}`。片段過憑證遮蔽。路徑不存在、沒登記＝`not_found` 附補救。
  - **開場工作約定**的跨 repo 那一行改成「search_knowledge 問誰有 → repo_entry 看從哪讀起 → 自己讀；要歸納才 ask_repo（慢）」（字數 79→78）。
    SKILL.md 的「跨 repo 參考」改成三步（parity 的 instructions 比對拿掉那一節）。
  - **卡上的建議照來源標示**（修第 3 輪）：`decide suggest` 看 cwd——在 spine＝總管（來源 `steward`）、在某個登記 repo＝那個 repo 的 agent（來源 `agent`）；
    對自己 repo 的卡、兩者都不是＝`bad_request`。機器行 `decide suggest from:steward|from:repo:<id>[ option:N]`（缺 `from:`＝總管）。
    **第 3 輪的合約改名**：`Card.steward` → `Card.advice`（`Advice{…, from: {kind: steward}|{kind: repo, repo}}`）、`Decided.steward_differs` → `advice_differs`（整筆建議）。
- **入口卡的「現在在等什麼」**（2026-11-14，F-126 補件）：`RepoEntry.last_handoff` 改成 `{ref, at, next_step, ask?{question, answer?}, waits_on_you, done}`——
  `next_step` 是「下次從這裡接」；交接帶提問就有 `ask`（`answer`＝已回答的答案，`decision_log::answer_of`），沒提問但 `relay::waits_on_you` 判斷在等人＝`waits_on_you: true`。
  上限仍 1000 字元，裁切優先序（最先砍的在前）：完成摘要 → 最近判斷 → 從哪讀起 → 介紹與標題縮短 → 最後才縮下一步與提問。`ctx repo entry` 的文字同步。
- **桌面畫面：要你決定、總管入口**（2026-11-14，F-127 第 5 輪；Python 沒有）：
  - `get_state` 多 `decide{count, all, auto_recent, key}`（`decide::summary`，用不跑 git 的 `relay::plan_light`）；`cards[]` 收掉已成為決策卡的那則交接未讀、
    與同一個 repo 在交接之前的「agent 等你回應」。`parity_state.py` 不在 check.sh 裡；它比的 Python state 沒有 `decide`。
  - 新 action：`decide_queue`（`decide::list_light`）、`decide_answer`、`decide_auto`、`decide_rules`、`decide_trust`、`decide_untrust`、`decide_overturn`、`steward_brief`
    （唯讀的列進 `READ_ONLY`）；`term_create` 帶 `steward: true` 開總管會話（`session::SessionScope::Steward`，origin `steward`，`term::STEWARD_ORIGIN`，標題的範圍是「總管」）。
    App 呼叫引擎不經過 CLI 的 `CLAUDECODE` 檢查（使用者本人在按）。
  - `Card` 多 `class`、`done`、`remaining`、`next_step`；`Evidence` 多 `repo`、`rel`。`collect::RepoState` 加 `Default`。
  - **撤回人的回答**（第 5 輪補件）：`decide::overturn` 給人的回答的 ref＝撤回——沿用推翻的留痕（`chosen`、來源 `cli`、`ref:` 指向那筆回答），
    第一行 `〔決定〕<repo>：撤回回答「…」`，機器行 `decide overturn of:human kind:<kind>`（推翻放行的機器行沒有 `of:`，舊紀錄照讀）。
    撤回的回答（`Answered::withdrawn()`）不算數：`answer_of` 不認（卡回到佇列）、`streak`／升級建議／`past`、抽查次數、`health` 的人回答統計都不算；
    規則等級不動（回答時若因「跟建議不同」降過級，撤回不會升回去）。已撤回的不能再撤；撤回後有新交接照新交接走。
    `Overturned` 多 `what: overturn|withdraw`。CLI：`ctx decide overturn` 對人的回答印「已撤回」＋「如果已經把回答送給 agent，要另外跟它說」，
    agent 的 shell 不擋（收緊方向）；`ctx decide answer` 多一行撤回指令；新 `ctx decide list --mine`（近 7 天、最多 10 筆）與 action `decide_mine`。
  - **會話裡的選擇也留痕**（F-135，2026-12-23）：App 會話的 `ctx hook tool-end` 遇到 `AskUserQuestion`、`ctx hook prompt` 遇到對提問卡的直接回話
    （編號、選項原文、「好／照建議」；其他自由文字不記），各寫一筆〔決定〕，來源 `session`、多一行「選項：」。選項式提問沒有可逆資訊，一律 `rev:no`，
    所以不推動自動放行；自動繼續送的那句不算。`Answered` 多 `in_session`。`ctx decide import [--days 30] [--apply]` 從過去的逐字稿撈同樣的選擇，預設只列。
    Codex 沒有對應的選項式提問 hook，只接得到直接回話（沒實測）。
    直接回話要真的在回那張卡才記：你上一句話之後 agent 才交接的，或這場會話的第一句（看 hook 給的逐字稿）；看不出來就不記。
- **驗收標準**（2026-12-23，F-136；Python 沒有）：使用者說「以後都要這樣」的話記成 `chosen` 事件，第一行〔標準〕、最後一行機器行
  `standard add｜retire｜check`（格式見 `crates/ctx-core/src/standards.rs`）；範圍看 token：`repo:`／`group:`／都沒有＝全部。
  MCP：`add_standard`（`quote` 原話必填）、`handoff` 選填 `checked: [{id, pass, how}]`、`report_standards` 補報；CLI：`ctx standard list｜add｜retire｜report`。
  管得到這個 repo 的標準在開場多一段（最多 6 條），`handoff` 回傳多 `standards`（過、沒過、沒回報的）；沒有標準時兩邊都一個字不多。
  「檢查」只是文字，引擎不執行，由 agent 在自己的權限底下跑。
  - 不可逆的卡沒有預設的主要按鈕（建議只標籤）；「設為自動」「推翻」「降回每次都問」「撤回」「之後再送」用有邊框的次要按鈕；
    「自動放行」面板改名「回答、放行與規則」，最上面一段「你最近的回答」（每筆一鍵撤回），也從待處理的「⋯」與 ⌘K 進得去。
- **會自己過期的收件匣**（2026-12-23，F-137；刻意差異）：`notify` 的未讀不再累積——超過 7 天的、同一個 repo 最後一筆交接之前的都不算
  （打斷、對講、碰撞照留；`ctx unread` 仍列全量，spine 不動）。判斷回顧先列人沒照建議的〔決定〕（`mine: true`、帶 `recommend`），其餘新的在前、
  超過 45 天不問（人的選擇 90 天）；`outcome_of` 也收 `chosen:` 的〔決定〕。反芻推薦某組近 30 天推了 20 筆以上、用上不到 5% 就不出卡（`ctx fresh` 照列）。
- **公開前把關 `ctx leak`**（2026-12-23，F-138）：名單從 registry 現算（別的 repo id〔參考除外〕、組名、家目錄），spine 的 `private_words.txt` 可加字、`!字` 排除。
  還沒推的 commit（訊息、檔名、新增的行；後來刪掉的也算）有命中就 exit 1；檔案裡已經有的只列出。git 失敗回錯誤，不當成沒命中。只讀、不連網、不替人決定推不推。
- **誰判的**（2026-12-23，F-139）：`log_decision` 可帶 `judged_by`，body 多一行 `誰判的：<人>`（只記使用者以外的人）；`ctx health` 多一行別人下的判斷幾筆、幾個人。
- **放很久的決策卡**（2026-12-23，F-140）：交接滿 14 天的卡 `cold: true`，排在最後，App 摺起來、CLI 加分隔行。
- **你一直在重講的話**（2026-12-23，F-141）：人很少說「以後都要這樣」，是每場再講一次。引擎從會話索引（Claude Code 與 Codex）數出同一句話跨幾場
  （≥ 4 場、≥ 3 天；工具的開場白與範本不算；只比用字、不呼叫模型），`ctx standard suggest` 列得到。每天跟反芻一起在背景重算到 `.state/repeats.json`，
  收件匣**一次只放一張**（`kind: repeat`）：「變成標準…」（可改寫，原話照留）或「不用」（`.state/repeats_dismissed.json`）。不自動建立標準。
  App「回答、放行與標準」面板列出全部標準與成績，可停用。
- **開場看遠端**（2026-12-23，F-142）：SessionStart 在背景 `git fetch`（不等它；3 分鐘內抓過就略過；要密碼直接失敗），之後的 hook（用完工具／你送出訊息，
  App 開的會話）看結果，遠端比較新才告訴 agent 一句；上次就知道落後的開場直接說。只 fetch，不 pull、不動工作區：乾淨又能快轉才請 agent 先 `git pull --ff-only`，
  有改動或分岔一律先問人。參考 repo 不看；`config.yaml` 的 `session.fetch_on_open: false` 關掉。狀態在 `.state/remote_watch/`。
- **交接帶工作區狀態**（2026-12-23，F-143）：MCP `handoff` 回傳多 `workspace`（幾個檔沒 commit、幾個 commit 沒 push），請 agent 收尾時照實說。
- **在等人的交接要附提問**（2026-12-23，F-146）：MCP `handoff` 的 `next_step` 看起來在等使用者、卻沒給 `ask`，回傳多 `ask_hint` 請 agent 帶同樣內容加提問再交接一次（各處都只看最新一筆）；不擋。
- **已經處理了**（2026-12-23，F-147）：決策卡上一個按鈕、`ctx decide done <repo>`（agent 的 shell 擋）、action `decide_settle`：記一筆不帶類別與建議的〔決定〕把卡收起來，不送給 agent、不影響自動放行；撤回同一般回答。
  交接之後已經有回答的，`context_for.last_handoff` 多 `answered: {at, answer, by}`，開場多一行「使用者之後已經回覆」，免得下一場再問一次。
- **判斷指標**（2026-12-23，F-148）：`ctx health` 多 `judgement`：會話裡留下的選擇、驗收標準的成績、等人驗收的進出、重講最多的那句（讀快取）。
- **等人驗收的積壓**（2026-12-23，F-144）：一個 repo 要人親自看／聽／試／決定的未結（`agentapi::needs_person`）滿 8 件、近 14 天結的比開的少，
  開場說一句、`add_todo` 回傳 `hint` 請 agent 併件（不擋）；state 多 `check_loads`，收件匣一行總數連到整批清理。這類未結不再列進開場給 agent 的未結，
  清理分類歸「等你決定或驗收」。
- **說過了要有跑過的紀錄**（2026-12-23，F-145）：標準的「檢查」用反引號包指令時，agent 回報「過」會對照這個 repo 最近 12 小時的會話紀錄（`ran.rs`，兩家都看）：
  跑過而且最後一次沒失敗才記成過（說明後面註明、`verified` ＋1）；沒看到或失敗就不記、放進回傳的 `standards.unproven`。引擎**不執行**指令；
  找不到會話紀錄就照 agent 說的記。防忘記，不防造假；`cmd | tail` 這種接管線的失敗看不出來。
- **`ctx todo list`**（2026-10-20；Python 沒有）：範圍內全部未結、逾期在前，`--json` 跟 `next_work` 的 todo 同一種物件；
  沒掛 MCP 的 agent（CLI 模式）之前只能靠 `ctx next` 的前 5 項。
- **任務包 `ctx todo brief #N`**（2026-10-10，ideation F-42；Python 沒有）：把一項未結組成給全新會話的 markdown——
  目標（待辦＋期限）／背景（範圍、組目標、上次交接、蓋住待辦文字 ≥20% 的有效判斷）／輸入（知識搜尋前 5 個 ref）／
  限制（範圍、相關判斷的重看條件、卡住 report_status）／完成條件（close_todo／handoff）。App 未結卡多「用任務包開會話」
  （前端動作 `brief_session`：先呼叫 `todo_brief`，再開預填任務的會話對話框）；`parity_state.py` 比對前拿掉這個動作。
- **判斷回顧**（2026-10-10，ideation F-23；Python 沒有）：`log_decision` 多選填 `outcome_of`（CLI `--outcome-of`）——
  寫成 outcome 事件、`ref:` 指回那筆判斷（要存在）；判斷搜尋會帶出它。滿 14 天、人／agent／回填寫的（有 id、不是
  〔工具紀錄〕、不是交接）、沒被取代、還沒有結果、沒延後的判斷＝待回顧：開場提最舊的一筆，App 收件匣 `retro` 卡
  （開會話回顧／延 30 天，延後跟「該重看」共用 `.state/reopen_snooze.json`）。
- **提醒集中＋MCP 同一份**（2026-10-10，ideation N-22）：`context_for` 多 `hints`（有才給；依序：未結體檢、該重看、
  判斷回顧、關係建議、有條件的判斷），開場渲染成「## 提醒」一段（取代先前散在各處的單行）；工作約定多一行新能力
  （supersedes／outcome_of／`ctx todo brief`）；開場的未結與建議下一步不印「（回填自…）」尾巴（資料不動）。
  對拍時比對前拿掉 `hints`、提醒段與新能力那一行。
- **健康指標 `ctx health [--days 14]`**（2026-10-10，ideation F-36／N-07；Python 沒有，新模組 `health`）：交接率、
  推薦命中率、判斷結果記錄率、未結開／關／逾期、工具用量。MCP 每次工具呼叫記一行到 `.state/metrics.jsonl`
  （工具、毫秒、成功與否；寫不進去不影響工具）。對拍時這個檔列為允許差異。
  App（F-50）：`build_state` 帶 `health`（近 14 天，只讀檔；1 萬筆事件規模 build_state 145→182ms），「活動」分頁最上方一行。
  `parity_state.py` 比對前拿掉這個鍵。
- **遞增延後**（2026-10-10，ideation F-45）：App 未結卡的延期依已延次數 7 → 14 → 30 天（次數＝spine 裡「延期 N 天」
  事件數；第一次同 Python 的「延 7 天」，之後標成「之後再說（N 天）」），延 3 次以上卡上提醒「還要做嗎」。
- **agent 看的 skill 多一段**（2026-10-10，ideation N-23）：`assets/SKILL.md` 加「判斷的沿革、回顧與交辦（Rust 版）」
  ——提醒段、supersedes／reopen_when／outcome_of、判斷搜尋、todo review／brief、registry suggest、fresh --try。
  對拍 `ctx instructions` 時拿掉這段再比。`ctx todo` 說明補 review／brief。
- **加入資料夾＋檔案分頁**（2026-10-11；Python 沒有）：App 多「檔案」分頁——目前範圍的每個 repo 是一個根目錄
  （像 IDE 的多根工作區），展開資料夾才讀下一層（action `repo_tree`，新模組 `filetree`：一次一層、不列 `.git` 與
  `git check-ignore` 忽略的、`dir` 不能跳出 repo、一層最多 2,000 項），每列複製絕對／相對路徑。點 repo（側欄牌組、Repo 表）開右側欄（分支、未提交、未推送／落後、最近 commit、檔案樹），
  右鍵選單（側邊欄開啟、更多細節…、開會話…、複製路徑、從這組移除、移出工作台…）——帶「…」的才跳視窗。
  「＋ 加入資料夾」＝ action `group_add_folder`（registry `add_folder`：同一實體路徑已登記就沿用，否則以資料夾名登記，
  再加進目前牌組）；「從這組移除」走既有 `update_group`；「移出工作台…」走既有 `remove_repo`（不刪檔）。
  `scan_dir` 動作改用 `scan_dir_with_self`：選到的資料夾本身就是未登記 repo 時排第一個（CLI `registry scan` 不變）。
  殼多命令 `pick_folder`（`tauri-plugin-dialog`，只在 Rust 端用）。macOS：單元／整合測試過，GUI 未實測；Windows：未測。
- **剪貼簿走殼層**（2026-10-19；Python 沒有）：所有「複製…」經 `lib/clipboard.ts` 的 `copyText`，Tauri 下呼叫殼命令
  `copy_text`（`tauri-plugin-clipboard-manager`，只在 Rust 端用），瀏覽器才退回 `navigator.clipboard`。原因：macOS WKWebView
  在 WebView 不是焦點時（剛從終端、選單列或別的視窗回來）會拒絕 Web API，使用者看到偶爾「無法複製到剪貼簿」。Windows：未測。
- **檔案樹照 git 狀態上色**（2026-10-19；Python 沒有）：`repo_changes` 多回 `unpushed`（`git diff --name-only @{u}...HEAD`，
  沒上游＝空）；前端 `lib/gitMarks.ts` 算每個路徑的記號——檔案照自己的狀態、資料夾取裡面最重的（衝突＞刪除＞修改＞改名＞
  已暫存＞新檔＞沒 push），跟 VS Code 一樣上色＋字母／點。掛上、state 變、磁碟變動（合併 400ms）、視窗回前景時重讀。
- **側欄排序、寬度與唯讀檢視器**（2026-10-11；Python 沒有）：牌組與組員可拖曳排序（Alt+↑↓ 也行）——action `reorder`
  （registry `reorder_groups`／`reorder_members`／`reorder_repos`：只換 registry.yaml 裡的順序、不是同一批就拒絕、
  不記 spine 事件）；左右側欄拖曳調寬（存本機偏好）。點檔案在主區開唯讀分頁——action `read_file`（`filetree::read_file`：
  同 `repo_tree` 的路徑防護；文字 ≤1MB、圖片 ≤8MB 以 base64 給 `<img>`、其他二進位只回大小）；Markdown 由前端
  自己轉成 React 元素（不用 innerHTML，repo 裡的 md 不能在 App 裡跑腳本），相對連結開新分頁、外部連結只複製。
  macOS：單元／整合測試過，GUI 未實測；Windows：未測。
- **會話歸組、牌組筆記、檔案樹跟著磁碟變**（2026-10-12；Python 沒有）：
  - `term_create` 多收 `home_group`（所屬牌組，只給畫面歸類：會話列放進牌組區塊、終端標題「組 › repo」）；
    `TermInfo` 有值才輸出 `home_group` 鍵，沒有時欄位跟 Python 一樣。
  - 牌組筆記：`notes` 模組＋action `group_notes`／`note_add`／`note_remove`，存 `<spine>/groups/<組>/notes.md`
    （普通 Markdown，一則＝`## YYYY-MM-DD HH:MM`＋內文，新的在上面；跟組資料夾一起改名、刪組保留）。
    不是脊椎事件：不進收件匣、不算判斷。
  - 殼多命令 `watch_tree`＋事件 `repo://changed`（`tree_watch.rs`）：只監看前端展開中的資料夾所在的 repo，
    只報這些資料夾裡的變動；檔案樹改成 VS Code 檔案總管風格（攤平列、縮排導引線、檔案圖示、目前檔案反白、
    右鍵複製路徑／相對路徑、方向鍵操作）。
  macOS：單元／整合測試過，GUI 未實測；Windows：未測（ReadDirectoryChangesW 遞迴監看理論上可用）。
- **repo 名片與組員名冊**（2026-10-13；Python 沒有）：
  - registry 的 repo 多三個選填鍵 `description`／`role`／`keywords`（registry 保留不認得的鍵，Python 讀寫照樣保留）。
    操作 `registry_describe`（操作表最後一項；CLI `ctx registry describe`、MCP 管理層），空字串／空清單＝清掉。
  - `profile` 模組：沒填介紹時從 repo 的 README（或 AGENTS.md）截第一句當推測（`description_source: "readme"`），
    只讀不存；依名片（名稱／角色／關鍵字／tag／介紹）排 repo。
  - `context_for` 多 `roster` 鍵（範圍有兩個以上 repo 才給）：每個成員的 id、絕對路徑、名片、`sessions`
    （開場 hook 標記數）、`you`、`uncommitted`（2026-10-14：有別的會話在跑的組員才查，還沒 commit 的檔數）；開場注入多「## 同組成員」段。`search_knowledge` 多 `repo_profiles` 鍵（有命中才給）。
  - MCP 工作層多 `describe_repo`（只能改主場：所在 repo＋同組成員，跨組要 `cross_scope_ok`）。
  - 對拍：`scripts/parity.py` 比對前拿掉 `roster`／`repo_profiles`／同組成員段／這兩個工具／skill 的名片段。
- **牌組筆記給 agent**（2026-10-14；Python 沒有）：`context_for` 在組範圍、組有筆記時多 `notes` 鍵
  `{path, total, items:[{at,text}]}`（最新 5 則、每則截 300 字元並補「…」）；開場注入多一行「組筆記（N 則，最新 …）：…——全文：<path>」。
  沒有筆記就不給鍵、不印（對拍的 fixture 沒有筆記，不用另外拿掉）；skill 的這一行在名片段裡，跟著一起拿掉。
- **App 首次設定可直接建 spine**（2026-10-13；Python 沒有）：殼多命令 `create_spine`（`ctx_core::init::init_spine`，
  跟 `ctx init` 同一份 scaffold），只建在新路徑或空資料夾，已是 spine 就直接用，有東西又不是 spine 一律拒絕。
  macOS：單元測試過，GUI 未實測；Windows：未測。
- **Agent 會話的 Terminal**（2026-10-13；Python 沒有）：`term_create` 的 shell 多收 `of: <sid>`——開在那個會話的
  目錄（`TermSession` 記下 cwd，不輸出到 `TermInfo`），origin 記 `shell-of:<sid>`；未知會話回「未知會話: <sid>」。
  App 的終端標題列在 agent 會話與它的 Terminal 之間切換（同一塊版面、Ctrl+Shift+`），Terminal 不另列在會話列
  （agent 不在了才出來）。macOS：單元／整合測試過，GUI 未實測；Windows：未測。
- **重構（2026-10-13）**：合約不變（CLI 對拍 153/153、state 對拍全同）。
  - 拆模組：`crossref/`（mod＝名字→路徑與鄰居、`read` 讀取與引用、`code` 程式碼定位、`ask` 委派、`drift` 變動與建議、
    `doclint` 文件路徑）、`workbench/state/`（mod＝get_state／get_scan、`scope` 範圍歸屬、`cards` 收件匣卡片、`sessions` 會話）、
    ctx-cli `mcp/`（mod＝協定、`args`、`schema`、`work` 工作層、`admin` 管理層、`tools` 工具表）。
  - `Error::Rejected.code` 改成 `RejectCode` enum；backfill 的會話狀態改成 `SessionStatus` enum，統計搬進 `backfill::summarize`。
  - CLI 與 MCP 共用：`crossref::check`（refs check 的資料）、`ctx_cli::text::relations`（關係的人話）。
  - 原本前端算的搬回引擎：`actions[].primary`、`scope.gone`、`term_create` 的 `home_group` 判斷、action 結果的 `rescan`。
    `parity_state.py` 比對前拿掉 `primary`／`gone`（Rust 才有）。
  - Rust 才有的 action（`repo_tree`、`read_file`、`write_file`、`reorder`、筆記）參數改用 struct 解析。
  - `once_cell` → `std::sync::LazyLock`；MCP `serverInfo.version` 讀 Cargo 版本。
  - 前端：有變動事件就不輪詢 state；xterm 等第一次開終端才載入（主程式包 670KB → 339KB）；檔案分頁抽成 `useFileTabs`；
    加 Prettier（`printWidth: 100`，CI 檢查）。
- **資安修正**（2026-10-13；與 Python 刻意不同）：`session::open_terminal` 的 macOS AppleScript 改用 `shlex_quote`
  跳脫每個參數與 cwd（Python 版只包單引號、不跳脫，task 文字可注入指令）；Windows `cmd /k` 遇到 `& | < > ^ % ! "`
  改印出指令、不開視窗。`registry::add_repo` 拒絕根目錄、家目錄與其上層（Python 版不擋）。
- **檢視器簡單編輯＋即時更新補強**（2026-10-13；Python 沒有）：action `write_file`（`filetree::write_file`）——只改既有的
  UTF-8 文字檔（≤1MB），帶讀檔時的 `version`（大小＋雜湊），磁碟上已被改過就不寫、回 `conflict`（`WriteOutcome` 型別），
  先寫暫存檔再改名、保留原檔 CRLF／BOM，不記 spine 事件（痕跡在 git）。`read_file` 的文字多 `editable`、`version`。
  前端：textarea、⌘S 存；沒改東西時磁碟一變就換上新內容，有未存修改時不重讀、提示「載入磁碟版本／用我的版本覆蓋」；
  未存的分頁標 ●、關閉要按兩次、不會被 12 個上限擠掉。即時更新：`tree_watch` 遇到 OS 漏事件（need_rescan 或錯誤）
  不再丟掉，改發 `rescan` 讓前端全部重讀；檔案樹同一層連續重讀時丟棄晚回來的舊結果。
  macOS：單元／整合測試過，GUI 未實測；Windows：未測（CRLF 還原有單元測試）。
- **判斷匯出成 AgDR `ctx decisions export <dir>`**（2026-10-10，ideation F-40；Python 沒有）：範圍內人／agent／回填寫的、
  有 id、不是交接的判斷寫成 `<dir>/AgDR-<id>.md`（frontmatter：id、timestamp、agent、status executed／superseded、
  supersedes、superseded_by、group／repo；內文：判斷、何時重看、結果）。沒變的檔不重寫；只寫指定目錄。
- **agent 拿到的資料設上限**（2026-10-10，ideation N-26）：`context_for` 未結超過 30 項只給 30 項（逾期 → 到期近 →
  沒期限），另給 `open_loops_more {count,total,hint}`，開場的「未結（N）」用總數；`ctx todo review` 預設進行中的只給
  `active[{id,text,why}]`、「可能已處理／擱置」最多 20 項（`items_more`），`--all` 才全給。規模 1 萬筆：context 51→33KB、
  review 157→34KB；真資料副本 review 8→2.1KB。只在超過時發生，對拍不受影響。

CLI／MCP（ctx-cli）：

- **`ctx ui` 不搬**：瀏覽器模式（本機 HTTP＋WebSocket）在 Rust 版沒有對應物；`ctx ui` 印一行
  「已停用：請改用 `ctx app`」到 stderr，exit 2。`--port`／`--no-browser` 仍收（不報用法錯）。
- **`ctx app` 改成啟動 Tauri 桌面 App**：依序找 `Repo Context.app`——ctx 同目錄（或 ctx 所在的 .app 包）、
  `/Applications`、`~/Applications`、`target/{release,debug}/bundle/macos/`；找到就 `open <app> --args --spine <d>`
  （spine 找不到就不帶，讓 App 自己問；明確給了錯的 `--spine` 照樣報錯）。找不到 App 時說明怎麼 build
  （`cd desktop && npm install && npm run bundle`），exit 1。`--port` 收但忽略。目前只支援 macOS（Windows 未做、未測）。
- **`ctx timer`**：前景跑 `timer::run_loop`，Ctrl+C 結束（印「timer 已停」、exit 0）。用 `ctrlc` crate：
  跨平台（macOS＋Windows VDI 都要）、只需要「收到中斷 → 送停止訊號給 run_loop」一件事，
  比 signal-hook 少寫平台分支。`--interval` 為相容保留但不再使用（見上面 run_loop），啟動訊息改成
  「睡到下一個排程點，最多 300s 重看一次」。
- **`--help` 的排版是 clap 的**（子命令順序、說明文字照 Python；argparse 與 clap 的版面不同，不對拍）。
  長旗標可縮寫（`infer_long_args`，同 argparse 的 prefix matching）。用法錯誤一律 exit 2（同 argparse）。
- **組名／repo id 有空白時的事件標頭**（2026-10-14，修 bug；Python 也有同樣的問題）：標頭的 token 用空白分隔，
  `group:PM Group` 會被拆成不合法的 token，寫入直接失敗（實測 PM Group 組員的判斷、交接、待辦全部寫不進去）。
  Rust 寫入時把 `group:`／`repo:` 值裡的空白換成 `_`（`spine::token_value`），比對時兩種寫法都認（`spine::same_token`、
  registry 的 `group()`／`repo()` 找不到原名時認換寫過的名字），App 的標籤顯示登記的原名。沒有空白的名字完全不變，
  對拍的 fixture 沒有空白名字，不受影響。
- **讀到壞標頭的錯誤訊息多了位置**（2026-10-14）：照舊整份失敗（同 Python），訊息尾巴多「（spine/events/<檔> 第 N 行；修好這行 spine 才讀得了）」。
- **App 開的 Claude Code 會話自動回報「等你／處理中」**（2026-10-14，Rust 才有）：`ctx hook` 多四個事件
  `stop｜notification｜prompt｜permission｜permission-request`（Notification 依 matcher 分：要你允許／回答＝permission，閒著＝notification；
  `PermissionRequest`＝permission-request，2026-10-16 F-81：寫「Bash：cargo test」這種看得出是哪個工具、做什麼的一句，只記錄、不回決定、提示照常交回 TUI；
  同一分鐘跟著來的 Notification 不蓋掉它；`PreToolUse`／`PostToolUse`＝tool-start／tool-end，2026-10-16 F-82：working＋`tool: {label, since}`
  「處理中：Bash：cargo test」、工具結束就拿掉，`annotate_terms` 算成 `tool: {label, minutes, stalled}`（≥10 分＝可能卡住）；
  PreToolUse 每次工具呼叫都 spawn 一次 `ctx`，不印東西＝不擋），只照環境變數 `REPO_CONTEXT_SESSION_STATUS` 給的路徑寫 `.state/session_status/<sid>.json`
  （沒有環境變數＝不是 App 開的會話，什麼都不做；不印東西、永遠 exit 0）。只由 App 開會話時的 `--settings` 掛上，
  `ctx setup --claude` 不裝這三個 hook（setup 輸出與對拍不變）。
  （2026-10-16，ideation F-80）`Stop` 寫的是 `finished`「這一輪做完了」不是 waiting：做完不等於等你，紅點只留給要你允許／回答；
  App 看過那個會話就呼叫 action `session_seen` 在狀態檔記 `seen: true`（下一個 hook 事件重寫整份、自然消失），
  `workbench::session_attention` 數「等你」與「做完沒看」各幾個，選單列寫「等你 N · 做完 M」、Dock 徽章＝兩者相加。
- **狀態雙通道：agent 自己在終端報的狀態（OSC 7501，F-130，2026-11-18，Rust 才有）**：App 開的 agent 會話，PTY 讀取執行緒
  多經過一個純狀態機（`program_status::Scanner`），輸出原樣往前端送；探詢 `OSC 7501 ; ?` 立刻寫回
  `OSC 7501 ; ?:states=idle,working,done,blocked,error:kinds=permission,question,auth ST`（要比前端 xterm.js 回 DA1 早到，Claude Code 才會送狀態），
  replay 不回。根紀錄的回報寫 `.state/session_status/<sid>.program.json`（**另一個檔**：hook 是別的行程、每次重寫整份 `<sid>.json`，
  同一個檔會互蓋）；狀態沒變不寫。檔案跟 hook 的同形 `{status, text, at, event, source: "program", ts, program{state,kind,app,msg,progress,title}}`；
  對應：working→working、done→finished、blocked+permission→blocked（`event: permission`）、blocked+question／auth／沒寫→waiting、
  error→waiting（`event: stop-failure`）、idle／clear→撤掉這筆（做完／出錯之後的 idle 不撤）。
  hook 寫的 `<sid>.json` **只增**兩個欄位 `source: "hook"`、`ts`（毫秒）；舊檔沒有照讀（`ts` 退回檔案修改時間）。
  優先規則 `session_status::pick_source`：有 hook 就 hook；hook 靜默超過門檻、程式回報在那之後換到不同階段→程式；下一個 hook 事件收回；
  hook 是 exited 一律 hook。新設定：`session.program_status`（預設開；`false`／`off`＝不解析、不回應探詢）、
  `thresholds.program_status_takeover_seconds`（預設 120；不在 DEFAULTS 裡，`config` 輸出與對拍不變）。
  只有 App 開的 agent 會話有（shell 會話、外部終端機開的不讀）；對講（`mailbox`）的 peers／送達判斷仍只看 hook 的檔。
- **會話可以跑在 App 之外：herdr-core 後端（F-128 路線 A，2026-11-18，Rust 才有）**：config 新增 `session.backend: pty | herdr-core`
  （沒設＝`pty`，行為跟以前一樣）、`session.hc_path`（指定 `hc`／`herdr-core` 執行檔；沒設＝PATH 上的 `hc`／`herdr-core` → `~/.local/bin/herdr-core`；
  有設就只用它，指錯了不默默換）、`session.hc_session`（`HC_SESSION`，預設 `ctx`，跟使用者自己的 Herdr 分開）。都不在 DEFAULTS 裡，`config` 輸出與對拍不變。
  設成 herdr-core 但找不到 hc、叫不起來、或在 Windows（named pipe 這次沒做）＝**退回行程內 PTY**，原因放進 `TermManager::backend_status().warning`
  （App 的 `get_state` 多 `session_backend`、會話區畫一行）。`.state/` 新檔：
  `.state/hc_sessions/<sid>.json`（每個 herdr-core 會話一份中繼資料：sid、core 位址、kind、title、origin、scope、scope_repos、task、home_group、started、cwd、agent；
  原子寫入，會話結束就刪）、`.state/session_backend.json`（App 上次開會話清冊時的 `BackendStatus`，`ctx health` 讀）。
  core 裡的終端機帶標籤 `ctx.sid`、`ctx.spine`（spine 路徑的 FNV-1a 短雜湊，12 個十六進位字）、`ctx.kind`。
  App 開時列出這個 spine 的終端機接回：活著的 attach（第一畫面＋1000 行歷史當 replay）、狀態檔留著（`session_status::clear_all_except`）、
  agentmark 重標、sid 接著編；App 關著期間結束的照「結束」處理一次（結束 hook 在 `set_on_exit` 時補發；畫面是 `terminal.read` 留下的字＋一行說明），
  然後 `terminal.rm`。App 結束（`TermManager::shutdown`）只殺行程內 PTY 的會話，herdr-core 的放手不殺、agentmark 與狀態檔都留著。
  OSC 7501 在這條路上由 core 解析、回探詢：我們不跑 Scanner，改吃 core 的 `status` 事件寫同一個 `<sid>.program.json`。
  PTY 後端的 sid 也從 `.state/hc_sessions` 最大的號碼之後編（退回 PTY 的那次不會跟還在 core 裡跑的會話撞名）。`ctx health` 多 `session_backend` 鍵與一行。
- **SIGPIPE 恢復預設**（2026-10-10，ideation N-27）：`ctx … | head` 截斷時安靜結束（exit 141），不再 panic
  「failed printing to stdout: Broken pipe」。Python 的行為是 BrokenPipeError traceback；Unix 指令慣例是安靜結束。
- **沒接住的錯誤**：Python 會印 traceback、exit 1；Rust 印一行「錯誤：<訊息>」到 stderr、exit 1（exit code 相同）。
  例：`collide run <不存在的 cid>`、`append` 不帶 `--dead-letter` 卻被 validator 拒。
- **`ctx search` 不給查詢文字**：Python 因參數被濾掉而 TypeError（traceback、exit 1）；Rust 走 agentapi 的
  `bad_request`「query 不能是空的」（exit 2，`--json` 時是 `{ok:false,...}`）。
- **`collide submit` 不給想法文字**：Python 炸 traceback；Rust 印「錯誤：collide submit 需要想法文字」、exit 1。
- **MCP 工作層缺必填參數**：Python 是 `TypeError` 經 `except Exception` 變 `{ok:false,error:"failed",message:"<fn>() missing 1 required positional argument: 'text'"}`；
  Rust 照抄同一句訊息（不是依賴語言行為），形狀相同。
- **單一 repo 開會話歸到所屬的組**（2026-10-14；Python 沒有）：App 從單一 repo 開 agent 會話時，`term_create` 由
  `home_group_for` 算出的組也交給 `session::build`（`SessionOpts.home_group`）。組裡只有這個 repo＝情境卡就是那個組
  （卡名、`groups/<組>/materials/`、presented 事件的 `group:`）；組裡還有別的 repo＝卡只講這個 repo，但料夾與事件
  掛那個組。之前卡叫「臨時(…)」、落 `groups/adhoc/`、事件只標 `repo:`，跟開場注入（hook 從 cwd 推組）說的範圍不一致。
  CLI `ctx session` 不帶 `home_group`，行為不變，對拍不受影響。
- **App 助手 `assist_plan`／`assist_log`**（2026-10-15，F-63；Python 沒有，新模組 `assist`）：一句話 → 白名單內的步驟，
  每步由引擎驗證（repo／組存在、參數型別、危險標記）；常見說法走本機規則，其他問 config `provider.assist`（沒設＝claude，
  model `provider.models.assist`，沒設＝haiku——不跟 `provider.default` 走，因為 default 常是 mock）。引擎不執行計畫，
  App 照步驟呼叫原本的 action；執行完 `assist_log` 落 presented [assist]。設計見 `docs/APP_ASSISTANT.md`。
- **新增檔案／資料夾 `create_entry`**（2026-10-15，F-65；Python 沒有）：見 `desktop/IPC.md`；不記 spine 事件。
- **MCP `workbench_apply`**（2026-10-15，F-63；Python 沒有）：agent 改工作台設定，跟 App 助手同一份白名單與驗證；
  預設只回預覽、`confirm=true` 才執行；碰到主場外的 repo 要 `cross_scope_ok`；畫面動作只在 App。
  執行走 App 按鈕的同一組 action，落 presented（source agent）。對拍時從 tools/list 拿掉（`MCP_EXTRA_TOOLS`）。
- **使用者畫面 `what_user_sees`**（2026-10-24；Python 沒有，新模組 `screen`）：App 主區換檔、換看法、捲動停 0.5 秒、換分頁或
  右側欄時呼叫 action `screen`，寫 `.state/screen.json`（`{view: {kind: file|workspace, …}, group?, panel?, at}`；跟上次一樣不重寫；
  不發 `workbench://changed`；App 結束時刪掉）。**不自動附進會話**：使用者說「根據畫面」才由 agent 呼叫 MCP `what_user_sees`
  ／CLI `ctx screen [--json]`，回 `summary`、`abs`（可直接讀的絕對路徑）、`same_repo`、`age_seconds`、`hint`。
  不寫 spine 事件。對拍時從 tools/list 拿掉（`MCP_EXTRA_TOOLS`）。
- **會話料：單一 repo 的情境卡**（2026-10-15，#73；Python 沒有）：`session::build` 改用 `context::build_session_card`——
  範圍只有一個 repo 時標題「情境卡 <repo>」、段名「這個 repo／本 repo」、角色換成 repo 管家（`ROLE_PROMPT_SOLO`），
  屬於登記的牌組時多一行「屬於牌組「X」」；開場句改「情境卡＋文件地圖…（repo 現況、…）」。
  CLI `group context`／MCP `group_context` 照舊（`build_context`，跟 Python 一樣）。對拍：會話料檔列允許差異、
  `session --print` 比對前把兩種開場句換成同一個樣子。
- **不讓機器睡**（2026-10-16，ideation F-86；殼才有）：`get_state` 的 `attention` 多 `working`（處理中的會話數），殼 `keep_awake.rs`
  在 >0 時開 `caffeinate -i`、歸零或 App 結束就收；使用者層設定 `keep_awake: false` 關。Windows／Linux 沒做（`sync` 不開）。
  2026-12-05 加手動那一級：狀態列「不休眠」開關（IPC `get_keep_awake`／`set_keep_awake`）開了跑 `caffeinate -dims`，手動優先、
  關掉後還有會話在跑就退回 `-i`；狀態不存檔。兩級都帶 `-w <App pid>`，App 被強制結束時 caffeinate 自己跟著結束。
- **程式化呼叫看得見**（2026-10-16，ideation F-84；Python 沒有）：`ClaudeProvider` 每次 `claude -p`（碰撞判定、ask_repo、
  App 助手、backfill）在 `.state/agent_calls.jsonl` 記一行 `{at, ms, ok, read_only, model}`；`health` 多 `agent_calls`
  （期間次數、今天、平均毫秒、失敗、policy），`ctx health` 與 App 活動分頁各一行並註明「另計額度」。config
  `provider.programmatic: "off"`（裸 `off` 在 YAML 是 false，也認）＝引擎在 spawn 前就拒絕（`Error::External`）；預設 allow。
  mock provider 不記。對拍不受影響（parity 一律 mock）。
- **額度餘光**（2026-10-16，ideation F-83；Python 沒有，新模組 `usage`）：App 開的 Claude Code 會話的 `--settings` 多一條
  `statusLine` → `ctx hook statusline`，從 Claude Code 每輪餵給 statusline 的 JSON 取 `rate_limits.five_hour／seven_day`
  （`used_percentage`，也認 `utilization`；`resets_at` epoch 或 ISO）、`context_window.used_percentage`、`model.display_name`，
  寫 `.state/usage.json`（內容沒變不重寫；原始 payload 留 `.state/usage_raw.json` 查欄位）；`api_state` 帶 `usage`，
  App 狀態列「5h 62%（23:10 重置） · 7d 31%」、≥80% 變琥珀，`ctx health` 也印一行。這條指令不印東西，所以 App 開的會話
  終端沒有 statusline（使用者接受；他機器上原本的 statusline 是 Orca 裝的、也不輸出）。**欄位名照 Orca 的解析器寫，還沒抓過
  真 payload 驗證**（🔗）——第一次真用後看 `usage_raw.json`。
- **額度：剩餘時間＋Codex**（2026-10-28；Python 沒有）：`usage.json` 的視窗多 `resets_at`（epoch 秒）；`usage::read` 讀出來時補
  `resets_in_min`、`age_min`（舊檔沒有 `resets_at` 就只有 `age_min`）。新增 `usage::codex()`：讀 `$CODEX_HOME/sessions`（預設 `~/.codex`）
  最新兩天裡最近改過的 `rollout-*.jsonl` 尾巴 512 KB，取最後一筆 `payload.rate_limits`（`primary／secondary` 依 `window_minutes`
  分成 `five_hour`／`seven_day`，`plan_type` → `plan`），形狀跟 Claude 一樣；檔案大小與修改時間沒變就用快取。`api_state` 多 `codex_usage`，
  `ctx health` 多一行 Codex。不另起 Codex 程序、不打網路（Orca 走 app-server RPC＋後端 API）。App 狀態列
  「Claude 5h 62%（2.5 hr 後重置）· 週 31%（3.2 天後重置）  Codex …」，超過 30 分鐘沒更新變淡、標「N 前」。
  2026-10-30 改寫剩多少：「Claude 5h 剩 38%（2.5 hr 後重置）· 週 剩 69%（3.2 天後重置）」（`ctx health` 同一套）；
  讀出時重置時間已過的視窗多 `expired: true`、寫「已重置」，`warn` 只算還沒重置的視窗。
- **版本看得見**（2026-11-02，F-114；Python 沒有）：`ctx-core/build.rs` 把 build 時的 commit、commit 時間、原始碼目錄寫進執行檔
  （HEAD 動了才重跑）；`ctx --version`＝`ctx 0.2.0 (a37c4b5 2026-11-01 10:30)`（Python 只印版本號，對拍不比這行）；
  action `build_info` 到原始碼目錄問 git（沒裝的 commit、從上次看過的那版到這版多了什麼），App 狀態列畫出來。
- **這組標為已讀 `ack_scope`**（2026-10-15，N-37；Python 沒有）：`.state/seen_scopes.json`（範圍鍵 → 時間），
  `build_state` 藏起該範圍在那之前的一般未讀卡；全域 `last_seen.txt`、`ack`、`unread` 清單都不變。
- **CLI `ctx assist "<一句話>" [--yes]`**（2026-10-15，F-63；Python 沒有）：跟 ⌘K「?」、MCP `workbench_apply` 同一份白名單；
  先印計畫、問 y/N（`--json` 只回計畫不執行、`--yes` 不問），執行走 `workbench_apply`（source cli、人自己下的不受主場限制）；
  畫面動作標「只在 App 做」。
- **claude provider 隔離**（2026-10-15；Python 版沒有）：`ClaudeProvider.build_cmd` 一律加 `--setting-sources project,local --strict-mcp-config`。
  一次性的判定／問答／助手規劃不載使用者層設定（`ctx setup --claude` 裝的 SessionStart／SessionEnd hook 就在那裡）、不掛 MCP，
  不然每次呼叫都被記成「agent 會話結束但沒有交接」灌進收件匣。
- **`read_from` 附 `linked_from`**（2026-10-15，F-69；Python 沒有）：讀到 md 時附上那個 repo 裡連到這份的 md（前 5 則、
  超過另給 `linked_from_total`）；沒有就不加鍵。對拍時拿掉（`strip_rust_only`）。
- **`ctx setup --codex`**（2026-11-14；Python 沒有）：Codex CLI 也掛同一套——`codex mcp add repo-context -- <ctx> mcp`
  （寫進 `~/.codex/config.toml`）、`~/.codex/hooks.json` 加 SessionStart／SessionEnd（形狀跟 Claude Code 的 `hooks` 一樣，
  加在既有項目後面：Codex 的信任紀錄以「事件:第幾組:第幾個」為鍵，插到前面會讓別人的 hook 失去信任）、
  `~/.codex/skills/repo-context/SKILL.md`。各家不同的地方收在 `agentsetup::AgentCli`。
  Codex 的新 hook 要使用者在 `/hooks` 信任後才會跑，setup 不代簽、只提醒；開場 hook 帶 `additionalContextLimit: 0`
  （Codex 預設把 hook 脈絡截到約 2500 token）。`ctx setup` 會順手更新其他已掛過那幾家的 skill；
  `ctx health` 的 `setup.clis` 列各家掛了沒，有裝沒掛會提醒。`--claude` 的輸出與對拍不變。
- **MCP 只讀工具標 `annotations.readOnlyHint`**（2026-11-14；Python 沒有）：where_am_i、context_for、next_work、messages、
  search_knowledge、repo_entry、repo_status、what_user_sees。Codex 對沒標的工具每次都要核准（`codex exec` 直接拒絕），
  實測標了才查得到脈絡；會留痕的（log_decision、handoff、read_from 記引用、ask_repo 另開 agent）不標。對拍時拿掉這個鍵。
- **agent 是哪一家：`config::AgentKind`**（2026-11-14；Python 沒有）：原本用 `mcp == "mcp-config"` 當「是不是 Claude Code」，
  現在是型別（`ClaudeCode`｜`Codex`｜`Other`）：config 的 agent 可以明寫 `kind: claude｜codex｜other`，沒寫就推
  （`mcp: mcp-config`＝Claude Code；指令裡有 `codex`＝Codex）。接續指令（`claude --resume <id>`／`codex resume <id>`）、
  開會話的旗標（Codex 只收 `--model=`）、要不要帶 `--settings` 都從它查。`SessionPlan.claude_code` 改成 `kind`。
  `api_state` 多 `agent_kinds`；會話列多 `agent_kind`。
- **Codex 的會話也算數**（2026-11-14；Python 沒有）：
  - hook 指令多一個選填 `--agent <claude|codex>`（`ctx setup --codex` 掛的會帶）。開場標記檔只有不是 Claude Code 時才多
    `agent` 鍵（Claude Code 的標記檔跟 Python 一字不差）；沒交接就結束的那一行變成 `接續：codex resume <id>（目錄 …）`，
    `hooks::resume_line` 兩種都認、回哪一家，收件匣的「接續補交接」帶 `agent`。
  - `ctx setup --codex` 另外把 App 會話狀態的 hook（Stop、UserPromptSubmit、PermissionRequest、PreToolUse、PostToolUse）
    掛在 `~/.codex/hooks.json`：Claude Code 的是每場會話用 `--settings` 單獨帶，Codex 沒有這種檔、新 hook 又要信任，
    只能掛使用者層；不是 App 開的會話沒有 `REPO_CONTEXT_SESSION_STATUS`，這幾個 hook 直接結束。狀態檔多選填的 `agent`。
  - 過去的會話（`history::past_sessions`）併入 Codex 的紀錄（`codex_sessions`：`$CODEX_HOME/sessions/**/rollout-*.jsonl`
    第一行的 `cwd` 在範圍內才讀；`codex exec` 與子 agent 不列；標題讀 `session_index.jsonl`），每筆多 `agent`、`resume`。
    `ctx sessions`、App「過去的會話」、`ctx relay answer`（接回留下交接的那場）都跟著有。
  - 還沒做：程式化呼叫（ask_repo、助手、碰撞判定）仍是 `claude -p`。逐字稿、`--digest`、backfill、分岔見下一條（F-134）。
- **過去的會話的正規化層與全文搜尋**（F-134，2026-11-18；Rust 才有，新模組 `convo`）：
  - 兩家各一個掃描器（`convo::Scanner`：`claude::ClaudeScanner` 讀 `~/.claude/projects`、`codex::CodexScanner` 讀
    `$CODEX_HOME/sessions`），產出同一種 `convo::Session`（`agent: AgentKind`、id、cwd、開始時間、標題、第一句、最後回覆、分支、
    `origin: Interactive｜Programmatic｜Subagent`）與 `convo::Item`（`Message`：角色 `User｜Assistant｜Thinking｜Tool｜Compact`、
    時間、文字；工具只有名稱、類別 `ToolAction::Shell｜Edit｜Other` 與一行摘要；另有 `ToolResult`、`Title`）。讀訊息一律逐行串流
    （`convo::Lines`），不整份讀進記憶體。`transcript.rs`、`codex_sessions.rs` 併進 `convo::claude`／`convo::codex`
    （`ctx_core::transcript` 仍是 `convo::claude` 的別名）。過去的會話清單、時間軸／交接包、backfill 都改走這一層；
    Claude Code 的輸出不變（`timeline` 測試留著舊的分類程式當規格，新舊路徑對同一份逐字稿 JSON 相同）。
  - Codex 的訊息只讀 `response_item`（`message`、`reasoning` 的摘要、`function_call`／`custom_tool_call`／`local_shell_call`／
    `web_search_call` 與各自的 `*_output`）與頂層 `compacted`；`event_msg` 的 `user_message`／`agent_message`／`item_completed`
    是同一件事的另一份，不讀（照 Codex 的 rollout 政策，兩種歷史模式都一定存 `response_item`）。0.169 的工具多半是
    `custom_tool_call` 的 `exec`（一段 JS）：每個 `tools.X(` 算一次，`exec_command` 取 `cmd`、`apply_patch` 取動到的檔。
  - Codex 現在也有：逐字稿（App「過去的會話」的「逐字稿」、`session_transcript` 多 `agent` 參數與回傳欄）、交接包
    （`ctx sessions --digest <id>` 兩家都找，Claude Code 先；回傳多 `agent`）、分岔（`codex fork <id>`，`term_create` 帶
    `agent: codex`＋`fork: true`）、backfill（scan 也列 Codex 的互動會話，`codex exec`／子 agent 不列；那幾筆 JSON 多
    `"agent": "codex"`，Claude Code 的不變；抽出的 `sessions/<sid>.json`、彙整候選的項目、彙整 prompt 的會話標題都只對 Codex
    多一個標記；收下的事件內文寫「（回填自 <日期> Codex 會話 <sid 前 8 碼>）」，Claude Code 的一字不差）。
    對拍的 fixture 裡沒有 Codex 的紀錄（`HOME` 是暫存目錄），所以沒有新的允許差異。
  - backfill 讀 Claude Code 逐字稿改成逐行串流（以前整份讀進記憶體再切行），結果相同。
  - **會話全文搜尋 `ctx sessions --grep <文字>`**（`--json`、`--limit`、範圍旗標同 `ctx sessions`）：每場一筆，
    `agent`、`id`、`title`、`repo`、`cwd`、`branch`、`started`、`updated`、`role`（命中的那則是誰說的）、`at`、`snippet`、
    `hits`、`resume`、`path`；`--json` 另有 `index`（庫裡幾場、各家幾場、訊息數、這次讀了幾份、只讀新增部分的幾份）。
    App 是 action `session_grep`、⌘K「&」前綴。MCP 沒有加工具。
  - 索引在 **`.state/sessions.db`**（新檔，跟 `knowledge.db` 分開；SQLite＋FTS5，`PRAGMA user_version`＝
    `convo::index::DB_SCHEMA_VERSION`，不符整個重建）：`files`（每份逐字稿的大小、mtime、讀到的位元組、略過的理由）、
    `sessions`、`messages`＋`messages_fts`（`tokenize='trigram'`）。只收 cwd 在登記的 repo 底下的互動會話，只存你說的、
    回覆、工具摘要（思考、工具結果、壓縮摘要不存），每則最多 2 萬字；寫進庫之前每段文字都過 `redact::redact_secrets`，
    片段從遮蔽後的文字切。查詢時增量更新：大小與 mtime 沒變＝不讀；變大＝從上次讀到的位元組往下讀完整的行；變小＝整份重讀；
    登記變了就重新歸屬、移出登記的整場刪掉。多行程與壞掉時的紀律同 `knowledge.db`（WAL、busy 3 秒、一份檔一個寫入交易、
    交易裡再看一次、拿不到鎖就照現有的查、壞了刪掉重建一次）。
  - 中文：trigram 對三個字元以上的詞走索引（`MATCH`）；一兩個字的詞 trigram 查不到，改用同一張表的 `LIKE`（SQLite 退回
    逐列比對）。實測（真資料 113 場、1.9 萬則、db 23 MB）：兩字詞（「索引」「登入」）20 ms、三字以上與英文 10 ms，都搜得到。
- **spine 靜態入口 `ctx home sync [--check]`**（2026-11-18，F-132；Python 沒有，新模組 `home`）：由 registry 生成三種 spine 檔——
  `AGENTS.md`（工作台是什麼、有 MCP 用哪些工具、沒有就 `ctx … --json`、每組一行指向它的清單、`registry.yaml`／`config.yaml`
  是資料來源；上限 60 行，組超過 15 個只留名稱與數目，再放不下就幾組併一行）、`CLAUDE.md`（一行 `@AGENTS.md`）、
  `groups/<組>/REPOS.md`（每個 repo 一行：名片或類別、本機路徑、`Clone from <remote> if missing.`、由類別推的提示；
  沒分組的放 `groups/_ungrouped/REPOS.md`）。remote 用 `upstream`（`owner/repo` 補成 GitHub URL），沒有就讀
  `git remote get-url origin`（URL 裡的帳密拿掉；讀不到就不寫）。每個生成檔第一行是 `home::MARKER`；檔案在、沒有標記＝手寫的，
  不覆蓋、回報衝突（`--check` 與 sync 都 exit 1）。組刪了／改名了，舊的生成檔帶標記才刪（資料夾空了才收掉）。
  `--check` 不寫，有過期或衝突就 exit 1；`--json` 回 `{ok, files:[{path, status}], conflicts}`（sync：written｜unchanged｜removed｜conflict）
  或 `{ok, check, up_to_date, stale, conflicts, files}`（check：create｜update｜remove｜unchanged｜conflict）。
  自動重生（`home::sync_quiet`，失敗只寫 stderr）：`ops::call` 成功之後（CLI／工作台／MCP 的 registry、組、名片、類別寫入都經過它，
  含 `workbench_apply`）、工作台的 reorder／group_add_folder／register_repos、`registry scan --apply`（CLI 與 MCP）、`spawn`、
  `ctx setup` 結束時（不印在 stdout）。組改名的 `moved_dir`、刪組的 `kept_dir` 不把「只有生成的 REPOS.md」的資料夾算成有料
  （跟 Python 的輸出一致）。`ctx health` 多 `home` 鍵（`stale`、`conflicts`；CLI 才接，引擎的 `health()` 不跑——App 的 build_state 每次都呼叫它），有就印一行叫你跑 `ctx home sync`。
  對拍時這幾個檔列為允許差異（`HOME_FILES_WHY`）。
- **工作台 skill（`<spine>/skills/<名稱>/`）**（2026-11-18，F-133；Python 沒有，模組 `shared_skills`）：教 agent 用本工具的 skill，
  **只在納管 repo 用得到、不發成檔案**（使用者 2026-11-18 定；早上那版發到使用者層，同日改掉）。漸進揭露三層：
  ① SessionStart hook 在納管 repo 的會話（`where_am_i` 有 repo）於開場注入後面接「## 工作台 skill」段（`shared_skills::opening`：
  每個一行「- 名稱：description」，說明截 100 字、最多 12 個，再多併成一行；不算進 `START_BUDGET`；spine 沒有可用的 skill＝開場一字不差，
  對拍不加允許差異）；不在納管 repo＝hook 照舊不輸出。Claude Code 的 SessionStart 沒設 matcher，壓縮後（source=compact）也會再注入。
  ② MCP `skill_get`（唯讀；`name` 省略＝清單，`{skills:[{name,description,files,ignored?}],hint}`）與 `ctx skill [<名稱>] [--file] [--cwd]`：
  回 `{name,file,text,files,dir}`；③ 帶 `file` 讀附檔。②③ 都經 `agentapi::skill_get`，**cwd 不在任何登記的 repo 就拒絕（not_found）**。
  只讀掃描時列出的檔（不跟指到 skill 資料夾外、指到資料夾、壞掉的 symlink；`..` 讀不到）；非 UTF-8 回錯誤並給絕對路徑。
  名稱小寫英數與 `-`（≤ 64 字）、要有 `SKILL.md`、`repo-context` 保留；`skills/<名稱>` 本身是 symlink、單檔 > 1 MB、整個 > 5 MB、
  > 1000 個檔都整個略過，`ctx health` 的 `setup.shared_skills.skipped` 列出（`{name,reason}`）並印一行。
  收回舊版：`ctx setup`（含沒點名、之前掛過的那幾家）與 App 的 `update_skill` 在內建 skill 之後，`<cli home>/skills/` 有帶本 spine
  `.ctx-managed` 標記的資料夾才多一步 `Step::RetireSharedSkills` 把它們刪掉（使用者自己的、別的 spine 的不動）；沒有就不多一步，
  setup 輸出跟 Python 一字不差。`ctx health` 的 `setup.shared_skills.retired`（`[{cli,label,names}]`）有就印一行叫你跑 setup。
  spine 的 `AGENTS.md` 有工作台 skill 時多「工作台 skill」段（每個一行：名稱＋description 截 60 字，最多 12 行，再多併成「另 N 個」），
  仍守 60 行；沒有就不出現。
- **內建 skill 精簡版**（2026-11-18，Rust 才改）：`crates/ctx-core/src/assets/SKILL.md`（`ctx setup` 裝到 `~/.claude/skills`、
  `~/.codex/skills` 的 `repo-context`，`ctx instructions` 印的也是它）從 146 行縮到約 30 行：只留工作節奏、範圍規則、沒掛 MCP 的退路，
  並寫明「不在登記的 repo 裡用不到」。它裝在使用者層，沒納管的地方也看得到，所以工具知識的細節搬進 spine 的工作台 skill
  （`cross-repo-research`、`pick-up-work`…），各工具的用法留在 MCP 工具說明。對拍的 `instructions` 不比內容、只比 exit code；
  內容由 `test_instructions_print_skill_without_frontmatter` 把關（必要的工具名都在、≤ 40 行）。
- **多台電腦共用 spine：號段與分檔**（2026-12-23，Rust 才有；設計 `docs/MULTI_MACHINE.md`）：spine 根目錄有 `machines.yaml` 才啟用，
  沒有＝寫出的位元組、編號、檔名都跟以前一樣。啟用後 0 號機不變；其他電腦的 `id:<日>-<前綴><N>`、`#N` 從 `slot×10000＋1` 起，
  事件寫 `spine/events/<日>.<電腦名>.md`（讀取取檔名前 10 個字當日期，同一天多個檔依時間穩定排序）。這台沒報到＝寫入被拒（`failed`）、讀取照常。
  「這台是誰」在 `~/.config/repo-context/config.json` 的 `machines: {<spine 路徑>: <名字>}`，測試用副本可用環境變數 `REPOCTX_MACHINE`。
  指令 `ctx machine init／join／list`。`ctx lint` 多「編號重複」（沒啟用也查；待辦延期重寫同號、碰撞沿用同 id 不算）。
  macOS：單元／整合測試過；Ubuntu、Windows 看 CI；真的 spine 還沒啟用。
- **配號與寫入在同一把鎖裡**（2026-12-23，Rust 才改）：判斷、待辦、對講、標準、碰撞都走 `spine::append_numbered`。
  Python 版（與之前的 Rust 版）先看下一號、再上鎖寫，好幾個 agent 同時寫會拿到同一號（24 個同時寫只有 8 個不同編號）。單一行程依序寫時結果相同。
  整份 spine 在鎖外讀，進鎖後只補讀大小或時間變了的事件檔，持鎖時間不會跟著 spine 變大；等鎖每 5 ms 看一次（Python 版 50 ms）。
  鎖檔協定沒變；Windows 上建鎖檔回「存取被拒」（前一個持鎖者剛刪、系統還沒收完）也當成有人佔著，等到逾時還是它才回錯（2026-12-25）。
