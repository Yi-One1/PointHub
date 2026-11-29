/**
 * 独立的「积分明细」页：切换账号、选择时间范围、按页查看。
 *
 * 与账号卡片弹窗共用 `useUsage`、时间范围、列表和分页，保证两处口径一致。
 */
import { useEffect, useMemo, useState } from "react";
import type { StateView } from "./types";
import {
  UsageFooter,
  UsageLoginHint,
  UsageRangeBar,
  UsageRows,
  UsageSummary,
  presetRange,
  shouldShowUsageLogin,
  usageEmptyText,
  useUsage,
} from "./UsageList";
import type { UsageRange } from "./UsageList";
import { VendorIcon } from "./VendorIcon";

const LAST_ACCOUNT_KEY = "ph.usage.last-account";

export function UsageScreen({
  view,
  initialAccountId,
  onRefresh,
}: {
  view: StateView;
  /** 从账号卡片跳过来时带上账号；之后由本页自己维护 */
  initialAccountId: string | null;
  /** 与总览「刷新」等价：同时刷新余额与明细 */
  onRefresh: () => void | Promise<void>;
}) {
  // 与「账号」页同序：先按平台顺序分组，平台内保持账号原始顺序。
  const accounts = useMemo(() => {
    const rank = new Map(view.platforms.map((p, i) => [p.vendor, i]));
    return view.accounts
      .filter((a) => a.has_credential)
      .slice()
      .sort((a, b) => (rank.get(a.vendor) ?? 99) - (rank.get(b.vendor) ?? 99));
  }, [view.accounts, view.platforms]);

  // 切出页面再回来时保持上次查看的账号，而不是回到第一个。
  const [accountId, setAccountId] = useState<string | null>(() => {
    if (initialAccountId && accounts.some((a) => a.id === initialAccountId)) {
      return initialAccountId;
    }
    const saved = localStorage.getItem(LAST_ACCOUNT_KEY);
    if (saved && accounts.some((a) => a.id === saved)) return saved;
    return accounts[0]?.id ?? null;
  });
  const [range, setRange] = useState<UsageRange>(() => presetRange("7"));
  const [page, setPage] = useState(1);
  const [pageSize, setPageSize] = useState(10);

  // 账号被删或从别处跳进来时，保证选中项仍然存在。
  useEffect(() => {
    if (accountId && accounts.some((a) => a.id === accountId)) return;
    setAccountId(accounts[0]?.id ?? null);
    setPage(1);
  }, [accounts, accountId]);

  useEffect(() => {
    if (initialAccountId && accounts.some((a) => a.id === initialAccountId)) {
      setAccountId(initialAccountId);
      localStorage.setItem(LAST_ACCOUNT_KEY, initialAccountId);
      setPage(1);
    }
  }, [initialAccountId, accounts]);

  const selectAccount = (id: string) => {
    setAccountId(id);
    localStorage.setItem(LAST_ACCOUNT_KEY, id);
    setPage(1);
  };

  const account = accounts.find((a) => a.id === accountId) ?? null;
  const { data, items, loading, error, refreshing, reload } = useUsage(
    accountId,
    range,
    page,
    pageSize,
  );
  // 只有「还没有任何数据」时才显示整块占位；翻页/换账号保留旧列表，避免闪白。
  const firstLoad = loading && data === null;
  const [refreshingAll, setRefreshingAll] = useState(false);
  const refreshAll = async () => {
    setRefreshingAll(true);
    try {
      await onRefresh();
    } finally {
      setRefreshingAll(false);
    }
  };

  const changeRange = (next: UsageRange) => {
    setRange(next);
    setPage(1);
  };

  // 同一判断既决定入口是否显示，也决定红字跟在按钮右侧还是单独一行。
  const showLogin = shouldShowUsageLogin(
    data?.official,
    account?.vendor ?? "",
    data?.identity_mismatch ?? false,
    data?.daily_aggregate ?? false,
  );

  return (
    <div className="usage-screen">
      <div className="head">
        <div>
          <h1>积分明细</h1>
          <p className="sub">
            数据来自官方；未登录网页或接口失败时显示上次缓存，并标注「缓存」
          </p>
        </div>
        <div className="acts">
          <button
            className="btn"
            onClick={() => void refreshAll()}
            disabled={refreshingAll || !account}
            title="刷新积分余额与明细"
          >
            {refreshingAll ? "刷新中…" : "刷新"}
          </button>
        </div>
      </div>

      {accounts.length === 0 ? (
        <div className="empty">
          <div className="empty-title">还没有可查明细的账号</div>
          <p className="empty-text">
            先在「账号」页导入一个账号；导入后这里会显示它的官方积分明细。
          </p>
        </div>
      ) : (
        <>
          <div className="usage-picker">
            <div className="field">
              <label>账号</label>
              <select
                className="select usage-select"
                value={accountId ?? ""}
                onChange={(e) => selectAccount(e.target.value)}
              >
                {accounts.map((a) => (
                  <option key={a.id} value={a.id}>
                    {a.vendor_display} · {a.label}
                  </option>
                ))}
              </select>
            </div>
            <div className="field">
              <label>时间范围</label>
              <UsageRangeBar range={range} onChange={changeRange} />
            </div>
            {account && (
              <div className="usage-picker-account">
                <VendorIcon vendor={account.vendor} size={18} />
                <span>{account.vendor_display}</span>
              </div>
            )}
          </div>

          {error && <p className="hint warn">{error}</p>}
          {account && (
            <UsageLoginHint
              accountId={account.id}
              vendor={account.vendor}
              official={data?.official}
              identityMismatch={data?.identity_mismatch ?? false}
              dailyAggregate={data?.daily_aggregate ?? false}
              note={showLogin ? data?.note : null}
              onReload={reload}
            />
          )}
          {!showLogin && data?.note && (
            <p className="hint warn usage-note">{data.note}</p>
          )}

          <UsageSummary
            spent={data?.spent ?? 0}
            gained={data?.gained ?? 0}
            stale={data?.stale}
          />

          <section className="panel usage-page">
            {firstLoad ? (
              <p className="panel-empty">正在读取…</p>
            ) : items.length === 0 ? (
              <p className="panel-empty">
                {usageEmptyText(data?.official, account?.vendor ?? "")}
              </p>
            ) : (
              <>
                <div className={`usage-scroll${refreshing ? " refreshing" : ""}`}>
                  <UsageRows items={items} />
                </div>
                <UsageFooter
                  total={data?.total ?? 0}
                  page={page}
                  pageSize={pageSize}
                  onPage={setPage}
                  onPageSize={(n) => {
                    setPageSize(n);
                    setPage(1);
                  }}
                />
              </>
            )}
          </section>
        </>
      )}
    </div>
  );
}
