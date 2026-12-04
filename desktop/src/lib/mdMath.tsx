import { useEffect, useState } from "react";
import type { KatexOptions } from "katex";

/**
 * Markdown 裡的數學式（KaTeX）。katex＋它的 CSS／字型延後載入：文件裡真的有數學才載，App 啟動不付這個成本。
 *
 * 安全：md 是不可信輸入，這裡是 `markdown.tsx` 允許 innerHTML 的兩處之一，只塞 `katex.renderToString` 的輸出。
 * `trust: false` 關掉 \href、\url、\includegraphics、\htmlClass／\htmlId／\htmlStyle／\htmlData
 * （會產生連結、外部資源、任意 class／style 的指令一律不展開，原樣顯示成紅字）；
 * KaTeX 自己會跳脫所有文字，不會吐出 script／事件屬性。`maxExpand`／`maxSize` 擋巨集炸彈和蓋住畫面的超大框線。
 */
const OPTIONS: KatexOptions = {
  throwOnError: false,
  trust: false,
  // 中文寫在數學式裡很常見；"ignore" 照 KaTeX 能排的排，不在 console 洗警告。
  strict: "ignore",
  maxExpand: 1000,
  maxSize: 20,
  errorColor: "var(--red)",
  output: "htmlAndMathml",
};

type Katex = typeof import("katex").default;
let katex: Katex | null = null;
let loading: Promise<Katex> | null = null;

/** 載入 KaTeX（含 CSS）；失敗時下次再試。 */
export function loadKatex(): Promise<Katex> {
  loading ??= Promise.all([import("katex"), import("katex/dist/katex.min.css")]).then(
    ([m]) => (katex = m.default),
    (e) => {
      loading = null;
      throw e;
    },
  );
  return loading;
}

// 同一段 TeX 不重排（編輯器即時預覽每個按鍵都會重算整份）。只留最近用過的幾百筆。
const cache = new Map<string, string>();
const CACHE_MAX = 500;

function render(k: Katex, tex: string, display: boolean): string {
  const ck = (display ? "D" : "I") + tex;
  let html = cache.get(ck);
  if (html === undefined) {
    html = k.renderToString(tex, { ...OPTIONS, displayMode: display });
    if (cache.size >= CACHE_MAX) cache.delete(cache.keys().next().value!);
  } else cache.delete(ck);
  cache.set(ck, html);
  return html;
}

/** 一段數學式。KaTeX 還沒載入時先顯示原始 TeX（淡色），載好後換成排版結果。 */
export function MathTex({ tex, display }: { tex: string; display: boolean }) {
  const [, setReady] = useState(katex !== null);
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    if (katex) return;
    let alive = true;
    loadKatex().then(
      () => alive && setReady(true),
      () => alive && setFailed(true),
    );
    return () => {
      alive = false;
    };
  }, []);
  const cls = display ? "mdmath mdmath-display" : "mdmath";
  if (!katex)
    return (
      <span
        className={cls + " mdmath-src"}
        title={failed ? "KaTeX 載入失敗，顯示原始 TeX" : undefined}
      >
        {display ? tex : "$" + tex + "$"}
      </span>
    );
  // 只放 KaTeX 的輸出（見檔頭）。
  return <span className={cls} dangerouslySetInnerHTML={{ __html: render(katex, tex, display) }} />;
}
