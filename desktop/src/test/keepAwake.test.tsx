import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";
import type { KeepAwakeStatus } from "../api/types";
import { WorkbenchStore } from "../store/store";
import { mockBackend } from "./fixtures";

async function mount(backend = mockBackend()) {
  const store = new WorkbenchStore(backend, { group: null, repos: null });
  const utils = render(<App store={store} autoStart={false} />);
  await act(async () => {
    await store.refreshAll();
  });
  return { store, backend, ...utils };
}

/** 假的殼：記著開關，照殼的規則回現況。 */
function shell(init: KeepAwakeStatus = { supported: true, on: false }) {
  let st = init;
  return {
    getKeepAwake: vi.fn(async () => st),
    setKeepAwake: vi.fn(async (on: boolean) => (st = { ...st, on })),
    kill: () => (st = { ...st, on: false }),
  };
}

const button = () => document.getElementById("keepawake") as HTMLButtonElement | null;

beforeEach(() => localStorage.clear());
afterEach(() => cleanup());

describe("狀態列「不休眠」開關", () => {
  it("按了亮起來、再按一次關掉；每次都照殼回的現況顯示", async () => {
    const sh = shell();
    await mount(mockBackend(sh));
    await waitFor(() => expect(button()).not.toBeNull());
    expect(button()!.textContent).toBe("○ 不休眠");
    expect(button()!.getAttribute("aria-pressed")).toBe("false");
    expect(button()!.classList.contains("on")).toBe(false);

    fireEvent.click(button()!);
    await waitFor(() => expect(button()!.getAttribute("aria-pressed")).toBe("true"));
    expect(sh.setKeepAwake).toHaveBeenLastCalledWith(true);
    expect(button()!.textContent).toBe("● 不休眠中");
    expect(button()!.classList.contains("on")).toBe(true);

    fireEvent.click(button()!);
    await waitFor(() => expect(button()!.getAttribute("aria-pressed")).toBe("false"));
    expect(sh.setKeepAwake).toHaveBeenLastCalledWith(false);
    expect(button()!.textContent).toBe("○ 不休眠");
  });

  it("執行中鎖住；開不起來：錯誤顯示出來，按鈕維持關", async () => {
    let fail!: (e: Error) => void;
    const sh = shell();
    sh.setKeepAwake.mockImplementationOnce(
      () => new Promise<KeepAwakeStatus>((_, reject) => (fail = reject)),
    );
    await mount(mockBackend(sh));
    await waitFor(() => expect(button()).not.toBeNull());
    fireEvent.click(button()!);
    await waitFor(() => expect(button()!.disabled).toBe(true));
    fireEvent.click(button()!);
    expect(sh.setKeepAwake).toHaveBeenCalledTimes(1);
    await act(async () => fail(new Error("開不了 caffeinate，沒有擋住休眠")));
    await waitFor(() => expect(button()!.disabled).toBe(false));
    expect(screen.getByText("開不了 caffeinate，沒有擋住休眠")).toBeTruthy();
    expect(button()!.getAttribute("aria-pressed")).toBe("false");
  });

  it("打開 App 時已經開著就直接亮；視窗回到前景重問一次，問不到留著上次的", async () => {
    const sh = shell({ supported: true, on: true });
    await mount(mockBackend(sh));
    await waitFor(() => expect(button()!.getAttribute("aria-pressed")).toBe("true"));
    // 問不到：留著上次的
    sh.getKeepAwake.mockRejectedValueOnce(new Error("boom"));
    await act(async () => {
      window.dispatchEvent(new Event("focus"));
    });
    expect(button()!.getAttribute("aria-pressed")).toBe("true");
    // 殼那邊已經關了（子程序被收掉）：回到前景後跟著暗掉
    sh.kill();
    await act(async () => {
      window.dispatchEvent(new Event("focus"));
    });
    await waitFor(() => expect(button()!.getAttribute("aria-pressed")).toBe("false"));
  });

  it("後端沒有這個功能（HTTP 版）或平台沒做：不顯示按鈕", async () => {
    await mount(mockBackend());
    expect(button()).toBeNull();
    cleanup();
    const sh = shell({ supported: false, on: false });
    await mount(mockBackend(sh));
    await waitFor(() => expect(sh.getKeepAwake).toHaveBeenCalled());
    expect(button()).toBeNull();
  });
});
