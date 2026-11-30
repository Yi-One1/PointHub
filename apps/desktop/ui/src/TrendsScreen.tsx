/**
 * 统计页：上半「月度统计」（某月每一天）、下半「年度统计」（某年每月）。
 *
 * 这一版与上一版的三个区别（口径变化见 docs/design/stats-redesign.md）：
 *
 * 1. **数据只走一条路**：`credit_scope_both` 一次取回月度与年度两个投影，
 *    `CreditSeries` 里缺数据是 `null` 而不是 0。页面不再 `fillTrend` /
 *    `maskTrend` —— 那两步的本质就是「把 null 填成 0 / 沿用前值」，与
 *    「缺数据留空」直接冲突。补 0 只发生在 `StatsChart` 画线那一步。
 * 2. **作用域在本页内部**：三级（全部平台 → 平台 → 该平台账号）由本页维护，
 *    两张图共用一份；App 只把「进入时的初始平台」带进来（`scope`），
 *    变化时通过 `onScope` 同步回去，下次从同一个入口进来仍是同一个平台。
 * 3. **每个点说得清自己是什么**：只覆盖部分账号的点标「含 N/M 个账号」，
 *    总额是倒推值的读数带 `≈`。
 *
 * 三条约束：两张图各有一份图例 state（合并就是之前两张图连动的 bug）；
 * 月份/年份可能连点，旧响应不许覆盖新选择（见 loadSeq）；
 * 补拉事件按作用域过滤后静默重绘，且保留旧图不闪空白。
 */
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { api } from "./api";
import { StatsChart, StatsLegend } from "./StatsChart";
import { coverageLine, seriesKey, toStatsPoints, yearOptions } from "./stats";
import { useTrendVisible } from "./TrendChart";
import { PlatformSelect } from "./PlatformSelect";
import type { CreditScope, CreditSeries, StateView } from "./types";

/// 与后端 `credit_scope_days` / `credit_scope_months` 的年份校验保持一致。
const MIN_YEAR = 2000;

function pad2(n: number): string {
  return String(n).padStart(2, "0");
}

/// `2026-11`
function monthKey(year: number, month: number): string {
  return `${year}-${pad2(month)}`;
}

/// 某年某月的天数（下个月第 0 天 = 本月最后一天，含闰年）。
function daysInMonth(year: number, month: number): number {
  return new Date(year, month, 0).getDate();
}

/// 一个时段切换器里的一项（月份或年份）。`disabled` 用于未来时段。
interface PeriodItem {
  value: number;
  label: string;
  disabled?: boolean;
}

/**
 * 时段切换：`‹` `›` 翻页 + 中间标签点开选择器。
 *
 * 选择器用 portal 挂到 body + fixed 定位：卡片在滚动容器（`main`）里，
 * 直接绝对定位会被 `overflow-y:auto` 裁掉或带着滚动条错位。两处都做了翻转
 * 与夹取，屏幕最右边/最下边也打不开边界外。
 */
function PeriodNav({
  label,
  prevAria,
  nextAria,
  prevTitle,
  nextTitle,
  canPrev,
  canNext,
  onPrev,
  onNext,
  items,
  value,
  onPick,
  yearNav,
}: {
  label: string;
  prevAria: string;
  nextAria: string;
  prevTitle: string;
  nextTitle: string;
  canPrev: boolean;
  canNext: boolean;
  onPrev: () => void;
  onNext: () => void;
  items: PeriodItem[];
  value: number;
  onPick: (v: number) => void;
  /// 月份弹层顶部的年份条：月份选择器本身不带年份，不先换年就只能翻今年。
  yearNav?: {
    year: number;
    canPrev: boolean;
    canNext: boolean;
    onStep: (delta: number) => void;
  };
}) {
  const trigger = useRef<HTMLButtonElement>(null);
  const [at, setAt] = useState<{ left: number; top: number } | null>(null);

  const close = useCallback(() => setAt(null), []);

  const open = () => {
    const r = trigger.current?.getBoundingClientRect();
    if (!r) return;
    const W = 216;
    const H = 236;
    const left = Math.min(Math.max(8, r.left + r.width / 2 - W / 2), window.innerWidth - W - 8);
    const top =
      r.bottom + 6 + H > window.innerHeight ? Math.max(8, r.top - H - 6) : r.bottom + 6;
    setAt({ left, top });
  };

  useEffect(() => {
    if (!at) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") close();
    };
    // fixed 浮层一旦页面滚动就和触发点错位，直接关掉比分不清位置好。
    // 但浮层**自己**的滚动（年份列表很长，滚轮/拖右侧滚动条）不算：
    // 那是用户在列表里找年份，关掉弹层等于把他刚做的事作废。
    const onScroll = (e: Event) => {
      const t = e.target as Element | null;
      if (t?.closest?.(".per-menu")) return;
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
  }, [at, close]);

  return (
    <div className="seg">
      <button
        className="seg-item per-arrow"
        onClick={onPrev}
        disabled={!canPrev}
        aria-label={prevAria}
        title={prevTitle}
      >
        {/* 用内联 SVG 而不是字体里的 ‹：字号会被 .tsec-head 的规则改掉，
            而且 13px 的 ‹ 笔画太细，放大也发灰。16px 的矢量箭头更清楚。 */}
        <svg width="16" height="16" viewBox="0 0 16 16" aria-hidden="true">
          <path
            d="M10 3 5 8l5 5"
            fill="none"
            stroke="currentColor"
            strokeWidth="2"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        </svg>
      </button>
      <button
        ref={trigger}
        className="seg-item active per-trigger"
        onClick={() => (at ? close() : open())}
        aria-haspopup="listbox"
        aria-expanded={at !== null}
        title="选择时段"
      >
        {label}
        <span className="per-caret" aria-hidden="true">
          <svg width="10" height="10" viewBox="0 0 10 10">
            <path
              d="M1.5 3.5 5 6.5l3.5-3"
              fill="none"
              stroke="currentColor"
              strokeWidth="1.6"
              strokeLinecap="round"
              strokeLinejoin="round"
            />
          </svg>
        </span>
      </button>
      <button
        className="seg-item per-arrow"
        onClick={onNext}
        disabled={!canNext}
        aria-label={nextAria}
        title={nextTitle}
      >
        <svg width="16" height="16" viewBox="0 0 16 16" aria-hidden="true">
          <path
            d="M6 3l5 5-5 5"
            fill="none"
            stroke="currentColor"
            strokeWidth="2"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        </svg>
      </button>
      {at &&
        createPortal(
          <>
            <button
              className="per-backdrop"
              aria-hidden="true"
              tabIndex={-1}
              onClick={close}
            />
            <div className="per-menu" role="listbox" style={{ left: at.left, top: at.top }}>
              {yearNav && (
                <div className="per-year">
                  <button
                    type="button"
                    className="per-year-arrow"
                    onClick={() => yearNav.onStep(-1)}
                    disabled={!yearNav.canPrev}
                    aria-label="上一年"
                    title="上一年"
                  >
                    <svg width="12" height="12" viewBox="0 0 16 16" aria-hidden="true">
                      <path
                        d="M10 3 5 8l5 5"
                        fill="none"
                        stroke="currentColor"
                        strokeWidth="2"
                        strokeLinecap="round"
                        strokeLinejoin="round"
                      />
                    </svg>
                  </button>
                  <span className="per-year-label">{yearNav.year} 年</span>
                  <button
                    type="button"
                    className="per-year-arrow"
                    onClick={() => yearNav.onStep(1)}
                    disabled={!yearNav.canNext}
                    aria-label="下一年"
                    title="下一年"
                  >
                    <svg width="12" height="12" viewBox="0 0 16 16" aria-hidden="true">
                      <path
                        d="M6 3l5 5-5 5"
                        fill="none"
                        stroke="currentColor"
                        strokeWidth="2"
                        strokeLinecap="round"
                        strokeLinejoin="round"
                      />
                    </svg>
                  </button>
                </div>
              )}
              {items.map((it) => (
                <button
                  key={it.value}
                  role="option"
                  aria-selected={it.value === value}
                  disabled={it.disabled}
                  className={`per-opt ${it.value === value ? "active" : ""}`}
                  title={it.disabled ? "还没到这一段时间" : it.label}
                  onClick={() => {
                    onPick(it.value);
                    close();
                  }}
                >
                  {it.label}
                </button>
              ))}
            </div>
          </>,
          document.body,
        )}
    </div>
  );
}

export function TrendsScreen({
  view,
  scope,
  onScope,
  onRefresh,
  busy,
}: {
  view: StateView;
  /** 进入这一页时的初始平台；null = 全部平台。之后的作用域由本页自己维护 */
  scope: string | null;
  /** 作用域变化时同步回 App（下次从同一入口进来沿用） */
  onScope: (v: string | null) => void;
  /** 与总览「刷新」等价：同时刷新积分余额与明细，再重绘两张图 */
  onRefresh: () => void | Promise<void>;
  /** App 统一持有的忙碌态；刷新由任何一页发起，切页后这里仍显示「刷新中」 */
  busy: string | null;
}) {
  // 每次渲染重算「今天」：跨零点后切换器的禁用态与上界会自动跟着变。
  const today = new Date();
  const curYear = today.getFullYear();
  const curMonth = today.getMonth() + 1;

  // 作用域两级：平台 → 该平台的账号。只作为初始值读一次 `scope`，
  // 之后不再被它覆盖——否则本页的选择会被父组件的旧值弹回去。
  const [vendor, setVendor] = useState<string | null>(scope);
  const [accountId, setAccountId] = useState<string | null>(null);
  const scopeObj = useMemo<CreditScope>(
    () => ({ vendor, account_id: accountId }),
    [vendor, accountId],
  );

  const [cursor, setCursor] = useState({ year: curYear, month: curMonth });
  const [year, setYear] = useState(curYear);
  // null = 还在读；拿到信封后结构固定（点数由后端保证），不需要前端裁剪。
  const [days, setDays] = useState<CreditSeries | null>(null);
  const [months, setMonths] = useState<CreditSeries | null>(null);
  // 两张图共用一次请求，所以也只有一个错误：失败时两张卡都如实说明。
  const [loadError, setLoadError] = useState<string | null>(null);
  // 后端已经排上补拉的 (作用域, 图) 键：空态先显示「正在加载」，不能先判「没有明细」。
  // 用键而不是一个布尔：切月/切年后，旧月份的加载态不能串到新月份上。
  const [pending, setPending] = useState<Set<string>>(() => new Set());
  const pendingTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const markPending = useCallback((keys: string[]) => {
    setPending((prev) => {
      const next = new Set(prev);
      for (const k of keys) next.add(k);
      return next;
    });
    // 兜底：后端异常 / 事件丢失时，别让界面永远停在「正在加载」。
    // 60 秒 > 一次按年补拉的正常耗时，又远短于「用户一直在等」的体感上限。
    clearTimeout(pendingTimer.current);
    pendingTimer.current = setTimeout(() => setPending(new Set()), 60000);
  }, []);

  // 两张图各一份图例 state。合并成一份正是本次返工要修的 bug（两张图连动）。
  const [monthVisible, toggleMonth] = useTrendVisible();
  const [yearVisible, toggleYear] = useTrendVisible();

  // 一次请求同时喂两张图，序号也只留一个：连点月份/年份时只认最后一次的结果。
  const loadSeq = useRef(0);

  // 契约 §8：同一组参数记住最近一次结果，切回来不重新 invoke。
  // 刷新、补拉、网页登录都会 **先清空** 再取——缓存里的正是要作废的旧数据。
  // 缓存仍按「单张图」存：某张图命中就先画出来，缺的那张等同一次请求回来。
  const cache = useRef(new Map<string, CreditSeries>());

  // 「数据自 … 起」的说明要用到时段边界；日期串只在这里算一次，避免两处各拼一份。
  const monthSpan = daysInMonth(cursor.year, cursor.month);
  const monthStart = `${monthKey(cursor.year, cursor.month)}-01`;
  const monthEnd = `${monthKey(cursor.year, cursor.month)}-${pad2(monthSpan)}`;
  const yearStart = `${year}-01-01`;
  const yearEnd = `${year}-12-31`;
  // 渲染侧单独算一份键：与缓存/补拉用同一套（`seriesKey`），避免两处拼法分叉。
  const daySeriesKey = seriesKey(scopeObj, cursor.year, cursor.month);
  const yearSeriesKey = seriesKey(scopeObj, year, null);
  const dayPending = pending.has(daySeriesKey);
  const yearPending = pending.has(yearSeriesKey);

  /// `silent` = 后台补完/刷新后的重绘：保留旧图，不出现「正在读取」的空白。
  ///
  /// 两张图共用一次请求（同一年后端只扫一遍数据文件）；缓存按单张图存，
  /// 命中就先把那张画出来，另一张等同一个响应。
  const loadBoth = useCallback(
    (silent: boolean) => {
      const dayKey = seriesKey(scopeObj, cursor.year, cursor.month);
      const monthKey = seriesKey(scopeObj, year, null);
      const seq = ++loadSeq.current;
      if (!silent) {
        const dayHit = cache.current.get(dayKey);
        const monthHit = cache.current.get(monthKey);
        if (dayHit && monthHit) {
          setDays(dayHit);
          setMonths(monthHit);
          setLoadError(null);
          return;
        }
        if (!dayHit) {
          setDays(null);
        }
        if (!monthHit) {
          setMonths(null);
        }
        setLoadError(null);
      }
      api
        .creditScopeBoth(scopeObj, cursor.year, cursor.month, year)
        .then((both) => {
          if (seq !== loadSeq.current) return;
          if (cache.current.size > 60) cache.current.clear();
          cache.current.set(dayKey, both.days);
          cache.current.set(monthKey, both.months);
          setDays(both.days);
          setMonths(both.months);
          setLoadError(null);
          // 空信封 + 后端已排上补拉 → 这两张图先显示「正在加载」。
          // 年度图的键只在同一年时加：跨年时补的是另一年，不该影响它。
          if (both.backfill_pending) {
            markPending(cursor.year === year ? [dayKey, monthKey] : [dayKey]);
          }
        })
        .catch((e) => {
          if (seq !== loadSeq.current) return;
          setLoadError(String(e));
        });
    },
    [scopeObj, cursor.year, cursor.month, year, markPending],
  );

  useEffect(() => {
    loadBoth(false);
  }, [loadBoth]);

  // 卸载时清掉兜底计时器，避免对已卸载组件 setState。
  useEffect(() => () => clearTimeout(pendingTimer.current), []);

  // 刷新状态由 App 统一持有：任何一页点刷新，切到统计页也保持「刷新中」。
  const refreshing = busy === "refresh";
  const refreshAll = async () => {
    await onRefresh();
    // 刷新会落新快照、补上官方明细，缓存整体作废；两张图静默重绘，不闪空白。
    cache.current.clear();
    loadBoth(true);
  };

  // 后端把缺失的官方明细补齐后会发这条事件：按作用域过滤，再静默重绘两张图。
  // 事件带平台 / 账号 / 区间，别的平台/账号的补拉不该惊动这一页。
  type BackfillPayload = {
    vendor?: string | null;
    account_id?: string | null;
    from?: string;
    to?: string;
  };
  const reloadRef = useRef<(p?: BackfillPayload) => void>(() => {});
  reloadRef.current = (p) => {
    // 作用域对不上就直接跳过：补的是别的平台/别的账号，这两张图不会变。
    if (p?.vendor && vendor && p.vendor !== vendor) return;
    if (p?.account_id && accountId && p.account_id !== accountId) return;
    // 补拉结束（不管有没有补到数据）都要撤掉加载态：失败时不能把界面卡住。
    setPending(new Set());
    clearTimeout(pendingTimer.current);
    // 两张图共用一次请求，补完就整体静默重绘：命中旧图不会闪空白，
    // 未受影响的图拿到的是同样的数据，看不出重绘。
    cache.current.clear();
    loadBoth(true);
  };
  useEffect(() => {
    let alive = true;
    let unlisten: (() => void) | undefined;
    (async () => {
      try {
        const { listen } = await import("@tauri-apps/api/event");
        const off = await listen<BackfillPayload>("ph://usage-backfill", (event) =>
          reloadRef.current(event.payload),
        );
        if (alive) unlisten = off;
        else off();
      } catch {
        /* 纯浏览器预览时没有 tauri 事件，忽略 */
      }
    })();
    return () => {
      alive = false;
      unlisten?.();
    };
  }, []);

  // 网页登录补上官方发放后，后端会作废该账号的每日汇总缓存；
  // 这里立即重载两张图，不能等用户切页才看到补回来的「新增」。
  useEffect(() => {
    let alive = true;
    let unlisten: (() => void) | undefined;
    (async () => {
      try {
        const { listen } = await import("@tauri-apps/api/event");
        const off = await listen("ph://web-login", () => {
          setPending(new Set());
          cache.current.clear();
          loadBoth(true);
        });
        if (alive) unlisten = off;
        else off();
      } catch {
        /* 纯浏览器预览时没有 tauri 事件，忽略 */
      }
    })();
    return () => {
      alive = false;
      unlisten?.();
    };
  }, [loadBoth]);

  const atCurMonth = cursor.year === curYear && cursor.month === curMonth;
  const canPrevMonth = !(cursor.year <= MIN_YEAR && cursor.month === 1);
  const canNextMonth = !atCurMonth;
  const canPrevYear = year > MIN_YEAR;
  const canNextYear = year < curYear;

  const stepMonth = (delta: number) => {
    setCursor((prev) => {
      const index = prev.year * 12 + (prev.month - 1) + delta;
      const nextYear = Math.floor(index / 12);
      const nextMonth = (index % 12) + 1;
      // 越界时不改状态：按钮已经 disabled，这里只是兜底。
      if (nextYear < MIN_YEAR) return prev;
      if (nextYear > curYear || (nextYear === curYear && nextMonth > curMonth)) return prev;
      return { year: nextYear, month: nextMonth };
    });
  };

  const stepYear = (delta: number) => {
    setYear((prev) => {
      const next = prev + delta;
      if (next < MIN_YEAR || next > curYear) return prev;
      return next;
    });
  };

  /// 月份弹层里的年份条：换年后月份保留；换回今年时不能停在还没到的月份上。
  const stepCursorYear = (delta: number) => {
    setCursor((prev) => {
      const next = prev.year + delta;
      if (next < MIN_YEAR || next > curYear) return prev;
      return {
        year: next,
        month: next === curYear ? Math.min(prev.month, curMonth) : prev.month,
      };
    });
  };

  /// 换平台：账号不再是同一个平台的了，必须一起清掉，否则会拿旧账号去查新平台。
  const pickVendor = (v: string | null) => {
    setVendor(v);
    setAccountId(null);
    onScope(v);
  };

  const vendorAccounts = useMemo(
    () => (vendor === null ? [] : view.accounts.filter((a) => a.vendor === vendor)),
    [view.accounts, vendor],
  );

  const scopeLabel = (() => {
    if (vendor === null) return "全部平台";
    const p = view.platforms.find((x) => x.vendor === vendor);
    const base = p?.display ?? vendor;
    if (accountId === null) return base;
    const a = vendorAccounts.find((x) => x.id === accountId);
    return a ? `${base} · ${a.label}` : base;
  })();

  // 未来月在下拉里也要禁用：`›` 按钮禁用了，选择器却能点进还没到的月份，
  // 用户会得到一张「所选时段还没有官方数据」的空图，看着像坏了。
  const monthItems: PeriodItem[] = Array.from({ length: 12 }, (_, i) => {
    const m = i + 1;
    return {
      value: m,
      label: `${m} 月`,
      disabled: cursor.year === curYear && m > curMonth,
    };
  });
  const yearItems: PeriodItem[] = yearOptions(curYear, MIN_YEAR).map((y) => ({
    value: y,
    label: `${y} 年`,
  }));

  // `null` 原样留在点里：读数显示「—」，画线才取 0。
  const dPoints = days === null ? [] : toStatsPoints(days.points, false);
  const mPoints = months === null ? [] : toStatsPoints(months.points, true);
  const dHasAny = dPoints.some(
    (p) => p.total !== null || p.up !== null || p.down !== null,
  );
  const mHasAny = mPoints.some(
    (p) => p.total !== null || p.up !== null || p.down !== null,
  );

  // 「数据自 … 起」的说明：年度图左边十几个空格必须有交代，
  // 否则用户会把「这段本来就没有官方明细」当成图画坏了。
  const dayCoverage = days === null ? "" : coverageLine(monthStart, monthEnd, days.first_flow);
  const yearCoverage =
    months === null ? "" : coverageLine(yearStart, yearEnd, months.first_flow);

  // 整页都没有官方明细时只留一处提示：两张卡各写一遍同样的话是噪声，
  // 而且这种状态下月份/年份切换也点不出内容。
  const noOfficial = days?.first_flow === null && months?.first_flow === null;

  return (
    <div className="trends-page">
      <div className="head">
        <div>
          <h1>统计</h1>
          <p className="sub">看积分的来去：新增了多少、消耗了多少、还剩多少。</p>
        </div>
        <div className="acts">
          <button
            className="btn"
            onClick={() => void refreshAll()}
            disabled={busy !== null}
            title="刷新积分余额与明细"
          >
            {refreshing ? "刷新中…" : "刷新"}
          </button>
        </div>
      </div>

      {/* 平台 / 账号两级作用域：与「积分明细」页同一套下拉，账号跟在平台右侧 */}
      <div className="stats-picker">
        <div className="field">
          <label htmlFor="stats-platform">平台</label>
          <PlatformSelect
            id="stats-platform"
            labelText="平台"
            value={vendor ?? ""}
            choices={[
              { value: "", label: "全部平台" },
              ...view.platforms.map((p) => ({
                value: p.vendor,
                label: p.display,
                vendor: p.vendor,
              })),
            ]}
            onChange={(v) => pickVendor(v === "" ? null : v)}
          />
        </div>
        {/* 三级作用域的第三级：选中具体平台后才有「账号」这一档 */}
        {vendor !== null && (
          <div className="field">
            <label htmlFor="stats-account">账号</label>
            <select
              id="stats-account"
              className="select stats-select"
              value={accountId ?? ""}
              onChange={(e) => setAccountId(e.target.value === "" ? null : e.target.value)}
            >
              <option value="">全部账号</option>
              {vendorAccounts.map((a) => (
                <option key={a.id} value={a.id}>
                  {a.label}
                </option>
              ))}
            </select>
          </div>
        )}
      </div>

      {noOfficial ? (
        <section className="bcard">
          <p className="panel-empty">
            {dayPending || yearPending
              ? "正在加载官方明细…"
              : "还没有官方明细数据，点刷新补拉"}
          </p>
        </section>
      ) : (
        <>
          <section className="bcard">
            <div className="tsec">
              <div className="tsec-head">
                <h4>月度统计 · {scopeLabel}</h4>
                <PeriodNav
                  label={monthKey(cursor.year, cursor.month)}
                  prevAria="上一个月"
                  nextAria="下一个月"
                  prevTitle="上一个月"
                  nextTitle={canNextMonth ? "下一个月" : "已经是最新的一个月"}
                  canPrev={canPrevMonth}
                  canNext={canNextMonth}
                  onPrev={() => stepMonth(-1)}
                  onNext={() => stepMonth(1)}
                  items={monthItems}
                  value={cursor.month}
                  onPick={(m) => setCursor((prev) => ({ ...prev, month: m }))}
                  yearNav={{
                    year: cursor.year,
                    canPrev: cursor.year > MIN_YEAR,
                    canNext: cursor.year < curYear,
                    onStep: stepCursorYear,
                  }}
                />
              </div>
              <div className="tlegend-line">
                <StatsLegend visible={monthVisible} onToggle={toggleMonth} />
                {/* 覆盖说明与图例同一行：切到数据起点更晚的月份时，
                    这句话出现/消失都不会把下面的图往下挤。 */}
                {dayCoverage && <p className="hint stats-coverage">{dayCoverage}</p>}
              </div>
              {loadError && <p className="hint warn">{loadError}</p>}
              {days === null ? (
                <p className="panel-empty">正在读取…</p>
              ) : days.first_flow === null ? (
                <p className="panel-empty">
                  {dayPending
                    ? "正在加载官方明细…"
                    : "还没有官方明细数据，点刷新补拉"}
                </p>
              ) : !dHasAny ? (
                <p className="panel-empty">
                  {dayPending
                    ? "正在加载官方明细…"
                    : dayCoverage || "所选时段还没有官方数据"}
                </p>
              ) : (
                <StatsChart
                  points={dPoints}
                  visible={monthVisible}
                  height={250}
                  accountsTotal={days.accounts_total}
                />
              )}
            </div>
          </section>

          <section className="bcard" style={{ marginTop: 12 }}>
            <div className="tsec">
              <div className="tsec-head">
                <h4>年度统计 · {scopeLabel}</h4>
                <PeriodNav
                  label={`${year} 年`}
                  prevAria="上一年"
                  nextAria="下一年"
                  prevTitle="上一年"
                  nextTitle={canNextYear ? "下一年" : "已经是最新的一年"}
                  canPrev={canPrevYear}
                  canNext={canNextYear}
                  onPrev={() => stepYear(-1)}
                  onNext={() => stepYear(1)}
                  items={yearItems}
                  value={year}
                  onPick={setYear}
                />
              </div>
              <div className="tlegend-line">
                <StatsLegend visible={yearVisible} onToggle={toggleYear} />
                {yearCoverage && <p className="hint stats-coverage">{yearCoverage}</p>}
              </div>
              {loadError && <p className="hint warn">{loadError}</p>}
              {months === null ? (
                <p className="panel-empty">正在读取…</p>
              ) : months.first_flow === null ? (
                <p className="panel-empty">
                  {yearPending
                    ? "正在加载官方明细…"
                    : "还没有官方明细数据，点刷新补拉"}
                </p>
              ) : !mHasAny ? (
                <p className="panel-empty">
                  {yearPending
                    ? "正在加载官方明细…"
                    : yearCoverage || "所选年份还没有官方数据"}
                </p>
              ) : (
                <>
                  {/* labelAll：12 个月逐点标注，横轴缺哪个月都得看得见（窄屏由组件降级抽稀） */}
                  <StatsChart
                    points={mPoints}
                    labelAll
                    visible={yearVisible}
                    height={230}
                    accountsTotal={months.accounts_total}
                  />
                </>
              )}
            </div>
          </section>
        </>
      )}
    </div>
  );
}
