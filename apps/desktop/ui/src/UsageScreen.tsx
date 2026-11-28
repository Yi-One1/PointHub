/**
 * 独立的「明细」页：切换账号、看最近 7/30 天、翻页加载。
 *
 * 与账号卡片弹窗共用 `useUsage` 和列表，保证两处口径一致。
 */
import { useEffect, useMemo, useState } from "react";
import type { StateView } from "./types";
import { UsageRows, UsageSummary, useUsage } from "./UsageList";
import type { UsageRangeDays as Range } from "./UsageList";
import { VendorIcon } from "./VendorIcon";

export function UsageScreen({
  view,
  initialAccountId,
}: {
  view: StateView;
  /** 从账号卡片跳过来时带上账号；之后由本页自己维护 */
  initialAccountId: string | null;
}) {
  const accounts = useMemo(
    () => view.accounts.filter((a) => a.has_credential),
    [view.accounts],
  );
  const [accountId, setAccountId] = useState<string | null>(
    initialAccountId ?? accounts[0]?.id ?? null,
  );
  const [days, setDays] = useState<Range>(30);

  // 账号被删或从别处跳进来时，保证选中项仍然存在。
  useEffect(() => {
    if (accountId && accounts.some((a) => a.id === accountId)) return;
    setAccountId(accounts[0]?.id ?? null);
  }, [accounts, accountId]);

  useEffect(() => {
    if (initialAccountId && accounts.some((a) => a.id === initialAccountId)) {
      setAccountId(initialAccountId);
    }
  }, [initialAccountId, accounts]);

  const account = accounts.find((a) => a.id === accountId) ?? null;
  const { data, items, loading, loadingMore, error, reload, loadMore } = useUsage(
    accountId,
    days,
  );

  return (
    <>
      <div className="head">
        <div>
          <h1>明细</h1>
          <p className="sub">
            官方积分明细优先；平台未接入时展示本机签到记录，来源逐条标注
          </p>
        </div>
        <div className="acts">
          <button
            className="btn"
            onClick={reload}
            disabled={loading || !account}
            title="重新读取当前账号的明细"
          >
            {loading ? "读取中…" : "刷新明细"}
          </button>
        </div>
      </div>

      {accounts.length === 0 ? (
        <div className="empty">
          <div className="empty-title">还没有可查明细的账号</div>
          <p className="empty-text">
            先在「账号」页导入一个账号；导入后这里会显示它的积分消耗与签到记录。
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
                onChange={(e) => setAccountId(e.target.value)}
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
              <div className="seg usage-seg">
                <button
                  className={`seg-item ${days === 30 ? "active" : ""}`}
                  onClick={() => setDays(30)}
                >
                  最近 30 天
                </button>
                <button
                  className={`seg-item ${days === 7 ? "active" : ""}`}
                  onClick={() => setDays(7)}
                >
                  最近 7 天
                </button>
              </div>
            </div>
            {account && (
              <div className="usage-picker-account">
                <VendorIcon vendor={account.vendor} size={18} />
                <span>{account.vendor_display}</span>
              </div>
            )}
          </div>

          {error && <p className="hint warn">{error}</p>}
          {data?.note && <p className="hint warn">{data.note}</p>}

          <section className="panel">
            <div className="phead">
              <span className="pname">{account ? account.label : "积分明细"}</span>
              <span className="psub">
                {data ? `共 ${data.total} 条` : "—"}
                {data && !data.official ? " · 本机记录" : data ? " · 官方明细" : ""}
              </span>
            </div>
            <UsageSummary items={items} />
            {loading ? (
              <p className="panel-empty">正在读取…</p>
            ) : items.length === 0 ? (
              <p className="panel-empty">
                {data?.official ? "这几天没有消耗记录" : "这几天还没有本机签到记录"}
              </p>
            ) : (
              <>
                <UsageRows items={items} />
                {data?.has_more && (
                  <div className="usage-more-wrap">
                    <button className="btn" onClick={loadMore} disabled={loadingMore}>
                      {loadingMore ? "加载中…" : "加载更多"}
                    </button>
                  </div>
                )}
              </>
            )}
          </section>
        </>
      )}
    </>
  );
}
