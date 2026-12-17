import type { PointerEvent as ReactPointerEvent } from "react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api } from "./api";
import { useTheme } from "./theme";
import { PointsIcon } from "./PointsIcon";
import { VendorIcon } from "./VendorIcon";
import type { AccountView, BallAction, StateView } from "./types";

/** 进度环半径 21 的周长；用于 SVG stroke-dasharray。 */
const RING_C = 2 * Math.PI * 21;

/**
 * 轻点后等一小会儿再执行单击动作；等待期间第二次轻点视为双击。
 * 不等的话，双击的第一下会先把卡片展开并改窗口尺寸，第二下再开主窗口。
 */
const CLICK_DELAY_MS = 260;

/** 等两帧，让面板先完成布局与绘制，再改窗口尺寸，避免展开时闪一帧空白。 */
function nextPaint(): Promise<void> {
  return new Promise((resolve) => {
    requestAnimationFrame(() => requestAnimationFrame(() => resolve()));
  });
}

/**
 * 桌面悬浮胶囊（B 方案「能量胶囊」）。
 *
 * 交互：
 * - 胶囊默认显示「全部账号合计」，也可在设置里或展开面板里指定某个账号；
 * - 显示积分时，右侧进度环表示今日已签比例，环心是待签数（全部签完显示 ✓）；
 * - **左键单击 / 双击**：动作可在「设置 → 外观与桌面」里配置，默认单击展开 / 收起、双击打开主界面；
 * - **按住拖动**：移动超过 5px 才触发窗口拖动，所以轻点不会误拖。
 *
 * 为什么点击与拖动要自己算：Tauri 的 `startDragging` 一旦触发就把鼠标交给系统，
 * 之后再收不到 click。用位移阈值区分是最稳的做法。
 */
export default function Ball() {
  const [view, setView] = useState<StateView | null>(null);
  const [expanded, setExpanded] = useState(false);
  // 窗口放大完成后再显示面板投影：提前渲染时投影会从 100px 高的收起窗口底边漏出一截。
  const [windowExpanded, setWindowExpanded] = useState(false);
  const [dragging, setDragging] = useState(false);
  const down = useRef<{ x: number; y: number; moved: boolean } | null>(null);
  const clickTimer = useRef<number | null>(null);
  const expandedRef = useRef(false);
  const dblHandledAt = useRef(0);

  const clearPendingClick = useCallback(() => {
    if (clickTimer.current !== null) {
      window.clearTimeout(clickTimer.current);
      clickTimer.current = null;
    }
  }, []);

  useEffect(() => () => clearPendingClick(), [clearPendingClick]);

  const load = useCallback(async () => {
    try {
      const v = await api.currentState();
      setView(v);
    } catch {
      /* 后端还没起来时静默，下一轮会好 */
    }
  }, []);

  useEffect(() => {
    load();
    const timer = setInterval(load, 20_000);
    let unlisten: (() => void) | undefined;
    let alive = true;
    (async () => {
      try {
        const { listen } = await import("@tauri-apps/api/event");
        const un = await listen("ph://changed", () => {
          load();
        });
        if (alive) unlisten = un;
        else un();
      } catch {
        /* 忽略 */
      }
    })();
    return () => {
      alive = false;
      clearInterval(timer);
      unlisten?.();
    };
  }, [load]);

  useEffect(() => {
    expandedRef.current = expanded;
  }, [expanded]);

  const toggle = useCallback(async (next: boolean) => {
    expandedRef.current = next;
    if (next) {
      // 先渲染面板（固定宽高、无投影，位于收起窗口下方被完全裁剪），等画好再原子放大窗口；
      // 反过来先放大窗口时面板还没渲染，会露出空白窗口闪一下。
      setExpanded(true);
      await nextPaint();
      try {
        await api.setBallExpanded(true);
        setWindowExpanded(true);
      } catch {
        /* 窗口操作失败不影响显示 */
      }
    } else {
      // 收起反过来：先缩窗口裁掉面板，再卸载内容，避免大窗口里空一块。
      try {
        await api.setBallExpanded(false);
      } catch {
        /* 窗口操作失败不影响显示 */
      }
      setExpanded(false);
      setWindowExpanded(false);
    }
  }, []);

  // Esc 收起，符合直觉
  useEffect(() => {
    if (!expanded) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") toggle(false);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [expanded, toggle]);

  // 点到桌面别处就收起：否则那块 336×486 的透明区会一直挡着鼠标。
  useEffect(() => {
    if (!expanded) return;
    let un: (() => void) | undefined;
    let alive = true;
    (async () => {
      try {
        const { getCurrentWindow } = await import("@tauri-apps/api/window");
        const cb = await getCurrentWindow().onFocusChanged(({ payload }) => {
          if (!payload) void toggle(false);
        });
        if (alive) un = cb;
        else cb();
      } catch {
        /* 拿不到焦点事件时不强求 */
      }
    })();
    return () => {
      alive = false;
      un?.();
    };
  }, [expanded, toggle]);

  // 悬浮窗是独立 WebView，主题要自己挂一次，否则深色模式下这块永远是白的。
  useTheme(view?.settings.theme);

  const skin = view?.settings.ball.skin ?? "capsule";
  const selected = view?.settings.ball.selected ?? null;
  const account = selected ? view?.accounts.find((a) => a.id === selected) ?? null : null;
  const show = view?.settings.ball.show ?? "total_credits";
  const singleAction: BallAction = view?.settings.ball.single_click ?? "toggle";
  const doubleAction: BallAction = view?.settings.ball.double_click ?? "open";
  const total = view?.aggregate.total_balance ?? 0;
  const pending = view?.aggregate.pending_count ?? 0;
  const ready = view?.aggregate.account_count ?? 0;
  const done = Math.max(ready - pending, 0);
  const ratio = ready === 0 ? 0 : done / ready;

  const groups = useMemo(() => groupByVendor(view), [view]);

  const value =
    show === "pending_count"
      ? String(pending)
      : account
        ? account.balance === null
          ? "—"
          : fmt(account.balance)
        : fmt(total);
  const caption = show === "pending_count" ? "待签" : account ? account.label : "合计";

  const startDrag = async () => {
    clearPendingClick();
    setDragging(true);
    try {
      const { getCurrentWindow } = await import("@tauri-apps/api/window");
      await getCurrentWindow().startDragging();
    } catch {
      /* 拖动失败不影响显示 */
    } finally {
      setTimeout(() => setDragging(false), 140);
    }
  };

  const openMain = useCallback(async () => {
    try {
      await api.showMain();
    } catch {
      /* 忽略 */
    }
  }, []);

  const performAction = useCallback(
    (action: BallAction) => {
      if (action === "toggle") void toggle(!expandedRef.current);
      else if (action === "open") void openMain();
    },
    [toggle, openMain],
  );

  const onPointerDown = (e: ReactPointerEvent) => {
    if (e.button !== 0) return;
    down.current = { x: e.clientX, y: e.clientY, moved: false };
  };

  const onPointerMove = (e: ReactPointerEvent) => {
    const d = down.current;
    if (!d || d.moved) return;
    if (Math.hypot(e.clientX - d.x, e.clientY - d.y) > 5) {
      d.moved = true;
      void startDrag();
    }
  };

  const onPointerUp = () => {
    const d = down.current;
    down.current = null;
    if (!d || d.moved) return;
    // 上一次轻点的单击动作还没执行：这次是双击的第二下，取消单击并执行双击动作。
    if (clickTimer.current !== null) {
      clearPendingClick();
      dblHandledAt.current = Date.now();
      performAction(doubleAction);
      return;
    }
    clickTimer.current = window.setTimeout(() => {
      clickTimer.current = null;
      performAction(singleAction);
    }, CLICK_DELAY_MS);
  };

  // 慢速双击（两次点击间隔超过 CLICK_DELAY_MS）时第一次单击可能已经执行；
  // 原生 dblclick 仍会到来，这里补执行双击动作。快速双击已在 pointerup 里处理，跳过避免重复触发。
  const onDoubleClick = () => {
    if (Date.now() - dblHandledAt.current < 500) return;
    clearPendingClick();
    performAction(doubleAction);
  };

  const pick = async (id: string | null) => {
    try {
      await api.setBallAccount(id);
      await load();
    } catch {
      /* 忽略 */
    }
    void toggle(false);
  };

  const ringCount = pending > 99 ? "99+" : String(pending);
  const singleHint =
    singleAction === "toggle"
      ? "单击展开/收起账号"
      : singleAction === "open"
        ? "单击打开软件界面"
        : null;
  const doubleHint =
    doubleAction === "toggle"
      ? "双击展开/收起账号"
      : doubleAction === "open"
        ? "双击打开软件界面"
        : null;
  const gestureHint = [singleHint, doubleHint, "拖动移动"].filter(Boolean).join(" · ");
  const capsule = (
    <div
      className={`ball-capsule ${dragging ? "ball-dragging" : ""}`}
      role="button"
      aria-label={`${caption} ${value}${show === "pending_count" ? "" : " 积分"}，今日 ${done}/${ready} 已签。${gestureHint}`}
      aria-expanded={expanded}
      title={gestureHint}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={onPointerUp}
      onPointerCancel={() => (down.current = null)}
      onDoubleClick={onDoubleClick}
    >
      <span className="ball-icon" aria-hidden>
        <svg viewBox="0 0 48 48" width="46" height="46" fill="none">
          <defs>
            <linearGradient id="ball-coin-a" x1="0" y1="0" x2="1" y2="1">
              <stop offset="0" stopColor="#ffe7a6" />
              <stop offset="0.55" stopColor="#f2c25d" />
              <stop offset="1" stopColor="#cf983a" />
            </linearGradient>
            <linearGradient id="ball-coin-b" x1="0" y1="0" x2="1" y2="1">
              <stop offset="0" stopColor="#ffd98a" />
              <stop offset="0.6" stopColor="#e8b14d" />
              <stop offset="1" stopColor="#c58a30" />
            </linearGradient>
            <linearGradient id="ball-leaf" x1="0" y1="0" x2="1" y2="1">
              <stop offset="0" stopColor="#a8dfb8" />
              <stop offset="0.55" stopColor="#63b381" />
              <stop offset="1" stopColor="#35885c" />
            </linearGradient>
          </defs>
          {/* 两枚叠放的金币 + 一片嫩叶，对应效果图左侧的积分徽章 */}
          <circle cx="15.5" cy="27.5" r="10.5" fill="url(#ball-coin-a)" stroke="#c48a32" strokeWidth="1.2" />
          <circle cx="15.5" cy="27.5" r="6.1" stroke="#fff0bf" strokeWidth="1.4" />
          <circle cx="23.5" cy="30.5" r="10.5" fill="url(#ball-coin-b)" stroke="#bd812c" strokeWidth="1.2" />
          <circle cx="23.5" cy="30.5" r="6.1" stroke="#fff0bf" strokeWidth="1.4" />
          <path
            d="M12.5 29.5C15.5 16.5 27 11.5 38.5 13.5C38.5 25.5 30.5 34.5 17.5 35.5C15.5 34 13.8 32 12.5 29.5Z"
            fill="url(#ball-leaf)"
            stroke="#2f7d52"
            strokeWidth="1.2"
            strokeLinejoin="round"
          />
          <path
            d="M16.2 34.5C21.5 27.5 28.5 21 36.5 15.5"
            stroke="#e4f8eb"
            strokeWidth="1.5"
            strokeLinecap="round"
          />
        </svg>
      </span>
      <span className="ball-main">
        <span className="ball-caption">{caption}</span>
        <span className="ball-value">{value}</span>
      </span>
      <span className={`ball-ring-wrap ${pending > 0 ? "has-pending" : ""}`} aria-hidden>
        <svg className="ball-ring-svg" viewBox="0 0 52 52">
          <circle className="ball-ring-track" cx="26" cy="26" r="21" />
          <circle
            className="ball-ring-bar"
            cx="26"
            cy="26"
            r="21"
            strokeLinecap="round"
            strokeDasharray={`${ratio * RING_C} ${RING_C}`}
            transform="rotate(-90 26 26)"
          />
        </svg>
        <span className="ball-ring-core">{pending > 0 ? ringCount : "✓"}</span>
      </span>
    </div>
  );

  return (
    <div className={`ball-shell ${windowExpanded ? "is-expanded" : ""}`} data-ball-skin={skin}>
      <div className="ball-stack">
        {capsule}
        {expanded && (
          <div className="ball-panel">
            <div className="bp-head">
              <span className="bp-title">积分枢纽</span>
              <span className="bp-sub">
                {pending > 0 ? `${pending} 个待签` : "今日已全部完成签到"}
              </span>
              <button className="bp-close" aria-label="收起" onClick={() => toggle(false)}>
                <svg viewBox="0 0 20 20" width="12" height="12" fill="none" stroke="currentColor" strokeWidth="2">
                  <path d="M5 5l10 10M15 5L5 15" />
                </svg>
              </button>
            </div>

            <div className="bp-body">
              <button className={`bp-row ${selected === null ? "on" : ""}`} onClick={() => pick(null)}>
                <span className="bp-tick">{selected === null ? "✓" : ""}</span>
                <span className="bp-name">全部合计</span>
                <span className="bp-val">
                  {fmt(total)}
                  <PointsIcon tone="bronze" size={8} />
                </span>
              </button>

              {groups.map((g) => (
                <div key={g.vendor}>
                  <div className="bp-group">
                    <VendorIcon vendor={g.vendor} size={13} />
                    <span>{g.display}</span>
                    <b>
                      {fmt(g.subtotal)}
                      <PointsIcon tone="ink" size={8} />
                    </b>
                  </div>
                  {g.accounts.map((a) => (
                    <button
                      key={a.id}
                      className={`bp-row ${selected === a.id ? "on" : ""}`}
                      onClick={() => pick(a.id)}
                      title={`${a.label}${a.checked_in_today === true ? " · 已签到" : ""}`}
                    >
                      <span className="bp-tick">{selected === a.id ? "✓" : ""}</span>
                      <span className="bp-name">{a.label}</span>
                      <span className="bp-val">
                        {a.balance === null ? (
                          "—"
                        ) : (
                          <>
                            {fmt(a.balance)}
                            <PointsIcon tone="jade" size={8} />
                          </>
                        )}
                      </span>
                    </button>
                  ))}
                </div>
              ))}

              {groups.length === 0 && <div className="bp-group">还没有账号</div>}
            </div>
          </div>
        )}
      </div>
    </div>
  );
}

function groupByVendor(view: StateView | null) {
  if (!view) return [];
  const map = new Map<string, AccountView[]>();
  for (const a of view.accounts) {
    const list = map.get(a.vendor);
    if (list) list.push(a);
    else map.set(a.vendor, [a]);
  }
  const order = view.platforms.map((p) => p.vendor);
  const keys = [...order.filter((v) => map.has(v)), ...[...map.keys()].filter((v) => !order.includes(v))];
  return keys.map((v) => {
    const list = map.get(v)!;
    const cap = view.platforms.find((p) => p.vendor === v);
    return {
      vendor: v,
      display: cap?.display ?? list[0].vendor_display,
      accounts: list,
      subtotal: list.reduce((n, a) => n + (a.balance ?? 0), 0),
    };
  });
}

function fmt(n: number): string {
  // 胶囊和面板都显示完整积分（例如 12,480），不要缩写成分/万，和效果图一致。
  return n.toLocaleString("zh-CN", { maximumFractionDigits: 1 });
}