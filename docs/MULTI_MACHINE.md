# 多台電腦安全共用 spine，與 ctx 跨平台

> 2026-12-23 設計，分階段實作中（進度見 §7）。做完一階段回來更新「進度」；全部做完後把合約收進 `RUST_PORTING.md`、用法收進 README，刪掉這份。

## 1. 目標與底線

**目標**：同一個人在幾台電腦（Mac、Ubuntu／WSL、Windows）輪流或同時用同一份 spine，判斷、待辦、交接一筆不少、編號不重複。
先做 `ctx`（CLI＋MCP＋hooks）；桌面 App 維持只做 macOS。

**底線：Mac 的使用與開發不能受影響。** 具體是四條，任何一條不過就不合併：

1. **沒啟用＝跟現在一樣。** spine 沒有 `machines.yaml` 時，寫出的位元組、編號、檔名、commit 時機都不變（與 Python 版的對拍照過）。
2. **啟用後，Mac 是 0 號機**，編號與檔名仍然跟現在一樣；既有資料不搬、不改號。
3. **不讓人等網路。** 連一次 GitHub 約 2.2 秒，所以 fetch／push 一律在背景，hook 不等它。
4. **速度有上限**（§6），新舊兩版在同一份 spine 副本上比過才算過。

不做：多人共用、即時同步、同步「已讀」與正在跑的會話、同步會話逐字稿、App 上 Windows／Linux。

## 2. 現在會出什麼事（2026-12-23 用兩份 clone 實測）

| 問題 | 原因 | 後果 |
|---|---|---|
| 編號重複 | 判斷 `<日>-d<N>` 與待辦 `#N` 都取「本機看到的下一號」 | 兩台各開一個 `#1`，讀回只剩一筆 |
| 合併衝突 | 兩台寫同一個 `spine/events/<日>.md` 的尾巴 | `git pull` 停在衝突 |
| 自動合併也不行 | `merge=union` 會把兩邊相同的標頭併成一行 | 不報錯，但內文接到別人的標頭底下 |
| push 失敗沒人知道 | 會話結束的背景 push 不看結果，也從來不 pull | 兩台越差越遠 |
| 換機器路徑失效 | registry 存絕對路徑 | 使用者名稱不同就整批找不到 |
| 生成檔互相覆蓋 | `REPOS.md`、`.mcp.json` 寫著本機絕對路徑又進 git | 每台都改一次，一直衝突 |

## 3. 設計

### 3.1 每台電腦一個號段

spine 根目錄加 `machines.yaml`（進 git）：

```yaml
machines:
  - {name: mac, slot: 0}
  - {name: wsl, slot: 1}
```

- 編號從 `slot × 10000 + 1` 開始找。0 號機照舊（`#372`、`2026-12-23-d17`）；1 號機是 `#10001`、`2026-12-23-d10001`。
- 判斷、對講、標準、待辦用同一條規則。待辦的「目前最大號」只看自己號段裡的。碰撞的 `-a…-z` 只給 0 號機，其他機器用既有的 `-z<N>` 寫法加號段。
- **為什麼用數字，不用 `#w12` 這種前綴**：待辦的文法只收 `#數字`，而一行不合文法就整份 spine 讀不了。沒升級的舊版碰到前綴會直接壞掉，碰到大數字不會。
- 待辦目前三個月用到三百多號，一個號段一萬夠用好幾年。用完會直接回錯、不會跑進別台的號段；`ctx machine list` 看得到各台編到幾號。

**這台是誰**記在使用者層設定 `~/.config/repo-context/config.json`，以 spine 路徑為鍵（同一台可以有好幾份 spine）。
不放 `.state/`：那裡是可以隨時刪掉重算的快取。測試用的副本以環境變數 `REPOCTX_MACHINE` 指定。

**沒報到就不能寫**：spine 有 `machines.yaml`、但這台沒有身分時，寫入回錯並說怎麼報到；讀取照常。
不默認當 0 號機，否則新電腦會直接跟 Mac 撞號。

### 3.2 每台電腦寫自己的檔

- 0 號機：`spine/events/2026-12-23.md`（不變）。其他：`spine/events/2026-12-23.<name>.md`。
- 一個檔只有一台會寫，所以 git 合併不會碰到同一段文字。
- 讀取：日期取檔名前 10 個字；同一天有好幾個檔才依時間穩定排序，只有一個檔時照檔內順序。時間是各台的當地時間，跨時區時順序可能不準。
- 「未讀」是跟上次看過的時間比：別台較早寫、較晚才同步進來的事件不會算未讀（判斷、待辦、交接本身都看得到）。階段 3 一起處理。
- App 的檔案監看認 `.md` 結尾，新檔名不用改就看得到。

### 3.3 其他會打架的檔

| 檔 | 做法 |
|---|---|
| `registry.yaml` 的路徑 | 家目錄底下的改寫成 `~/…`（引擎本來就會展開）。放在別處的，在使用者層設定用 `paths: {<repo id>: <路徑>}` 蓋掉 |
| 這台沒有 clone 的 repo | 標「這台沒有」，不算路徑失效的紅字 |
| `AGENTS.md`、`CLAUDE.md`、`groups/*/REPOS.md`、`.mcp.json` | 都能重新生成，啟用後改成不進 git，每台自己產生。內容照舊用絕對路徑 |
| `refs/cites.jsonl` | 一行一筆、順序不重要，設 `merge=union` |
| `registry.yaml`、`config.yaml`、組筆記同時改 | 不自動猜：退回合併前的樣子，請人處理 |

### 3.4 `ctx sync`

```
1. 持鎖：commit 本機變更
2. 放鎖：git fetch
3. 持鎖：能快轉就快轉，不然 merge；衝突就 merge --abort
4. 放鎖：git push；被拒（別台剛推）就回到 2，最多 3 次
```

- **網路動作不持鎖**：寫入等鎖最多 10 秒，持鎖連網會讓 agent 的留痕失敗。
- 用 merge，不用 rebase：不改寫已經存在的 commit。
- 發現進行到一半的合併（不是自己做的）就停下來回報，不碰它。不 force push、不 stash。
- 結果寫 `.state/sync.json`；`ctx health` 列出上次成功時間、領先／落後幾筆、卡在什麼。

**什麼時候跑**（只在啟用後）：

| 時機 | 做什麼 |
|---|---|
| 會話開場 | 背景跑一次；3 分鐘內跑過就略過 |
| 會話結束 | 背景跑一次，取代現在「距上次 commit 滿 6 小時才 commit＋push」 |
| 手動 | `ctx sync`，等它做完並印結果 |

開場不等網路，所以第一眼可能還是舊的。同步進這個 repo 的新交接時，App 開的會話在下一個 hook 補一句；
不是 App 開的會話，要等 agent 下次呼叫 `context_for` 才看得到。換機器後想確定是最新的，先跑一次 `ctx sync`。

### 3.5 指令

```bash
ctx machine init mac          # 在主力機跑一次：建 machines.yaml、路徑改 ~/、生成檔移出 git。先印計畫，--apply 才做
ctx machine join wsl          # 在新電腦 clone 後跑：領下一個號段、push、產生這台的生成檔
ctx machine list              # 有哪幾台、各用到幾號
ctx sync                      # 立刻同步
```

- 兩台同時 `join`：號段以 push 成功為準，被拒就重抓、改領下一個。
- `ctx setup` 發現 spine 有 `machines.yaml` 而這台沒報到，直接提示跑 `join`。

### 3.6 舊版混用

舊版讀得了新資料（Rust 現行版與 Python 版都實測過），但**會寫錯號**：看到 `#10001` 就接著開 `#10002`。

- `machine init`／`join` 會提醒：每台先升級，並重開 agent 會話（開著的會話還掛著舊的 `ctx mcp`）。
- `ctx lint` 加一條「編號重複」，沒啟用的 spine 也檢查。

### 3.7 退回

刪掉 `machines.yaml` 就回到單機寫法。已寫的 `<日>.<name>.md` 與大編號照樣讀得到；只是之後的待辦會從最大號接下去。

## 4. 隱私

clone 就是拿到整份 spine 的歷史。公司電腦建議用 `ctx init` 另建一份，不要共用私人的那份。

## 5. ctx 跨平台

**現況**（2026-12-23）：Ubuntu 進了 CI，引擎與 CLI 的測試第一次跑就全過；真的 agent 會話還沒在 Ubuntu 上走過。
Windows 從 2026-11-18（herdr-core 後端）起編譯失敗，已修；測試全過，但略過兩項還沒做的：判斷程序是否活著、repo 狀態卡的「正在跑的程序」。
真的 agent 會話與 hook 還沒在 Windows 上走過。

| 平台 | 要做的 | 完成的樣子 |
|---|---|---|
| Ubuntu／WSL | CI 加一個 job 跑 `ctx-core`、`ctx-cli` 的測試，修跑出來的問題 | 真的 Claude Code 走完「開場 → 記判斷 → 交接」 |
| Windows 原生 | ~~修編譯~~、~~`canonicalize` 帶出的 `\\?\` 前綴~~（完成）；`pid_alive` 現在一律回 true；hook 指令實測 | 同上 |

**停損**：Windows 編譯修好後，如果測試還一直冒出系統差異，就在 README 寫明「Windows 請用 WSL2」，只保留編譯檢查。

**不影響 Mac 開發的規則**

- 平台差異放在 `cfg` 分支，集中在已經有分支的檔（`exe.rs`、`fsutil.rs`、`term.rs`、`session.rs`、`agentmark.rs`）；不改 macOS 那一支的行為。
- 新依賴只能掛在 `[target.'cfg(windows)'.dependencies]` 這類條件下，Mac 不編譯。
- 本機的 `scripts/check.sh` 不加跨平台編譯；Ubuntu／Windows 只在 CI 跑，跟 macOS 的 job 平行、不擋它。
- 開發 Mac 功能時不需要同時做完別的平台，照舊註明「Windows／Ubuntu 沒測」即可。

## 6. Mac 速度上限

基準：2026-12-23，已安裝版 `13e3e59`，真 spine 的副本（2,345 筆事件、83 個檔），中位數。

| 動作 | 現在 | 上限 |
|---|---|---|
| SessionStart hook | 164 ms | 180 ms |
| SessionEnd hook | 40 ms | 50 ms |
| `ctx log`／`ctx todo add` | 13 ms | 16 ms |
| `ctx loops` | 11 ms | 14 ms |
| `ctx context` | 139 ms | 155 ms |
| `scripts/check.sh` | 約 10 分鐘（腳本註解；這次沒重量） | 最多多 30 秒 |

量法：新舊兩版 release 在同一份副本上輪流跑，各至少 9 次；啟用與沒啟用都量。

## 7. 階段

| 階段 | 內容 | 驗收 | 進度 |
|---|---|---|---|
| 0 | CI 回到綠燈：macOS 的 `json_output_shapes`（CI 上 `msg list` 形狀不同、本機會過）、Windows 編譯、加 Ubuntu job | 三個 job 的結果都看得懂；Mac 的 job 沒變慢 | 完成（2026-12-23，`8c4d655`）：macOS 758、Ubuntu 731、Windows 706 項全過。macOS 紅燈的原因是測試吃到 App 會話的環境變數，不是產品問題 |
| 1 | 機器身分、號段、分檔讀寫、`lint` 查重複編號 | 兩份 clone 同一天各寫 50 筆，合併後 100 筆都在、編號不重複；沒啟用時對拍全過；§6 過 | 完成（2026-12-23）：兩份 clone 各 50 筆合併後都在；另外修掉同一台多個 agent 同時寫會撞號的舊 bug；新舊版輪流量，各項差距 0.4 ms 內；對拍 153 項過。真 spine 沒啟用 |
| 2 | 路徑改 `~/`、這台的路徑覆寫、生成檔移出 git | 換一個家目錄，`ctx where`、`context`、`resolve` 都對；兩台輪流改 registry 不因生成檔衝突 | 未開始 |
| 3 | `ctx sync` 與開場、收尾的背景同步 | 斷網、push 被拒、registry 衝突、同步到一半被砍，資料都不掉且 `health` 說得出原因；§6 過 | 未開始 |
| 4 | 真機：Mac＋一台 Ubuntu／WSL 用一週，再試 Windows 原生 | 交接兩邊都看得到；`ctx lint` 沒有重複編號 | 未開始 |

每一階段各自能停：做完階段 1、2，就算沒有自動同步，手動 `git pull`／`push` 也是安全的。
**真的 spine 到階段 4 才啟用**，之前都用副本；啟用前先推一份備份分支。
