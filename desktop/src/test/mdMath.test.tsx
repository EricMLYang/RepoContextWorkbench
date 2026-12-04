import { cleanup, render } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { Markdown } from "../lib/markdown";
import { loadKatex } from "../lib/mdMath";

afterEach(() => cleanup());
// KaTeX 是延後載入的；先載好，下面的 render 就是同步排版
beforeAll(async () => {
  await loadKatex();
});

const hooks = () => ({
  onLink: vi.fn(),
  image: vi.fn((_src: string, alt: string, key: string) => <span key={key}>[img {alt}]</span>),
});

const md = (text: string) => render(<Markdown hooks={hooks()} text={text} />).container;
const tex = (el: Element) =>
  [...el.querySelectorAll(".katex annotation")].map((a) => a.textContent);

describe("數學式（KaTeX）", () => {
  it("使用者的例子：區塊 $$…$$ 同一行", () => {
    const c = md("$$P_{\\text{E2E}} = \\prod_{i=1}^{n} \\Big(p_i + (1 - p_i) \\cdot r_i\\Big)$$");
    expect(c.querySelector(".mdmath-block .katex-display")).not.toBeNull();
    expect(c.querySelector(".katex-error")).toBeNull();
    expect(tex(c)).toEqual([
      "P_{\\text{E2E}} = \\prod_{i=1}^{n} \\Big(p_i + (1 - p_i) \\cdot r_i\\Big)",
    ]);
    expect(c.querySelector("p")).toBeNull();
  });

  it("$$ 獨立一行、跨多行；段落後面直接接 $$ 也算", () => {
    const c = md(["前文", "$$", "a = b", "+ c", "$$", "後文"].join("\n"));
    expect(c.querySelectorAll(".mdmath-block .katex-display").length).toBe(1);
    expect(tex(c)).toEqual(["a = b\n+ c"]);
    expect([...c.querySelectorAll("p")].map((p) => p.textContent)).toEqual(["前文", "後文"]);
  });

  it("$$ 開頭帶內容、結尾帶內容", () => {
    const c = md("$$ x\ny $$");
    expect(tex(c)).toEqual([" x\ny "]);
  });

  it("$$ 沒收尾（或中間有空行）就當一般文字", () => {
    const c = md("$$\nx\n\ny\n$$");
    expect(c.querySelector(".katex")).toBeNull();
    expect(c.textContent).toContain("$$");
  });

  it("```math 程式碼區塊", () => {
    const c = md("```math\n\\frac{a}{b}\n```");
    expect(c.querySelector(".mdmath-block .katex-display")).not.toBeNull();
    expect(tex(c)).toEqual(["\\frac{a}{b}"]);
    expect(c.querySelector("pre")).toBeNull();
  });

  it("行內 $x^2$，前後文字照常", () => {
    const c = md("面積是 $x^2$ 平方公尺");
    const p = c.querySelector("p")!;
    expect(p.querySelector(".mdmath .katex")).not.toBeNull();
    expect(p.querySelector(".katex-display")).toBeNull();
    expect(tex(c)).toEqual(["x^2"]);
    expect(p.firstChild!.textContent).toBe("面積是 ");
  });

  it("中文緊貼著 $ 也是數學", () => {
    expect(tex(md("面積是$x^2$平方公尺，機率$p_i$。"))).toEqual(["x^2", "p_i"]);
  });

  it("金額、環境變數不當數學", () => {
    for (const s of [
      "花了 $5 和 $10",
      "US$5 與 US$6",
      "$5,$6 都可以",
      "價格 $ 10 $ 20",
      "路徑 $HOME/$USER 底下",
      "US$5 起，NT$x 另計",
    ]) {
      const c = md(s);
      expect(c.querySelector(".katex"), s).toBeNull();
      expect(c.textContent).toBe(s);
      cleanup();
    }
  });

  it("\\$ 是跳脫：顯示成 $，也不會開啟數學", () => {
    const c = md("價格 \\$5 到 \\$x\\$ 都行");
    expect(c.querySelector(".katex")).toBeNull();
    expect(c.textContent).toBe("價格 $5 到 $x$ 都行");
  });

  it("數學裡的 \\$ 不算結尾", () => {
    const c = md("$a\\$b$ 後");
    expect(tex(c)).toEqual(["a\\$b"]);
  });

  it("行內 code 與程式碼區塊裡的 $ 不動", () => {
    const c = md("執行 `echo $HOME$x` 試試\n\n```sh\necho $a $b$\n```");
    expect(c.querySelector(".katex")).toBeNull();
    expect(c.querySelector("p code")!.textContent).toBe("echo $HOME$x");
    expect(c.querySelector("pre code")!.textContent).toBe("echo $a $b$");
  });

  it("數學裡的 * _ [ ] 不變成強調或連結；數學外的強調照常且可以包住數學", () => {
    const c = md("$a*b*c$ 與 $x_1 + y_1 = [z](w)$ 和 **粗 $k$** 還有 *斜*");
    expect(tex(c)).toEqual(["a*b*c", "x_1 + y_1 = [z](w)", "k"]);
    expect(c.querySelectorAll("em").length).toBe(1);
    expect(c.querySelector("em")!.textContent).toBe("斜");
    expect(c.querySelector("a")).toBeNull();
    expect(c.querySelector("strong .katex")).not.toBeNull();
  });

  it("清單項目、待辦、引言裡的數學", () => {
    const c = md(["- 第一 $a$", "- [ ] 待辦 $b$", "", "> 引言 $c$", ">", "> $$d$$"].join("\n"));
    expect(c.querySelector("li .katex")).not.toBeNull();
    expect(c.querySelector("li.task .katex")).not.toBeNull();
    expect(c.querySelector("li.task > input[type=checkbox]")).not.toBeNull();
    expect(c.querySelector("blockquote p .katex")).not.toBeNull();
    expect(c.querySelector("blockquote .mdmath-block .katex-display")).not.toBeNull();
    expect(tex(c)).toEqual(["a", "b", "c", "d"]);
  });

  it("表格儲存格裡的數學；$|x|$ 的直線不切儲存格", () => {
    const c = md(["| 式 | 值 |", "|---|---|", "| $|x|$ | $a*b$ |", "| 花 $5 | $10 |"].join("\n"));
    const rows = [...c.querySelectorAll("tbody tr")];
    expect(rows.length).toBe(2);
    expect(rows[0].querySelectorAll("td").length).toBe(2);
    expect(tex(rows[0])).toEqual(["|x|", "a*b"]);
    expect([...rows[1].querySelectorAll("td")].map((td) => td.textContent)).toEqual([
      "花 $5",
      "$10",
    ]);
  });

  it("連結文字裡可以有數學；連結網址裡的 $ 保持原文", () => {
    const h = hooks();
    const c = render(<Markdown hooks={h} text="[看 $x$](docs/$y$.md)" />).container;
    expect(c.querySelector("a .katex")).not.toBeNull();
    c.querySelector("a")!.click();
    expect(h.onLink).toHaveBeenCalledWith("docs/$y$.md");
  });

  it("不信任的 TeX：\\href／\\url／\\includegraphics 不會產生連結或圖片", () => {
    const c = md(
      "$\\href{javascript:alert(1)}{x}$ $\\url{https://e.com}$ $\\includegraphics{https://e.com/a.png}$ $\\htmlId{x}{y}$",
    );
    expect(c.querySelector("a")).toBeNull();
    expect(c.querySelector("img")).toBeNull();
    expect(c.querySelector("#x")).toBeNull();
    // 不展開的指令原樣顯示（KaTeX 用 errorColor 標色）
    expect(c.textContent).toContain("\\href");
    expect(c.textContent).toContain("\\includegraphics");
  });

  it("語法錯的 TeX 不會讓預覽壞掉，顯示成錯誤字", () => {
    const c = md("前 $\\frac{a$ 後\n\n下一段");
    expect(c.querySelector(".katex-error")).not.toBeNull();
    expect(c.querySelectorAll("p").length).toBe(2);
  });

  it("沒有 $ 的既有語法輸出不變", () => {
    const c = md("一段 **粗** 和 *斜* 還有 `code` 與 [連結](a.md)");
    expect(c.querySelector("p")!.innerHTML).toBe(
      '一段 <strong>粗</strong> 和 <em>斜</em> 還有 <code>code</code> 與 <a href="#" title="a.md">連結</a>',
    );
  });
});
