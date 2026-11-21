import { act, cleanup, fireEvent, render, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";
import { FIT_DEBOUNCE_MS, TERM_OPTIONS, TERM_THEME } from "../components/sessions/TerminalPanel";
import { WorkbenchStore } from "../store/store";
import { makeState, mockBackend } from "./fixtures";

// ── WCAG 2 對比（只給測試用，不是產品程式碼）──
function luminance(hex: string): number {
  const m = /^#([0-9a-f]{6})$/i.exec(hex);
  if (!m) throw new Error("不是 #rrggbb：" + hex);
  const [r, g, b] = [0, 2, 4].map((i) => {
    const v = parseInt(m[1].slice(i, i + 2), 16) / 255;
    return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}
function contrast(a: string, b: string): number {
  const [x, y] = [luminance(a), luminance(b)].sort((p, q) => q - p);
  return (x + 0.05) / (y + 0.05);
}

const ANSI = [
  "black",
  "red",
  "green",
  "yellow",
  "blue",
  "magenta",
  "cyan",
  "white",
  "brightBlack",
  "brightRed",
  "brightGreen",
  "brightYellow",
  "brightBlue",
  "brightMagenta",
  "brightCyan",
  "brightWhite",
] as const;

describe("終端配色的對比", () => {
  it("對比計算本身對：黑白 21:1、agy 的 #5f6368 在底色上不到 4.5", () => {
    expect(contrast("#000000", "#ffffff")).toBeCloseTo(21, 5);
    expect(contrast("#5f6368", "#11151b")).toBeLessThan(4.5);
  });

  it("minimumContrastRatio ≥ 4.5（truecolor 深灰也會被提亮）", () => {
    expect(TERM_OPTIONS.minimumContrastRatio).toBeGreaterThanOrEqual(4.5);
    expect(TERM_OPTIONS.theme).toEqual(TERM_THEME);
  });

  it("ANSI 16 色都有設；除了 black，每一色與前景在底色上都 ≥ 4.5:1", () => {
    const bg = TERM_THEME.background!;
    for (const k of ANSI) expect(TERM_THEME[k], k).toMatch(/^#[0-9a-f]{6}$/i);
    for (const k of [...ANSI.filter((k) => k !== "black"), "foreground"] as const)
      expect(contrast(TERM_THEME[k]!, bg), k).toBeGreaterThanOrEqual(4.5);
  });
});

// ── 終端那一欄尺寸變了要重新 fit（ResizeObserver＋debounce）──

const fits = vi.hoisted(() => [] as Array<ReturnType<typeof vi.fn>>);
vi.mock("@xterm/addon-fit", () => ({
  FitAddon: class {
    fit = vi.fn();
    constructor() {
      fits.push(this.fit);
    }
    activate() {}
    dispose() {}
    proposeDimensions() {
      return undefined;
    }
  },
}));

class FakeResizeObserver {
  static all: FakeResizeObserver[] = [];
  targets: Element[] = [];
  disconnected = false;
  constructor(private cb: ResizeObserverCallback) {
    FakeResizeObserver.all.push(this);
  }
  observe(el: Element) {
    this.targets.push(el);
  }
  unobserve() {}
  disconnect() {
    this.disconnected = true;
  }
  fire() {
    this.cb([], this as unknown as ResizeObserver);
  }
}

describe("終端跟著容器尺寸重新 fit", () => {
  beforeEach(() => {
    localStorage.clear();
    fits.length = 0;
    FakeResizeObserver.all = [];
    vi.stubGlobal("ResizeObserver", FakeResizeObserver);
  });
  afterEach(() => {
    cleanup();
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });

  it("#termbody 尺寸連續變動：debounce 後作用中會話只 fit 一次；卸載後 disconnect", async () => {
    const backend = mockBackend({
      getState: vi.fn(async () =>
        makeState({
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
              agent_status: null,
              home_group: "產品開發",
            },
          ] as never,
        }),
      ),
    });
    const store = new WorkbenchStore(backend, { group: null, repos: null });
    const { unmount } = render(<App store={store} autoStart={false} />);
    await act(async () => {
      await store.refreshAll();
    });
    const card = document.querySelector('.gcard[data-key="產品開發"]') as HTMLElement;
    await act(async () =>
      fireEvent.click(within(card).getByRole("button", { name: /claude · a/ })),
    );
    await waitFor(() => expect(backend.openTerminal).toHaveBeenCalledWith("t1"));
    await waitFor(() => expect(fits).toHaveLength(1));

    const body = document.getElementById("termbody")!;
    const ro = FakeResizeObserver.all.find((o) => o.targets.includes(body));
    expect(ro).toBeDefined();
    const fit = fits[0];
    const before = fit.mock.calls.length;

    vi.useFakeTimers();
    // 拖 Resizer：一連串 pointermove 各改一次尺寸
    for (let i = 0; i < 5; i++) {
      ro!.fire();
      vi.advanceTimersByTime(FIT_DEBOUNCE_MS / 4);
    }
    expect(fit.mock.calls.length).toBe(before);
    vi.advanceTimersByTime(FIT_DEBOUNCE_MS);
    expect(fit.mock.calls.length).toBe(before + 1);

    // 之後沒再變就不會再 fit（不輪詢）
    vi.advanceTimersByTime(FIT_DEBOUNCE_MS * 10);
    expect(fit.mock.calls.length).toBe(before + 1);

    // 卸載：disconnect，等著的 fit 也取消
    ro!.fire();
    unmount();
    expect(ro!.disconnected).toBe(true);
    vi.advanceTimersByTime(FIT_DEBOUNCE_MS * 2);
    expect(fit.mock.calls.length).toBe(before + 1);
  });
});
