/**
 * 账号卡片上的「积分明细」弹窗。
 *
 * 与独立明细页共用时间范围、列表和分页；弹窗只做就近查看，完整操作可跳转。
 */
import { useEffect, useState } from "react";
import type { AccountView } from "./types";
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

export function UsageModal({
  account,
  onClose,
  onOpenPage,
  onRefresh,
  busy,
}: {
  account: AccountView;
  onClose: () => void;
  /** 跳到独立明细页（由 App 切页并关掉弹窗） */
  onOpenPage: () => void;
  /** 与总览「刷新」等价：同时刷新余额与明细 */
  onRefresh: () => void | Promise<void>;
  /** App 统一持有的忙碌态；任何一页发起刷新，弹窗也显示「刷新中」 */
  busy: string | null;
}) {
  const [range, setRange] = useState<UsageRange>(() => presetRange("7"));
  const [page, setPage] = useState(1);
  const [pageSize, setPageSize] = useState(10);
  const { data, items, loading, error, refreshing, reload } = useUsage(
    account.id,
    range,
    page,
    pageSize,
  );
  // 首次打开才显示整块占位；翻页时保留旧列表，避免闪白。
  const firstLoad = loading && data === null;
  // 刷新状态由 App 统一持有，切页/切换入口后仍然保持「刷新中」。
  const refreshingAll = busy === "refresh";

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const changeRange = (next: UsageRange) => {
    setRange(next);
    setPage(1);
  };

  // 同一判断既决定入口是否显示，也决定红字跟在按钮右侧还是单独一行。
  const showLogin = shouldShowUsageLogin(
    data?.official,
    account.vendor,
    data?.identity_mismatch ?? false,
    data?.daily_aggregate ?? false,
  );

  return (
    <div
      className="modal-mask"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div
        className="modal usage-modal"
        role="dialog"
        aria-modal="true"
        aria-label={`积分明细 ${account.label}`}
      >
        <div className="modal-head">
          <h3>积分明细 · {account.label}</h3>
          <button className="icon-btn" onClick={onClose} title="关闭" aria-label="关闭">
            ✕
          </button>
        </div>

        <div className="usage-toolbar">
          <UsageRangeBar range={range} onChange={changeRange} />
          <span className="usage-vendor">{account.vendor_display}</span>
        </div>

        {error && <p className="hint warn">{error}</p>}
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
        {!showLogin && data?.note && (
          <p className="hint warn usage-note">{data.note}</p>
        )}

        <UsageSummary
          spent={data?.spent ?? 0}
          gained={data?.gained ?? 0}
          stale={data?.stale}
        />

        <div className="usage-body">
          {firstLoad ? (
            <p className="panel-empty">正在读取…</p>
          ) : items.length === 0 ? (
            <p className="panel-empty">
              {usageEmptyText(data?.official, account.vendor)}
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
        </div>

        <div className="modal-actions" style={{ marginTop: 14 }}>
          <button
            className="btn"
            onClick={() => void onRefresh()}
            disabled={busy !== null}
            title="刷新积分余额与明细"
          >
            {refreshingAll ? "刷新中…" : "刷新"}
          </button>
          <button className="btn" onClick={onOpenPage}>
            查看完整明细 →
          </button>
        </div>
      </div>
    </div>
  );
}
