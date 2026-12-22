import { useState } from "react";
import { fullTextSpec } from "../dialogs/FullText";
import { AckConfirm } from "../dialogs/misc";
import {
  bannerText,
  cardCounts,
  scopeKindLabel,
  scopeLabel,
  scopeSessions,
  scopedCards,
  sessionFresh,
  sessionNeedsYou,
  sessionWhere,
} from "../lib/view";
import { useSnapshot, useStore, useUi, type Tab } from "../store/context";
import { AsyncButton } from "./AsyncButton";
import { ContextMenu } from "./ContextMenu";
import { autoListSpec } from "./inbox/DecideRules";
import { Composer } from "./Composer";
import { ActivityPane } from "./deep/ActivityPane";
import { FilesPane } from "./deep/FilesPane";
import { RelationsPane } from "./deep/RelationsPane";
import { ReposPane } from "./deep/ReposPane";
import { InboxPane } from "./inbox/InboxPane";
import { NotesPane } from "./notes/NotesPane";

const TABS: [Tab, string][] = [
  ["inbox", "待處理"],
  ["notes", "筆記"],
  ["repos", "Repo"],
  ["files", "檔案"],
  ["activity", "活動"],
  ["relations", "關係"],
];

/** 工作區：標題＋摘要＋開組會話、碰撞台、斷線橫幅、五分頁＋工具列。 */
export function Workspace(props: {
  tab: Tab;
  composerOpen: boolean;
  composerFocusSeq: number;
  /** 每次「記一筆」（選單列）遞增：筆記分頁把游標放進輸入框。 */
  notesFocusSeq?: number;
  closeComposer: () => void;
  /** 主區正在看檔案分頁時藏起來（不卸載，搜尋與篩選保留）。 */
  hidden?: boolean;
}) {
  const { tab, composerOpen, composerFocusSeq, closeComposer } = props;
  const store = useStore();
  const ui = useUi();
  const snap = useSnapshot();
  const { state, scan, scope, stateReady, stateError, scanError, scanLoading, scanAt } = snap;
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState("all");
  const [lastTab, setLastTab] = useState(tab);
  // 換分頁清空搜尋（跟舊版 showTab 一樣）
  if (lastTab !== tab) {
    setLastTab(tab);
    setQuery("");
  }
  const q = query.trim().toLocaleLowerCase();
  const repos = store.scopeRepos;
  const local = scopedCards(state, scan);
  // 數字分開講（UX-04）：未讀不是待辦——待跟進／要你判斷的才算「要處理」
  const counts = cardCounts(local);
  // F-127：要你決定（決策佇列）＋原本的待跟進與要你判斷
  const decideN = state.decide?.count ?? 0;
  const todo = decideN + counts.loop + counts.decide;
  const [moreMenu, setMoreMenu] = useState<{ x: number; y: number } | null>(null);
  const err = stateError || scanError;
  const live = scopeSessions(state.terms, scope);
  const [pickMenu, setPickMenu] = useState<{ x: number; y: number } | null>(null);
  const noScope = !stateReady || !repos.length;

  return (
    <div id="workspace" hidden={props.hidden}>
      <div className="eyebrow">
        WORKSPACE <span id="scopekind">{scopeKindLabel(scope)}</span>
      </div>
      <div className="workspacehead">
        <div>
          <h1 id="scopename">{scopeLabel(scope)}</h1>
          <p id="worksummary" className="muted">
            {stateReady
              ? [
                  repos.length + " 個 repo",
                  // 是 0 的不講（省一行，也不把「沒事」講成一個數字）
                  decideN ? "要你決定 " + decideN : "",
                  counts.loop ? "待跟進 " + counts.loop : "",
                  counts.decide ? "要你判斷 " + counts.decide : "",
                  counts.unread ? "未讀 " + counts.unread : "",
                  counts.pending ? "分析中 " + counts.pending : "",
                ]
                  .filter(Boolean)
                  .join(" · ")
              : "正在載入工作空間…"}
          </p>
        </div>
        <div className="head-actions">
          <button
            type="button"
            id="notebtn"
            className="ghost"
            disabled={!stateReady || !scope.group}
            title={
              scope.group
                ? "寫一則筆記存進這個牌組（只保存，不會啟動 Agent）"
                : "筆記記在牌組上；先選一個牌組"
            }
            onClick={() => ui.showTab("notes")}
          >
            寫組筆記
          </button>
          <button
            type="button"
            id="ideatoggle"
            className="ghost"
            disabled={noScope}
            title="寫下想法，讓 Agent 對照這組 repo 分析；結果回到「待處理」"
            onClick={ui.showComposer}
          >
            請 Agent 分析想法…
          </button>
          {live.length ? (
            <button
              type="button"
              id="resumeagent"
              className="primary"
              title={
                "回到「" +
                live[0].title +
                "」" +
                (sessionNeedsYou(live[0])
                  ? "（在等你）"
                  : sessionFresh(live[0])
                    ? "（做完了）"
                    : "") +
                (live.length > 1 ? "；其他 " + (live.length - 1) + " 個在左側會話列" : "")
              }
              aria-haspopup={live.length > 1 ? "menu" : undefined}
              aria-expanded={live.length > 1 ? !!pickMenu : undefined}
              onClick={(e) => {
                // 只有一個就直接回去；多個列出來選（在等你的在前）
                if (live.length === 1) return ui.selectTerm(live[0].sid);
                const r = e.currentTarget.getBoundingClientRect();
                setPickMenu(pickMenu ? null : { x: r.left, y: r.bottom + 4 });
              }}
            >
              {sessionNeedsYou(live[0])
                ? "回到會話（等你回覆）"
                : sessionFresh(live[0])
                  ? "回到會話（做完了）"
                  : "回到會話"}
              {live.length > 1 ? " · " + live.length + " ▾" : ""}
            </button>
          ) : null}
          {pickMenu ? (
            <ContextMenu
              id="resumemenu"
              title="回到哪個會話"
              items={live.map((t) => ({
                key: t.sid,
                label:
                  t.title + (sessionNeedsYou(t) ? "（等你）" : sessionFresh(t) ? "（做完了）" : ""),
                hint: sessionWhere(t).label,
                run: () => ui.selectTerm(t.sid),
              }))}
              x={pickMenu.x}
              y={pickMenu.y}
              onClose={() => setPickMenu(null)}
            />
          ) : null}
          <button
            type="button"
            id="newagent"
            className={live.length ? "" : "primary"}
            disabled={noScope}
            title={
              "在「" + scopeLabel(scope) + "」開一個新的 Agent 會話（開之前會讓你確認範圍與任務）"
            }
            onClick={() => ui.openSession({ origin: "group:" + scopeLabel(scope) })}
          >
            新建 Agent 會話…
          </button>
        </div>
      </div>
      <Composer open={composerOpen} focusSeq={composerFocusSeq} onClose={closeComposer} />
      <div id="syncerror" className="errorbanner" role="alert" hidden={!err}>
        {bannerText(err)} {/* UX-11：失敗時就地重試，不用去找頂列的按鈕 */}
        <AsyncButton
          className="small"
          disabled={scanLoading}
          onError={(m) => store.toast(m)}
          run={() => store.refreshAll()}
        >
          重試
        </AsyncButton>
      </div>
      <nav id="tabs" aria-label="工作區頁面">
        {TABS.map(([key, label]) => (
          <button
            key={key}
            type="button"
            data-tab={key}
            className={tab === key ? "on" : ""}
            aria-current={tab === key ? "page" : undefined}
            onClick={() => ui.showTab(key)}
          >
            {label}
            {key === "inbox" ? (
              <>
                {" "}
                <span
                  id="inboxcount"
                  className="tabcount"
                  title={
                    "要處理 " +
                    todo +
                    "＝要你決定 " +
                    decideN +
                    "＋待跟進 " +
                    counts.loop +
                    "＋要你判斷 " +
                    counts.decide +
                    "；另有未讀 " +
                    counts.unread
                  }
                >
                  {stateReady ? todo : "—"}
                </span>
              </>
            ) : null}
          </button>
        ))}
        <span className="spacer" />
        <span id="scantime" className="small muted">
          {scanLoading ? "更新中…" : scanAt ? "更新於 " + scanAt : "尚未更新"}
        </span>
      </nav>
      <div className="toolbar">
        <label className="searchbox">
          <span aria-hidden="true">⌕</span>
          <input
            id="search"
            type="search"
            aria-label="搜尋目前頁面"
            placeholder="搜尋標題、repo 或內容"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
          />
        </label>
        <select
          id="cardfilter"
          aria-label="篩選待處理類型"
          hidden={tab !== "inbox"}
          value={filter}
          onChange={(e) => setFilter(e.target.value)}
        >
          <option value="all">所有類型</option>
          <option value="question">需要判斷</option>
          <option value="collision">分析結果</option>
          <option value="loop">待跟進</option>
          <option value="fresh">相關新料</option>
          <option value="reopen">該重看</option>
          <option value="retro">判斷回顧</option>
          <option value="repeat">你一直在重講的話</option>
          <option value="pending">處理中</option>
        </select>
        <span className="spacer" />
        {/* F-127：不常用的三個收進「⋯」（跟終端列一樣）；所有組標為已讀仍要確認 */}
        <button
          type="button"
          id="inboxmore"
          className="ghost small"
          hidden={tab !== "inbox"}
          disabled={noScope && !state.unread?.length}
          aria-label="收件匣的其他動作"
          aria-haspopup="menu"
          aria-expanded={!!moreMenu}
          onClick={(e) => {
            const r = e.currentTarget.getBoundingClientRect();
            setMoreMenu(moreMenu ? null : { x: r.right - 220, y: r.bottom + 4 });
          }}
        >
          ⋯
        </button>
        {moreMenu ? (
          <ContextMenu
            id="inboxmenu"
            title="收件匣的其他動作"
            x={moreMenu.x}
            y={moreMenu.y}
            onClose={() => setMoreMenu(null)}
            items={[
              ...(noScope
                ? []
                : [
                    {
                      label: "存成今日簡報",
                      run: async () => {
                        try {
                          const r = await store.action("brief", store.scopePayload);
                          ui.openDetail(fullTextSpec("今日簡報已儲存", r.text, r.file));
                          await store.refreshState();
                        } catch (e) {
                          store.toast((e as Error).message);
                        }
                      },
                    },
                  ]),
              ...((scope.group || Array.isArray(scope.repos)) && stateReady && counts.unread
                ? [
                    {
                      label: "這組標為已讀",
                      hint: "只動這個範圍的未讀",
                      run: async () => {
                        try {
                          await store.action("ack_scope", store.scopePayload);
                          await store.refreshState();
                          store.toast("「" + scopeLabel(scope) + "」的未讀已標為已讀");
                        } catch (e) {
                          store.toast((e as Error).message);
                        }
                      },
                    },
                  ]
                : []),
              {
                label: "回答、放行與標準…",
                hint: "你最近的回答可以撤回",
                run: () => ui.openDetail(autoListSpec()),
              },
              ...(stateReady && state.unread?.length
                ? [
                    {
                      label: "所有組標為已讀…",
                      sep: true,
                      run: () =>
                        ui.openDetail({
                          title: "將所有組的事件標為已讀？",
                          eyebrow: "ALL WORKSPACES",
                          content: <AckConfirm />,
                        }),
                    },
                  ]
                : []),
            ]}
          />
        ) : null}
      </div>
      <InboxPane query={q} filter={filter} active={tab === "inbox"} />
      <NotesPane query={q} active={tab === "notes"} focusSeq={props.notesFocusSeq ?? 0} />
      <ReposPane query={q} active={tab === "repos"} />
      <FilesPane query={q} active={tab === "files"} />
      <ActivityPane query={q} active={tab === "activity"} />
      <RelationsPane query={q} active={tab === "relations"} />
    </div>
  );
}
