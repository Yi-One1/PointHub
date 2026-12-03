/**
 * 独立的「积分明细」页：切换账号、选择时间范围、按页查看。
 *
 * 与账号卡片弹窗共用 `useUsage`、时间范围、列表和分页，保证两处口径一致。
 */
import { useEffect, useMemo, useState } from "react";
import { PlatformSelect } from "./PlatformSelect";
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

const LAST_ACCOUNT_KEY = "ph.usage.last-account";

export function UsageScreen({
  view,
  initialAccountId,
  onRefresh,
  busy,
}: {
  view: StateView;
  /** 从账号卡片跳过来时带上账号；之后由本页自己维护 */
  initialAccountId: string | null;
  /** 与总览「刷新」等价：同时刷新余额与明细 */
  onRefresh: () => void | Promise<void>;
  /** App 统一持有的忙碌态；任何一页发起刷新，切页后这里也显示「刷新中」 */
  busy: string | null;
}) {
  // 与「账号」页同序：先按平台顺序分组，平台内保持账号原始顺序。
  const accounts = useMemo(() => {
    const rank = new Map(view.platforms.map((p, i) => [p.vendor, i]));
    return view.accounts
      .filter((a) => a.has_credential)
      .slice()
      .sort((a, b) => (rank.get(a.vendor) ?? 99) - (rank.get(b.vendor) ?? 99));
  }, [view.accounts, view.platforms]);

  // 按平台分组，为「先选平台再选账号」提供数据源。
  const groups = useMemo(() => {
    const map = new Map<string, typeof accounts>();
    for (const a of accounts) {
      const list = map.get(a.vendor);
      if (list) list.push(a);
      else map.set(a.vendor, [a]);
    }
    const order = view.platforms.map((p) => p.vendor);
    const keys = [...order.filter((v) => map.has(v)), ...[...map.keys()].filter((v) => !order.includes(v))];
    return keys.map((v) => ({
      vendor: v,
      display: view.platforms.find((p) => p.vendor === v)?.display ?? map.get(v)![0].vendor_display,
      accounts: map.get(v)!,
    }));
  }, [accounts, view.platforms]);

  // 切出页面再回来时保持上次查看的账号，而不是回到第一个。
  const [accountId, setAccountId] = useState<string | null>(() => {
    if (initialAccountId && accounts.some((a) => a.id === initialAccountId)) {
      return initialAccountId;
    }
    const saved = localStorage.getItem(LAST_ACCOUNT_KEY);
    if (saved && accounts.some((a) => a.id === saved)) return saved;
    return accounts[0]?.id ?? null;
  });

  // 平台选择：跟着当前账号走。若从 localStorage 恢复了账号，平台必须同源，
  // 否则账号下拉框会没有可选项、看起来像「换了账号却还是上一个账号的数据」。
  const [platformId, setPlatformId] = useState<string | null>(() => {
    const a = accounts.find((x) => x.id === accountId);
    if (a) return a.vendor;
    return accounts[0]?.vendor ?? groups[0]?.vendor ?? null;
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

  // 账号与平台必须始终一致：账号被别处改动、平台停在别的平台时立刻对齐，
  // 保证账号框里的选项就是当前明细的来源。
  useEffect(() => {
    if (!accountId) return;
    const a = accounts.find((x) => x.id === accountId);
    if (a && a.vendor !== platformId) setPlatformId(a.vendor);
  }, [accountId, accounts, platformId]);

  // 从总览页/账号页跳进来时，自动切到指定账号，并同步 platformId。
  useEffect(() => {
    if (!initialAccountId) return;
    const a = view.accounts.find((x) => x.id === initialAccountId);
    if (!a) return;
    // 同时同步两个 state，避免中间帧两个 select 不同步
    setPlatformId(a.vendor);
    setAccountId(a.id);
    localStorage.setItem(LAST_ACCOUNT_KEY, a.id);
    setPage(1);
  }, [initialAccountId, view.accounts]);

  // 选平台 → 立刻同步切到该平台的第一个账号（同一次 batch，没有中间帧）
  const selectPlatform = (vendor: string) => {
    setPlatformId(vendor);
    const first = accounts.find((a) => a.vendor === vendor);
    if (first) {
      setAccountId(first.id);
      localStorage.setItem(LAST_ACCOUNT_KEY, first.id);
    } else {
      setAccountId(null);
    }
    setPage(1);
  };

  // 选账号 → 确保 platformId 也同步（用户直接用键盘 tab 到账号 select 也能对齐）
  const selectAccount = (id: string) => {
    const a = accounts.find((x) => x.id === id);
    if (a && a.vendor !== platformId) setPlatformId(a.vendor);
    setAccountId(id);
    localStorage.setItem(LAST_ACCOUNT_KEY, id);
    setPage(1);
  };

  // 当前平台下的账号，用于第二个 select 的选项。
  const platformAccounts = useMemo(
    () => groups.find((g) => g.vendor === platformId)?.accounts ?? [],
    [groups, platformId],
  );

  const account = accounts.find((a) => a.id === accountId) ?? null;
  const { data, items, loading, error, refreshing, reload } = useUsage(
    accountId,
    range,
    page,
    pageSize,
  );
  // 只有「还没有任何数据」时才显示整块占位；翻页/换账号保留旧列表，避免闪白。
  const firstLoad = loading && data === null;
  // 刷新状态由 App 统一持有，不在这里各存一份：否则切页后按钮会假装空闲。
  const refreshingAll = busy === "refresh";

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
            onClick={() => void onRefresh()}
            disabled={busy !== null || !account}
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
              <label htmlFor="usage-platform">平台</label>
              <PlatformSelect
                id="usage-platform"
                labelText="平台"
                value={platformId ?? ""}
                choices={groups.map((g) => ({
                  value: g.vendor,
                  label: g.display,
                  vendor: g.vendor,
                }))}
                onChange={selectPlatform}
              />
            </div>
            <div className="field">
              <label>账号</label>
              <select
                className="select usage-select"
                value={accountId ?? ""}
                onChange={(e) => selectAccount(e.target.value)}
              >
                {platformAccounts.map((a) => (
                  <option key={a.id} value={a.id}>
                    {a.label}
                  </option>
                ))}
              </select>
            </div>
            <div className="field">
              <label>时间范围</label>
              <UsageRangeBar range={range} onChange={changeRange} />
            </div>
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
              webLoginAt={data?.web_login_at ?? null}
              hasWebCookie={data?.has_web_cookie ?? false}
              webLastOkAt={data?.web_last_ok_at ?? null}
              webAuthFailed={data?.web_auth_failed ?? false}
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
