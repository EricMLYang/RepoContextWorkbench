import { act, cleanup, render, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Markdown } from "../lib/markdown";
import { clearMermaidCache } from "../lib/mdMermaid";

// jsdom 沒有版面量測，mermaid 本體換成假的：只看我們怎麼接它。
const m = vi.hoisted(() => ({
  initialize: vi.fn(),
  render: vi.fn<(id: string, src: string) => Promise<{ svg: string }>>(),
}));
vi.mock("mermaid", () => ({ default: m }));

const hooks = () => ({
  onLink: vi.fn(),
  image: vi.fn((_src: string, alt: string, key: string) => <span key={key}>[img {alt}]</span>),
});

const fence = (src: string) => "```mermaid\n" + src + "\n```";
const ok = (id: string, src: string) =>
  Promise.resolve({ svg: `<svg id="${id}" data-src="${src.replace(/\W/g, "")}"></svg>` });

/** 可以手動 resolve 的 render。 */
function deferred() {
  let resolve!: (v: { svg: string }) => void;
  const p = new Promise<{ svg: string }>((r) => (resolve = r));
  return { p, resolve };
}

beforeEach(() => {
  clearMermaidCache();
  m.render.mockReset();
  m.render.mockImplementation(ok);
});
afterEach(() => cleanup());

describe("流程圖（Mermaid）", () => {
  it("```mermaid 走流程圖元件，成功時顯示 svg；設定用 strict", async () => {
    const { container: c } = render(<Markdown hooks={hooks()} text={fence("graph TD; A-->B")} />);
    expect(c.querySelector(".mdmermaid-loading")).not.toBeNull();
    await waitFor(() => expect(c.querySelector(".mdmermaid svg")).not.toBeNull());
    expect(c.querySelector("pre")).toBeNull();
    expect(m.render).toHaveBeenCalledWith(expect.stringMatching(/^mmd-/), "graph TD; A-->B");
    expect(m.initialize).toHaveBeenCalledWith(
      expect.objectContaining({
        securityLevel: "strict",
        startOnLoad: false,
        secure: expect.arrayContaining(["securityLevel", "dompurifyConfig"]),
      }),
    );
  });

  it("語法錯誤：顯示原始碼＋一行錯誤，不留下 mermaid 塞到 body 的元素，其他內容照常", async () => {
    m.render.mockImplementation((id: string) => {
      const d = document.createElement("div");
      d.id = "d" + id;
      document.body.appendChild(d);
      return Promise.reject(new Error("Parse error on line 1:\ngraph ???\n---^\nExpecting 'SEMI'"));
    });
    const { container: c } = render(
      <Markdown hooks={hooks()} text={"前文\n\n" + fence("graph ???") + "\n\n後文"} />,
    );
    await waitFor(() => expect(c.querySelector(".mdmermaid-msg")).not.toBeNull());
    expect(c.querySelector(".mdmermaid-msg")!.textContent).toBe(
      "Mermaid 錯誤：Parse error on line 1: Expecting 'SEMI'",
    );
    expect(c.querySelector(".mdmermaid-error pre code")!.textContent).toBe("graph ???");
    expect(document.body.querySelector("[id^='dmmd-']")).toBeNull();
    expect([...c.querySelectorAll("p")].map((p) => p.textContent)).toEqual(["前文", "後文"]);
  });

  it("同一段原始碼不重畫：重新 render、卸載再掛回去都用快取", async () => {
    const text = fence("graph LR; X-->Y");
    const r = render(<Markdown hooks={hooks()} text={text} />);
    await waitFor(() => expect(r.container.querySelector(".mdmermaid svg")).not.toBeNull());
    r.rerender(<Markdown hooks={hooks()} text={text} />);
    r.unmount();
    const { container: c } = render(<Markdown hooks={hooks()} text={text} />);
    // 快取命中：一掛上就有圖，沒有佔位
    expect(c.querySelector(".mdmermaid svg")).not.toBeNull();
    expect(m.render).toHaveBeenCalledTimes(1);
  });

  it("畫好的圖被擠出快取：畫面上那張照樣顯示，不退回等待中、也不重畫", async () => {
    const text = fence("graph LR; S-->T");
    const r = render(<Markdown hooks={hooks()} text={text} />);
    await waitFor(() => expect(r.container.querySelector(".mdmermaid svg")).not.toBeNull());
    clearMermaidCache();
    r.rerender(<Markdown hooks={hooks()} text={"前面多一段\n\n" + text} />);
    expect(r.container.querySelector(".mdmermaid svg")).not.toBeNull();
    expect(r.container.querySelector(".pending")).toBeNull();
    expect(m.render).toHaveBeenCalledTimes(1);
  });

  it("原始碼換了：新的圖畫好前保留上一張；舊的結果晚到也不會蓋掉新的", async () => {
    const r = render(<Markdown hooks={hooks()} text={fence("graph A")} />);
    await waitFor(() => expect(r.container.querySelector("svg[data-src=graphA]")).not.toBeNull());
    const slowB = deferred();
    const fastC = deferred();
    m.render.mockImplementation((_id, src) => (src === "graph B" ? slowB.p : fastC.p));
    r.rerender(<Markdown hooks={hooks()} text={fence("graph B")} />);
    // 等待中：還是上一張，標成 pending
    expect(r.container.querySelector(".mdmermaid.pending svg[data-src=graphA]")).not.toBeNull();
    await waitFor(() => expect(m.render).toHaveBeenCalledWith(expect.any(String), "graph B"));
    r.rerender(<Markdown hooks={hooks()} text={fence("graph C")} />);
    await act(async () => slowB.resolve({ svg: '<svg data-src="graphB"></svg>' }));
    await waitFor(() => expect(m.render).toHaveBeenCalledWith(expect.any(String), "graph C"));
    expect(r.container.querySelector("svg[data-src=graphB]")).toBeNull();
    await act(async () => fastC.resolve({ svg: '<svg data-src="graphC"></svg>' }));
    await waitFor(() => expect(r.container.querySelector("svg[data-src=graphC]")).not.toBeNull());
    expect(r.container.querySelector(".pending")).toBeNull();
  });

  it("卸載後結果才回來：不更新畫面、不報錯", async () => {
    const d = deferred();
    m.render.mockImplementation(() => d.p);
    const errors = vi.spyOn(console, "error").mockImplementation(() => {});
    const r = render(<Markdown hooks={hooks()} text={fence("graph Z")} />);
    await waitFor(() => expect(m.render).toHaveBeenCalled());
    r.unmount();
    await act(async () => d.resolve({ svg: "<svg></svg>" }));
    expect(errors).not.toHaveBeenCalled();
    errors.mockRestore();
  });

  it("前面段落增減，後面的圖不重掛（key 穩定）", async () => {
    const tail = "\n\n" + fence("graph K");
    const r = render(<Markdown hooks={hooks()} text={"一段" + tail} />);
    await waitFor(() => expect(r.container.querySelector(".mdmermaid svg")).not.toBeNull());
    const el = r.container.querySelector(".mdmermaid");
    r.rerender(<Markdown hooks={hooks()} text={"# 標題\n\n一段\n\n> 引言\n\n另一段" + tail} />);
    expect(r.container.querySelector(".mdmermaid")).toBe(el);
  });

  it("圖裡的連結點不出去、表單元件冒充不了待辦方塊", async () => {
    m.render.mockImplementation(() =>
      Promise.resolve({
        svg:
          '<svg><a href="https://e.com" target="_blank"><text>x</text></a>' +
          '<foreignObject><li class="task"><input type="checkbox"></li><button>b</button></foreignObject>' +
          '<use href="#marker"></use></svg>',
      }),
    );
    const { container: c } = render(
      <Markdown hooks={hooks()} text={"- [ ] 真的待辦\n\n" + fence("graph Q")} />,
    );
    await waitFor(() => expect(c.querySelector(".mdmermaid svg")).not.toBeNull());
    const svg = c.querySelector(".mdmermaid svg")!;
    expect(svg.querySelector("a")!.hasAttribute("href")).toBe(false);
    expect(svg.querySelector("a")!.hasAttribute("target")).toBe(false);
    expect(svg.querySelector("input, button")).toBeNull();
    expect(svg.querySelector("use")!.getAttribute("href")).toBe("#marker");
    expect(c.querySelectorAll("li.task > input[type=checkbox]").length).toBe(1);
  });

  it("一般的 ```js 區塊不受影響", () => {
    const { container: c } = render(<Markdown hooks={hooks()} text={"```js\nconst a = 1;\n```"} />);
    expect(c.querySelector("pre.mdcode[data-lang=js] code")!.textContent).toBe("const a = 1;");
    expect(c.querySelector(".mdmermaid")).toBeNull();
    expect(m.render).not.toHaveBeenCalled();
  });
});
