import { useEffect, useState } from "react";
import type { KeepAwakeStatus } from "../api/types";
import { useStore } from "../store/context";
import { AsyncButton } from "./AsyncButton";

/**
 * 狀態列的「不休眠」開關（桌面殼、macOS 才有）：按了亮起來，螢幕和電腦都不會自動睡（殼跑 `caffeinate -dims`），
 * 再按一次關掉，之後照系統設定的時間睡。狀態在殼裡——關視窗不影響，結束 App 就關；不存檔，重開 App 是關的。
 * 只在打開和視窗回到前景時問殼；問不到就留著上次的。
 */
export function KeepAwakeToggle() {
  const store = useStore();
  const [st, setSt] = useState<KeepAwakeStatus | null>(null);

  useEffect(() => {
    const get = store.backend.getKeepAwake;
    if (!get) return;
    let live = true;
    const ask = () =>
      void get()
        .then((r) => {
          if (live) setSt(r);
        })
        .catch(() => {});
    ask();
    window.addEventListener("focus", ask);
    return () => {
      live = false;
      window.removeEventListener("focus", ask);
    };
  }, [store]);

  const set = store.backend.setKeepAwake;
  if (!st?.supported || !set) return null;
  return (
    <AsyncButton
      id="keepawake"
      className={"statusbtn keepawake" + (st.on ? " on" : "")}
      pressed={st.on}
      title={
        st.on
          ? "不休眠開著：螢幕和電腦都不會自動睡。再按一次關掉，之後照系統設定的時間睡；結束 App 也會關"
          : "按了之後螢幕和電腦都不會自動睡（等同在終端跑 caffeinate -dims），直到再按一次或結束 App。闔上筆電蓋還是會睡"
      }
      onError={(m) => store.toast(m)}
      run={async () => setSt(await set(!st.on))}
    >
      {st.on ? "● 不休眠中" : "○ 不休眠"}
    </AsyncButton>
  );
}
