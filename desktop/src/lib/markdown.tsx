import type { ReactNode } from "react";
import { langOf, tokenizeLine, type HlState } from "./highlight";
import { MathTex } from "./mdMath";
import { MermaidDiagram } from "./mdMermaid";

/** 程式碼區塊：標了認得的語言就輕量上色，不然原樣。 */
function highlighted(lines: string[], tag: string | undefined): ReactNode {
  const lang = langOf(tag);
  if (!lang) return lines.join("\n");
  const st: HlState = { block: null };
  return lines.map((l, i) => (
    <span key={i}>
      {tokenizeLine(l, lang, st).map((t, j) =>
        t.cls ? (
          <span key={j} className={"tk-" + t.cls}>
            {t.text}
          </span>
        ) : (
          t.text
        ),
      )}
      {i < lines.length - 1 ? "\n" : null}
    </span>
  ));
}

/**
 * 唯讀檢視器用的 Markdown → React（只產生 React 元素，不用 innerHTML——repo 裡的 md 不能在 App 裡跑腳本）。
 * 支援：標題、段落、清單（巢狀、待辦勾選）、引言、程式碼區塊、表格、分隔線、front matter；
 * 行內：`code`、**粗**、*斜*、~~刪除~~、[連結](…)、![圖](…)、<網址>（底線不當強調，免得 snake_case 變斜體）。
 * 數學式（KaTeX）：`$…$`、`$$…$$`（單行或跨行）、```math；`\$` 是字面上的錢號。流程圖：```mermaid。
 * 原始 HTML 一律當文字顯示。
 *
 * innerHTML 只有兩處例外，都集中在小元件裡、只塞函式庫自己產生的輸出，md 原文不會直接進 DOM：
 * - `mdMath.tsx`：`katex.renderToString`。`trust: false`（不展開 \href／\url／\includegraphics／\html*，
 *   產生不了連結、外部資源、任意 class／style），文字一律由 KaTeX 跳脫；`maxExpand`／`maxSize` 擋巨集炸彈。
 * - `mdMermaid.tsx`：`mermaid.render` 的 SVG。`securityLevel: "strict"`（click／callback 不綁、標籤經 DOMPurify），
 *   輸出整張再過 DOMPurify（去掉 script、on* 屬性、javascript: 連結），`secure` 鎖住圖裡 `%%{init}%%` 改不了的設定；
 *   進快取前再拿掉 `<a>` 的連結目標和表單元件（點不出 App、冒充不了待辦方塊）。
 * 兩者都不用 eval／new Function（CSP 維持 `script-src 'self'`），外部圖片／字型也被 CSP 擋在外面。
 */
export interface MdHooks {
  /** 點連結（相對路徑或網址），由檢視器決定開檔或複製。 */
  onLink(href: string): void;
  /** 圖片（相對路徑由檢視器去讀；網址不載入）。 */
  image(src: string, alt: string, key: string): ReactNode;
  /** 待辦方塊可以點（檢視器用事件委派處理，見 `toggleTask`）；沒給＝唯讀。 */
  tasks?: boolean;
}

const FENCE = /^\s{0,3}(```+|~~~+)\s*([^`\s]*)?.*$/;
const HEADING = /^\s{0,3}(#{1,6})\s+(.*?)\s*#*\s*$/;
const HR = /^\s{0,3}([-*_])(\s*\1){2,}\s*$/;
const QUOTE = /^\s{0,3}>\s?(.*)$/;
const ITEM = /^(\s*)([-*+]|\d{1,9}[.)])\s+(.*)$/;
const TABLE_SEP = /^\s*\|?\s*:?-{2,}:?\s*(\|\s*:?-{2,}:?\s*)*\|?\s*$/;

/** 表格一列切成儲存格：`\|` 和數學式（`$|x|$`）裡的 `|` 不切。 */
function cells(line: string): string[] {
  let t = line.trim();
  if (t.startsWith("|")) t = t.slice(1);
  if (t.endsWith("|") && !t.endsWith("\\|")) t = t.slice(0, -1);
  const math = scan(t).filter((x) => x.kind === "math");
  const out: string[] = [];
  let start = 0;
  for (let i = 0; i < t.length; i++)
    if (t[i] === "|" && t[i - 1] !== "\\" && !math.some((m) => m.start < i && i < m.end)) {
      out.push(t.slice(start, i));
      start = i + 1;
    }
  out.push(t.slice(start));
  return out.map((c) => c.trim().replace(/\\\|/g, "|"));
}

function indentOf(line: string) {
  return line.length - line.trimStart().length;
}

const INLINE =
  /(`+)([\s\S]*?[^`])\1(?!`)|!\[([^\]]*)\]\(\s*<?([^)\s>]*)>?(?:\s+"[^"]*")?\s*\)|\[([^\]]+)\]\(\s*<?([^)\s>]*)>?(?:\s+"[^"]*")?\s*\)|<(https?:\/\/[^\s>]+)>|(\*\*)(?=\S)([\s\S]*?\S)\*\*|~~(?=\S)([\s\S]*?\S)~~|(\*)(?=\S)([\s\S]*?\S)\*/;

const CODE = /(`+)([\s\S]*?[^`])\1(?!`)/y;

/** 行內先抽出來、不再參與其他行內語法的片段：`code`、數學式、跳脫的 `\$`。 */
interface Span {
  kind: "code" | "math" | "dollar";
  start: number;
  end: number;
  /** code：內容；math：TeX。 */
  body: string;
  display: boolean;
}

/**
 * 行內數學的結尾 `$`：前面不是空白也不是 `\`、後面不接英數字
 * （`花了 $5 和 $10`、`$HOME/$USER` 都不算數學；中文緊貼著 `$` 沒關係）。
 */
function mathEnd(s: string, from: number): number {
  for (let q = s.indexOf("$", from); q >= 0; q = s.indexOf("$", q + 1))
    if (q > from && !/\s/.test(s[q - 1]) && s[q - 1] !== "\\" && !/\w/.test(s[q + 1] ?? ""))
      return q;
  return -1;
}

/**
 * 由左往右找 `code`、`$…$`、`$$…$$`、`\$`；誰先開始誰算（跟原本 INLINE 的「最早的比對優先」一致），
 * 所以 code 裡的 `$` 不是數學、數學裡的反引號也不是 code。
 */
function scan(s: string): Span[] {
  const out: Span[] = [];
  let p = 0;
  while (p < s.length) {
    const c = s[p];
    if (c === "`") {
      CODE.lastIndex = p;
      const m = CODE.exec(s);
      if (m) {
        out.push({ kind: "code", start: p, end: p + m[0].length, body: m[2], display: false });
        p += m[0].length;
        continue;
      }
    } else if (c === "\\" && s[p + 1] === "$") {
      out.push({ kind: "dollar", start: p, end: p + 2, body: "$", display: false });
      p += 2;
      continue;
    } else if (c === "$" && s[p + 1] === "$") {
      const q = s.indexOf("$$", p + 2);
      if (q > 0 && s.slice(p + 2, q).trim()) {
        out.push({ kind: "math", start: p, end: q + 2, body: s.slice(p + 2, q), display: true });
        p = q + 2;
      } else p += 2;
      continue;
    } else if (
      c === "$" &&
      s[p + 1] !== undefined &&
      !/\s/.test(s[p + 1]) &&
      // 開頭的 `$` 前面緊貼英數字（`US$5`、`a$b`）不算
      !/\w/.test(s[p - 1] ?? "")
    ) {
      const q = mathEnd(s, p + 1);
      if (q > 0) {
        out.push({ kind: "math", start: p, end: q + 1, body: s.slice(p + 1, q), display: false });
        p = q + 1;
        continue;
      }
    }
    p++;
  }
  return out;
}

// 抽出來的片段在字串裡換成私用區字元包起來的編號，其他行內語法就看不到裡面的 `*`、`_`、`[`、`|`。
const HOLE = /\uE000(\d+)\uE001/g;

interface Ctx {
  hooks: MdHooks;
  spans: Span[];
  src: string;
  key: string;
}

/** 字串裡的片段編號換回 React 元素。 */
function fill(s: string, cx: Ctx): ReactNode[] {
  const out: ReactNode[] = [];
  let last = 0;
  for (const m of s.matchAll(HOLE)) {
    const sp = cx.spans[+m[1]];
    if (!sp) continue;
    if (m.index > last) out.push(s.slice(last, m.index));
    const k = cx.key + "~" + m[1];
    if (sp.kind === "code") out.push(<code key={k}>{sp.body.trim()}</code>);
    else if (sp.kind === "math") out.push(<MathTex key={k} tex={sp.body} display={sp.display} />);
    else out.push("$");
    last = m.index + m[0].length;
  }
  if (last < s.length) out.push(s.slice(last));
  return out;
}

/** 字串裡的片段編號換回原文（連結網址、圖片路徑與替代文字用）。 */
function raw(s: string, cx: Ctx): string {
  return s.replace(HOLE, (h, i: string) => {
    const sp = cx.spans[+i];
    return sp ? cx.src.slice(sp.start, sp.end) : h;
  });
}

/** 行內語法。 */
export function inline(text: string, hooks: MdHooks, key = "i"): ReactNode[] {
  const spans = scan(text);
  if (!spans.length) return parse(text, { hooks, spans, src: text, key }, key);
  // 原文裡本來就有的私用區字元換掉，免得被當成片段編號
  if (/[\uE000\uE001]/.test(text))
    return inline(text.replace(/[\uE000\uE001]/g, "\uFFFD"), hooks, key);
  let s = "";
  let last = 0;
  spans.forEach((sp, i) => {
    s += text.slice(last, sp.start) + "\uE000" + i + "\uE001";
    last = sp.end;
  });
  s += text.slice(last);
  return parse(s, { hooks, spans, src: text, key }, key);
}

function parse(text: string, cx: Ctx, key: string): ReactNode[] {
  const { hooks } = cx;
  const out: ReactNode[] = [];
  let rest = text;
  let n = 0;
  while (rest) {
    const m = INLINE.exec(rest);
    if (!m) {
      out.push(...fill(rest, cx));
      break;
    }
    if (m.index > 0) out.push(...fill(rest.slice(0, m.index), cx));
    const k = key + "-" + n++;
    if (m[1]) out.push(<code key={k}>{raw(m[2], cx).trim()}</code>);
    else if (m[4] !== undefined && m[0].startsWith("!"))
      out.push(hooks.image(raw(m[4], cx), raw(m[3], cx), k));
    else if (m[5] !== undefined) {
      const href = raw(m[6], cx);
      out.push(
        <a
          key={k}
          href="#"
          title={href}
          onClick={(e) => {
            e.preventDefault();
            hooks.onLink(href);
          }}
        >
          {parse(m[5], cx, k)}
        </a>,
      );
    } else if (m[7]) {
      const href = raw(m[7], cx);
      out.push(
        <a
          key={k}
          href="#"
          title={href}
          onClick={(e) => {
            e.preventDefault();
            hooks.onLink(href);
          }}
        >
          {href}
        </a>,
      );
    } else if (m[8]) out.push(<strong key={k}>{parse(m[9], cx, k)}</strong>);
    else if (m[10] !== undefined) out.push(<del key={k}>{parse(m[10], cx, k)}</del>);
    else if (m[11]) out.push(<em key={k}>{parse(m[12], cx, k)}</em>);
    rest = rest.slice(m.index + m[0].length);
  }
  return out;
}

/**
 * `$$` 開頭的區塊數學：`$$…$$` 同一行，或 `$$` 起頭、某行 `…$$` 收尾（中間不能有空行）。
 * 回傳 TeX 和下一個區塊的起點；收不了尾就不是數學（當一般段落）。
 */
function mathBlock(lines: string[], i: number): [string, number] | null {
  const t = lines[i].trim();
  if (!t.startsWith("$$")) return null;
  const first = t.slice(2);
  if (first.length >= 2 && first.endsWith("$$")) {
    const tex = first.slice(0, -2);
    return tex.trim() && !tex.includes("$$") ? [tex, i + 1] : null;
  }
  if (first.includes("$$")) return null; // `$$a$$ 後面還有字`：段落裡的行內數學
  const body = first.trim() ? [first] : [];
  for (let j = i + 1; j < lines.length; j++) {
    const l = lines[j].trim();
    if (!l) return null;
    if (l.endsWith("$$")) {
      const last = l.slice(0, -2);
      if (last.includes("$$")) return null;
      if (last.trim()) body.push(last);
      const tex = body.join("\n");
      return tex.trim() ? [tex, j + 1] : null;
    }
    if (l.includes("$$")) return null;
    body.push(l);
  }
  return null;
}

/**
 * 區塊語法（遞迴：引言、清單項目裡面再 parse 一次）。
 * key 照「種類＋同種類的第幾個」編，不照總順序：前面多一段文字，後面的流程圖、數學式、表格不會整個重掛重畫。
 */
function blocks(lines: string[], hooks: MdHooks, key: string): ReactNode[] {
  const out: ReactNode[] = [];
  let i = 0;
  const seen: Record<string, number> = {};
  const k = (kind: string) => key + "." + kind + (seen[kind] = (seen[kind] ?? -1) + 1);
  while (i < lines.length) {
    const line = lines[i];
    if (!line.trim()) {
      i++;
      continue;
    }
    const fence = FENCE.exec(line);
    if (fence) {
      const mark = fence[1];
      const body: string[] = [];
      i++;
      while (i < lines.length && !lines[i].trimStart().startsWith(mark)) body.push(lines[i++]);
      i++;
      const lang = fence[2]?.toLowerCase();
      if (lang === "mermaid") out.push(<MermaidDiagram key={k("mmd")} src={body.join("\n")} />);
      else if (lang === "math")
        out.push(
          <div key={k("math")} className="mdmath-block">
            <MathTex tex={body.join("\n")} display />
          </div>,
        );
      else
        out.push(
          <pre key={k("code")} className="mdcode" data-lang={fence[2] || undefined}>
            <code>{highlighted(body, fence[2])}</code>
          </pre>,
        );
      continue;
    }
    const mb = mathBlock(lines, i);
    if (mb) {
      out.push(
        <div key={k("math")} className="mdmath-block">
          <MathTex tex={mb[0]} display />
        </div>,
      );
      i = mb[1];
      continue;
    }
    const h = HEADING.exec(line);
    if (h) {
      const level = h[1].length;
      const hk = k("h");
      const Tag = ("h" + level) as "h1" | "h2" | "h3" | "h4" | "h5" | "h6";
      out.push(<Tag key={hk}>{inline(h[2], hooks, hk)}</Tag>);
      i++;
      continue;
    }
    if (HR.test(line)) {
      out.push(<hr key={k("hr")} />);
      i++;
      continue;
    }
    if (QUOTE.test(line)) {
      const inner: string[] = [];
      while (i < lines.length && lines[i].trim() && QUOTE.test(lines[i]))
        inner.push(QUOTE.exec(lines[i++])![1]);
      const qk = k("q");
      out.push(<blockquote key={qk}>{blocks(inner, hooks, qk)}</blockquote>);
      continue;
    }
    const item = ITEM.exec(line);
    if (item) {
      const base = indentOf(line);
      const ordered = /\d/.test(item[2]);
      const items: string[][] = [];
      while (i < lines.length) {
        const l = lines[i];
        const m = ITEM.exec(l);
        if (m && indentOf(l) === base && /\d/.test(m[2]) === ordered) {
          items.push([m[3]]);
          i++;
        } else if (l.trim() && indentOf(l) > base && items.length) {
          items[items.length - 1].push(l.slice(Math.min(indentOf(l), base + 2)));
          i++;
        } else if (
          !l.trim() &&
          i + 1 < lines.length &&
          indentOf(lines[i + 1]) > base &&
          items.length
        ) {
          items[items.length - 1].push("");
          i++;
        } else break;
      }
      const lk = k(ordered ? "ol" : "ul");
      const lis = items.map((body, j) => {
        const task = /^\[( |x|X)\]\s+/.exec(body[0]);
        const first = task ? body[0].slice(task[0].length) : body[0];
        const restLines = body.slice(1);
        const simple = !restLines.some((x) => x.trim());
        return (
          <li key={j} className={task ? "task" : undefined}>
            {task ? (
              <input
                type="checkbox"
                checked={task[1] !== " "}
                readOnly
                disabled={!hooks.tasks}
                aria-label={hooks.tasks ? "勾選或取消這個待辦" : undefined}
              />
            ) : null}
            {simple ? (
              inline(first, hooks, lk + "-" + j)
            ) : task ? (
              // 待辦有子項目：第一行跟方塊放同一行，其餘（子清單、段落）接在下面
              <>
                {inline(first, hooks, lk + "-" + j + "f")}
                {blocks(restLines, hooks, lk + "-" + j)}
              </>
            ) : (
              blocks([first, ...restLines], hooks, lk + "-" + j)
            )}
          </li>
        );
      });
      out.push(ordered ? <ol key={lk}>{lis}</ol> : <ul key={lk}>{lis}</ul>);
      continue;
    }
    if (line.includes("|") && i + 1 < lines.length && TABLE_SEP.test(lines[i + 1])) {
      const head = cells(line);
      const rows: string[][] = [];
      i += 2;
      while (i < lines.length && lines[i].trim() && lines[i].includes("|"))
        rows.push(cells(lines[i++]));
      const tk = k("t");
      out.push(
        <div key={tk} className="mdtable">
          <table>
            <thead>
              <tr>
                {head.map((c, j) => (
                  <th key={j}>{inline(c, hooks, tk + "h" + j)}</th>
                ))}
              </tr>
            </thead>
            <tbody>
              {rows.map((r, ri) => (
                <tr key={ri}>
                  {head.map((_, j) => (
                    <td key={j}>{inline(r[j] ?? "", hooks, tk + "r" + ri + "c" + j)}</td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>,
      );
      continue;
    }
    // 段落：到空行或下一個區塊為止
    const para: string[] = [];
    while (
      i < lines.length &&
      lines[i].trim() &&
      !(
        para.length &&
        (FENCE.test(lines[i]) ||
          HEADING.test(lines[i]) ||
          QUOTE.test(lines[i]) ||
          HR.test(lines[i]) ||
          ITEM.test(lines[i]) ||
          mathBlock(lines, i))
      )
    )
      para.push(lines[i++].trim());
    const pk = k("p");
    const parts: ReactNode[] = [];
    para.forEach((p, j) => {
      if (j) parts.push(<br key={pk + "br" + j} />);
      parts.push(...inline(p, hooks, pk + "-" + j));
    });
    out.push(<p key={pk}>{parts}</p>);
  }
  return out;
}

/** 整份 Markdown。開頭的 YAML front matter 用淡色程式碼區塊顯示。 */
export function Markdown({ text, hooks }: { text: string; hooks: MdHooks }) {
  let lines = text.replace(/\r\n?/g, "\n").split("\n");
  let front: string[] | null = null;
  if (lines[0]?.trim() === "---") {
    const end = lines.findIndex((l, j) => j > 0 && (l.trim() === "---" || l.trim() === "..."));
    if (end > 0) {
      front = lines.slice(1, end);
      lines = lines.slice(end + 1);
    }
  }
  return (
    <div className="markdown">
      {front ? (
        <pre className="mdfront">
          <code>{front.join("\n")}</code>
        </pre>
      ) : null}
      {blocks(lines, hooks, "m")}
    </div>
  );
}
