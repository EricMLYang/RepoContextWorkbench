# docs

| 文件 | 內容 | 什麼時候看 |
|---|---|---|
| `VISION.md` | 一開始的目的、現在的定義、核心概念與護欄、走到哪、接下來的方向 | 判斷要不要做某個功能、排優先序之前 |
| `DEVELOPMENT.md` | 寫程式的準則：分層、Rust／Tauri／React／MCP 重點、測試、資訊安全、開源缺口 | 寫程式之前 |
| `RUST_PORTING.md` | Python → Rust 的搬遷規約、合約、每一條刻意差異（合併回 main 後縮成「合約」一節） | 改到 spine／registry／CLI／MCP 的格式時 |
| `TESTING.md` | 要人點才測得到的手動測試清單（GUI、選單列、通知、互動式會話），每項分 macOS／Windows | 裝上新版後實測、合併回 main 之前 |
| `UIUX_REVIEW.md` | App 的 UI/UX 檢討（內容待補） | 檢討畫面與互動、排前端體驗改進之前 |
| `REPO_CLASSES.md` | repo 六類（程式／領域 Agent／數據探索／文件・PM／知識／參考）：怎麼分、第一版做了什麼、之後要加的共同限制 | 替某類 repo 加行為或限制之前 |
| `APP_ASSISTANT.md` | App 助手設計：一句話 → 計畫 → 確認 → 走同一組 action 改設定（換組、標籤…） | 做助手或開放設定類 MCP 工具之前 |
| `TECH_FOUNDATION_PLAN.md` | 技術基礎升級的開發規劃：spine 靜態入口、狀態雙通道、會話跑在 App 之外、索引換 SQLite、合約生成；每階段的做法、驗收、要使用者決定的 | 開始做其中任何一階段之前；做完一階段回來更新進度 |
| `MULTI_MACHINE.md` | 設計稿：多台電腦共用 spine（號段、分檔、`ctx sync`）與 ctx 跨平台；Mac 不受影響的底線與速度上限、分階段驗收 | 改到事件編號、事件檔名、spine 的 git 同步，或做 Ubuntu／Windows 支援之前 |
| `ideation/` | 構想池（`backlog.md`）、對標（`benchmarks.md`）、非功能基準（`baseline.md`）、最近一輪盤點（`rounds/`） | 跑 pm-ideation、挑下一個要做的功能時 |

IPC 合約在 `../desktop/IPC.md`；硬規定在 `../AGENTS.md`。

慣例：這裡只放**往後還會用到**的文件。單次檢討、落地記錄、截圖寫完就收斂回上面幾份，原始過程留在 git 歷史。
