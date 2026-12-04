import { useEffect, useState } from "react";
import type { Mermaid, MermaidConfig } from "mermaid";

/**
 * ```mermaid 程式碼區塊畫成圖。mermaid 很大，只在文件裡真的出現 mermaid 區塊時才 `import()`。
 *
 * 安全：md 是不可信輸入，這裡是 `markdown.tsx` 允許 innerHTML 的兩處之一，只塞 `mermaid.render` 回傳的 SVG。
 * `securityLevel: "strict"`：圖裡的 click／callback 不綁、標籤文字經 mermaid 內建的 DOMPurify 清過，
 * 最後整張 SVG 再經 DOMPurify（拿掉 script、on* 事件屬性、javascript: 連結）；`secure` 鎖住的設定
 * 不能被圖裡的 `%%{init}%%`／front matter 改回去（含 DOMPurify 設定、themeCSS）。外部圖片另有 CSP 擋。
 * DOMPurify 預設仍放行 `<a href>`、`<input>` 這類元素（strict 下 `click X href` 也會產生連結），所以進快取前
 * 再由 `harden` 拿掉連結目標與表單元件：圖裡點不出 App、也冒充不了待辦方塊（`taskIndex` 靠方塊的畫面順序）。
 */

type Outcome = { svg: string } | { error: string };

// 同一段原始碼只畫一次（編輯器即時預覽每個按鍵都會重算整份）；只留最近幾十張。
const cache = new Map<string, Outcome>();
const CACHE_MAX = 60;

function remember(src: string, out: Outcome) {
  cache.delete(src);
  if (cache.size >= CACHE_MAX) cache.delete(cache.keys().next().value!);
  cache.set(src, out);
}

/** 測試用：清掉已畫好的圖。 */
export function clearMermaidCache() {
  cache.clear();
}

function cssVar(name: string, fallback: string) {
  const v = getComputedStyle(document.documentElement).getPropertyValue(name).trim();
  return v || fallback;
}

function config(): MermaidConfig {
  // 配色跟 App 的 CSS 變數走（mermaid 要具體色碼來推導深淺，不能直接給 var(...)）。
  const bg = cssVar("--bg", "#15181e");
  const panel = cssVar("--panel", "#1c2028");
  const panel2 = cssVar("--panel2", "#242a34");
  const line = cssVar("--line", "#303744");
  const ink = cssVar("--ink", "#e9edf4");
  const sub = cssVar("--sub", "#a0aaba");
  const font = getComputedStyle(document.documentElement).fontFamily || "system-ui, sans-serif";
  const fit = { useMaxWidth: false };
  return {
    startOnLoad: false,
    securityLevel: "strict",
    suppressErrorRendering: true,
    maxTextSize: 50000,
    maxEdges: 500,
    secure: [
      "secure",
      "securityLevel",
      "startOnLoad",
      "maxTextSize",
      "suppressErrorRendering",
      "maxEdges",
      "dompurifyConfig",
      "themeCSS",
    ],
    theme: "base",
    fontFamily: font,
    themeVariables: {
      darkMode: true,
      background: bg,
      fontFamily: font,
      fontSize: "14px",
      primaryColor: panel2,
      primaryTextColor: ink,
      primaryBorderColor: "#59677d",
      secondaryColor: panel,
      tertiaryColor: panel,
      lineColor: sub,
      textColor: ink,
      mainBkg: panel2,
      nodeBorder: "#59677d",
      clusterBkg: panel,
      clusterBorder: line,
      edgeLabelBackground: panel,
      titleColor: ink,
      noteBkgColor: "#3a3424",
      noteTextColor: ink,
      noteBorderColor: "#6b5d3a",
    },
    // 用圖本來的大小；太寬時由外面的容器橫向捲，不縮到看不見字。
    flowchart: fit,
    sequence: fit,
    class: fit,
    state: fit,
    er: fit,
    gantt: fit,
    journey: fit,
    timeline: fit,
    gitGraph: fit,
    mindmap: fit,
    requirement: fit,
    architecture: fit,
    block: fit,
    c4: fit,
  };
}

let loading: Promise<Mermaid> | null = null;

function loadMermaid(): Promise<Mermaid> {
  loading ??= import("mermaid").then(
    (m) => {
      m.default.initialize(config());
      return m.default;
    },
    (e) => {
      loading = null;
      throw e;
    },
  );
  return loading;
}

/** mermaid 的錯誤常是好幾行（含 ^ 指示）；取第一行＋最後一行，夠看出哪裡錯。 */
function shortError(e: unknown): string {
  const msg = e instanceof Error ? e.message : String(e);
  const lines = msg
    .split("\n")
    .map((l) => l.trim())
    .filter(Boolean);
  const s = lines.length > 1 ? lines[0] + " " + lines[lines.length - 1] : (lines[0] ?? "未知錯誤");
  return s.length > 200 ? s.slice(0, 199) + "…" : s;
}

/** 在惰性的 <template> 裡（不跑 script、不載圖）拿掉連結目標和表單元件。 */
function harden(svg: string): string {
  const t = document.createElement("template");
  t.innerHTML = svg;
  for (const el of t.content.querySelectorAll(
    "input, button, select, textarea, form, iframe, object, embed, script",
  ))
    el.remove();
  for (const a of t.content.querySelectorAll("a")) {
    a.removeAttribute("href");
    a.removeAttribute("xlink:href");
    a.removeAttributeNS("http://www.w3.org/1999/xlink", "href");
    a.removeAttribute("target");
  }
  return t.innerHTML;
}

let seq = 0;
let queue: Promise<unknown> = Promise.resolve();

/** 一次畫一張（mermaid 有全域狀態）；畫完不論成敗都清掉它暫放在 body 的元素。 */
function draw(src: string): Promise<Outcome> {
  const run = async (): Promise<Outcome> => {
    const hit = cache.get(src);
    if (hit) return hit;
    let mermaid: Mermaid;
    try {
      mermaid = await loadMermaid();
    } catch (e) {
      // 載入失敗不快取，下次再試
      return { error: "Mermaid 載入失敗：" + shortError(e) };
    }
    const id = "mmd-" + ++seq;
    let out: Outcome;
    try {
      out = { svg: harden((await mermaid.render(id, src)).svg) };
    } catch (e) {
      out = { error: "Mermaid 錯誤：" + shortError(e) };
    } finally {
      for (const x of [id, "d" + id, "i" + id]) document.getElementById(x)?.remove();
    }
    remember(src, out);
    return out;
  };
  const p = queue.then(run, run);
  queue = p.catch(() => undefined);
  return p;
}

/** 已經有一張圖在畫面上時，等打字停一下再畫，免得每個按鍵都跑一次 mermaid。 */
const TYPING_DELAY = 250;

/**
 * 一張 mermaid 圖。新的圖畫好前保留上一張（打字途中不閃）；非同步結果回來時已卸載或原始碼已換就不更新畫面。
 * 語法錯誤：有上一張成功的圖就保留它＋一行錯誤，沒有就顯示原始碼＋一行錯誤。
 */
export function MermaidDiagram({ src }: { src: string }) {
  const [prev, setPrev] = useState<{ src: string; out: Outcome } | null>(null);
  // 快取只留最近幾十張：這張的結果被別張擠出去時，自己記著的那份照用
  // （不然改同份文件的另一張圖改久了，這張會一直停在等待中的半透明）。
  const cur = cache.get(src) ?? (prev?.src === src ? prev.out : undefined);
  const [lastSvg, setLastSvg] = useState<string | null>(null);
  const [, setTick] = useState(0);
  // 結果到了（或從快取直接拿到）就記成「上一次畫好的」：render 中依條件更新，React 允許這種寫法。
  if (cur && (prev?.src !== src || prev.out !== cur)) {
    setPrev({ src, out: cur });
    if ("svg" in cur) setLastSvg(cur.svg);
  }
  const shown = prev !== null;
  useEffect(() => {
    if (cache.has(src)) return;
    let alive = true;
    const t = setTimeout(
      () => {
        void draw(src).then((out) => {
          if (!alive) return;
          // 載入失敗沒進快取：直接記成這次的結果
          if (!cache.has(src)) setPrev({ src, out });
          else setTick((n) => n + 1);
        });
      },
      shown ? TYPING_DELAY : 0,
    );
    return () => {
      alive = false;
      clearTimeout(t);
    };
    // shown 只決定要不要等一下，不需要因為它重跑
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [src]);

  const view = cur ?? prev?.out ?? null;
  const pending = !cur;
  if (!view)
    return (
      <div className="mdmermaid mdmermaid-loading" role="status">
        Mermaid 圖繪製中…
      </div>
    );
  if ("svg" in view)
    return (
      <div
        className={"mdmermaid" + (pending ? " pending" : "")}
        // 只放 mermaid（strict＋DOMPurify）的輸出（見檔頭）。
        dangerouslySetInnerHTML={{ __html: view.svg }}
      />
    );
  return (
    <div className="mdmermaid-error">
      <div className="mdmermaid-msg" role="alert">
        {view.error}
        {lastSvg ? "（先顯示上一張畫好的圖）" : null}
      </div>
      {lastSvg ? (
        <div className="mdmermaid pending" dangerouslySetInnerHTML={{ __html: lastSvg }} />
      ) : (
        <pre className="mdcode" data-lang="mermaid">
          <code>{src}</code>
        </pre>
      )}
    </div>
  );
}
