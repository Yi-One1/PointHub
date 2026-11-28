/**
 * 积分明细的共用数据与列表。
 *
 * 明细按需从后端取，不进 bootstrap：一次 30 天的消耗流水跟着每次刷新下发，
 * 代价远大于打开弹窗/明细页时取一次。
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "./api";
import { credits } from "./format";
import { PointsIcon } from "./PointsIcon";
import type { UsageItem, UsagePage } from "./types";

export type UsageRangeDays = 7 | 30;

/** 本地日期 → `YYYY-MM-DD`（后端只认这个格式）。 */
export function usageYmd(d: Date): string {
  const m = String(d.getMonth() + 1).padStart(2, "0");
  const day = String(d.getDate()).padStart(2, "0");
  return `${d.getFullYear()}-${m}-${day}`;
}

function rangeStart(days: UsageRangeDays): Date {
  const d = new Date();
  d.setDate(d.getDate() - (days - 1));
  return d;
}

/**
 * 取某账号的明细并维护分页。
 *
 * `reset=true` 重新取第一页（同时刷新本机签到记录）；`reset=false` 追加下一页。
 * 用递增序号丢弃过期响应，快速切换账号时不会把旧账号的数据盖回来。
 */
export function useUsage(accountId: string | null, days: UsageRangeDays) {
  const [data, setData] = useState<UsagePage | null>(null);
  const [items, setItems] = useState<UsageItem[]>([]);
  const [loading, setLoading] = useState(false);
  const [loadingMore, setLoadingMore] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const nextPage = useRef(1);
  const seq = useRef(0);

  const load = useCallback(
    async (reset: boolean) => {
      if (!accountId) return;
      const mine = ++seq.current;
      if (reset) {
        setLoading(true);
        setError(null);
      } else {
        setLoadingMore(true);
      }
      try {
        const page = reset ? 1 : nextPage.current;
        const res = await api.usageDetail(
          accountId,
          usageYmd(rangeStart(days)),
          usageYmd(new Date()),
          page,
          100,
        );
        if (mine !== seq.current) return;
        if (reset) {
          setData(res);
          setItems(res.items);
        } else {
          // 分页只翻官方消耗；本机签到记录只出现在第一页。
          setItems((prev) => [...prev, ...res.items]);
          setData((prev) =>
            prev
              ? { ...prev, has_more: res.has_more, total: Math.max(prev.total, res.total) }
              : res,
          );
        }
        nextPage.current = page + 1;
      } catch (e) {
        if (mine === seq.current) setError(String(e));
      } finally {
        if (mine === seq.current) {
          setLoading(false);
          setLoadingMore(false);
        }
      }
    },
    [accountId, days],
  );

  useEffect(() => {
    setData(null);
    setItems([]);
    setError(null);
    nextPage.current = 1;
    if (accountId) void load(true);
  }, [accountId, days, load]);

  return {
    data,
    items,
    loading,
    loadingMore,
    error,
    reload: () => void load(true),
    loadMore: () => void load(false),
  };
}

/** 明细时间：优先用平台原文（去掉年份，列表里够用），否则按 epoch 格式化。 */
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

/** 当前已加载条目的汇总：消耗为正数，获得为正数，分开展示。 */
export function usageTotals(items: UsageItem[]): { spent: number; gained: number } {
  let spent = 0;
  let gained = 0;
  for (const it of items) {
    if (it.delta < 0) spent += -it.delta;
    else gained += it.delta;
  }
  return { spent, gained };
}

export function UsageSummary({ items }: { items: UsageItem[] }) {
  const { spent, gained } = usageTotals(items);
  return (
    <div className="usage-summary">
      <span>
        消耗 <b className="usage-spend">{credits(spent)}</b>
      </span>
      <span>
        获得 <b className="usage-gain">{credits(gained)}</b>
      </span>
      <small>获得仅含本机签到记录</small>
    </div>
  );
}

export function UsageRows({ items }: { items: UsageItem[] }) {
  return (
    <div className="usage-list">
      <div className="usage-head" aria-hidden>
        <span>时间</span>
        <span>模型 / 奖励</span>
        <span>来源</span>
        <span>积分</span>
      </div>
      {items.map((it) => {
        const spend = it.delta < 0;
        return (
          <div className="usage-row" key={it.id}>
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
            <span className={`usage-delta ${spend ? "spend" : "gain"}`}>
              {spend ? "-" : "+"}
              {credits(Math.abs(it.delta))}
              <PointsIcon tone={spend ? "ruby" : "jade"} size={9} />
            </span>
          </div>
        );
      })}
    </div>
  );
}
