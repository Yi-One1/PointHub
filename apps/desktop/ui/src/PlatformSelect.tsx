import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { VendorIcon } from "./VendorIcon";

/**
 * 带平台图标的下拉框。
 *
 * 为什么不用原生 `<select>`：Chromium 的 `<option>` 不接受图片/背景图，
 * 平台图标放不进去。这里用「按钮触发 + 浮层列表」复刻 select 的外观与交互，
 * 只给平台这一级用；账号仍是原生 select，不需要图标。
 *
 * 浮层与时段选择器同一套做法：portal 到 body + fixed 定位，避免被卡片或
 * 滚动容器裁掉；页面滚动关闭、浮层自己滚动不关闭。
 */
export interface PlatformChoice {
  /** 空串表示「全部平台」 */
  value: string;
  label: string;
  /** 平台 id；「全部平台」这类选项不传 */
  vendor?: string | null;
}

export function PlatformSelect({
  id,
  labelText,
  value,
  choices,
  onChange,
}: {
  id?: string;
  labelText?: string;
  value: string;
  choices: PlatformChoice[];
  onChange: (v: string) => void;
}) {
  const trigger = useRef<HTMLButtonElement>(null);
  const [at, setAt] = useState<{ left: number; top: number; width: number } | null>(null);

  const close = () => setAt(null);
  const open = () => {
    const r = trigger.current?.getBoundingClientRect();
    if (!r) return;
    // 菜单高度粗估：每条 34px + 内边距；放不下就向上翻，别伸出屏幕。
    const h = Math.min(choices.length * 34 + 10, 320);
    const top = r.bottom + 4 + h > window.innerHeight ? Math.max(8, r.top - h - 4) : r.bottom + 4;
    setAt({ left: r.left, top, width: r.width });
  };

  useEffect(() => {
    if (!at) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") close();
    };
    // 与时段选择器一致：页面滚动关闭（fixed 浮层会错位），
    // 浮层自己的滚动（选项多时）不算。
    const onScroll = (e: Event) => {
      const t = e.target as Element | null;
      if (t?.closest?.(".pselect-menu")) return;
      close();
    };
    window.addEventListener("keydown", onKey);
    window.addEventListener("scroll", onScroll, true);
    window.addEventListener("resize", close);
    return () => {
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("scroll", onScroll, true);
      window.removeEventListener("resize", close);
    };
  }, [at]);

  const current = choices.find((c) => c.value === value) ?? choices[0];

  return (
    <div className="pselect">
      <button
        ref={trigger}
        id={id}
        type="button"
        className="select pselect-trigger"
        aria-haspopup="listbox"
        aria-expanded={at !== null}
        aria-label={labelText}
        onClick={() => (at ? close() : open())}
      >
        {current?.vendor ? <VendorIcon vendor={current.vendor} size={14} /> : null}
        <span className="pselect-label">{current?.label ?? ""}</span>
        <svg className="pselect-caret" width="10" height="10" viewBox="0 0 10 10" aria-hidden="true">
          <path
            d="M1.5 3.5 5 6.5l3.5-3"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.6"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        </svg>
      </button>
      {at &&
        createPortal(
          <>
            <div className="pselect-backdrop" onClick={close} />
            <div
              className="pselect-menu"
              role="listbox"
              style={{ left: at.left, top: at.top, width: at.width }}
            >
              {choices.map((c) => (
                <button
                  key={c.value}
                  type="button"
                  role="option"
                  aria-selected={c.value === value}
                  className={`pselect-opt ${c.value === value ? "active" : ""}`}
                  onClick={() => {
                    onChange(c.value);
                    close();
                  }}
                >
                  {c.vendor ? (
                    <VendorIcon vendor={c.vendor} size={14} />
                  ) : (
                    <span className="pselect-spacer" aria-hidden="true" />
                  )}
                  <span className="pselect-opt-label">{c.label}</span>
                </button>
              ))}
            </div>
          </>,
          document.body,
        )}
    </div>
  );
}
