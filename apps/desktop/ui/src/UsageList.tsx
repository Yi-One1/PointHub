/**
 * 积分明细的共用数据、时间范围、列表与分页。
 *
 * 明细按需从后端取，不进 bootstrap；后端只返回官方数据并统一分页，
 * 所以这里只负责「第几页、每页多少条」。官方接口失败时展示上次缓存，
 * 由 `stale` 标记提醒用户。
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "./api";
import { credits } from "./format";
import { PointsIcon } from "./PointsIcon";
import type { UsageItem, UsagePage } from "./types";
import { loginRowText, webSessionHint } from "./webSession";

export type UsagePreset = "today" | "7" | "30" | "custom";

export interface UsageRange {
  /** 本地日期 `YYYY-MM-DD` */
  from: string;
  /** 本地日期 `YYYY-MM-DD` */
  to: string;
  preset: UsagePreset;
}

export const USAGE_PAGE_SIZES = [10, 50, 100] as const;

/**
 * 平台标识判断。
 *
 * 后端序列化出来的是 `trae-cn`；早期前端按 `trae` 判断导致登录入口不显示。
 * 两个值都认，避免以后改标识再次踩坑。
 */
export function isTraeVendor(vendor: string): boolean {
  return vendor === "trae-cn" || vendor === "trae";
}

/** 该平台的官方明细是否需要（或可以）网页登录。 */
export function supportsWebLogin(vendor: string): boolean {
  return (
    isTraeVendor(vendor) ||
    vendor === "qoder-cn" ||
    vendor === "qoder" ||
    vendor === "huawei-codedao" ||
    // 豆包工作没有 OAuth：网页会话是它唯一的登录态，重登入口和其它平台放在同一处。
    vendor === "doubao-work"
  );
}

/** 明细为空时给用户一句能行动的话，而不是只报「没有记录」。 */
export function usageEmptyText(official: boolean | undefined, vendor: string): string {
  if (official) return "这个时间范围内没有官方记录";
  if (supportsWebLogin(vendor)) {
    return "还没有官方明细：点上方的「网页登录」，登录后即可查看";
  }
  return "暂时没有官方明细：请点「刷新」重试";
}

/** 本地日期 → `YYYY-MM-DD`（后端只认这个格式）。 */
export function usageYmd(d: Date): string {
  const m = String(d.getMonth() + 1).padStart(2, "0");
  const day = String(d.getDate()).padStart(2, "0");
  return `${d.getFullYear()}-${m}-${day}`;
}

/** `YYYY-MM-DD` → 本地 0 点；解析失败时退回今天。 */
function parseYmd(s: string): Date {
  const [y, m, d] = s.split("-").map(Number);
  if (!y || !m || !d) return new Date();
  return new Date(y, m - 1, d);
}

function addDays(s: string, n: number): string {
  const d = parseYmd(s);
  d.setDate(d.getDate() + n);
  return usageYmd(d);
}

/** 今天 / 近 7 天 / 近 30 天（含今天）。 */
export function presetRange(preset: Exclude<UsagePreset, "custom">): UsageRange {
  const today = usageYmd(new Date());
  if (preset === "today") return { from: today, to: today, preset };
  const span = preset === "7" ? 7 : 30;
  return { from: addDays(today, -(span - 1)), to: today, preset };
}

/** 区间天数（含首尾）。 */
export function rangeDayCount(from: string, to: string): number {
  const a = parseYmd(from).getTime();
  const b = parseYmd(to).getTime();
  return Math.round((b - a) / 86_400_000) + 1;
}

/** `2026/11/21 – 2026/11/28`；单日只显示一个日期。 */
export function formatRange(from: string, to: string): string {
  const f = from.replaceAll("-", "/");
  const t = to.replaceAll("-", "/");
  return f === t ? f : `${f} – ${t}`;
}

/**
 * 将区间钳位到合法范围：不能选未来、from ≤ to、区间 ≤ 30 天（含首尾）。
 * anchor 指明用户刚改的是哪一端——锚点尽量保留，改另一端。
 * "both" 表示两端同时变（首次打开弹层时），保守策略：from 固定，to 钳到 from+29。
 */
export function clampRange(
  from: string,
  to: string,
  anchor: "from" | "to" | "both" = "both",
): { from: string; to: string } {
  const today = usageYmd(new Date());
  let a = from;
  let b = to;

  // 1. 不能选未来
  if (a > today) a = today;
  if (b > today) b = today;

  // 2. from ≤ to
  if (a > b) {
    if (anchor === "from") a = b;
    else if (anchor === "to") b = a;
    else a = b; // both：from 降到 to
  }

  // 3. 区间 ≤ 30 天
  if (rangeDayCount(a, b) > 30) {
    if (anchor === "to") {
      a = addDays(b, -29);
    } else {
      b = addDays(a, 29);
      if (b > today) b = today;
    }
  }

  return { from: a, to: b };
}

/**
 * 取某账号某一页的明细。
 *
 * 后端有落盘缓存：同一「账号 + 区间」直接返回上次结果，只有超过新鲜期才在
 * 结果里标 `stale`。这里先展示缓存，再静默取一次最新，打开和翻页都不闪空白。
 * `force=true` 跳过后端缓存（点「刷新明细」时用）。
 * 用递增序号丢弃过期响应，快速切账号/翻页时不会把旧数据盖回来。
 */
export function useUsage(
  accountId: string | null,
  range: UsageRange,
  page: number,
  pageSize: number,
) {
  // 数据连同「属于哪个账号」一起存：切账号后旧账号的行立刻不再暴露，
  // 避免请求失败或变慢时把上一个账号（例如 Qoder）的明细留在界面上。
  // 同一账号内翻页/改范围仍保留旧列表，防止闪白。
  const [state, setState] = useState<{ accountId: string; data: UsagePage } | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const seq = useRef(0);
  // 最近一次「非静默」请求的序号。
  //
  // 静默刷新会推进 `seq`，所以收尾时不能用 `seq` 判断加载态：缓存命中后会立刻
  // 发起后台刷新，外层请求的收尾就被判成「过期」而跳过 `setLoading(false)`，
  // 列表会一直套着 `.refreshing` 的灰色，直到切走再回来。
  const loadingMine = useRef(0);
  // 已自动刷新过的区间：接口一直返回 stale 时也不会无限循环。
  const autoRefreshed = useRef<string | null>(null);

  const load = useCallback(
    async (force: boolean, silent = false) => {
      if (!accountId) return;
      const mine = ++seq.current;
      if (!silent) {
        loadingMine.current = mine;
        setLoading(true);
        setError(null);
      }
      try {
        const res = await api.usageDetail(
          accountId,
          range.from,
          range.to,
          page,
          pageSize,
          force,
        );
        if (mine !== seq.current) return;
        setState({ accountId, data: res });
        const key = `${accountId}|${range.from}|${range.to}`;
        if (force) {
          autoRefreshed.current = null;
        } else if (res.stale && autoRefreshed.current !== key) {
          // 缓存过期：先让用户看到旧结果，再在后台静默换成最新，不阻塞界面。
          autoRefreshed.current = key;
          void load(true, true);
        }
      } catch (e) {
        if (mine === seq.current && !silent) setError(String(e));
      } finally {
        if (!silent && loadingMine.current === mine) setLoading(false);
      }
    },
    [accountId, range.from, range.to, page, pageSize],
  );

  // 手动/自动刷新余额后，后端会清掉明细行缓存并广播：静默重取当前区间。
  // 这样两个「刷新」按钮与自动刷新都能让明细跟着更新，不需要再各自加定时器。
  const refreshRef = useRef<() => void>(() => {});
  refreshRef.current = () => {
    void load(false, true);
  };
  useEffect(() => {
    let alive = true;
    let unlisten: (() => void) | undefined;
    (async () => {
      try {
        const { listen } = await import("@tauri-apps/api/event");
        const off = await listen("ph://usage-refreshed", () => refreshRef.current());
        if (alive) unlisten = off;
        else off();
      } catch {
        /* 浏览器预览时没有 tauri 事件 */
      }
    })();
    return () => {
      alive = false;
      unlisten?.();
    };
  }, []);

  useEffect(() => {
    if (!accountId) {
      setState(null);
      return;
    }
    void load(false);
  }, [accountId, load]);

  // 只认当前账号的数据；旧账号的请求结果即使晚到也不会被显示。
  const data = state && state.accountId === accountId ? state.data : null;

  return {
    data,
    items: data?.items ?? [],
    loading,
    error,
    /** 已有数据、只是正在后台取下一页/最新数据 */
    refreshing: loading && data !== null,
    reload: () => void load(true),
  };
}

/** 时间范围：今天 / 7 天 / 30 天 + 可点击的自定义范围。 */
export function UsageRangeBar({
  range,
  onChange,
}: {
  range: UsageRange;
  onChange: (r: UsageRange) => void;
}) {
  const [open, setOpen] = useState(false);
  const [draftFrom, setDraftFrom] = useState(range.from);
  const [draftTo, setDraftTo] = useState(range.to);
  const box = useRef<HTMLDivElement>(null);
  const today = usageYmd(new Date());

  useEffect(() => {
    if (!open) return;
    const onDoc = (e: MouseEvent) => {
      if (box.current && !box.current.contains(e.target as Node)) setOpen(false);
    };
    document.addEventListener("mousedown", onDoc);
    return () => document.removeEventListener("mousedown", onDoc);
  }, [open]);

  const openPicker = () => {
    setDraftFrom(range.from);
    setDraftTo(range.to);
    setOpen(true);
  };

  const changeFrom = (val: string) => {
    const { from, to } = clampRange(val, draftTo, "from");
    setDraftFrom(from);
    setDraftTo(to);
  };

  const changeTo = (val: string) => {
    const { from, to } = clampRange(draftFrom, val, "to");
    setDraftFrom(from);
    setDraftTo(to);
  };

  return (
    <div className="usage-range">
      <div className="seg usage-seg">
        {(
          [
            ["today", "今天"],
            ["7", "7 天"],
            ["30", "30 天"],
          ] as const
        ).map(([key, label]) => (
          <button
            key={key}
            className={`seg-item ${range.preset === key ? "active" : ""}`}
            onClick={() => onChange(presetRange(key))}
          >
            {label}
          </button>
        ))}
      </div>
      <div className="usage-range-wrap" ref={box}>
        <button
          className="usage-range-text"
          onClick={openPicker}
          title="点击自定义时间范围（最多 30 天）"
        >
          {formatRange(range.from, range.to)}
        </button>
        {open && (
          <div className="usage-range-pop" role="dialog" aria-label="自定义时间范围">
            <div className="usage-range-fields">
              <label>
                开始
                <input
                  type="date"
                  value={draftFrom}
                  max={today}
                  onChange={(e) => changeFrom(e.target.value)}
                  onKeyDown={(e) => e.preventDefault()}
                  onKeyUp={(e) => e.preventDefault()}
                  onInput={(e) => e.preventDefault()}
                />
              </label>
              <span className="usage-range-dash">–</span>
              <label>
                结束
                <input
                  type="date"
                  value={draftTo}
                  max={today}
                  onChange={(e) => changeTo(e.target.value)}
                  onKeyDown={(e) => e.preventDefault()}
                  onKeyUp={(e) => e.preventDefault()}
                  onInput={(e) => e.preventDefault()}
                />
              </label>
            </div>
            <p className="usage-range-hint">最多可选 30 天（超范围会自动收敛）</p>
            <div className="usage-range-actions">
              <button className="btn" onClick={() => setOpen(false)}>
                取消
              </button>
              <button
                className="btn btn-primary"
                onClick={() => {
                  onChange({ from: draftFrom, to: draftTo, preset: "custom" });
                  setOpen(false);
                }}
              >
                确定
              </button>
            </div>
          </div>
        )}
      </div>
    </div>
  );
}

/**
 * 登录入口是否需要显示。
 *
 * - 还没登录网页：需要；
 * - 网页账号与导入账号不一致：必须保留换号入口；
 * - Qoder 当前只有每日合计：给一个升级到「按对话」的入口；
 * - 已连接且身份一致、也没有可升级模式时隐藏，0 条也不显示。
 *
 * 父组件用同一个判断决定红字是跟在按钮右侧，还是单独占一行。
 */
export function shouldShowUsageLogin(
  official: boolean | undefined,
  vendor: string,
  identityMismatch: boolean,
  dailyAggregate: boolean,
): boolean {
  if (official === undefined || !supportsWebLogin(vendor)) return false;
  return !official || identityMismatch || dailyAggregate;
}

/**
 * 官方明细的网页登录入口。
 *
 * Trae 的官方明细走网页接口，需要用户在软件内登录一次网页；
 * 入口只放在明细区域（弹窗 / 独立页），不放到账号页。
 * 登录成功后后端会发 `ph://web-login`，这里收到就刷新当前页。
 */
export function UsageLoginHint({
  accountId,
  vendor,
  official,
  identityMismatch,
  dailyAggregate,
  note,
  webLoginAt,
  webLastOkAt,
  hasWebCookie,
  webAuthFailed,
  onReload,
}: {
  accountId: string;
  vendor: string;
  /** undefined 表示还在加载，不闪按钮 */
  official: boolean | undefined;
  /** 网页登录账号与导入账号不一致；此时必须保留换号入口 */
  identityMismatch: boolean;
  /** Qoder 当前只有官方每日合计，登录网页后可查看按对话明细 */
  dailyAggregate: boolean;
  /** 与登录入口相关的红字提醒，排在按钮右侧 */
  note?: string | null;
  /** 网页登录时间与最近一次成功读取时间（epoch 秒），用于「可能已过期」提示 */
  webLoginAt?: number | null;
  webLastOkAt?: number | null;
  /** 存了网页 Cookie 但没有登录时间（旧版本登录） */
  hasWebCookie?: boolean;
  /** 本次失败是登录态失效：只有这种情况「重新登录」才有用 */
  webAuthFailed?: boolean;
  onReload: () => void;
}) {
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  // reload 每次渲染都是新函数，用 ref 避免反复重订阅事件。
  const reloadRef = useRef(onReload);
  reloadRef.current = onReload;

  useEffect(() => {
    let alive = true;
    let unlisten: (() => void) | undefined;
    (async () => {
      try {
        const { listen } = await import("@tauri-apps/api/event");
        const off = await listen<{ accountId: string; ok: boolean; message: string }>(
          "ph://web-login",
          (e) => {
            if (e.payload?.accountId !== accountId) return;
            setBusy(false);
            setMessage(e.payload.message);
            if (e.payload.ok) reloadRef.current();
          },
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
  }, [accountId]);

  const session = webSessionHint(
    webLoginAt,
    webLastOkAt,
    Math.floor(Date.now() / 1000),
    Boolean(hasWebCookie),
  );
  const needButton = shouldShowUsageLogin(official, vendor, identityMismatch, dailyAggregate);
  const row = loginRowText({ note, session, needButton, dailyAggregate, busy, message });
  // 有登录时间就必须摆出来：这是「现在这份数据是谁、什么时候读到的」的唯一交代。
  // 只有既不需要按钮、又没话可说时，整行才不占位。
  if (!needButton && !row) {
    return null;
  }

  // 三种情况重登才有用：登错号、会话可能过期、后端明确说登录态失效。
  // 其它失败（网络抖动、平台 5xx）重登一遍还是错，按钮保持「网页登录」。
  const needRelogin = identityMismatch || session?.tone === "warn" || Boolean(webAuthFailed);
  const label = needRelogin ? "重新登录" : "网页登录";

  const start = async () => {
    setBusy(true);
    setMessage(null);
    try {
      await api.webLogin(accountId);
      setMessage("已打开登录窗口，请在窗口中完成登录；成功后会自动刷新明细");
    } catch (e) {
      setBusy(false);
      setMessage(String(e));
    }
  };

  return (
    <div className="usage-login">
      {needButton && (
        <button className="btn" onClick={start} disabled={busy} title="打开官网登录">
          {busy ? "等待网页登录…" : label}
        </button>
      )}
      {row && (
        <span className={row.warn ? "usage-login-note" : "usage-login-msg"}>{row.text}</span>
      )}
    </div>
  );
}

/** 所选区间的合计：获得在左、消耗在右，数值后带积分符号。 */
export function UsageSummary({
  spent,
  gained,
  stale,
}: {
  spent: number;
  gained: number;
  /** 官方接口暂时不可用，当前显示的是上次缓存 */
  stale?: boolean;
}) {
  return (
    <div className="usage-summary">
      <span>
        获得{" "}
        <b className="usage-gain">
          {credits(gained)}
          <PointsIcon tone="jade" size={10} />
        </b>
      </span>
      <span>
        消耗{" "}
        <b className="usage-spend">
          {credits(spent)}
          <PointsIcon tone="ruby" size={10} />
        </b>
      </span>
      <small
        className={stale ? "usage-summary-src stale" : "usage-summary-src"}
        title={stale ? "官方接口暂时不可用，显示上次读取的缓存" : "数据来自官方接口"}
      >
        {stale ? "缓存 · 官方数据" : "官方数据"}
      </small>
    </div>
  );
}

/** 明细行的 React key：官方 id 可能与旧缓存/同会话重复，索引兜底保证唯一。 */
export function usageRowKey(item: UsageItem, index: number): string {
  return `${item.id}-${index}`;
}

/** 表头与数据行共用同一套 grid 列宽。 */
export function UsageRows({ items }: { items: UsageItem[] }) {
  return (
    <div className="usage-list">
      <div className="usage-head" aria-hidden>
        <span>时间</span>
        <span>模型 / 请求</span>
        <span>来源</span>
        <span>积分</span>
      </div>
      {items.map((it, idx) => {
        const zero = it.delta === 0;
        const spend = it.delta < 0;
        // 0 不是「获得」：去掉符号，用灰色中性色，避免被误读成新增。
        const sign = zero ? "" : spend ? "-" : "+";
        const tone = zero ? "ink" : spend ? "ruby" : "jade";
        return (
          <div className="usage-row" key={usageRowKey(it, idx)}>
            <time>{usageTime(it)}</time>
            <div className="usage-main">
              <b>{it.title}</b>
              {it.detail && (
                <span className="usage-detail" title={it.detail}>
                  {it.detail}
                </span>
              )}
            </div>
            <span className={`usage-src ${it.source === "official" ? "official" : "local"}`}>
              {it.source === "official" ? "官方" : "本机"}
            </span>
            <span className={`usage-delta ${zero ? "zero" : spend ? "spend" : "gain"}`}>
              {sign}
              {credits(Math.abs(it.delta))}
              <PointsIcon tone={tone} size={9} />
            </span>
          </div>
        );
      })}
    </div>
  );
}

/** 明细时间：优先用平台原文（去掉年份），否则按 epoch 格式化。 */
export function usageTime(item: UsageItem): string {
  if (item.time_text) {
    // `2026-11-01 23:50:00` → `11-01 23:50`
    return item.time_text.slice(5, 16);
  }
  if (item.at !== null) {
    const d = new Date(item.at * 1000);
    const mm = String(d.getMonth() + 1).padStart(2, "0");
    const dd = String(d.getDate()).padStart(2, "0");
    const hh = String(d.getHours()).padStart(2, "0");
    const mi = String(d.getMinutes()).padStart(2, "0");
    return `${mm}-${dd} ${hh}:${mi}`;
  }
  return "—";
}

/** 右下角：总数、每页条数、上一页/页码/下一页。 */
export function UsageFooter({
  total,
  page,
  pageSize,
  onPage,
  onPageSize,
}: {
  total: number;
  page: number;
  pageSize: number;
  onPage: (page: number) => void;
  onPageSize: (size: number) => void;
}) {
  const pages = Math.max(1, Math.ceil(total / pageSize));
  const current = Math.min(page, pages);
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState(String(current));
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (!editing) return;
    inputRef.current?.focus();
    inputRef.current?.select();
  }, [editing]);

  useEffect(() => {
    if (!editing) setDraft(String(current));
  }, [current, editing]);

  const commit = () => {
    const n = Number(draft);
    const next = Number.isFinite(n)
      ? Math.min(pages, Math.max(1, Math.trunc(n)))
      : current;
    setEditing(false);
    if (next !== current) onPage(next);
  };

  return (
    <div className="usage-footer">
      <span className="usage-total">
        {total} 条数据，共 {pages} 页
      </span>
      <div className="usage-footer-right">
        <select
          className="select usage-pagesize"
          value={pageSize}
          onChange={(e) => onPageSize(Number(e.target.value))}
          aria-label="每页条数"
        >
          {USAGE_PAGE_SIZES.map((n) => (
            <option key={n} value={n}>
              {n} 条/页
            </option>
          ))}
        </select>
        <div className="usage-pager">
          <button
            className="usage-page-btn"
            disabled={current <= 1}
            onClick={() => onPage(current - 1)}
            aria-label="上一页"
            title="上一页"
          >
            &lt;
          </button>
          {editing ? (
            <input
              ref={inputRef}
              className="usage-page-input"
              type="number"
              min={1}
              max={pages}
              value={draft}
              onChange={(e) => setDraft(e.target.value)}
              onBlur={commit}
              onKeyDown={(e) => {
                if (e.key === "Enter") commit();
                if (e.key === "Escape") setEditing(false);
              }}
              aria-label="输入页码"
            />
          ) : (
            <button
              className="usage-page-btn usage-page-current"
              onClick={() => {
                setDraft(String(current));
                setEditing(true);
              }}
              title={`当前第 ${current} 页，点击输入页码`}
            >
              {current}
            </button>
          )}
          <button
            className="usage-page-btn"
            disabled={current >= pages}
            onClick={() => onPage(current + 1)}
            aria-label="下一页"
            title="下一页"
          >
            &gt;
          </button>
        </div>
      </div>
    </div>
  );
}
