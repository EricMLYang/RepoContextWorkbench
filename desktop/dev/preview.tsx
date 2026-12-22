/**
 * 畫面預覽（開發用，不進 App）：真的 App 元件＋固定的假資料，用網址 `?scene=` 選場景。
 * 給沒辦法開 App 實測時（使用者的 App 開著）用 headless 瀏覽器截圖看排版：
 *   npx vite --port 5199  →  http://localhost:5199/dev/preview.html?scene=editor
 * 場景：workspace（工作區＋右欄變更頁）、editor（md 分割編輯）、code（程式碼上色＋尋找）、
 *       assist（⌘K 請助手的計畫）、assist-empty（只打「?」）、tree-new（檔案樹新增檔案的輸入列）、retro-form（判斷回顧「記結果…」表單）、
 *       panel-info（右欄資訊頁）、term-menu（終端列的「⋯」）、md-view（md 預覽＋反向連結）、
 *       edit-find（編輯中的尋找取代）、no-session（沒有會話、所有 repo）、palette（一般搜尋）、composer（請 Agent 分析想法）、
 *       rename（檔案樹 F2 改名）、tablist（開啟的檔案清單）
 * R37：transcript（逐字稿）、commands（插入 /指令）、prompts（常用 prompt）、auto-continue（自動繼續）、
 *       launch-opts（開會話的權限／模型／worktree）、panel-extras（右欄 Worktree＋GitHub）、commits（最近的 commit＋差異）、
 *       csv（表格預覽）、gauges（會話列小量表與出錯中斷）
 * F-127：decide（要你決定，3 張）、decide-answered（回答後＋升級建議）、decide-empty（沒有卡）、decide-many（12 張）、
 *       auto-list（回答、放行與標準面板）、steward-dialog（開總管會話）、
 *       decide-irreversible（聚焦不可逆的 push 卡）、decide-legacy（聚焦沒有選項的舊交接卡，交接全文展開）
 */
import { createRoot } from "react-dom/client";
import "../src/styles.css";
import type { Backend, TermStream } from "../src/api/backend";
import { App } from "../src/App";
import { EMPTY_SCAN, EMPTY_STATE, WorkbenchStore } from "../src/store/store";

const scene = new URLSearchParams(location.search).get("scene") || "workspace";
localStorage.clear();
const put = (k: string, v: unknown) => localStorage.setItem("workbench:" + k, JSON.stringify(v));

const NOTES = `# 夜間迭代筆記

## 待辦
- [x] UI/UX 檢討落地
- [ ] 重裝 App 實測
  - [ ] 分割編輯

## 程式碼
\`\`\`rust
fn main() {
    let s = "hello"; // 註解
    println!("{s} {}", 42);
}
\`\`\`

| 項目 | 狀態 |
| --- | --- |
| 助手 | 完成 |
`;
const RS = `//! 範例
use std::path::Path;

/// 讀一個檔
pub fn read(p: &Path) -> Result<String, std::io::Error> {
    let text = std::fs::read_to_string(p)?; /* 區塊
    註解 */
    Ok(format!("{} bytes: {}", text.len(), 'a'))
}
`;
const files: Record<string, string> = {
  "docs/notes.md": NOTES,
  "src/main.rs": RS,
  "README.md": "# repo-a\n",
  "data/users.csv":
    'id,name,note,joined\n1,王小明,"說""好""，\n第二行",2026-10-01\n2,Alice,"a, b",2026-10-02\n3,Bob,,2026-10-03\n',
};

const term = {
  sid: "t1",
  title: "claude · repo-a",
  alive: true,
  kind: "agent",
  origin: null,
  scope: "repo-a",
  scope_repos: ["repo-a"],
  started: "2026-10-15 01:00",
  task: "整理 UI",
  report: null,
  report_basis: "",
  // F-80：做完一輪、還沒看（亮綠點、牌組「1 個做完沒看」）
  agent_status: { status: "finished", text: "這一輪做完了", at: "01:30", event: "stop" },
  home_group: "產品開發",
  // F-71：Claude Code 取的標題＋最後回覆
  ai_title: "整理登入頁的 UI",
  last_reply: "改好了：按鈕對齊、錯誤訊息改成紅字。要我順便補測試嗎？",
  // F-97／F-98／F-100／F-101／F-102（R37）
  claude_session: "8d110180-5810",
  resume_cwd: "/Users/me/repo-a",
  context_pct: 84,
  model: "Opus",
  subagents: 2,
  cache_cold: false,
  auto_continue: { prompt: "照計畫做下一步", max: 3, count: 1 },
};
const card = (key: string, kind: string, title: string) => ({
  key,
  kind,
  lane: "scope",
  scope_kind: "repo",
  scope_label: "repo-a",
  scope_repos: ["repo-a"],
  time: "01:00",
  date: "2026-10-15",
  title,
  lines: [],
  actions: [],
});
const state = {
  ...EMPTY_STATE,
  repos: ["repo-a", "repo-b"],
  groups: [{ name: "產品開發", members: ["repo-a", "repo-b"], goal: "把登入做完", goal_at: "" }],
  tiers: { "repo-a": "active", "repo-b": "active" },
  tags: { "repo-a": ["開發"], "repo-b": [] },
  agents: ["claude"],
  // F-83：額度餘光（狀態列右下）
  usage: {
    at: "2026-10-16 20:50",
    five_hour: { used: 62, resets: "23:10", resets_in_min: 150 },
    seven_day: { used: 31, resets: "10-20 09:00", resets_in_min: 4608 },
    context: 41,
    model: "Opus",
    warn: false,
    age_min: 3,
  },
  codex_usage: {
    at: "2026-10-16 19:10",
    five_hour: { used: 3, resets: "23:56", resets_in_min: 186 },
    seven_day: { used: 0, resets: "10-22 14:56", resets_in_min: 8526 },
    plan: "plus",
    warn: false,
    age_min: 100,
  },
  terms: [
    term,
    {
      ...term,
      sid: "t2",
      alive: false,
      ai_title: "快取改成分片",
      last_reply: null,
      agent_status: { status: "exited", text: "程序已結束", at: "00:40", event: "exit" },
      claude_session: "02908d1e-7843",
      resume_cwd: "/Users/me/repo-a",
    },
    {
      // F-81／F-85：要你允許工具（紅點、「回答…」）
      ...term,
      sid: "t3",
      ai_title: "補登入頁測試",
      last_reply: null,
      agent_status: {
        status: "blocked",
        text: "Bash：rm -rf dist",
        at: "01:40",
        event: "permission",
      },
    },
    {
      // F-82：處理中、跑超過 10 分（可能卡住）
      ...term,
      sid: "t4",
      ai_title: "重構快取層",
      last_reply: null,
      agent_status: {
        status: "working",
        text: "處理中：Bash：cargo build",
        at: "01:20",
        event: "tool-start",
      },
      tool: { label: "Bash：cargo build", minutes: 12, stalled: true },
      context_pct: 37,
      subagents: 0,
      // F-121 對講：這場在等別的 repo 的 agent 回覆
      talk: {
        label: "等 draftagent 回覆",
        waiting: true,
        lines: ["→ draftagent（01:18，已送到）：MCP 多一個 limit 參數，介面見 docs/IPC.md"],
      },
      auto_continue: null,
    },
    {
      // F-99：這一輪出錯中斷（StopFailure）＋F-100 快取已冷
      ...term,
      sid: "t5",
      ai_title: "寫遷移腳本",
      last_reply: null,
      agent_status: {
        status: "waiting",
        text: "這一輪出錯中斷：5-hour limit reached",
        at: "00:10",
        event: "stop-failure",
      },
      context_pct: 12,
      subagents: 0,
      cache_cold: true,
      auto_continue: null,
    },
  ],
  cards: [
    {
      ...card("repeat:x", "repeat", "你在 53 場會話裡都講了「git add commit push」"),
      lines: ["變成標準後，agent 開場就會看到、交接時要回報有沒有做到（10 個 repo 講過）"],
      actions: [
        { label: "變成標準…", action: "standard_adopt", payload: {}, primary: true },
        { label: "不用", action: "repeat_dismiss", payload: {} },
      ],
    },
    card("loop:#1", "loop", "驗證 Windows 版"),
    {
      // F-121 對講：別的 repo 的 agent 請這個 repo 做事、還沒送到
      ...card(
        "event:talk",
        "event",
        "〔對講〕draftagent → repo-a：export 加一個 --limit，做完回我",
      ),
      actions: [
        {
          label: "交給 repo-a 在跑的會話",
          action: "msg_deliver",
          payload: { id: "2026-11-05-m1" },
        },
        {
          label: "開會話處理",
          action: "term_create",
          payload: { kind: "agent", repos: ["repo-a"] },
        },
        { label: "忽略並記錄", action: "ignore", payload: {} },
      ],
    },
    {
      ...card(
        "retro:decision:2026-09-26-d4",
        "retro",
        "判斷回顧：採納「Agent 友善」改造：MCP 分工作／管理兩層",
      ),
      ref: "decision:2026-09-26-d4",
      lines: ["20 天前的判斷，還沒記結果——後來怎樣？"],
      actions: [
        {
          label: "記結果…",
          action: "decision_outcome",
          payload: { ref: "decision:2026-09-26-d4", group: "產品開發", repo: null },
          primary: true,
        },
        {
          label: "開會話回顧",
          action: "term_create",
          payload: { kind: "agent", group: "產品開發" },
        },
        {
          label: "延 30 天",
          action: "reopen_defer",
          payload: { ref: "decision:2026-09-26-d4", days: 30 },
        },
      ],
    },
    card("e1", "event", "交接：夜間迭代完成"),
    card("e2", "event", "判斷：助手一律先確認"),
  ],
  scope: { group: "產品開發", repos: null, members: ["repo-a", "repo-b"] },
};
const repoState = (id: string) => ({
  id,
  repo_type: "mine",
  tier: "active",
  path: "/Users/me/" + id,
  exists: true,
  dirty: 2,
  dirty_days: 0,
  last_commit_days: 0.2,
  ahead: 1,
  behind: 0,
  branch: "main",
  last_subject: "feat：助手",
  worktrees: 1,
  commits_7d: 12,
  commits_30d: 40,
  recent_commits: [],
  agents: [],
  note: "",
});
const scan = {
  ...EMPTY_SCAN,
  group: "產品開發",
  states: [repoState("repo-a"), repoState("repo-b")],
  quiet: 0,
};
const plan = {
  ok: true,
  text: "把 repo-b 移出產品開發，repo-a 加標籤 規格，然後打開筆記",
  summary: "調整組員與標籤",
  source: "agent",
  steps: [
    {
      op: "set_members",
      args: { group: "產品開發", repos: ["repo-a"] },
      text: "牌組「產品開發」：移出 repo-b",
      why: "使用者要移出",
      danger: true,
    },
    {
      op: "tag",
      args: { id: "repo-a", add: ["規格"], remove: [] },
      text: "repo-a：加標籤「規格」",
      why: "",
      danger: false,
    },
    {
      op: "remove_group",
      args: {},
      text: "remove_group",
      why: "",
      danger: false,
      error: "助手不能做「remove_group」（不在白名單）",
    },
    { op: "open_tab", args: { tab: "notes" }, text: "打開「筆記」分頁", why: "", danger: false },
  ],
};

const stream: TermStream = {
  onData() {},
  onOpen() {},
  onClose() {},
  write() {},
  resize() {},
  close() {},
  connected: false,
};
// term-fit：會回話的假終端——每次 resize 重畫一次，印出目前的 cols、agy 那種寫死的深灰字（#5f6368）、
// 一行比畫面寬的字。用來截圖看兩件事：深灰字讀不讀得到；開右側欄之後 xterm 有沒有跟著重新 fit
// （沒有的話 cols 還是舊的，那行字會鑽到右側欄底下）。
const fitStream = (): TermStream => {
  let out: (b: Uint8Array) => void = () => {};
  const enc = new TextEncoder();
  const paint = (cols: number, rows: number) =>
    out(
      enc.encode(
        [
          "\x1b[2J\x1b[H\x1b[1mcols=" + cols + " rows=" + rows + "\x1b[0m",
          "\x1b[38;2;95;99;104m  ↑/↓ Navigate · enter Confirm（agy 的次要文字：truecolor #5f6368）\x1b[0m",
          "\x1b[90m  brightBlack（SGR 90）\x1b[0m  \x1b[2m  dim（SGR 2）\x1b[0m  \x1b[30m  black（SGR 30）\x1b[0m",
          "\x1b[31mred \x1b[32mgreen \x1b[33myellow \x1b[34mblue \x1b[35mmagenta \x1b[36mcyan \x1b[37mwhite\x1b[0m",
          "> " + "1234567890".repeat(30) + "<END",
        ].join("\r\n"),
      ),
    );
  return {
    onData: (f) => (out = f),
    onOpen: (f) => setTimeout(f, 50),
    onClose() {},
    write() {},
    resize: paint,
    close() {},
    connected: true,
  };
};
// ── F-127：要你決定的場景（decide／decide-answered／decide-empty／decide-many／auto-list／steward-dialog） ──
const dcard = (over: Record<string, unknown>) => ({
  repo: "character-play-studio",
  group: "MyFamily",
  about: "字字樂園：給孩子的識字影片產線＋播放器，在本機跑；家長看過、聽過的回饋決定下一批動畫",
  role: "個人專案",
  path: "/Users/me/character-play-studio",
  handoff_ref: "decision:2026-11-14-d5",
  handoff_at: "2026-11-14 13:55",
  days: 0,
  hours: 3,
  structured: true,
  question: "主角館的牆在 iPad 拉不到最上面：先修版面再加新角色，還是兩件一起做？",
  kind: "choose",
  options: [
    { n: 1, text: "先修版面，下一輪再加新角色", recommended: true },
    { n: 2, text: "兩件一起做（多半天）", recommended: false },
    { n: 3, text: "先加新角色，版面之後再說", recommended: false },
  ],
  recommend: "先修版面，下一輪再加新角色",
  reversible: true,
  evidence: [
    {
      ref: "src/pages/names/NamesWall.tsx",
      path: "/x",
      exists: true,
      repo: "character-play-studio",
      rel: "src/pages/names/NamesWall.tsx",
    },
    {
      ref: "docs/ipad_layout_notes.md",
      path: "/y",
      exists: false,
      repo: "character-play-studio",
      rel: "docs/ipad_layout_notes.md",
    },
  ],
  relay_status: "needs_you",
  notes: [],
  advice: {
    ref: "chosen:2026-11-14-q1",
    at: "2026-11-14 16:40",
    repo: "character-play-studio",
    handoff_ref: "decision:2026-11-14-d5",
    from: { kind: "steward" },
    text: "先修版面，下一輪再加新角色",
    option: 1,
    why: "版面問題會擋住小孩點到上排的字，新角色不急",
  },
  class: "程式",
  done: "主角館（44 個名字、44 支動畫）、字庫 380 字已 commit＋push（2852543，main）",
  remaining: null,
  next_step: "請使用者在 5199 確認主角館的牆拉得到最上面（iPad、手機都看）",
  ...over,
});
const DECIDE_CARDS = [
  dcard({}),
  dcard({
    repo: "card_notes",
    group: "Knowledge",
    about:
      "個人第二大腦（BASB＋Zettelkasten）：書摘、論文、課程素材整理成卡片與文章；其他 repo 找背景知識來這裡",
    role: "知識庫",
    handoff_ref: "decision:2026-11-13-d6",
    handoff_at: "2026-11-13 23:25",
    hours: 17,
    question: "發佈檔看過了嗎？要 push 到 main 讓 GitHub Pages 上線嗎？",
    kind: "push",
    reversible: false,
    options: [
      { n: 1, text: "push", recommended: false },
      { n: 2, text: "先不要，我還要改", recommended: false },
    ],
    recommend: null,
    evidence: [],
    advice: null,
  }),
  dcard({
    repo: "PM_Head",
    group: "MI3.0",
    about: null,
    role: null,
    class: "文件・PM",
    handoff_ref: "decision:2026-11-13-d4",
    handoff_at: "2026-11-13 00:20",
    days: 1,
    hours: 39,
    structured: false,
    question:
      "等使用者口頭補各段續辦事項（md 內 HTML 註解已列）後改正文，再決定是否 commit 與產 PPT；11/19 前 11/10 定位主軸需入帳 PM_MI 07_decisions.md。",
    kind: null,
    options: [],
    recommend: null,
    reversible: null,
    evidence: [],
    advice: null,
  }),
];
const MANY = Array.from({ length: 12 }, (_, i) =>
  dcard({
    repo: [
      "character-play-studio",
      "card_notes",
      "PM_Head",
      "databricks_coding",
      "AWS_StudyGroup",
      "AgentStudyGroup",
      "iso-ai-audit",
      "language-learning",
      "draftagent",
      "AgentCodingPM",
      "MI3Agents",
      "better-agent-terminal",
    ][i],
    handoff_ref: "decision:m" + i,
    days: i < 8 ? i : i * 5,
    cold: i >= 8,
    question:
      i === 0
        ? DECIDE_CARDS[0].question
        : [
            "週會 Forecast 參考頁提案要放進 11/17 的稿嗎？這一頁需要業務那邊的數字，還沒拿到",
            "SAP-C02 第 3 週的題目改用新版題庫？",
            "verifier 的高程容許誤差放寬到 5 公分？",
            "ISO 42001 起始會議腳本給講師看過了嗎？",
          ][i % 4],
  }),
);
// 不可逆：push 卡排第一、帶建議（看建議在不可逆時是不是仍沒有主要按鈕）
const IRREVERSIBLE = [
  {
    ...DECIDE_CARDS[1],
    question: "發佈檔看過了：要 push 到 main 讓 GitHub Pages 上線嗎？上線後讀者馬上看得到",
    options: [
      { n: 1, text: "push，上線", recommended: true },
      { n: 2, text: "先不要，我還要改", recommended: false },
    ],
    recommend: "push，上線",
    evidence: [
      {
        ref: "dist/index.html",
        path: "/z",
        exists: true,
        repo: "card_notes",
        rel: "dist/index.html",
      },
    ],
    done: "04_writing_rules 依上次的手改更新；發佈檔重產（dist/，42 篇）；本機預覽過首頁與 3 篇長文",
    next_step: "等使用者確認發佈檔後 push 到 main（GitHub Pages 會自動上線）",
  },
  DECIDE_CARDS[0],
  DECIDE_CARDS[2],
];
// 舊交接：沒有選項，交接全文有完成／剩下／下一步
const LEGACY = [
  {
    ...DECIDE_CARDS[2],
    done: "11/10 定位主軸的段落改寫完；各段續辦事項以 HTML 註解列在 md 裡（共 7 處）；PPT 大綱 12 頁草稿在 drafts/",
    remaining: "各段續辦事項等使用者口頭補；PM_MI 07_decisions.md 還沒入帳；PPT 未產",
    // 舊交接的問題就是「下次從這裡接」
    next_step: DECIDE_CARDS[2].question,
  },
  DECIDE_CARDS[0],
  DECIDE_CARDS[1],
];
const decideOn = scene.startsWith("decide") || scene === "auto-list";
const queue =
  scene === "decide-many"
    ? MANY
    : scene === "decide-empty"
      ? []
      : scene === "decide-irreversible"
        ? IRREVERSIBLE
        : scene === "decide-legacy"
          ? LEGACY
          : DECIDE_CARDS;
if (decideOn || scene === "steward-dialog")
  (state as Record<string, unknown>).decide = {
    count: decideOn ? queue.length : 3,
    all: decideOn ? queue.length + 4 : 7,
    auto_recent: scene === "decide-empty" ? 0 : 2,
    key: scene,
  };
// F-144：等人驗收積太多
if (scene === "decide-load")
  (state as Record<string, unknown>).check_loads = [
    { repo: "repo-a", waiting: 48, opened: 28, closed: 0 },
    { repo: "repo-b", waiting: 11, opened: 9, closed: 2 },
  ];
if (decideOn) {
  (state as { scope: unknown }).scope = { group: null, repos: null, members: ["repo-a", "repo-b"] };
}
const decideAction = (name: string): unknown => {
  if (name === "decide_queue")
    return { scope: "全部", at: "2026-11-14 17:00", cards: queue, structured: 2, suggestions: [] };
  if (name === "decide_answer")
    return {
      ref: "chosen:2026-11-14-q9",
      at: "2026-11-14 17:01",
      repo: "character-play-studio",
      handoff_ref: "decision:2026-11-14-d5",
      kind: "choose",
      follow: "followed",
      by: "human",
      reversible: true,
      rule: null,
      question: DECIDE_CARDS[0].question,
      answer: "先修版面，下一輪再加新角色",
      recommend: "先修版面，下一輪再加新角色",
      overturned_by: null,
      option: 1,
      relay: {
        repo: "character-play-studio",
        path: "/Users/me/character-play-studio",
        handoff_at: "2026-11-14 13:55",
        handoff_ref: "decision:2026-11-14-d5",
        next_step: "",
        task: "接續…",
        delivery: {
          kind: "resume",
          claude_session_id: "8d11",
          cwd: "/Users/me/character-play-studio",
        },
        commands: [],
        redacted: 0,
      },
      suggestion: {
        repo: "character-play-studio",
        kind: "choose",
        streak: 3,
        command: "ctx decide trust character-play-studio choose",
      },
    };
  if (name === "decide_mine")
    return {
      since: "2026-11-07 17:00",
      items: [
        {
          ref: "chosen:2026-11-14-q8",
          at: "2026-11-14 16:58",
          repo: "databricks_coding",
          handoff_ref: "decision:2026-11-08-d5",
          kind: "choose",
          follow: "differed",
          by: "human",
          reversible: true,
          rule: null,
          question: "新分類代碼先用爬蟲端的暫定名稱做 #284，還是等定案？",
          answer: "等定案，先做 #285",
          recommend: "先用暫定名稱",
          overturned_by: null,
          command: "ctx decide overturn chosen:2026-11-14-q8",
        },
        {
          ref: "chosen:2026-11-14-q6",
          at: "2026-11-14 11:30",
          repo: "AWS_StudyGroup",
          handoff_ref: "decision:2026-11-04-d10",
          kind: null,
          follow: "no_recommendation",
          by: "human",
          reversible: false,
          rule: null,
          question: "在 Keynote 打開 opening.pptx 目視檢查版面",
          answer: "先不做，下週再說",
          recommend: null,
          overturned_by: "chosen:2026-11-14-q7",
          command: null,
        },
      ],
    };
  if (name === "decide_auto")
    return {
      since: "2026-11-07 17:00",
      items: [
        {
          ref: "chosen:2026-11-14-p2",
          at: "2026-11-14 15:20",
          repo: "draftagent",
          handoff_ref: null,
          kind: "commit",
          follow: "followed",
          by: "rule",
          reversible: true,
          rule: "draftagent/commit",
          question: "verifier 的測試補完了，要 commit 嗎？",
          answer: "要，commit",
          recommend: "要，commit",
          overturned_by: null,
          command: "ctx decide overturn chosen:2026-11-14-p2",
        },
        {
          ref: "chosen:2026-11-13-p1",
          at: "2026-11-13 22:05",
          repo: "AgentCodingPM",
          handoff_ref: "decision:2026-11-13-d2",
          kind: "content_review",
          follow: "followed",
          by: "rule",
          reversible: true,
          rule: "AgentCodingPM/content_review",
          question: "速讀版第 2 段改好了，照這版給組長們看？",
          answer: "照這版",
          recommend: "照這版",
          overturned_by: null,
          command: "x",
        },
      ],
    };
  if (name === "standards")
    return [
      {
        id: "2026-11-10-s1",
        ref: "chosen:2026-11-10-s1",
        at: "2026-11-10 09:00",
        reach: { kind: "all" },
        text: "做完就 git add、commit、push，不用再問",
        quote: "git add commit push",
        check: null,
        passed: 4,
        failed: 1,
        skipped: 2,
        last_fail: "push 被拒，要先 pull",
      },
    ];
  if (name === "decide_rules")
    return {
      file: "/Users/me/repo-spine/policy.yaml",
      exists: true,
      rules: [
        {
          repo: "draftagent",
          kind: "commit",
          level: "auto",
          since: "2026-11-12 10:00",
          paths: [],
          approvals: 6,
          overturned: 0,
        },
        {
          repo: "AgentCodingPM",
          kind: "content_review",
          level: "auto",
          since: "2026-11-10 09:00",
          paths: [],
          approvals: 2,
          overturned: 0,
        },
        {
          repo: "PM_Head",
          kind: "commit",
          level: "ask",
          since: "2026-11-13 21:00",
          paths: [],
          approvals: 0,
          overturned: 1,
        },
      ],
      suggestions: [],
      problems: ["第 4 條：draftagent/push 寫成 auto，但「push」類永遠要人回答（這條不生效）"],
    };
  return undefined;
};

// no-session：沒有會話、所有 repo 範圍
if (scene === "no-session") {
  (state as { terms: unknown[] }).terms = [];
  (state as { scope: unknown }).scope = { group: null, repos: null, members: ["repo-a", "repo-b"] };
}
const backend: Backend = {
  kind: "http",
  getState: async () => state as never,
  getScan: async () => scan as never,
  openTerminal: () => (scene === "term-fit" ? fitStream() : stream),
  action: (async (name: string, p: Record<string, unknown>) => {
    const dec = decideAction(name);
    if (dec !== undefined) return dec;
    if (name === "repo_tree")
      return {
        ok: true,
        id: p.id,
        root: "/Users/me/" + p.id,
        dir: p.dir || "",
        more: 0,
        entries: p.dir
          ? Object.keys(files)
              .filter((f) => f.startsWith(p.dir + "/"))
              .map((f) => ({ name: f.split("/").pop(), path: f, abs: "/x/" + f, dir: false }))
          : [
              { name: "docs", path: "docs", abs: "/x/docs", dir: true },
              { name: "src", path: "src", abs: "/x/src", dir: true },
              { name: "README.md", path: "README.md", abs: "/x/README.md", dir: false },
              { name: "spec.pdf", path: "spec.pdf", abs: "/x/spec.pdf", dir: false },
            ],
      };
    // F-114：版本（裝了新版第一次打開＋原始碼還有沒裝的）
    if (name === "build_info")
      return {
        ok: true,
        commit: "eb4aa0f",
        date: "2026-11-03 00:04",
        skill: "stale",
        source: "/Users/me/RepoContextWorkbench",
        pending: {
          count: 1,
          commits: [{ sha: "0c4036e", date: "11-03 00:05", subject: "fix：自我審查三個修正" }],
        },
        since: p.since
          ? {
              from: p.since,
              count: 3,
              commits: [
                {
                  sha: "eb4aa0f",
                  date: "11-03 00:04",
                  subject: "feat：版本看得見（F-114）＋在 Finder 中顯示（F-115）",
                },
                {
                  sha: "a37c4b5",
                  date: "11-01 10:30",
                  subject: "feat(files)：檔案樹「移到垃圾桶」（F-67）",
                },
                { sha: "1bb9546", date: "10-30 10:48", subject: "feat(usage)：額度改寫「剩多少」" },
              ],
              tests: [
                {
                  id: "8d-20",
                  step: "檔案樹某個檔按右鍵「移到垃圾桶…」",
                  expect: "那一列出現「移到垃圾桶？」；確定後那列消失、toast 說已移到垃圾桶",
                },
                {
                  id: "8d-21",
                  step: "重裝後打開 App",
                  expect: "藍字「已更新 · N 項改動」，點開列出這版多了什麼",
                },
              ],
            }
          : null,
      };
    // R38：⌘K「%」搜內容
    if (name === "search_content")
      return {
        ok: true,
        scope: "產品開發",
        files: [
          {
            repo: "repo-a",
            file: "docs/notes.md",
            path: "/x/docs/notes.md",
            score: 24,
            why: ["30 天內改過"],
            snippets: [{ line: 12, text: "登入頁的錯誤訊息改紅字，按鈕對齊；之後補登入測試" }],
            ref: "repo-a:docs/notes.md",
          },
        ],
        code: [
          {
            repo: "repo-b",
            file: "src/login.ts",
            path: "/x/src/login.ts",
            score: 1.1,
            why: ["程式碼含 登入"],
            snippets: [{ line: 40, text: "// 登入失敗：顯示紅字錯誤訊息" }],
            ref: "repo-b:src/login.ts",
          },
        ],
        decisions: [
          {
            ref: "decision:2026-10-15-d2",
            at: "2026-10-15 01:00",
            text: "登入頁先不做第三方登入，等使用者數量起來再說",
            hit: "登入頁先不做第三方登入",
            group: "產品開發",
            repo: "repo-a",
          },
        ],
      };
    // F-115：App 裡看不了的檔
    if (name === "read_file" && String(p.path).endsWith(".pdf"))
      return {
        ok: true,
        id: p.id,
        path: p.path,
        abs: "/x/" + p.path,
        size: 348160,
        kind: "binary",
      };
    if (name === "read_file") {
      const text = files[String(p.path)] ?? "";
      return {
        ok: true,
        id: p.id,
        path: p.path,
        abs: "/x/" + p.path,
        size: text.length,
        kind: "text",
        text,
        truncated: false,
        editable: true,
        version: "v1",
      };
    }
    if (name === "repo_changes")
      return {
        ok: true,
        id: p.id,
        changes: [
          { path: "docs/notes.md", status: "modified" },
          { path: "src/new.rs", status: "untracked" },
        ],
        more: 0,
      };
    if (name === "palette")
      return {
        ok: true,
        query: p.query,
        repos: [
          {
            repo: "repo-a",
            score: 100,
            why: ["名稱開頭"],
            role: "實作",
            description: "登入服務",
            groups: ["產品開發"],
          },
        ],
        groups: [],
        files: [
          { repo: "repo-a", path: "docs/notes.md", name: "notes.md", abs: "/x/docs/notes.md" },
        ],
      };
    if (name === "assist_plan") return plan;
    if (name === "file_diff")
      return {
        ok: true,
        id: p.id,
        path: p.path,
        truncated: false,
        diff: [
          "diff --git a/src/main.rs b/src/main.rs",
          "--- a/src/main.rs",
          "+++ b/src/main.rs",
          "@@ -1,4 +1,5 @@",
          " //! 範例",
          "-fn main() {}",
          "+fn main() {",
          '+    println!("hi");',
          "+}",
          " ",
        ].join("\n"),
      };
    if (name === "past_sessions")
      return {
        ok: true,
        sessions: [
          {
            id: "8d110180-5810",
            repo: "repo-a",
            cwd: "/Users/me/repo-a",
            title: "整理登入頁的 UI",
            prompt: "情境卡＋文件地圖已備好…",
            reply: "改好了：按鈕對齊、錯誤訊息改成紅字。要我順便補測試嗎？",
            branch: "main",
            started: "2026-10-16T01:00:00Z",
            updated: "2026-10-16 01:30",
            live: true,
            path: "/x.jsonl",
          },
          {
            id: "02908d1e-7843",
            repo: "repo-b",
            cwd: "/Users/me/repo-b",
            title: "快取改成分片",
            prompt: "幫我看一下快取",
            reply: "已經 commit：快取拆成 16 片，查詢 450ms → 120ms。",
            branch: "cache",
            started: "2026-10-15T20:00:00Z",
            updated: "2026-10-15 22:37",
            live: false,
            path: "/y.jsonl",
          },
        ],
      };
    if (name === "backlinks")
      return {
        ok: true,
        id: p.id,
        path: p.path,
        items: [
          { path: "README.md", line: 12, text: "夜裡做了什麼見 [筆記](docs/notes.md)" },
          { path: "docs/plan.md", line: 4, text: "- [ ] 照 [筆記](notes.md#待辦) 重裝實測" },
        ],
        more: 0,
      };
    if (name === "assist_recent")
      return { ok: true, texts: ["切到 產品開發", "repo-a 加標籤 規格"] };
    if (name === "repo_profile")
      return { ok: true, id: p.id, path: "/x", role: "實作", description: "登入服務" };
    if (name === "group_notes") return { ok: true, group: "產品開發", path: "/x", notes: [] };
    if (name === "session_transcript")
      return {
        ok: true,
        id: "8d110180-5810",
        truncated: false,
        title: "整理登入頁的 UI",
        path: "/Users/me/.claude/projects/-Users-me-repo-a/8d110180-5810.jsonl",
        frames: [
          {
            kind: "you",
            text: "幫我整理登入頁：按鈕對齊、錯誤訊息改紅字",
            at: "2026-10-16T01:00:00Z",
          },
          { kind: "thinking", text: "先看 LoginForm 的樣式…", at: "2026-10-16T01:00:03Z" },
          {
            kind: "tool",
            tool: "Read",
            text: "/Users/me/repo-a/src/LoginForm.tsx",
            result: "export function LoginForm() {…",
            at: null,
          },
          {
            kind: "tool",
            tool: "Bash",
            text: "npm test -- LoginForm",
            result: "FAIL  LoginForm › shows error\n  expected red",
            error: true,
            at: null,
          },
          {
            kind: "tool",
            tool: "Edit",
            text: "/Users/me/repo-a/src/LoginForm.tsx",
            result: "ok",
            at: null,
          },
          {
            kind: "reply",
            text: "改好了：按鈕對齊、錯誤訊息改成紅字。要我順便補測試嗎？",
            at: "2026-10-16T01:30:00Z",
          },
          { kind: "you", text: "好，補測試", at: "2026-10-16T01:31:00Z" },
        ],
      };
    if (name === "agent_commands")
      return {
        ok: true,
        cwd: "/Users/me/repo-a",
        commands: [
          {
            name: "pm-ideation",
            description: "以 PM 角度做一輪構想盤點",
            kind: "skill",
            source: "project",
          },
          { name: "frontend:lint", description: "跑前端 lint", kind: "command", source: "project" },
          {
            name: "repo-context",
            description: "跨 repo 的工作脈絡與留痕",
            kind: "skill",
            source: "user",
          },
          {
            name: "code-review:code-review",
            description: "審查 PR",
            kind: "command",
            source: "plugin",
          },
        ],
      };
    if (name === "prompts")
      return {
        ok: true,
        dir: "/Users/me/spine/prompts",
        prompts: [
          {
            name: "做下一步",
            text: "照計畫做下一步，做完一步就停下來說做了什麼",
            updated: "2026-10-22 00:30",
          },
          {
            name: "先列風險",
            text: "動手前先列出風險與要我確認的地方",
            updated: "2026-10-21 22:10",
          },
        ],
      };
    if (name === "repo_worktrees")
      return {
        ok: true,
        id: p.id,
        worktrees: [
          {
            path: "/Users/me/repo-a",
            branch: "main",
            head: "0123abcd",
            main: true,
            dirty: 2,
            unique: 0,
            locked: false,
            prunable: false,
            removable: false,
          },
          {
            path: "/Users/me/repo-a/.claude/worktrees/agent-a0248",
            branch: "worktree-agent-a0248",
            head: "fedc9876",
            main: false,
            dirty: 0,
            unique: 0,
            locked: false,
            prunable: false,
            removable: true,
          },
          {
            path: "/Users/me/repo-a/.claude/worktrees/ctx-1022-0130",
            branch: "ctx-1022-0130",
            head: "aaaa1111",
            main: false,
            dirty: 3,
            unique: 2,
            locked: false,
            prunable: false,
            removable: false,
          },
        ],
      };
    if (name === "repo_github")
      return {
        ok: true,
        id: p.id,
        prs: [
          {
            number: 42,
            title: "登入頁錯誤訊息改紅字",
            url: "https://github.com/me/repo-a/pull/42",
            author: "me",
            updated: new Date().toISOString(),
            branch: "fix-login",
            draft: false,
            review: "REVIEW_REQUIRED",
            labels: [],
          },
        ],
        issues: [
          {
            number: 7,
            title: "Windows 上登入按鈕跑版",
            url: "https://github.com/me/repo-a/issues/7",
            author: "alice",
            updated: "2026-10-12T00:00:00Z",
            labels: ["bug", "windows"],
          },
        ],
      };
    if (name === "repo_log")
      return {
        ok: true,
        id: p.id,
        commits: [
          {
            sha: "a1b2c3d4e5",
            short: "a1b2c3d",
            subject: "feat(login)：錯誤訊息改紅字",
            author: "me",
            at: new Date().toISOString(),
          },
          {
            sha: "b2c3d4e5f6",
            short: "b2c3d4e",
            subject: "fix：按鈕對齊",
            author: "me",
            at: "2026-10-21T10:00:00+08:00",
          },
          {
            sha: "c3d4e5f6a7",
            short: "c3d4e5f",
            subject: "docs：README",
            author: "alice",
            at: "2026-09-01T10:00:00+08:00",
          },
        ],
      };
    if (name === "commit_diff")
      return {
        ok: true,
        id: p.id,
        sha: p.sha,
        truncated: false,
        diff: [
          "commit a1b2c3d4e5",
          "Author: me <me@x>",
          "Date:   2026-10-22T01:00:00+08:00",
          "",
          "feat(login)：錯誤訊息改紅字",
          "",
          " src/LoginForm.tsx | 3 ++-",
          " 1 file changed, 2 insertions(+), 1 deletion(-)",
          "",
          "diff --git a/src/LoginForm.tsx b/src/LoginForm.tsx",
          "@@ -10,3 +10,4 @@",
          '-  <p className="err">{msg}</p>',
          '+  <p className="err red">{msg}</p>',
          "+  <Retry />",
        ].join("\n"),
      };
    return { ok: true };
  }) as never,
};

put(
  "scope",
  scene === "no-session" || decideOn
    ? { group: null, repos: null }
    : { group: "產品開發", repos: null },
);
if (scene === "workspace" || scene === "panel-info") {
  put("panelRepo", "repo-a");
  put("panelTab", scene === "workspace" ? "changes" : "info");
}
if (scene === "build-updated") put("build:seen", "9a41433");
if (scene === "binary") {
  put("openFiles", [{ repo: "repo-a", path: "spec.pdf" }]);
  put("activeFile", "repo-a\u0000spec.pdf");
}
if (scene === "tree-new" || scene === "rename" || scene === "trash" || scene === "tree-menu") {
  put("panelRepo", "repo-a");
  put("panelTab", "files");
}
if (scene === "editor" || scene === "edit-find" || scene === "tablist") {
  put("openFiles", [
    { repo: "repo-a", path: "docs/notes.md", edit: true },
    { repo: "repo-b", path: "docs/notes.md" },
  ]);
  put("activeFile", "repo-a\u0000docs/notes.md");
  put("editLayout", "split");
}
if (scene === "diff-notes") {
  put("openFiles", [{ repo: "repo-a", path: "src/main.rs", diff: true }]);
  put("activeFile", "repo-a\u0000src/main.rs");
}
if (scene === "md-view") {
  put("openFiles", [{ repo: "repo-a", path: "docs/notes.md" }]);
  put("activeFile", "repo-a\u0000docs/notes.md");
}
if (scene === "csv") {
  put("openFiles", [{ repo: "repo-a", path: "data/users.csv" }]);
  put("activeFile", "repo-a\u0000data/users.csv");
}
if (scene === "panel-extras" || scene === "commits" || scene === "launch-opts") {
  put("panelRepo", "repo-a");
  put("panelTab", scene === "commits" ? "changes" : "info");
}
if (scene === "code") {
  put("openFiles", [{ repo: "repo-a", path: "src/main.rs" }]);
  put("activeFile", "repo-a\u0000src/main.rs");
}

const store = new WorkbenchStore(
  backend,
  scene === "no-session" || decideOn
    ? { group: null, repos: null }
    : { group: "產品開發", repos: null },
);
createRoot(document.getElementById("root")!).render(<App store={store} />);

// 需要互動的場景：等畫面好了再送鍵盤事件（只送給這一頁）
const later = (ms: number, f: () => void) => setTimeout(f, ms);
const typeInto = (el: HTMLInputElement, v: string) => {
  const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!;
  set.call(el, v);
  el.dispatchEvent(new Event("input", { bubbles: true }));
};
if (scene === "assist" || scene === "assist-empty") {
  later(600, () => {
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "k", metaKey: true, bubbles: true }));
    later(200, () => {
      const box = document.querySelector<HTMLInputElement>("#palette input")!;
      typeInto(box, scene === "assist" ? "?" + plan.text : "?");
      if (scene === "assist")
        later(200, () =>
          box.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true })),
        );
    });
  });
}
if (scene === "code") {
  later(800, () => {
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "f", metaKey: true, bubbles: true }));
    later(200, () => typeInto(document.querySelector<HTMLInputElement>(".findbar input")!, "text"));
  });
}

const click = (sel: string) => document.querySelector<HTMLElement>(sel)?.click();
if (scene === "tree-new")
  later(800, () => click('#repopanel button[aria-label="新增檔案到 repo-a"]'));
if (scene === "term-fit")
  later(600, () => {
    click(".gsessions button");
    // 終端先照沒有右側欄的寬度 fit 好，再開右側欄（只改 CSS，沒有 window resize）
    later(1500, () => click('#termbar button[title^="在右側欄看"]'));
  });
if (scene === "term-menu")
  later(600, () => {
    click(".gsessions button");
    later(1200, () => click("#termmore"));
  });
if (scene === "edit-find")
  later(900, () => {
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "f", metaKey: true, bubbles: true }));
    later(200, () =>
      typeInto(document.querySelector<HTMLInputElement>(".editfind input")!, "待辦"),
    );
  });
if (scene === "palette")
  later(600, () => {
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "k", metaKey: true, bubbles: true }));
    later(200, () => typeInto(document.querySelector<HTMLInputElement>("#palette input")!, "repo"));
  });
if (scene === "composer") later(700, () => click("#ideatoggle"));
if (scene === "palette-content")
  later(600, () => {
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "k", metaKey: true, bubbles: true }));
    later(200, () =>
      typeInto(document.querySelector<HTMLInputElement>("#palette input")!, "%登入"),
    );
  });
if (scene === "rename")
  later(900, () => {
    const row = document.querySelector<HTMLElement>(
      '#repopanel [role="treeitem"][data-path="README.md"]',
    );
    row?.dispatchEvent(new KeyboardEvent("keydown", { key: "F2", bubbles: true }));
  });
if (scene === "trash")
  later(900, () => {
    const row = document.querySelector<HTMLElement>(
      '#repopanel [role="treeitem"][data-path="README.md"]',
    );
    row?.dispatchEvent(new KeyboardEvent("keydown", { key: "Delete", bubbles: true }));
  });
if (scene === "build-updated") later(900, () => click("#buildupdated"));
if (scene === "tree-menu")
  later(900, () => {
    const row = document.querySelector<HTMLElement>(
      '#repopanel [role="treeitem"][data-path="README.md"]',
    );
    const r = row?.getBoundingClientRect();
    row?.dispatchEvent(
      new MouseEvent("contextmenu", {
        bubbles: true,
        clientX: (r?.left ?? 0) + 40,
        clientY: (r?.top ?? 0) + 10,
      }),
    );
  });
if (scene === "tablist") later(900, () => click('button[aria-label="開啟的檔案清單"]'));
if (scene === "past-sessions") later(700, () => click("#pastbtn"));
if (scene === "diff-notes")
  later(900, () => {
    document.querySelectorAll<HTMLElement>(".dlnote")[2]?.click();
    later(200, () => {
      const ta = document.querySelector<HTMLTextAreaElement>(".dlcomment textarea")!;
      const set = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!;
      set.call(ta, "改成回傳 Result，錯誤往上丟");
      ta.dispatchEvent(new Event("input", { bubbles: true }));
      later(100, () => click(".dlcommentacts button"));
      later(300, () => document.querySelectorAll<HTMLElement>(".dlnote")[4]?.click());
    });
  });
if (scene === "ended-session") later(700, () => click(`button[aria-label="展開產品開發"]`));
// 工作區分頁：tab-notes／tab-repos／tab-files／tab-activity／tab-relations（看各頁排版與空狀態）
if (scene.startsWith("tab-")) {
  const label = {
    notes: "筆記",
    repos: "Repo",
    files: "檔案",
    activity: "活動",
    relations: "關係",
  }[scene.slice(4)];
  later(700, () => {
    [...document.querySelectorAll<HTMLElement>("#tabs button")]
      .find((b) => b.textContent?.trim().startsWith(label ?? "§"))
      ?.click();
  });
}
if (scene === "retro-form")
  later(700, () => {
    [...document.querySelectorAll<HTMLElement>("article.retro button")]
      .find((b) => b.textContent === "記結果…")
      ?.click();
  });
if (scene === "reply-box")
  later(700, () => {
    click(`button[aria-label="展開產品開發"]`);
    later(200, () => click(".sessionreply"));
  });

// R37 的新畫面：逐字稿、/指令、常用 prompt、自動繼續、開會話選項、worktree＋GitHub、最近的 commit
const menuItem = (label: string) =>
  [...document.querySelectorAll<HTMLElement>('#termmenu [role="menuitem"]')]
    .find((b) => b.textContent?.startsWith(label))
    ?.click();
const viaTermMenu: Record<string, string> = {
  transcript: "逐字稿",
  commands: "插入 /指令",
  prompts: "常用 prompt",
  "auto-continue": "自動繼續",
};
if (viaTermMenu[scene])
  later(600, () => {
    click(".gsessions button");
    later(1200, () => {
      click("#termmore");
      later(200, () => menuItem(viaTermMenu[scene]));
    });
  });
if (scene === "launch-opts")
  later(700, () =>
    [...document.querySelectorAll<HTMLElement>("#repopanel button")]
      .find((b) => b.textContent === "開啟 Agent 會話")
      ?.click(),
  );
if (scene === "panel-extras")
  later(700, () => {
    document.querySelectorAll<HTMLDetailsElement>(".panelworktrees, .panelgithub").forEach((d) => {
      d.open = true;
      d.dispatchEvent(new Event("toggle"));
    });
  });
if (scene === "commits")
  later(700, () => {
    const d = document.querySelector<HTMLDetailsElement>(".panelcommits");
    if (d) {
      d.open = true;
      d.dispatchEvent(new Event("toggle"));
    }
    later(400, () => click(".commitrow"));
  });
if (scene === "gauges") later(700, () => click(`button[aria-label="展開產品開發"]`));

// F-127
if (scene === "decide-answered") later(900, () => click("#decide .decideopts button.primary"));
if (scene === "auto-list")
  later(900, () => {
    const b = [...document.querySelectorAll<HTMLButtonElement>("#decide .decidehead button")].find(
      (x) => x.textContent?.startsWith("回答與放行"),
    );
    b?.click();
  });
if (scene === "decide-legacy")
  later(900, () => {
    const d = document.querySelector<HTMLDetailsElement>("#decide .decidefull");
    if (d) d.open = true;
  });
if (scene === "steward-dialog")
  later(700, () => {
    const b = [...document.querySelectorAll<HTMLButtonElement>(".steward button")].find(
      (x) => x.textContent === "開總管會話",
    );
    b?.click();
  });
