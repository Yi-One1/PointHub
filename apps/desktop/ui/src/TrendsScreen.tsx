/**
 * 统计页：上半「月度统计」、下半「年度统计」两张曲线图。
 *
 * 两张图都从当前平台范围第一条官方积分变化开始画；当前月/当前年展示
 * 「首次变化 → 今天」的连续曲线，切到历史月份/年份只看该时段。
 * 起点之后总额、新增、消耗三条线必须同时存在。
 *
 * 为什么单独一页而不塞进总览：整月 31 天 + 整年 12 个月是两个完整坐标系，
 * 挤在卡片里只能缩成装饰。总览卡片继续承担「曲线一眼看变化」，要看细的
 * 走这里。这一页是专门读数的，字号与图高整体比卡片大一档（见 `.trends-page`）。
 *
 * 三条约束：
 * - 平台作用域受控（`scope` 由 App 持有）：从总览「月度 ›」跳进来是「全部平台」，
 *   从某个平台面板的弹窗跳进来就只看该平台。
 * - 两张图各有一份图例 state，互不影响。
 * - 月份/年份切换都可能连点，旧响应不许覆盖新选择（见两个 seq 计数器）。
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "./api";
import {
  TrendChart,
  TrendLegend,
  dayTrendPoints,
  fillTrend,
  maskTrend,
  monthTrendPoints,
  useTrendVisible,
} from "./TrendChart";
import { VendorIcon } from "./VendorIcon";
import type { DayPoint, MonthPoint, StateView } from "./types";

/// 与后端 `credit_year_months` 的年份校验保持一致。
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

/// `YYYY-MM-DD` → 本地 0 点。
function parseYmd(s: string): Date {
  const [y, m, d] = s.split("-").map(Number);
  return new Date(y, m - 1, d);
}

/// 本地日期 → `YYYY-MM-DD`。
function ymd(d: Date): string {
  return `${d.getFullYear()}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())}`;
}

/// 相差天数；用 UTC 日序号，避开夏令时导致的 23/25 小时。
function dayNumber(d: Date): number {
  return Math.floor(Date.UTC(d.getFullYear(), d.getMonth(), d.getDate()) / 86_400_000);
}

function diffDays(from: Date, to: Date): number {
  return dayNumber(to) - dayNumber(from);
}

export function TrendsScreen({
  view,
  scope,
  onScope,
  onRefresh,
}: {
  view: StateView;
  /** null = 全部平台 */
  scope: string | null;
  onScope: (v: string | null) => void;
  /** 与总览「刷新」等价：同时刷新积分余额与明细，再重绘两张图 */
  onRefresh: () => void | Promise<void>;
}) {
  // 每次渲染重算「今天」：跨零点后切换器的禁用态与上界会自动跟着变。
  const today = new Date();
  const curYear = today.getFullYear();
  const curMonth = today.getMonth() + 1;

  const [cursor, setCursor] = useState({ year: curYear, month: curMonth });
  const [year, setYear] = useState(curYear);
  const [days, setDays] = useState<DayPoint[] | null>(null);
  const [months, setMonths] = useState<MonthPoint[] | null>(null);
  // 两张图的错误各记一份：切月份成功不该顺手抹掉上一年的失败提示，反之亦然。
  const [dayError, setDayError] = useState<string | null>(null);
  const [monthError, setMonthError] = useState<string | null>(null);
  // 后台补拉完成后提示一句；切换月份/年份时清掉，免得把旧提示当成新数据。
  const [updated, setUpdated] = useState(false);
  // 当前平台范围第一条官方积分变化的日期；undefined = 还在读，null = 没有官方数据。
  const [firstChange, setFirstChange] = useState<string | null | undefined>(undefined);

  // 两张图各一份图例 state。合并成一份正是本次返工要修的 bug（两张图连动）。
  const [monthVisible, toggleMonth] = useTrendVisible();
  const [yearVisible, toggleYear] = useTrendVisible();

  // 请求序号：连点月份/年份时只认最后一次的结果，先发的旧响应直接丢掉。
  const daySeq = useRef(0);
  const monthSeq = useRef(0);

  // 首次变化是曲线起点；切换平台后重新读，避免拿上一个平台的起点画新图。
  const firstSeq = useRef(0);
  const loadFirstChange = useCallback(() => {
    const seq = ++firstSeq.current;
    api
      .creditFirstChange(scope)
      .then((v) => {
        if (seq === firstSeq.current) setFirstChange(v);
      })
      .catch(() => {
        if (seq === firstSeq.current) setFirstChange(null);
      });
  }, [scope]);

  useEffect(() => {
    setDays(null);
    setMonths(null);
    setFirstChange(undefined);
    loadFirstChange();
  }, [loadFirstChange]);

  /// `silent` = 后台补完官方明细后的重绘：保留旧图，不出现「正在读取」的空白。
  const loadDays = useCallback(
    (silent: boolean) => {
      if (firstChange === undefined) return;
      if (firstChange === null) {
        if (!silent) {
          setDays([]);
          setDayError(null);
          setUpdated(false);
        }
        return;
      }
      const seq = ++daySeq.current;
      const monthStart = new Date(cursor.year, cursor.month - 1, 1);
      const from = ymd(monthStart);
      const span = daysInMonth(cursor.year, cursor.month);
      if (!silent) {
        setDays(null);
        setDayError(null);
        setUpdated(false);
      }
      api
        .creditDays(scope, from, span)
        .then((rows) => {
          if (seq !== daySeq.current) return;
          // 坐标系固定为整月；首次变化之前、今天之后的点由 maskTrend 置空。
          setDays(rows.slice(0, span));
          setDayError(null);
          if (silent) setUpdated(true);
        })
        .catch((e) => {
          if (seq === daySeq.current) setDayError(String(e));
        });
    },
    [scope, cursor.year, cursor.month, firstChange],
  );

  const loadMonths = useCallback(
    (silent: boolean) => {
      if (firstChange === undefined) return;
      if (firstChange === null) {
        if (!silent) {
          setMonths([]);
          setMonthError(null);
          setUpdated(false);
        }
        return;
      }
      const seq = ++monthSeq.current;
      if (!silent) {
        setMonths(null);
        setMonthError(null);
        setUpdated(false);
      }
      api
        .creditYearMonths(scope, year)
        .then((rows) => {
          if (seq !== monthSeq.current) return;
          // 坐标系固定 1–12 月；首次变化之前的月份由 maskTrend 置空。
          setMonths(rows);
          setMonthError(null);
          if (silent) setUpdated(true);
        })
        .catch((e) => {
          if (seq === monthSeq.current) setMonthError(String(e));
        });
    },
    [scope, year, firstChange],
  );

  useEffect(() => {
    loadDays(false);
  }, [loadDays]);

  useEffect(() => {
    loadMonths(false);
  }, [loadMonths]);

  // 与总览 / 明细页共用同一条刷新路径：余额与明细一起更新，再重绘两张图。
  const [refreshingAll, setRefreshingAll] = useState(false);
  const refreshAll = async () => {
    setRefreshingAll(true);
    try {
      await onRefresh();
    } finally {
      setRefreshingAll(false);
    }
    // 刷新可能补到更早的官方数据，起点要重读；两张图静默重绘，不闪空白。
    loadFirstChange();
    loadDays(true);
    loadMonths(true);
  };

  // 后端把缺失的官方明细补齐后会发这条事件：只重绘被它影响到的图。
  // 事件带平台与区间，避免「补某个平台某一年」时把所有图都重画一遍。
  type BackfillPayload = { vendor?: string | null; from?: string; to?: string };
  const reloadRef = useRef<(p?: BackfillPayload) => void>(() => {});
  reloadRef.current = (p) => {
    if (p?.vendor && scope && p.vendor !== scope) return;
    const key = monthKey(cursor.year, cursor.month);
    const monthFrom = `${key}-01`;
    const monthTo = `${key}-${pad2(daysInMonth(cursor.year, cursor.month))}`;
    const coversDay = !p?.from || !p?.to || (p.from <= monthTo && p.to >= monthFrom);
    if (coversDay) loadDays(true);
    const payloadYear = p?.from ? Number(p.from.slice(0, 4)) : null;
    if (payloadYear === null || payloadYear === year) loadMonths(true);
    // 补到更早的官方数据时，首次变化可能前移，起点也要跟着刷新。
    loadFirstChange();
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
          loadFirstChange();
          loadDays(false);
          loadMonths(false);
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
  }, [loadDays, loadMonths, loadFirstChange]);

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

  // 坐标系固定完整：月看 1 号到月末，年看 1–12 月。
  // 曲线只在「首次变化之后、今天之前」绘制；区间外置空，坐标轴仍保留。
  const monthDays = daysInMonth(cursor.year, cursor.month);
  const monthStart = new Date(cursor.year, cursor.month - 1, 1);
  const monthEnd = new Date(cursor.year, cursor.month, 0);
  let dayStart = monthDays;
  if (firstChange) {
    const d = parseYmd(firstChange);
    if (d <= monthStart) dayStart = 0;
    else if (d <= monthEnd) dayStart = diffDays(monthStart, d);
  }
  const dayEnd =
    cursor.year === curYear && cursor.month === curMonth
      ? new Date().getDate()
      : monthDays;
  const monthStartIdx = (() => {
    if (!firstChange) return 12;
    const [fy, fm] = firstChange.split("-").map(Number);
    if (fy > year) return 12;
    if (fy < year) return 0;
    return fm - 1;
  })();
  const monthEndIdx = year === curYear ? curMonth : 12;

  const dPoints =
    days === null
      ? []
      : maskTrend(fillTrend(dayTrendPoints(days)), dayStart, dayEnd);
  const mPoints =
    months === null
      ? []
      : maskTrend(fillTrend(monthTrendPoints(months)), monthStartIdx, monthEndIdx);
  const dHasAny = dPoints.some(
    (p) => p.total !== null || p.up !== null || p.down !== null,
  );
  const mHasAny = mPoints.some(
    (p) => p.total !== null || p.up !== null || p.down !== null,
  );

  const scopeDisplay =
    scope === null
      ? "全部平台"
      : (view.platforms.find((p) => p.vendor === scope)?.display ?? scope);

  return (
    <div className="trends-page">
      <div className="head">
        <div>
          <h1>统计</h1>
          <p className="sub">
            每月固定 1 号到月末、每年固定 1–12 月；曲线从首次积分变化开始。
          </p>
          {updated && <p className="sub">已按官方明细更新</p>}
        </div>
        <div className="acts">
          <button
            className="btn"
            onClick={() => void refreshAll()}
            disabled={refreshingAll}
            title="刷新积分余额与明细"
          >
            {refreshingAll ? "刷新中…" : "刷新"}
          </button>
        </div>
      </div>

      <div className="field">
        <label>平台</label>
        <div className="seg seg-platforms">
          <button
            className={`seg-item ${scope === null ? "active" : ""}`}
            onClick={() => onScope(null)}
            title="全部平台"
          >
            <span className="seg-label">全部平台</span>
          </button>
          {view.platforms.map((p) => (
            <button
              key={p.vendor}
              className={`seg-item ${scope === p.vendor ? "active" : ""}`}
              onClick={() => onScope(p.vendor)}
              title={p.display}
            >
              <VendorIcon vendor={p.vendor} size={14} />
              <span className="seg-label">{p.display}</span>
            </button>
          ))}
        </div>
      </div>

      <section className="bcard">
        <div className="tsec">
          <div className="tsec-head">
            <h4>月度统计 · {scopeDisplay}</h4>
            <div className="seg">
              <button
                className="seg-item"
                onClick={() => stepMonth(-1)}
                disabled={!canPrevMonth}
                aria-label="上一个月"
                title="上一个月"
              >
                ‹
              </button>
              <span className="seg-item active">{monthKey(cursor.year, cursor.month)}</span>
              <button
                className="seg-item"
                onClick={() => stepMonth(1)}
                disabled={!canNextMonth}
                aria-label="下一个月"
                title={canNextMonth ? "下一个月" : "已经是最新的一个月"}
              >
                ›
              </button>
            </div>
          </div>
          <TrendLegend visible={monthVisible} onToggle={toggleMonth} />
          {dayError && <p className="hint warn">{dayError}</p>}
          {days === null ? (
            <p className="panel-empty">正在读取…</p>
          ) : !dHasAny ? (
            <p className="panel-empty">所选时段还没有官方数据</p>
          ) : (
            <TrendChart points={dPoints} visible={monthVisible} height={250} />
          )}
        </div>
      </section>

      <section className="bcard" style={{ marginTop: 12 }}>
        <div className="tsec">
          <div className="tsec-head">
            <h4>年度统计 · {scopeDisplay}</h4>
            <div className="seg">
              <button
                className="seg-item"
                onClick={() => stepYear(-1)}
                disabled={!canPrevYear}
                aria-label="上一年"
                title="上一年"
              >
                ‹
              </button>
              <span className="seg-item active">{year} 年</span>
              <button
                className="seg-item"
                onClick={() => stepYear(1)}
                disabled={!canNextYear}
                aria-label="下一年"
                title={canNextYear ? "下一年" : "已经是最新的一年"}
              >
                ›
              </button>
            </div>
          </div>
          <TrendLegend visible={yearVisible} onToggle={toggleYear} />
          {monthError && <p className="hint warn">{monthError}</p>}
          {months === null ? (
            <p className="panel-empty">正在读取…</p>
          ) : !mHasAny ? (
            <p className="panel-empty">所选年份还没有官方数据</p>
          ) : (
            // labelAll：12 个月必须逐点标注，横轴缺哪个月都得看得见
            <TrendChart points={mPoints} visible={yearVisible} height={230} labelAll />
          )}
        </div>
      </section>
    </div>
  );
}
