import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import axe from "axe-core";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";
import { WorkbenchStore } from "../store/store";
import {
  decideCard,
  decideQueue,
  decided,
  interruptCard,
  loopCard,
  makeScan,
  makeState,
  mockBackend,
} from "./fixtures";

/**
 * 無障礙稽核（#12 的自動化部分）：把 App 用假資料掛起來，跑 axe-core，serious／critical 的違規要是 0。
 * jsdom 算不了顏色對比，color-contrast 關掉（那要真瀏覽器）；其餘規則照 WCAG 2.1 AA 預設。
 */
async function violations(
  scope: { group: string | null; repos: string[] | null },
  prepare: () => Promise<void> = async () => {},
) {
  const backend = mockBackend({
    getState: vi.fn(async () =>
      makeState({
        cards: [interruptCard, loopCard],
        // F-127：要你決定的卡（每個場景都帶，順便稽核）
        decide: { count: 2, all: 3, auto_recent: 1, key: "k" },
        terms: [
          {
            sid: "t1",
            title: "claude · a",
            alive: true,
            kind: "agent",
            origin: null,
            scope: "a",
            scope_repos: ["a"],
            started: "2026-10-12 09:00",
            task: null,
            report: null,
            report_basis: "",
            home_group: "產品開發",
            agent_status: {
              status: "blocked",
              text: "要你允許 Bash",
              at: "2026-10-14 01:05",
              event: "permission",
            },
            // R37：會話列小量表
            claude_session: "8d110180-5810",
            resume_cwd: "/r/a",
            context_pct: 84,
            model: "Opus",
            subagents: 2,
            auto_continue: { prompt: "繼續", max: 3, count: 1 },
          },
          {
            // R37 F-99：出錯中斷（「繼續」按鈕）＋快取已冷
            sid: "t2",
            title: "claude · a",
            alive: true,
            kind: "agent",
            origin: null,
            scope: "a",
            scope_repos: ["a"],
            started: "2026-10-12 09:00",
            task: null,
            report: null,
            report_basis: "",
            home_group: "產品開發",
            agent_status: {
              status: "waiting",
              text: "這一輪出錯中斷：rate limit",
              at: "2026-10-14 01:05",
              event: "stop-failure",
            },
            cache_cold: true,
          },
        ] as never,
      }),
    ),
    getScan: vi.fn(async () =>
      makeScan({
        states: [
          {
            id: "a",
            type: "mine",
            tier: "active",
            path: "/r/a",
            exists: true,
            dirty: 3,
            dirty_days: 1,
            last_commit_days: 2.2,
            ahead: 1,
            behind: 0,
            branch: "main",
            last_subject: "修好登入",
            worktrees: 1,
            commits_7d: 4,
            commits_30d: 9,
            recent_commits: [],
            agents: [],
            note: "",
          },
        ] as never,
      }),
    ),
    action: vi.fn(async (name: string, p?: { path?: string }) => {
      if (name === "decide_queue")
        return decideQueue([
          decideCard(),
          decideCard({
            repo: "b",
            handoff_ref: "decision:x",
            question: "push 到 origin？",
            kind: "push",
            reversible: false,
            options: [
              { n: 1, text: "push", recommended: true },
              { n: 2, text: "先不要", recommended: false },
            ],
            recommend: null,
            advice: null,
          }),
        ]);
      if (name === "decide_answer")
        return decided({
          suggestion: {
            repo: "a",
            kind: "commit",
            streak: 3,
            command: "ctx decide trust a commit",
          },
        });
      if (name === "decide_mine")
        return {
          since: "2026-11-07 12:00",
          items: [{ ...decided(), command: "ctx decide overturn chosen:2026-11-14-q10" }],
        };
      if (name === "decide_auto")
        return {
          since: "2026-11-07 12:00",
          items: [{ ...decided(), by: "rule", rule: "a/commit", ref: "chosen:p1", command: "x" }],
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
            verified: 0,
            skipped: 2,
            last_fail: "push 被拒，要先 pull",
          },
        ];
      if (name === "decide_rules")
        return {
          file: "/s/policy.yaml",
          exists: true,
          rules: [
            {
              repo: "a",
              kind: "commit",
              level: "auto",
              since: "2026-11-14 10:00",
              paths: [],
              approvals: 1,
              overturned: 0,
            },
          ],
          suggestions: [],
          problems: ["第 2 條：level「x」看不懂"],
        };
      if (name === "repo_tree")
        return {
          ok: true,
          id: "a",
          root: "/r/a",
          dir: "",
          more: 0,
          entries: [
            { name: "README.md", path: "README.md", abs: "/r/a/README.md", dir: false },
            { name: "spec.pdf", path: "spec.pdf", abs: "/r/a/spec.pdf", dir: false },
          ],
        };
      // R38：App 裡看不了的檔（檢視器給「用預設 App 開啟」）
      if (name === "read_file" && p?.path === "spec.pdf")
        return {
          ok: true,
          id: "a",
          path: "spec.pdf",
          abs: "/r/a/spec.pdf",
          kind: "binary",
          size: 9,
        };
      // R38：⌘K「%」搜內容
      if (name === "search_content")
        return {
          ok: true,
          scope: "產品開發",
          files: [
            {
              repo: "a",
              file: "README.md",
              path: "/r/a/README.md",
              score: 1,
              why: [],
              snippets: [{ line: 3, text: "- [ ] 待辦" }],
              ref: "a:README.md",
            },
          ],
          code: [],
          decisions: [
            {
              ref: "decision:x",
              at: "2026-11-01 10:30",
              text: "待辦先記在 README",
              hit: "待辦",
              group: "產品開發",
              repo: "a",
            },
          ],
        };
      if (name === "repo_changes")
        return { ok: true, id: "a", changes: [{ path: "README.md", status: "modified" }], more: 0 };
      if (name === "read_file")
        return {
          ok: true,
          id: "a",
          path: "README.md",
          abs: "/r/a/README.md",
          kind: "text",
          text: "# 說明\n\n- [ ] 待辦\n",
          editable: true,
          version: "v1",
          size: 20,
        };
      if (name === "backlinks") return { ok: true, id: "a", path: "README.md", links: [] };
      if (name === "session_transcript")
        return {
          ok: true,
          id: "x",
          truncated: false,
          title: "t",
          path: "/p.jsonl",
          frames: [
            { kind: "you", text: "跑測試", at: "2026-10-14T01:00:00Z" },
            { kind: "thinking", text: "嗯", at: null },
            { kind: "tool", tool: "Bash", text: "npm test", result: "fail", error: true, at: null },
            { kind: "reply", text: "好了", at: null },
          ],
        };
      if (name === "prompts")
        return {
          ok: true,
          dir: "/sp/prompts",
          prompts: [{ name: "下一步", text: "照計畫做下一步", updated: "2026-10-22 00:30" }],
        };
      if (name === "agent_commands")
        return {
          ok: true,
          cwd: "/r/a",
          commands: [{ name: "lint", description: "跑 lint", kind: "command", source: "project" }],
        };
      if (name === "repo_worktrees")
        return {
          ok: true,
          id: "a",
          worktrees: [
            {
              path: "/r/a",
              branch: "main",
              head: "0123abcd",
              main: true,
              dirty: 0,
              unique: 0,
              locked: false,
              prunable: false,
              removable: false,
            },
            {
              path: "/r/a/wt",
              branch: "x",
              head: "fedcba98",
              main: false,
              dirty: 0,
              unique: 0,
              locked: false,
              prunable: false,
              removable: true,
            },
          ],
        };
      if (name === "repo_github")
        return {
          ok: true,
          id: "a",
          prs: [
            {
              number: 1,
              title: "修登入",
              url: "https://github.com/o/a/pull/1",
              author: "me",
              updated: null,
              branch: "fix",
              draft: false,
              review: null,
              labels: [],
            },
          ],
          issues: [],
        };
      if (name === "repo_log")
        return {
          ok: true,
          id: "a",
          commits: [
            {
              sha: "a1b2c3d4",
              short: "a1b2c3d",
              subject: "修好登入",
              author: "me",
              at: "2026-10-14T01:00:00Z",
            },
          ],
        };
      // F-114：狀態列的版本（已更新＋沒裝）
      if (name === "build_info")
        return {
          ok: true,
          commit: "bbbbbbb",
          date: "2026-11-03 00:00",
          skill: "stale",
          source: "/src",
          pending: { count: 1, commits: [{ sha: "ccccccc", date: "11-03 01:00", subject: "fix" }] },
          since: {
            from: "aaaaaaa",
            count: 1,
            commits: [{ sha: "bbbbbbb", date: "11-03 00:00", subject: "feat" }],
            tests: [{ id: "8d-21", step: "重裝後打開", expect: "已更新" }],
          },
        };
      return { ok: true };
    }) as never,
  });
  const store = new WorkbenchStore(backend, scope);
  render(<App store={store} autoStart={false} />);
  await act(async () => {
    await store.refreshAll();
  });
  await prepare();
  const r = await axe.run(document.body, {
    rules: { "color-contrast": { enabled: false } },
  });
  // A11Y_ALL=1 npx vitest run src/test/a11y.test.tsx：連 minor／moderate 都印出來看
  if (process.env.A11Y_ALL)
    console.log(
      r.violations
        .map(
          (v) =>
            `${v.id}（${v.impact}）${v.help}：` + v.nodes.map((n) => n.target.join(" ")).join("、"),
        )
        .join("\n"),
    );
  return r.violations
    .filter((v) => v.impact === "serious" || v.impact === "critical")
    .map(
      (v) =>
        `${v.id}（${v.impact}）：${v.help}\n  ` +
        v.nodes
          .slice(0, 3)
          .map((n) => n.target.join(" "))
          .join("\n  "),
    );
}

describe("無障礙稽核（axe-core）", () => {
  // 偏好（分頁、開著的檔）記在 localStorage：每個案例都從乾淨的狀態開始
  beforeEach(() => localStorage.clear());
  afterEach(() => cleanup());
  it("工作區（全部範圍）沒有 serious／critical 違規", async () => {
    const found = await violations({ group: null, repos: null });
    expect(found, found.join("\n")).toEqual([]);
  });
  it("牌組範圍（有會話、卡片）沒有 serious／critical 違規", async () => {
    const found = await violations({ group: "產品開發", repos: null });
    expect(found, found.join("\n")).toEqual([]);
  });
  it("開著「新建 Agent 會話…」對話框時沒有違規", async () => {
    const found = await violations({ group: "產品開發", repos: null }, async () => {
      await act(async () =>
        fireEvent.click(screen.getByRole("button", { name: "新建 Agent 會話…" })),
      );
    });
    expect(found, found.join("\n")).toEqual([]);
  });
  it("F-127：收件匣有決策卡、回答後的下一步、自動放行面板、總管的開會話對話框都沒有違規", async () => {
    const wait = () => act(async () => new Promise((r) => setTimeout(r, 0)));
    let found = await violations({ group: null, repos: null }, wait);
    expect(document.getElementById("decide")).not.toBeNull();
    expect(found, "有決策卡：\n" + found.join("\n")).toEqual([]);
    cleanup();
    found = await violations({ group: null, repos: null }, async () => {
      await wait();
      await act(async () => fireEvent.keyDown(window, { key: "ArrowDown" }));
    });
    expect(document.querySelector(".decidewarn")).not.toBeNull();
    expect(found, "不可逆的卡：\n" + found.join("\n")).toEqual([]);
    cleanup();
    found = await violations({ group: null, repos: null }, async () => {
      await wait();
      await act(async () => fireEvent.click(screen.getByRole("button", { name: /要，commit/ })));
      await wait();
    });
    expect(document.querySelector(".decidecard.answered")).not.toBeNull();
    expect(found, "回答後：\n" + found.join("\n")).toEqual([]);
    cleanup();
    found = await violations({ group: null, repos: null }, async () => {
      await wait();
      await act(async () =>
        fireEvent.click(screen.getByRole("button", { name: "回答與放行 · 自動 1" })),
      );
      await wait();
    });
    expect(screen.getByRole("dialog").textContent).toContain("你最近的回答");
    expect(found, "回答、放行與標準面板：\n" + found.join("\n")).toEqual([]);
    cleanup();
    found = await violations({ group: null, repos: null }, async () => {
      await act(async () => fireEvent.click(screen.getByRole("button", { name: "開總管會話" })));
    });
    expect(found, "總管對話框：\n" + found.join("\n")).toEqual([]);
  });
  it("⌘K 開著時沒有違規", async () => {
    const found = await violations({ group: "產品開發", repos: null }, async () => {
      await act(async () => fireEvent.keyDown(window, { key: "k", metaKey: true }));
    });
    expect(found, found.join("\n")).toEqual([]);
  });
  it("開著一份 md（檢視器＋編輯工具列）時沒有違規", async () => {
    const found = await violations({ group: "產品開發", repos: null }, async () => {
      await act(async () =>
        fireEvent.click(
          within(document.getElementById("tabs")!).getByRole("button", { name: "檔案" }),
        ),
      );
      await act(async () =>
        fireEvent.click(
          within(document.getElementById("tab-files")!).getByRole("button", { name: "a" }),
        ),
      );
      const readme = await screen.findByRole("treeitem", { name: /README\.md/ });
      await act(async () => fireEvent.click(readme));
      const viewer = document.querySelector(".viewer:not([hidden])") as HTMLElement | null;
      expect(viewer).not.toBeNull();
      await act(async () => fireEvent.click(within(viewer!).getByRole("button", { name: "編輯" })));
      expect(viewer!.querySelector("textarea")).not.toBeNull();
    });
    expect(found, found.join("\n")).toEqual([]);
  });
  const openTermMenuItem = async (label: string) => {
    // 側欄第一場會話（有小量表的那場）
    await act(async () => fireEvent.click(document.querySelector<HTMLElement>(".session button")!));
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "更多會話動作" })));
    await act(async () => fireEvent.click(screen.getByRole("menuitem", { name: label })));
  };
  it("R37：逐字稿對話框開著時沒有違規", async () => {
    const found = await violations({ group: "產品開發", repos: null }, () =>
      openTermMenuItem("逐字稿（完整對話與工具）"),
    );
    expect(found, found.join("\n")).toEqual([]);
  });
  it("R37：常用 prompt、插入 /指令、自動繼續對話框開著時沒有違規", async () => {
    for (const label of ["常用 prompt…", "插入 /指令…", "自動繼續（1/3）…"]) {
      const found = await violations({ group: "產品開發", repos: null }, () =>
        openTermMenuItem(label),
      );
      expect(found, label + "\n" + found.join("\n")).toEqual([]);
      cleanup();
      localStorage.clear();
    }
  });
  it("R37：右側欄展開 Worktree、GitHub、最近的 commit 時沒有違規", async () => {
    const found = await violations({ group: "產品開發", repos: null }, async () => {
      await act(async () =>
        fireEvent.click(
          within(document.getElementById("tabs")!).getByRole("button", { name: "Repo" }),
        ),
      );
      await act(async () =>
        fireEvent.click(
          within(document.getElementById("deeptable")!).getByRole("button", { name: "a" }),
        ),
      );
      for (const sel of [".panelworktrees", ".panelgithub", ".panelcommits"]) {
        const d = document.querySelector<HTMLDetailsElement>(sel)!;
        expect(d, sel).not.toBeNull();
        await act(async () => {
          d.open = true;
          d.dispatchEvent(new Event("toggle"));
        });
      }
      expect(document.querySelector(".wtrow")).not.toBeNull();
      expect(document.querySelector(".ghrow")).not.toBeNull();
      expect(document.querySelector(".commitrow")).not.toBeNull();
    });
    expect(found, found.join("\n")).toEqual([]);
  });
  const openTree = async () => {
    await act(async () =>
      fireEvent.click(
        within(document.getElementById("tabs")!).getByRole("button", { name: "檔案" }),
      ),
    );
    await act(async () =>
      fireEvent.click(
        within(document.getElementById("tab-files")!).getByRole("button", { name: "a" }),
      ),
    );
    return screen.findByRole("treeitem", { name: /README\.md/ });
  };
  const openTreeItem = async (name: RegExp) => {
    await openTree();
    return screen.findByRole("treeitem", { name });
  };
  it("R38：檔案樹「移到垃圾桶？」確認列與改名輸入框開著時沒有違規", async () => {
    const found = await violations({ group: "產品開發", repos: null }, async () => {
      const readme = await openTree();
      await act(async () => fireEvent.keyDown(readme, { key: "Delete" }));
      expect(screen.getByRole("button", { name: "移到垃圾桶" })).toBeTruthy();
    });
    expect(found, found.join("\n")).toEqual([]);
    cleanup();
    localStorage.clear();
    const renaming = await violations({ group: "產品開發", repos: null }, async () => {
      const readme = await openTree();
      await act(async () => fireEvent.keyDown(readme, { key: "F2" }));
      expect(screen.getByRole("textbox", { name: /新名稱/ })).toBeTruthy();
    });
    expect(renaming, renaming.join("\n")).toEqual([]);
  });
  it("R38：⌘K「%」搜內容的結果沒有違規", async () => {
    const found = await violations({ group: "產品開發", repos: null }, async () => {
      await act(async () => fireEvent.keyDown(window, { key: "k", metaKey: true }));
      fireEvent.change(screen.getByRole("combobox", { name: "搜尋或執行指令" }), {
        target: { value: "%待辦" },
      });
      await screen.findByText("待辦先記在 README");
    });
    expect(found, found.join("\n")).toEqual([]);
  });
  it("R38：二進位檔的檢視器（用預設 App 開啟／在 Finder 中顯示）沒有違規", async () => {
    const binary = await violations({ group: "產品開發", repos: null }, async () => {
      const pdf = await openTreeItem(/spec\.pdf/);
      await act(async () => fireEvent.click(pdf));
      await screen.findByRole("button", { name: "用預設 App 開啟" });
    });
    expect(binary, binary.join("\n")).toEqual([]);
  });
  it("R38：狀態列版本（已更新／沒裝）與「已更新」對話框開著時沒有違規", async () => {
    localStorage.setItem("workbench:build:seen", JSON.stringify("aaaaaaa"));
    const found = await violations({ group: "產品開發", repos: null }, async () => {
      const chip = await screen.findByRole("button", { name: "已更新 · 1 項改動" });
      expect(screen.getByRole("button", { name: "1 個改動沒裝" })).toBeTruthy();
      expect(screen.getByRole("button", { name: "更新 agent 的 skill" })).toBeTruthy();
      await act(async () => fireEvent.click(chip));
      expect(screen.getByText("可以驗收的（docs/TESTING.md，1 項）")).toBeTruthy();
    });
    expect(found, found.join("\n")).toEqual([]);
  });
  it("右側欄開著（檔案／變更／資訊）時沒有違規", async () => {
    const found = await violations({ group: "產品開發", repos: null }, async () => {
      // 跟 app.test 一樣：Repo 分頁的表格點 repo 名開右側欄
      await act(async () =>
        fireEvent.click(
          within(document.getElementById("tabs")!).getByRole("button", { name: "Repo" }),
        ),
      );
      await act(async () =>
        fireEvent.click(
          within(document.getElementById("deeptable")!).getByRole("button", { name: "a" }),
        ),
      );
      expect(document.getElementById("repopanel")).not.toBeNull();
    });
    expect(found, found.join("\n")).toEqual([]);
  });
});
