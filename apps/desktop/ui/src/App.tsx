import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { ReactNode } from "react";
import { api } from "./api";
import { BRAND_MARK, BRAND_MARK_DARK, VENDOR_NAME } from "./assets";
import { useTheme } from "./theme";
import { PointsIcon } from "./PointsIcon";
import { VendorIcon } from "./VendorIcon";
import { IconAccounts, IconGear, IconOverview, IconTrend } from "./icons";
import SettingsScreen from "./SettingsScreen";
import { TitleBar } from "./TitleBar";
import { TrendModal } from "./TrendModal";
import { TrendsScreen } from "./TrendsScreen";
import { TrendChart, TrendLegend, dayTrendPoints, useTrendVisible, type TrendPoint } from "./TrendChart";
import { UsageModal } from "./UsageModal";
import { UsageScreen } from "./UsageScreen";
import { credits } from "./format";
import { loginHost, loginName } from "./loginEntry";
import type { SettingsSectionId } from "./settings";
import { Modal } from "./ui";
import type {
  AccountView,
  DayPoint,
  LocalImportStatus,
  Settings,
  StateView,
  UpdateCheck,
  UpdateProgress,
} from "./types";

/** 排序拖拽进行中的状态。vendor 只在账号排序时有意义。 */
type ReorderDrag = {
  kind: "platform" | "account";
  vendor: string;
  fromId: string;
  overId: string | null;
};

/**
 * 平台 / 账号顺序拖拽：按住手柄拖动重排。
 * 不使用 HTML5 drag（在 WebView2 里不可靠），改用 Pointer Events：
 * 按下手柄即捕获指针，移动时用 elementFromPoint 找指针下的目标项，松手时提交。
 */
function useReorderDrag(onCommit: (d: ReorderDrag) => void) {
  const [drag, setDrag] = useState<ReorderDrag | null>(null);
  const dragRef = useRef<ReorderDrag | null>(null);
  const commitRef = useRef(onCommit);
  commitRef.current = onCommit;

  const update = (d: ReorderDrag | null) => {
    dragRef.current = d;
    setDrag(d);
  };

  const onPointerDown = (
    e: React.PointerEvent<HTMLElement>,
    info: { kind: "platform" | "account"; vendor?: string; fromId: string },
  ) => {
    if (e.button !== 0) return;
    e.preventDefault();
    e.stopPropagation();
    e.currentTarget.setPointerCapture(e.pointerId);
    update({ kind: info.kind, vendor: info.vendor ?? "", fromId: info.fromId, overId: null });
  };

  const onPointerMove = (e: React.PointerEvent<HTMLElement>) => {
    const d = dragRef.current;
    if (!d) return;
    const hit = document.elementFromPoint(e.clientX, e.clientY);
    let overId: string | null = null;
    if (hit) {
      if (d.kind === "platform") {
        overId = hit.closest("[data-drag-platform]")?.getAttribute("data-drag-platform") ?? null;
      } else {
        const row = hit.closest("[data-drag-account]");
        if (row && row.getAttribute("data-vendor") === d.vendor) {
          overId = row.getAttribute("data-account-id");
        }
      }
    }
    if (overId === d.fromId) overId = null;
    if (overId !== d.overId) update({ ...d, overId });
  };

  const finish = (e: React.PointerEvent<HTMLElement>) => {
    const d = dragRef.current;
    if (!d) return;
    if (e.currentTarget.hasPointerCapture(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId);
    }
    if (d.overId && d.overId !== d.fromId) commitRef.current(d);
    update(null);
  };

  return {
    drag,
    onPointerDown,
    onPointerMove,
    onPointerUp: finish,
    onPointerCancel: finish,
  };
}

/** 把 fromId 移到 overId 的位置，返回新数组；找不到时返回 null。 */
function moveItem<T>(list: T[], idOf: (x: T) => string, fromId: string, overId: string): T[] | null {
  const ids = list.map(idOf);
  const from = ids.indexOf(fromId);
  const to = ids.indexOf(overId);
  if (from < 0 || to < 0 || from === to) return null;
  const next = list.slice();
  const [moved] = next.splice(from, 1);
  next.splice(to, 0, moved);
  return next;
}

type Tab = "overview" | "accounts" | "trends" | "usage";

/** 上一屏的缓存键。只用于「首帧直接画出来」，拿到新数据后立即被覆盖。 */
const LAST_VIEW_KEY = "ph.last-view";
/** 缓存结构版本：StateView 改结构时必须 +1，否则升级后会拿旧结构去渲染。 */
const VIEW_CACHE_VERSION = 1;

/**
 * 读取上一屏状态，用于首帧。
 *
 * 为什么要有它：`bootstrap` 虽然是本地读（D47），仍然是一次 IPC 往返，React
 * 第一帧必然是 `view === null`，于是「正在读取账号数据…」会闪一下。用户看到的
 * 就是「打开软件先闪一个加载页」。
 *
 * 只做结构校验 + 缓存版本校验：升级后字段可能变，宁可回到 boot 也不要画出半截界面。
 * 缓存永远只是**过渡帧**，`bootstrap` 回来就被替换，不会当作最终数据源。
 */
function readCachedView(): StateView | null {
  try {
    const raw = localStorage.getItem(LAST_VIEW_KEY);
    if (!raw) return null;
    const cached = JSON.parse(raw) as { v?: number; view?: StateView };
    if (cached?.v !== VIEW_CACHE_VERSION) return null;
    const v = cached.view;
    const ok =
      !!v &&
      typeof v.version === "string" &&
      Array.isArray(v.accounts) &&
      Array.isArray(v.platforms) &&
      !!v.settings &&
      !!v.aggregate;
    return ok ? v : null;
  } catch {
    return null;
  }
}

/** 重建主窗口时后端把上次页面放在 URL 上，用来让首帧直接画出正确页面，避免先闪总览。 */
type LaunchView = { tab: Tab; settingsOpen: boolean };

function readLaunchView(): LaunchView | null {
  try {
    const params = new URLSearchParams(window.location.search);
    const page = params.get("page");
    if (!page) return null;
    const tab: Tab =
      page === "accounts" || page === "trends" || page === "usage" ? page : "overview";
    return { tab, settingsOpen: params.get("settings") === "1" };
  } catch {
    return null;
  }
}

interface ReimportAskPayload {
  requestId: string;
  vendor: string;
  display: string;
  label: string;
}

export default function App() {
  const [launchView] = useState(readLaunchView);
  const [view, setView] = useState<StateView | null>(() => readCachedView());
  const [tab, setTab] = useState<Tab>(launchView?.tab ?? "overview");
  // 关闭到托盘会销毁 WebView；重建后首帧直接取回上次页面，
  // 否则先画默认的「总览」再切页，会闪一下。
  const [viewRestored, setViewRestored] = useState(launchView !== null);
  // 同一账号重复导入时，后端会停下来等这个弹窗的答复。
  const [reimportAsk, setReimportAsk] = useState<ReimportAskPayload | null>(null);

  const answerReimport = async (useNew: boolean) => {
    const ask = reimportAsk;
    if (!ask) return;
    setReimportAsk(null);
    try {
      await api.confirmReimport(ask.requestId, useNew);
    } catch {
      // 后端已超时（默认保留原来的），不用再提示。
    }
  };
  // 进入统计页时的初始平台；null = 全部平台。三级作用域（平台 → 账号）由统计页
  // 自己维护，这里只负责「从哪进来就先看哪个平台」，并在它变化时同步回来。
  const [trendScope, setTrendScope] = useState<string | null>(null);
  // 明细页看哪个账号；null = 由明细页自己选第一个。
  const [usageAccount, setUsageAccount] = useState<string | null>(null);
  // 明细弹窗打开的账号 id；null = 关闭。
  const [usageModalId, setUsageModalId] = useState<string | null>(null);
  const [settingsOpen, setSettingsOpen] = useState(launchView?.settingsOpen ?? false);
  const [settingsSection, setSettingsSection] = useState<SettingsSectionId | null>(null);
  const [settingsSectionTick, setSettingsSectionTick] = useState(0);
  const [settingsAnchor, setSettingsAnchor] = useState<"data-location" | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  // 更新检查与下载安装状态放在 App 层：标题栏和设置页共用同一份。
  const [update, setUpdate] = useState<UpdateCheck | null>(null);
  const [updateChecking, setUpdateChecking] = useState(false);
  const updateChecked = useRef(false);
  const [updateApplying, setUpdateApplying] = useState(false);
  const [updateMsg, setUpdateMsg] = useState<string | null>(null);
  const [updateProgress, setUpdateProgress] = useState<UpdateProgress | null>(null);
  const [installerPath, setInstallerPath] = useState<string | null>(null);
  const [runningInstaller, setRunningInstaller] = useState(false);
  const [toasts, setToasts] = useState<{ id: number; text: string; kind: "ok" | "warn" }[]>([]);
  const toastSeq = useRef(0);

  const notify = useCallback((text: string, kind: "ok" | "warn" = "ok") => {
    const id = ++toastSeq.current;
    setToasts((t) => [...t, { id, text, kind }]);
    setTimeout(() => setToasts((t) => t.filter((x) => x.id !== id)), 4200);
  }, []);

  // 重建主窗口时后端把上次页面放在 URL 上，首帧已经用过了，清掉避免刷新时残留旧页面。
  useEffect(() => {
    if (!launchView) return;
    try {
      window.history.replaceState(null, "", window.location.pathname);
    } catch {
      // 某些受保护协议下 replaceState 会抛错；参数只用于首帧初始化，留着也不影响功能。
    }
  }, [launchView]);

  // 首次启动（URL 没带页面）才向后端取上次页面；重建窗口时已由 URL 同步初始化。
  useEffect(() => {
    if (launchView) return;
    let alive = true;
    api
      .resumeMainView()
      .then((v) => {
        if (!alive) return;
        if (v.page !== "overview") setTab(v.page);
        if (v.settings_open) setSettingsOpen(true);
        setViewRestored(true);
      })
      .catch(() => {
        if (alive) setViewRestored(true);
      });
    return () => {
      alive = false;
    };
  }, [launchView]);

  // 页面切换时持续告诉后端当前界面，托盘重新打开时据此恢复。
  useEffect(() => {
    if (!viewRestored) return;
    api.setMainView({ page: tab, settings_open: settingsOpen }).catch(() => undefined);
  }, [viewRestored, tab, settingsOpen]);

  // 首屏：拉一次状态。拿到就覆盖缓存帧。
  useEffect(() => {
    api
      .bootstrap()
      .then(setView)
      .catch((e) => notify(`初始化失败：${e}`, "warn"));
  }, [notify]);

  // 每次视图变化都刷新首帧缓存。写入失败无所谓——它只是加速下一帧。
  useEffect(() => {
    if (!view) return;
    try {
      localStorage.setItem(
        LAST_VIEW_KEY,
        JSON.stringify({ v: VIEW_CACHE_VERSION, view }),
      );
    } catch {
      /* 缓存只是加速首帧，写不进去不影响功能 */
    }
  }, [view]);

  /** 检查更新；silent=true 时失败不打扰（启动自动检查用）。 */
  const checkUpdate = useCallback(
    async (silent = false) => {
      setUpdateChecking(true);
      try {
        setUpdate(await api.updateCheck());
      } catch (e) {
        if (!silent) notify(`检查更新失败：${e}`, "warn");
      } finally {
        setUpdateChecking(false);
      }
    },
    [notify],
  );

  const updateEnabled = view?.settings.update.enabled ?? false;

  // 启动时按设置自动检查一次：只提示，不自动安装；保存其他设置不会重复请求。
  useEffect(() => {
    if (!view) return;
    if (!updateEnabled) {
      updateChecked.current = false;
      setUpdate(null);
      return;
    }
    if (updateChecked.current) return;
    updateChecked.current = true;
    void checkUpdate(true);
  }, [view?.version, updateEnabled, checkUpdate]);

  const openUpdateSettings = useCallback(() => {
    setSettingsSection("update");
    setSettingsAnchor(null);
    setSettingsOpen(true);
    // 设置页已打开且停在别的分区时，也强制切回「更新」。
    setSettingsSectionTick((n) => n + 1);
  }, []);

  // 更新下载/安装由 App 层执行：标题栏「更新」和设置页按钮走同一套流程。
  const applyUpdate = useCallback(async () => {
    if (updateApplying) return;
    const latest = update?.latest;
    if (!latest?.asset) return;
    const isSetupAsset = latest.asset.name.toLowerCase().endsWith("-setup.exe");
    setUpdateApplying(true);
    setUpdateMsg(null);
    setInstallerPath(null);
    setUpdateProgress(null);
    notify("开始下载更新…", "ok");
    try {
      const r = await api.updateApply();
      setUpdateMsg(r.detail);
      if (r.action === "latest") {
        notify("已经是最新版本", "ok");
        setUpdate(null);
      } else if (r.action === "installing") {
        notify("安装包已启动，应用即将重新打开", "ok");
      } else if (r.action === "downloaded") {
        if (isSetupAsset) {
          setInstallerPath(r.path);
          // 从标题栏发起时自动落到更新页，方便直接点「运行安装包」。
          openUpdateSettings();
        }
        notify(isSetupAsset ? "更新包已下载" : "便携包已下载", "ok");
      } else if (r.action === "permission") {
        notify("需要先允许安装未知应用", "warn");
      } else {
        notify("安装器已打开，请按提示完成安装", "ok");
      }
      // 静默安装会结束当前进程：先保持「更新中」；万一安装器没起来，超时后再放开。
      if (r.action === "installing") {
        window.setTimeout(() => setUpdateApplying(false), 15000);
      } else {
        setUpdateApplying(false);
        setUpdateProgress(null);
      }
    } catch (e) {
      const msg = String(e);
      setUpdateMsg(msg);
      notify(`更新失败：${msg}`, "warn");
      setUpdateApplying(false);
      setUpdateProgress(null);
    }
  }, [updateApplying, update, notify, openUpdateSettings]);

  const runInstaller = useCallback(async () => {
    if (!installerPath || runningInstaller) return;
    setRunningInstaller(true);
    try {
      const path = await api.updateRunInstaller(installerPath);
      setUpdateMsg(`安装包已启动：${path}`);
      notify("安装包已启动，按提示完成安装", "ok");
    } catch (e) {
      notify(String(e), "warn");
    } finally {
      setRunningInstaller(false);
    }
  }, [installerPath, runningInstaller, notify]);

  // 后端下载时逐块发进度；浏览器预览没有 Tauri 事件，忽略即可。
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let alive = true;
    (async () => {
      try {
        const { listen } = await import("@tauri-apps/api/event");
        const un = await listen<UpdateProgress>("ph://update-progress", (e) => {
          if (alive) setUpdateProgress(e.payload);
        });
        if (alive) unlisten = un;
        else un();
      } catch {
        /* 纯浏览器预览时没有 tauri 事件 */
      }
    })();
    return () => {
      alive = false;
      unlisten?.();
    };
  }, []);

  // 后台调度或悬浮球改了东西时，后端会推一条事件；收到就重拉，不做轮询。
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let unlistenLogin: (() => void) | undefined;
    let unlistenReimport: (() => void) | undefined;
    let alive = true;
    (async () => {
      try {
        const { listen } = await import("@tauri-apps/api/event");
        const un = await listen("ph://changed", () => {
          api.currentState().then(setView).catch(() => undefined);
        });
        if (alive) unlisten = un;
        else un();

        // 浏览器登录导入的结果：后端已经建好账号，这里只负责把它说出来。
        const unLogin = await listen<string>("ph://login", (e) => {
          const msg = e.payload ?? "浏览器登录完成";
          const bad = msg.includes("失效") || msg.includes("失败") || msg.includes("超时");
          notify(msg, bad ? "warn" : "ok");
          api.bootstrap().then(setView).catch(() => undefined);
        });
        if (alive) unlistenLogin = unLogin;
        else unLogin();

        // 同一账号再次导入：后端在覆盖前停下来，等这里问用户。
        const unReimport = await listen<ReimportAskPayload>(
          "ph://reimport-confirm",
          (e) => setReimportAsk(e.payload),
        );
        if (alive) unlistenReimport = unReimport;
        else unReimport();
      } catch {
        /* 纯浏览器预览时没有 tauri 事件，忽略即可 */
      }
    })();
    return () => {
      alive = false;
      unlisten?.();
      unlistenLogin?.();
      unlistenReimport?.();
    };
  }, [notify]);

  // 主题：settings.theme 决定；system 时跟随系统并监听变化
  useTheme(view?.settings.theme);

  // 远程模式下定期从电脑拉一次数据，让积分「实时」可见。
  // 只在页面可见时拉，后台不空转。
  useEffect(() => {
    if (view?.mode !== "remote") return;
    const timer = setInterval(() => {
      if (document.hidden) return;
      api.bootstrap().then(setView).catch(() => undefined);
    }, 30_000);
    return () => clearInterval(timer);
  }, [view?.mode]);

  const run = async (key: string, fn: () => Promise<void>) => {
    setBusy(key);
    try {
      await fn();
    } catch (e) {
      notify(String(e), "warn");
    } finally {
      setBusy(null);
    }
  };

  /// 跳到统计页并指定平台（null = 全部平台）。总览卡片与平台弹窗共用这一条路径。
  const openTrends = useCallback((vendor: string | null) => {
    setTrendScope(vendor);
    setTab("trends");
  }, []);

  /// 跳到明细页并指定账号（null = 由明细页自己选）。
  const openUsage = useCallback((accountId: string | null) => {
    setUsageAccount(accountId);
    setUsageModalId(null);
    setTab("usage");
  }, []);

  // 统计页 / 明细页在远程模式下没有入口也取不到数；账号为空时明细页也没内容。
  // 恢复上次页面时可能出现这些组合，统一送回总览，避免主区空白。
  useEffect(() => {
    if (!view) return;
    if (view.mode === "remote" && (tab === "trends" || tab === "usage")) setTab("overview");
    else if (tab === "usage" && view.accounts.length === 0) setTab("overview");
  }, [view, tab]);

  const refresh = () =>
    run("refresh", async () => {
      const v = await api.refreshAll();
      setView(v);
      notify(`已刷新 ${v.accounts.length} 个账号`);
    });

  const checkinAll = () =>
    run("checkin-all", async () => {
      const outcomes = await api.checkin();
      setView(await api.bootstrap());
      const claimed = outcomes.filter((o) => o.status === "claimed").length;
      const failed = outcomes.filter((o) => o.status === "failed" || o.status === "authfailed").length;
      notify(
        failed > 0 ? `领取 ${claimed} 个，${failed} 个需要处理` : `领取完成，新到 ${claimed} 个账号的积分`,
        failed > 0 ? "warn" : "ok"
      );
    });

  const checkinOne = (a: AccountView) =>
    run(`checkin-${a.id}`, async () => {
      const [o] = await api.checkin([a.id]);
      setView(await api.bootstrap());
      if (o) notify(`${a.label}：${o.status_text} · ${o.message}`, o.status === "failed" ? "warn" : "ok");
    });

  /** 豆包工作的签到只能在客户端完成：这里只把客户端打开，不代签。 */
  const openClientCheckin = (a: AccountView) =>
    run(`client-${a.id}`, async () => {
      const r = await api.openClientCheckin(a.vendor);
      notify(`${a.label}：${r.detail}`, r.opened ? "ok" : "warn");
    });

  const travel = (a: AccountView) =>
    run(`travel-${a.id}`, async () => {
      const msg = await api.travel(a.id, "auto");
      notify(`${a.label}：${msg}`);
      setView(await api.refreshAll());
    });

  const toggle = (a: AccountView, enabled: boolean) =>
    run(`toggle-${a.id}`, async () => {
      await api.setAccountEnabled(a.id, enabled);
      setView(await api.bootstrap());
    });

  const settingsSeq = useRef(0);

  const saveSettings = async (next: Settings, silent = false): Promise<boolean> => {
    const seq = ++settingsSeq.current;
    setBusy("settings");
    try {
      const v = await api.saveSettings(next);
      if (seq === settingsSeq.current) setView(v);
      if (!silent) notify("设置已保存");
      return true;
    } catch (e) {
      notify(String(e), "warn");
      return false;
    } finally {
      if (seq === settingsSeq.current) setBusy(null);
    }
  };

  if (!view) {
    return (
      <div className="shell">
        <TitleBar title="积分枢纽 PointHub" />
        <div className="boot">
          <img className="boot-mark mark-light" src={BRAND_MARK} alt="" />
          <img className="boot-mark mark-dark" src={BRAND_MARK_DARK} alt="" />
          <div>正在读取账号数据…</div>
        </div>
      </div>
    );
  }

  // 明细弹窗只认当前仍存在的账号：账号被删后残留的 id 不会再打开一个空弹窗。
  const usageAccountView = usageModalId
    ? view.accounts.find((a) => a.id === usageModalId) ?? null
    : null;

  return (
    <div className="shell">
      <TitleBar
        title="积分枢纽 PointHub"
        version={view.version}
        updateVersion={update?.latest?.version ?? null}
        updateCanApply={Boolean(update?.latest?.asset)}
        updateBusy={updateApplying}
        updatePercent={updateProgress?.percent ?? null}
        onOpenUpdate={openUpdateSettings}
        onApplyUpdate={() => void applyUpdate()}
      />
      <div className="app">
        <aside className="rail">
        <div className="brand">
          <img className="mark mark-light" src={BRAND_MARK} alt="" aria-hidden />
          <img className="mark mark-dark" src={BRAND_MARK_DARK} alt="" aria-hidden />
          <div>
            <div className="bname-row">
              <div className="bname">积分枢纽</div>
              <span className="bver">v{view.version}</span>
            </div>
            <div className="bsub">POINTHUB</div>
          </div>
        </div>

        <nav>
          <NavItem
            active={tab === "overview"}
            onClick={() => setTab("overview")}
            label="总览"
            icon={<IconOverview />}
          />
          <NavItem
            active={tab === "accounts"}
            onClick={() => setTab("accounts")}
            label="账号"
            badge={view.accounts.length}
            icon={<IconAccounts />}
          />
          {/* 远程模式下统计命令在电脑端，本机会直接拒绝，入口干脆不出现 */}
          {view.mode !== "remote" && (
            <NavItem
              active={tab === "trends"}
              onClick={() => setTab("trends")}
              label="统计"
              icon={<IconTrend />}
            />
          )}
          {/* 明细同样由电脑端读凭据，远程模式没有入口 */}
          {view.mode !== "remote" && view.accounts.length > 0 && (
            <NavItem
              active={tab === "usage"}
              onClick={() => {
                setUsageAccount(null);
                setTab("usage");
              }}
              label="积分明细"
              icon={<IconList />}
            />
          )}
          <button
            className="nav rail-settings"
            onClick={() => {
              setSettingsSection(null);
              setSettingsAnchor(null);
              setSettingsOpen(true);
            }}
            aria-label="设置"
            title="设置"
          >
            <span className="nav-ico">
              <IconGear />
            </span>
            <span>设置</span>
          </button>
        </nav>
      </aside>

      <main>
        {tab === "overview" && (
          <Overview
            view={view}
            busy={busy}
            onRefresh={refresh}
            onCheckinAll={checkinAll}
            onCheckinOne={checkinOne}
            onOpenClient={openClientCheckin}
            onTravel={travel}
            onToggle={toggle}
            onAdd={() => setTab("accounts")}
            onOpenTrends={openTrends}
            onOpenUsage={(id) => setUsageModalId(id)}
            onOpenCheckinSettings={() => {
              setSettingsSection("checkin");
              setSettingsAnchor(null);
              setSettingsOpen(true);
            }}
            onChanged={setView}
            notify={notify}
          />
        )}

        {tab === "accounts" && (
          <AccountsPage
            view={view}
            busy={busy}
            onChanged={setView}
            notify={notify}
            onOpenUsage={(id) => setUsageModalId(id)}
            onOpenSettings={(section) => {
              setSettingsSection(section ?? null);
              setSettingsAnchor(section === "data" ? "data-location" : null);
              setSettingsOpen(true);
            }}
          />
        )}

        {tab === "trends" && view.mode !== "remote" && (
          <TrendsScreen
            view={view}
            scope={trendScope}
            onScope={setTrendScope}
            onRefresh={refresh}
            busy={busy}
          />
        )}

        {tab === "usage" && view.mode !== "remote" && (
          <UsageScreen
            view={view}
            initialAccountId={usageAccount}
            onRefresh={refresh}
            busy={busy}
          />
        )}
      </main>

      {usageAccountView && (
        <UsageModal
          account={usageAccountView}
          onClose={() => setUsageModalId(null)}
          onOpenPage={() => openUsage(usageAccountView.id)}
          onRefresh={refresh}
          busy={busy}
        />
      )}

      {settingsOpen && (
        <SettingsScreen
          view={view}
          onSave={saveSettings}
          notify={notify}
          onClose={() => {
            setSettingsOpen(false);
            setSettingsAnchor(null);
          }}
          initialSection={settingsSection ?? undefined}
          sectionRequestTick={settingsSectionTick}
          initialAnchor={settingsAnchor ?? undefined}
          update={update}
          checkingUpdate={updateChecking}
          onCheckUpdate={() => void checkUpdate()}
          updateApplying={updateApplying}
          updateMsg={updateMsg}
          updateProgress={updateProgress}
          installerPath={installerPath}
          runningInstaller={runningInstaller}
          onApplyUpdate={() => void applyUpdate()}
          onRunInstaller={() => void runInstaller()}
        />
      )}

      {reimportAsk && (
        <Modal
          title="这个账号已经导入过"
          onClose={() => void answerReimport(false)}
        >
          <p className="modal-text">
            「{reimportAsk.label}」已经在本机。这次登录拿到了新的登录信息，要更新它吗？
          </p>
          <p className="hint">
            选择「保留原来的」不会改动现有账号，这次登录信息不会保存。
          </p>
          <div className="modal-actions">
            <button className="btn" onClick={() => void answerReimport(false)}>
              保留原来的
            </button>
            <button className="btn primary" onClick={() => void answerReimport(true)}>
              更新登录信息
            </button>
          </div>
        </Modal>
      )}

      <div className="toast-stack">
        {toasts.map((t) => (
          <div key={t.id} className={`toast toast-${t.kind}`}>
            {t.text}
          </div>
        ))}
      </div>
      </div>
    </div>
  );
}

// ------------------------------------------------------------------ 总览

function Overview({
  view,
  busy,
  onRefresh,
  onCheckinAll,
  onCheckinOne,
  onOpenClient,
  onTravel,
  onToggle,
  onAdd,
  onOpenTrends,
  onOpenUsage,
  onOpenCheckinSettings,
  onChanged,
  notify,
}: {
  view: StateView;
  busy: string | null;
  onRefresh: () => void;
  onCheckinAll: () => void;
  onCheckinOne: (a: AccountView) => void;
  /** 豆包工作：打开官方客户端完成签到（本程序不代签） */
  onOpenClient: (a: AccountView) => void;
  onTravel: (a: AccountView) => void;
  onToggle: (a: AccountView, enabled: boolean) => void;
  onAdd: () => void;
  /** 跳到统计页；参数是该图要看的平台（null = 全部平台） */
  onOpenTrends: (vendor: string | null) => void;
  /** 打开某账号的积分明细弹窗 */
  onOpenUsage: (accountId: string) => void;
  /** 打开设置并落在「签到与通知」分区（各平台签到时间在同一处） */
  onOpenCheckinSettings: () => void;
  /** 排序保存后更新整个 StateView */
  onChanged: (v: StateView) => void;
  /** 操作反馈提示 */
  notify: (t: string, k?: "ok" | "warn") => void;
}) {
  const enabled = view.accounts.filter((a) => a.enabled);
  const done = enabled.filter((a) => a.checked_in_today === true).length;
  const pending = Math.max(enabled.length - done, 0);
  // G4：三项 KPI 走后端「积分明细聚合」（官方明细优先，缺数据的账号回退本机签到）。
  // 后端没给出时退回走势最后一天，兼容旧版数据源或空缓存。
  const todayPoint = view.trend.length > 0 ? view.trend[view.trend.length - 1] : null;
  const todayUp = view.aggregate.today_gained ?? todayPoint?.up ?? null;
  const todayDown = view.aggregate.today_spent ?? todayPoint?.down ?? null;
  // 小字说明当前数字的来源：官方明细 / 本机签到兜底 / 完全没有数据。
  const flowLabel =
    view.aggregate.flow_source === "usage"
      ? "官方明细聚合"
      : view.aggregate.flow_source === "checkin"
        ? "本机签到流水"
        : "暂无数据";
  // 小于半分的变化当成 0：浮点残差不该让卡片显示「-0」。
  const upPositive = todayUp !== null && todayUp >= 0.005;
  const downPositive = todayDown !== null && todayDown >= 0.005;

  // 按平台分组，顺序跟随能力表——平台顺序是产品决定，不该被账号加入顺序带跑。
  const groups = useMemo(() => {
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
        verified: cap?.verified ?? false,
        accounts: list,
        subtotal: list.reduce((n, a) => n + (a.balance ?? 0), 0),
        unknown: list.filter((a) => a.balance === null).length,
      };
    });
  }, [view.accounts, view.platforms]);

  const lastSample = view.aggregate.last_sampled_at ? clock(view.aggregate.last_sampled_at) : null;
  // null 表示没开弹窗；vendor 为 null 时看全部平台。弹窗只放曲线，
  // 月度统计/年度统计在左侧「统计」页（`onOpenTrends`）。
  const [modalScope, setModalScope] = useState<{ vendor: string | null; display: string } | null>(null);

  // 总览页拖拽排序：按住手柄拖动，松手后提交顺序。
  const ovDrag = useReorderDrag(async (d) => {
    if (d.kind === "platform") {
      const next = moveItem(view.platforms.map((p) => p.vendor), (v) => v, d.fromId, d.overId!);
      if (!next) return;
      try {
        onChanged(await api.setPlatformOrder(next));
        notify("已更新平台顺序");
      } catch (err) {
        notify(String(err), "warn");
      }
    } else {
      const group = groups.find((g) => g.vendor === d.vendor);
      if (!group) return;
      const next = moveItem(group.accounts.map((a) => a.id), (id) => id, d.fromId, d.overId!);
      if (!next) return;
      try {
        onChanged(await api.setAccountOrder(d.vendor, next));
        notify("已更新账号顺序");
      } catch (err) {
        notify(String(err), "warn");
      }
    }
  });

  return (
    <>
      <div className="head">
        <div>
          <h1>总览</h1>
          <p className="sub">
            {view.mode === "remote" && (
              <span className="tag tag-muted">远程 · {view.remote?.server_name ?? "电脑"}</span>
            )}
            {view.mode === "remote" && view.remote?.error
              ? ` 连接异常：${view.remote.error}`
              : enabled.length === 0
                ? "还没有账号，去「账号」页导入一个"
                : `已签到 ${done} / ${enabled.length}${lastSample ? ` · 最近采样 ${lastSample}` : ""}`}
          </p>
        </div>
        <div className="acts">
          <button className="btn" onClick={onRefresh} disabled={busy !== null}>
            {busy === "refresh" ? "刷新中…" : "刷新"}
          </button>
          <button className="btn primary" onClick={onCheckinAll} disabled={busy !== null || enabled.length === 0}>
            {busy === "checkin-all" ? "签到中…" : "一键全部签到"}
          </button>
        </div>
      </div>

      <div className="kpis">
        <div className="kpi">
          <div className="klabel">积分总额</div>
          <div className="kval">
            {credits(view.aggregate.total_balance)}
            <PointsIcon tone="bronze" size={18} />
          </div>
          <div className="kfoot">
            {enabled.length === 0
              ? "还没有账号"
              : `已签 ${done}/${enabled.length}${lastSample ? ` · 最近采样 ${lastSample}` : ""}`}
          </div>
        </div>
        <div className="kpi">
          <div className="klabel">今日新增</div>
          <div className={`kval ${upPositive ? "up" : ""}`}>
            {todayUp === null ? (
              "—"
            ) : (
              <>
                <span className="ksign">{upPositive ? "+" : ""}</span>
                {credits(upPositive ? (todayUp ?? 0) : 0)}
                <PointsIcon tone={upPositive ? "jade" : "ink"} size={18} />
              </>
            )}
          </div>
          <div className="kfoot">{flowLabel}</div>
        </div>
        <div className="kpi">
          <div className="klabel">今日消耗</div>
          <div className={`kval ${downPositive ? "down" : ""}`}>
            {todayDown === null ? (
              "—"
            ) : (
              <>
                <span className="ksign">{downPositive ? "-" : ""}</span>
                {credits(downPositive ? (todayDown ?? 0) : 0)}
                <PointsIcon tone={downPositive ? "ruby" : "ink"} size={18} />
              </>
            )}
          </div>
          <div className="kfoot">{flowLabel}</div>
        </div>
        <div className="kpi">
          <div className="klabel">本月领取总积分</div>
          <div className="kval">
            {view.aggregate.claimed_this_month === null ? (
              "—"
            ) : (
              <>
                {credits(view.aggregate.claimed_this_month)}
                <PointsIcon tone="jade" size={18} />
              </>
            )}
          </div>
          <div className="kfoot">{flowLabel}</div>
        </div>
        <div className="kpi">
          <div className="klabel">已签到</div>
          <div className="kval">
            {done}
            <small>/ {enabled.length}</small>
          </div>
          <div className="kfoot">{pending > 0 ? `${pending} 个待签` : "全部完成"}</div>
        </div>
      </div>

      {(view.checkin_alerts?.length ?? 0) > 0 && (
        <div className="alert-bar" role="alert">
          <div className="alert-main">
            <b>今日签到异常（{view.checkin_alerts.length}）</b>
            <span className="alert-text">
              {view.checkin_alerts
                .map((a) => `${a.label}：${a.message}`)
                .join("；")}
            </span>
          </div>
          <button className="btn" onClick={onCheckinAll} disabled={busy !== null}>
            立即重试
          </button>
        </div>
      )}

      {view.accounts.length === 0 ? (
        <div className="empty">
          <div className="empty-title">还没有纳管任何账号</div>
          <p className="empty-text">
            {view.mode === "remote"
              ? "电脑上还没有账号。先在电脑端导入，手机这边会自动同步过来。"
              : "导出一个长效令牌就能开始。令牌会以当前 Windows 用户身份加密保存，不会离开这台电脑。"}
          </p>
          {view.mode !== "remote" && (
            <button className="btn primary" onClick={onAdd}>
              去添加账号
            </button>
          )}
        </div>
      ) : (
        <div className="panels">
          {groups.map((g) => {
            const platformDragging =
              ovDrag.drag?.kind === "platform" && ovDrag.drag.fromId === g.vendor;
            const platformDragOver =
              ovDrag.drag?.kind === "platform" && ovDrag.drag.overId === g.vendor;
            return (
            <section
              className={`panel ${platformDragging ? "dragging" : ""} ${platformDragOver ? "drag-over" : ""}`}
              key={g.vendor}
              data-drag-platform={view.mode !== "remote" ? g.vendor : undefined}
            >
              <div className="phead">
                {view.mode !== "remote" && (
                  <button
                    className="drag-handle"
                    title="按住拖动以调整平台顺序"
                    aria-label={`按住拖动以调整 ${g.display} 的平台顺序`}
                    onPointerDown={(e) => ovDrag.onPointerDown(e, { kind: "platform", fromId: g.vendor })}
                    onPointerMove={ovDrag.onPointerMove}
                    onPointerUp={ovDrag.onPointerUp}
                    onPointerCancel={ovDrag.onPointerCancel}
                  >
                    ⋮⋮
                  </button>
                )}
                <VendorIcon vendor={g.vendor} size={20} />
                <span className="pname">{g.display}</span>
                {!g.verified && <span className="tag tag-muted">端点待实测</span>}
                <span className="psub">
                  {g.accounts.length} 账号 · 小计 {credits(g.subtotal)}
                  <PointsIcon tone="ink" size={8} />
                  {g.unknown > 0 ? ` · ${g.unknown} 个未知` : ""}
                </span>
                {view.mode !== "remote" && (
                  <button
                    className="phead-btn"
                    onClick={() => setModalScope({ vendor: g.vendor, display: g.display })}
                    title={`查看 ${g.display} 的积分曲线`}
                  >
                    曲线
                  </button>
                )}
                {view.mode !== "remote" && (
                  <button
                    className="phead-btn"
                    onClick={onOpenCheckinSettings}
                    title={`设置 ${g.display} 的自动签到时间`}
                  >
                    签到时间
                  </button>
                )}
              </div>

              {g.accounts.map((a) => {
                const st = statusOf(a);
                const working =
                  busy === `checkin-${a.id}` ||
                  busy === `travel-${a.id}` ||
                  busy === `client-${a.id}`;
                // 豆包工作：签到只能在官方客户端完成，按钮改成「打开客户端」。
                // 打开客户端不需要本机凭据，所以不能沿用 has_credential 的禁用条件。
                const clientOnly = a.vendor === "doubao-work" && !a.can_checkin;
                const acctDragging =
                  ovDrag.drag?.kind === "account" && ovDrag.drag.fromId === a.id;
                const acctDragOver =
                  ovDrag.drag?.kind === "account" && ovDrag.drag.overId === a.id;
                return (
                  <div
                    className={`arow ${view.mode === "remote" ? "no-handle" : ""} ${acctDragging ? "dragging" : ""} ${acctDragOver ? "drag-over" : ""}`}
                    key={a.id}
                    data-drag-account={view.mode !== "remote" ? a.id : undefined}
                    data-vendor={g.vendor}
                    data-account-id={a.id}
                  >
                    {view.mode !== "remote" && (
                      <button
                        className="drag-handle"
                        title="按住拖动以调整账号顺序"
                        aria-label={`按住拖动以调整 ${a.label} 的账号顺序`}
                        onPointerDown={(e) =>
                          ovDrag.onPointerDown(e, { kind: "account", vendor: g.vendor, fromId: a.id })
                        }
                        onPointerMove={ovDrag.onPointerMove}
                        onPointerUp={ovDrag.onPointerUp}
                        onPointerCancel={ovDrag.onPointerCancel}
                      >
                        ⋮⋮
                      </button>
                    )}
                    <button
                      className="acell acell-btn"
                      onClick={() => onOpenUsage(a.id)}
                      disabled={view.mode === "remote" || !a.has_credential}
                      title={
                        view.mode === "remote"
                          ? "远程模式请在电脑上查看明细"
                          : a.has_credential
                            ? "查看积分明细"
                            : "该账号缺少凭据，无法读取明细"
                      }
                    >
                      <div className="rname">
                        {a.label}
                        {!a.enabled && <span className="tag tag-muted">已停用</span>}
                        {!a.has_credential && <span className="tag tag-warn">缺凭据</span>}
                      </div>
                      <div className="rhint">
                        {a.schedule_text}
                        {a.streak_days !== null && a.streak_days > 0 ? ` · 连签 ${a.streak_days} 天` : ""}
                      </div>
                    </button>

                    <div className="rnum">
                      {a.balance === null ? (
                        <span className="rnum-none">—</span>
                      ) : (
                        <>
                          {credits(a.balance)}
                          <PointsIcon tone="jade" size={13} />
                        </>
                      )}
                    </div>

                    <span className={`pill pill-${st.kind}`} title={a.last_error ?? st.hint}>
                      <i />
                      {st.text}
                    </span>

                    <div className="tf">
                      {a.can_travel && (
                        <button
                          className="go"
                          onClick={() => onTravel(a)}
                          disabled={working || !a.has_credential || busy !== null}
                        >
                          派猫猫
                        </button>
                      )}
                      <button
                        className={`go ${a.can_checkin ? "solid" : ""}`}
                        onClick={() => (clientOnly ? onOpenClient(a) : onCheckinOne(a))}
                        disabled={
                          working ||
                          busy !== null ||
                          (!clientOnly && (!a.has_credential || !a.can_checkin))
                        }
                        title={
                          a.can_checkin
                            ? a.schedule_text
                            : clientOnly
                              ? "打开豆包工作客户端，在客户端里点「立即签到」（本程序不代签）"
                              : "该平台的签到需要在官方客户端完成，本程序不代签"
                        }
                      >
                        {working ? "处理中" : a.can_checkin ? "签到" : "客户端签到"}
                      </button>
                      <button
                        className={`switch mini ${a.enabled ? "on" : ""}`}
                        role="switch"
                        aria-checked={a.enabled}
                        aria-label={`启用 ${a.label}`}
                        onClick={() => onToggle(a, !a.enabled)}
                        style={view.mode === "remote" ? { display: "none" } : undefined}
                      >
                        <span />
                      </button>
                    </div>
                  </div>
                );
              })}
            </section>
            );
          })}
        </div>
      )}

      <div className="bottom">
        <TrendCard
          trend={view.trend}
          onOpenMonths={view.mode === "remote" ? undefined : () => onOpenTrends(null)}
        />
        <ActivityCard events={view.events} />
      </div>

      {modalScope && (
        <TrendModal
          vendor={modalScope.vendor}
          display={modalScope.display}
          onClose={() => setModalScope(null)}
          onOpenTrends={() => {
            const vendor = modalScope.vendor;
            setModalScope(null);
            onOpenTrends(vendor);
          }}
        />
      )}
    </>
  );
}

function TrendCard({ trend, onOpenMonths }: { trend: DayPoint[]; onOpenMonths?: () => void }) {
  // 这一张图自己一份图例 state，与统计页的两张图互不影响。
  const [visible, toggle] = useTrendVisible();
  // 总额、新增、消耗都会画；哪一项没数据就单独断线（口径见 dayTrendPoints）。
  const points: TrendPoint[] = dayTrendPoints(trend);
  const hasAny = trend.some((d) => d.known > 0 || d.up !== null || d.down !== null);

  return (
    <div className="bcard">
      <div className="btitle">
        <span>曲线</span>
        {onOpenMonths && (
          <button className="btitle-btn" onClick={onOpenMonths} title="去统计页看月度统计与年度统计">
            更多 ›
          </button>
        )}
      </div>
      {!hasAny ? (
        <div className="ev-empty">还没有采样数据，点右上「刷新」跑一次就有</div>
      ) : (
        <>
          <TrendLegend visible={visible} onToggle={toggle} />
          <TrendChart points={points} visible={visible} height={140} />
        </>
      )}
    </div>
  );
}

function ActivityCard({ events }: { events: StateView["events"] }) {
  const list = events.slice(0, 4);
  const [open, setOpen] = useState(false);
  return (
    <div className="bcard">
      <div className="btitle">
        最近活动
        {events.length > list.length && (
          <button className="btitle-btn" onClick={() => setOpen(true)}>
            更多
          </button>
        )}
      </div>
      {list.length === 0 ? (
        <div className="ev-empty">还没有签到记录，跑一次就有</div>
      ) : (
        list.map((e, i) => <EventRow key={`${e.at}-${e.account_id}-${i}`} e={e} />)
      )}
      {open && (
        <Modal title="最近活动" className="modal-ev" onClose={() => setOpen(false)}>
          <div className="ev-list">
            {events.map((e, i) => (
              <EventRow key={`${e.at}-${e.account_id}-${i}`} e={e} />
            ))}
          </div>
        </Modal>
      )}
    </div>
  );
}

/// 一条活动流水：卡片只取前 4 条，弹窗里复用同一行，避免两处口径不一致。
function EventRow({ e }: { e: StateView["events"][number] }) {
  return (
    <div className="ev">
      <b>{e.label}</b>
      <span className="ev-vendor">{VENDOR_NAME[e.vendor] ?? e.vendor}</span>
      <span className="ev-text">{e.text}</span>
      {e.delta !== null && e.delta > 0 && (
        <span className="ev-delta">
          +{e.delta}
          <PointsIcon tone="jade" size={8} />
        </span>
      )}
      <time>{clock(e.at)}</time>
    </div>
  );
}

/// 账号副标题的悬停提示：指纹只在提示里出现，不摆在行内。
///
/// 两页共用一份文案——令牌指纹本身不是身份标识（续期后会变），
/// 所以必须说明它「只用于区分凭据」，否则又会被当成账号 id。
/// 调度时间从行内移到提示里：行内位置留给「现在怎么样」，
/// 「什么时候自动跑」属于配置，需要时看提示即可（2026-12-02 用户确认）。
function accountMetaTitle(a: AccountView): string {
  const st = statusOf(a);
  return [
    `${st.text}：${st.hint}`,
    `令牌指纹 ${a.hint}｜仅用于区分同一平台的多份凭据，重新导入后会变`,
    `签到时间：${a.schedule_text}`,
    a.last_error ? `最近一次失败：${a.last_error}` : "",
  ]
    .filter(Boolean)
    .join("\n");
}

/// 导入来源的界面用词；老数据没有来源时返回空串（界面只显示签到时间）。
function importSourceText(source: AccountView["source"]): string {
  switch (source) {
    case "local":
      return "本机导入";
    case "browser":
      return "网页登录";
    default:
      return "";
  }
}

/// 采样时间是否落在今天（本地时区）。昨天以前的快照不能证明今天签过。
function sampledToday(ts: number | null): boolean {
  if (ts == null) return false;
  return new Date(ts * 1000).toDateString() === new Date().toDateString();
}

function statusOf(a: AccountView): { kind: string; text: string; hint: string } {
  if (!a.enabled) return { kind: "idle", text: "已停用", hint: "该账号已停用，不会自动签到" };
  if (!a.has_credential) return { kind: "idle", text: "缺凭据", hint: "还没有导入令牌" };
  // 今天的官方快照已确认签过，就盖过历史失败：旧令牌失效之类的报错是
  // 上一次请求留下的，不能拿来否定今天已经领到的事实。
  if (a.checked_in_today === true && sampledToday(a.captured_at)) {
    return { kind: "ok", text: "已签到", hint: "今天已领到" };
  }
  if (a.last_error) return { kind: "err", text: "签到失败", hint: a.last_error };
  // 平台明确没有给这个账号任何签到活动（例如 Qoder 客户端里没有签到入口）：
  // 既不是「待签到」，也不是失败；后端已暂停它的自动签到。
  if (a.checkin_available === false) {
    return {
      kind: "idle",
      text: "无签到活动",
      hint: a.snapshot_note?.trim() || "平台没有给该账号签到任务，已暂停自动签到",
    };
  }
  // 本程序不能代签、但平台给了签到状态（豆包工作只能在官方客户端点「立即签到」）：
  // 给「待签到/已签到」并直说该怎么做，不写成「未接入」。
  if (!a.can_checkin) {
    if (a.checked_in_today === true) {
      return { kind: "ok", text: "已签到", hint: "今天已领到" };
    }
    if (a.checked_in_today === false) {
      return {
        kind: "todo",
        text: "待签到",
        hint: a.snapshot_note?.trim() || "需要在官方客户端完成签到",
      };
    }
    // 连状态都读不到：这才是「未接入」，别让人一直等一个不会发生的动作。
    return { kind: "idle", text: "未接入", hint: "该平台签到端点待实测" };
  }
  if (a.checked_in_today === true) return { kind: "ok", text: "已签到", hint: "今天已领到" };
  if (a.checked_in_today === false) return { kind: "todo", text: "待签到", hint: "今天还没领" };
  // 今天采样成功、但平台没有给出「今天是否已签」（常见于领取窗口还没开）：
  // 归入「待签到」，用平台说明补充原因，避免误标成「未采样」。
  if (sampledToday(a.captured_at)) {
    return {
      kind: "todo",
      text: "待签到",
      hint: a.snapshot_note?.trim() || "今天已采样，平台尚未给出签到状态",
    };
  }
  return { kind: "idle", text: "未采样", hint: "还没有拉到余额" };
}

// ------------------------------------------------------------------ 账号页

function AccountsPage({
  view,
  busy,
  onChanged,
  notify,
  onOpenUsage,
  onOpenSettings,
}: {
  view: StateView;
  busy: string | null;
  onChanged: (v: StateView) => void;
  notify: (t: string, k?: "ok" | "warn") => void;
  onOpenUsage: (accountId: string) => void;
  onOpenSettings: (section?: SettingsSectionId) => void;
}) {
  const [vendor, setVendor] = useState("workbuddy");
  const [mode, setMode] = useState<"browser" | "local">("browser");
  const isPhone = /Android|iPhone|iPad|iPod/i.test(navigator.userAgent);
  const [local, setLocal] = useState<LocalImportStatus[]>([]);
  const [importing, setImporting] = useState(false);
  const [target, setTarget] = useState<AccountView | null>(null);
  // 就地改名：editingId 指向正在编辑的行；cancelRename 用来吞掉 Esc 之后的 blur 提交。
  const [editingId, setEditingId] = useState<string | null>(null);
  const cancelRename = useRef(false);
  const [opening, setOpening] = useState(false);
  // 授权链接：浏览器没被自动拉起来时的兜底入口
  const [authUrl, setAuthUrl] = useState("");

  // 后端把授权链接推过来，浏览器被拦或用户想换设备打开时还能手动复制
  useEffect(() => {
    let un: (() => void) | undefined;
    let alive = true;
    (async () => {
      try {
        const { listen } = await import("@tauri-apps/api/event");
        const fn = await listen<string>("ph://auth-url", (e) => setAuthUrl(e.payload ?? ""));
        if (alive) un = fn;
        else fn();
      } catch {
        /* 纯浏览器预览时没有 tauri 事件 */
      }
    })();
    return () => {
      alive = false;
      un?.();
    };
  }, []);

  const cap = view.platforms.find((p) => p.vendor === vendor);
  const localStatus = local.find((l) => l.vendor === vendor);
  // 手机端没有 CodeArts 登录态，也不支持网页登录；先在电脑导入，再「连接电脑」使用。
  const phoneHuaweiUnsupported = isPhone && vendor === "huawei-codedao";
  // 豆包工作没有官方 OAuth 授权页：授权在**本应用的登录窗口**里完成，
  // 登录成功后直接建账号。入口位置与其它平台的「网页登录」完全一致，
  // 只有「在哪登录」和「拿什么落库」不同——这是平台本身的差异，不是界面分叉。
  const webLoginInApp = loginHost(vendor) === "in-app-web";
  // Trae 也改成在应用内窗口登录，但走的是官方授权：一次登录同时拿到令牌与网页会话，
  // 导入完就能看官方明细。文案要说清「窗口开在哪」，不能还写「浏览器会新开标签页」。
  const inAppAuthorize = loginHost(vendor) === "in-app-auth";

  // 本机导入只在电脑上探测；手机上没有客户端，也不该多一次 IPC。
  useEffect(() => {
    if (isPhone) return;
    let alive = true;
    api
      .localImportScan()
      .then((rows) => alive && setLocal(rows))
      .catch(() => alive && setLocal([]));
    return () => {
      alive = false;
    };
  }, [isPhone]);

  const startLocalImport = async (allowKeyFetch = false) => {
    setImporting(true);
    try {
      const msg = await api.localImport(vendor, allowKeyFetch);
      onChanged(await api.bootstrap());
      notify(msg);
    } catch (e) {
      notify(String(e), "warn");
    } finally {
      setImporting(false);
    }
  };

  const startBrowserLogin = async () => {
    setOpening(true);
    setAuthUrl("");
    try {
      await api.browserLogin(vendor);
      const where = inAppAuthorize ? "本应用的登录窗口" : "你的浏览器";
      notify(`已在${where}打开 ${cap?.display ?? vendor} 授权页，完成后会自动导入`);
    } catch (e) {
      notify(String(e), "warn");
    } finally {
      setOpening(false);
    }
  };

  // 没有 OAuth 授权页的平台：同一个入口，改成在应用内登录窗口里完成，登录后直接建账号。
  const startWebLoginNew = async () => {
    setOpening(true);
    setAuthUrl("");
    try {
      await api.webLoginNew(vendor);
      notify(
        `已打开 ${cap?.display ?? vendor} 登录窗口，登录完成后会自动添加账号`,
      );
    } catch (e) {
      notify(String(e), "warn");
    } finally {
      setOpening(false);
    }
  };

  const remove = async (a: AccountView) => {
    try {
      await api.removeAccount(a.id);
      setTarget(null);
      onChanged(await api.bootstrap());
      notify(`已删除 ${a.label}`);
    } catch (e) {
      notify(String(e), "warn");
    }
  };

  // 按平台分组，顺序跟能力表——平台顺序是产品决定，不该被导入顺序带跑。
  const groups = useMemo(() => {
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
      };
    });
  }, [view.accounts, view.platforms]);

  // 账号页拖拽排序状态
  // 账号页拖拽排序：按住手柄拖动，松手后提交顺序。
  const pageDrag = useReorderDrag(async (d) => {
    if (d.kind === "platform") {
      const next = moveItem(view.platforms.map((p) => p.vendor), (v) => v, d.fromId, d.overId!);
      if (!next) return;
      try {
        onChanged(await api.setPlatformOrder(next));
        notify("已更新平台顺序");
      } catch (err) {
        notify(String(err), "warn");
      }
    } else {
      const group = groups.find((g) => g.vendor === d.vendor);
      if (!group) return;
      const next = moveItem(group.accounts.map((a) => a.id), (id) => id, d.fromId, d.overId!);
      if (!next) return;
      try {
        onChanged(await api.setAccountOrder(d.vendor, next));
        notify("已更新账号顺序");
      } catch (err) {
        notify(String(err), "warn");
      }
    }
  });

  const saveName = async (a: AccountView, raw: string) => {
    setEditingId(null);
    const next = raw.trim();
    if (!next || next === a.label) return;
    try {
      await api.renameAccount(a.id, next);
      onChanged(await api.bootstrap());
      notify(`已改名为「${next}」`);
    } catch (e) {
      notify(String(e), "warn");
    }
  };

  if (view.mode === "remote") {
    return (
      <>
        <div className="head">
          <div>
            <h1>账号</h1>
            <p className="sub">远程模式：账号、凭据和签到都在电脑上</p>
          </div>
        </div>

        <div className="empty">
          <div className="empty-title">账号由电脑管理</div>
          <p className="empty-text">
            在电脑端的「账号」页导入、删除或停用账号；手机这边只负责实时查看和远程签到。
          </p>
        </div>
      </>
    );
  }

  return (
    <>
      <div className="head">
        <div>
          <h1>
            账号
            <span className="head-count">{view.accounts.length} 个</span>
          </h1>
          <p className="sub">同一平台下可以有多个账号，各自独立定时、独立凭据</p>
        </div>
      </div>

      <div className="split">
        <div className="panels">
          {view.accounts.length === 0 ? (
            <section className="panel">
              <p className="panel-empty">还没有账号。右侧导入第一个。</p>
            </section>
          ) : (
            groups.map((g) => {
              const platformDragging =
                pageDrag.drag?.kind === "platform" && pageDrag.drag.fromId === g.vendor;
              const platformDragOver =
                pageDrag.drag?.kind === "platform" && pageDrag.drag.overId === g.vendor;
              return (
              <section
                className={`panel ${platformDragging ? "dragging" : ""} ${platformDragOver ? "drag-over" : ""}`}
                key={g.vendor}
                data-drag-platform={view.mode !== "remote" ? g.vendor : undefined}
              >
                <div className="phead">
                  {view.mode !== "remote" && (
                    <button
                      className="drag-handle"
                      title="按住拖动以调整平台顺序"
                      aria-label={`按住拖动以调整 ${g.display} 的平台顺序`}
                      onPointerDown={(e) => pageDrag.onPointerDown(e, { kind: "platform", fromId: g.vendor })}
                      onPointerMove={pageDrag.onPointerMove}
                      onPointerUp={pageDrag.onPointerUp}
                      onPointerCancel={pageDrag.onPointerCancel}
                    >
                      ⋮⋮
                    </button>
                  )}
                  <VendorIcon vendor={g.vendor} size={20} />
                  <span className="pname">{g.display}</span>
                  <span className="psub">{g.accounts.length} 账号</span>
                </div>
                <ul className="acct-list">
                  {g.accounts.map((a) => {
                    const acctDragging =
                      pageDrag.drag?.kind === "account" && pageDrag.drag.fromId === a.id;
                    const acctDragOver =
                      pageDrag.drag?.kind === "account" && pageDrag.drag.overId === a.id;
                    const acctStatus = statusOf(a);
                    return (
                    <li
                      key={a.id}
                      className={`acct-row ${acctDragging ? "dragging" : ""} ${acctDragOver ? "drag-over" : ""}`}
                      data-drag-account={view.mode !== "remote" ? a.id : undefined}
                      data-vendor={g.vendor}
                      data-account-id={a.id}
                    >
                      {view.mode !== "remote" && (
                        <button
                          className="drag-handle"
                          title="按住拖动以调整账号顺序"
                          aria-label={`按住拖动以调整 ${a.label} 的账号顺序`}
                          onPointerDown={(e) =>
                            pageDrag.onPointerDown(e, { kind: "account", vendor: g.vendor, fromId: a.id })
                          }
                          onPointerMove={pageDrag.onPointerMove}
                          onPointerUp={pageDrag.onPointerUp}
                          onPointerCancel={pageDrag.onPointerCancel}
                        >
                          ⋮⋮
                        </button>
                      )}
                      <div className="acct-main">
                        <div className="acct-title">
                          {editingId === a.id ? (
                            <input
                              className="acct-name-input"
                              defaultValue={a.label}
                              maxLength={24}
                              autoFocus
                              onKeyDown={(e) => {
                                if (e.key === "Enter") e.currentTarget.blur();
                                if (e.key === "Escape") {
                                  cancelRename.current = true;
                                  e.currentTarget.blur();
                                }
                              }}
                              onBlur={(e) => {
                                if (cancelRename.current) {
                                  cancelRename.current = false;
                                  setEditingId(null);
                                  return;
                                }
                                void saveName(a, e.currentTarget.value);
                              }}
                            />
                          ) : (
                            <button
                              className="acct-name"
                              title="点击改名"
                              onClick={() => setEditingId(a.id)}
                            >
                              {a.label}
                            </button>
                          )}
                          {!a.enabled && <span className="tag tag-muted">已停用</span>}
                          {!a.has_credential && <span className="tag tag-warn">缺凭据</span>}
                        </div>
                        <div
                          className="acct-sub"
                          title={accountMetaTitle(a)}
                        >
                          {importSourceText(a.source) && (
                            <span>{importSourceText(a.source)} · </span>
                          )}
                          <span className={acctStatus.kind === "err" ? "sub-err" : undefined}>
                            {acctStatus.text}
                          </span>
                          {a.captured_at !== null && ` · ${clock(a.captured_at)}`}
                        </div>
                      </div>
                      <div className="acct-balance">
                        {a.balance === null ? (
                          "—"
                        ) : (
                          <>
                            {credits(a.balance)}
                            <PointsIcon tone="jade" size={12} />
                          </>
                        )}
                      </div>
                      <button
                        className="icon-btn"
                        title="积分明细"
                        aria-label={`查看 ${a.label} 的积分明细`}
                        onClick={() => onOpenUsage(a.id)}
                        disabled={!a.has_credential}
                      >
                        <IconList />
                      </button>
                      <button className="icon-btn" title="删除" onClick={() => setTarget(a)} disabled={busy !== null}>
                        <IconTrash />
                      </button>
                    </li>
                    );
                  })}
                </ul>
              </section>
              );
            })
          )}
        </div>

        <section className="panel">
          <div className="phead">
            <span className="pname">导入账号</span>
          </div>

          <div className="pbody">
            <div className="field">
              <label>平台</label>
              {/* 平台会越来越多：等宽网格自动换行，不依赖固定 3 格滑轨 */}
              <div className="seg seg-platforms">
                {view.platforms.map((p) => (
                  <button
                    key={p.vendor}
                    className={`seg-item ${vendor === p.vendor ? "active" : ""}`}
                    onClick={() => setVendor(p.vendor)}
                    title={p.display}
                  >
                    <VendorIcon vendor={p.vendor} size={15} />
                    <span className="seg-label">{p.display}</span>
                  </button>
                ))}
              </div>
              {cap && !cap.checkin && (
                <p className="hint warn">
                  {webLoginInApp
                    ? "豆包工作的签到必须在官方客户端点「立即签到」：导入后只读取额度与签到状态，不代签。"
                    : `${cap.display} 当前版本只做展示，签到端点待实测。导入后不会自动签到。`}
                </p>
              )}
            </div>

            <div className="field">
              <label>导入方式</label>
              <div className="seg">
                <button
                  className={`seg-item ${mode === "browser" ? "active" : ""}`}
                  onClick={() => setMode("browser")}
                >
                  网页登录（推荐）
                </button>
                {!isPhone && (
                  <button
                    className={`seg-item ${mode === "local" ? "active" : ""}`}
                    onClick={() => setMode("local")}
                  >
                    本机导入
                  </button>
                )}
              </div>
              {phoneHuaweiUnsupported && (
                <p className="hint warn">
                  手机端暂不支持添加华为云码道账号：请先在电脑端导入，再用「连接电脑」查看余额和代签。
                </p>
              )}
            </div>

            {mode === "browser" ? (
              <>
                {webLoginInApp ? (
                  <ol className="steps">
                    <li>
                      <strong>打开登录窗口</strong>：点击下方按钮，会在本应用内打开登录窗口。
                    </li>
                    <li>
                      <strong>完成登录</strong>：在窗口里登录豆包账号，看到已登录的对话页即可。
                    </li>
                    <li>
                      <strong>确认结果</strong>：登录完成后窗口会自动关闭。
                    </li>
                  </ol>
                ) : inAppAuthorize ? (
                  <ol className="steps">
                    <li>
                      <strong>打开登录窗口</strong>：点击下方按钮，会在本应用内打开登录窗口。
                    </li>
                    <li>
                      <strong>完成授权</strong>：在窗口里登录 {loginName(vendor)}，按页面提示确认授权。
                    </li>
                    <li>
                      <strong>确认结果</strong>：登录完成后窗口会自动关闭。
                    </li>
                  </ol>
                ) : (
                  <ol className="steps">
                    <li>
                      <strong>打开授权页</strong>：点击下方按钮，系统默认浏览器会新开一个标签页
                      （不会新开窗口）。
                    </li>
                    <li>
                      <strong>完成授权</strong>：在该页面登录，并点击「授权」；看到成功提示后即可关闭标签页。
                    </li>
                    <li>
                      <strong>确认结果</strong>：返回本应用，导入会自动完成并显示账户余额，
                      用于确认令牌确实可用。
                    </li>
                  </ol>
                )}
                <button
                  className="btn primary block"
                  onClick={webLoginInApp ? startWebLoginNew : () => void startBrowserLogin()}
                  disabled={opening || phoneHuaweiUnsupported}
                >
                  {opening ? "正在打开…" : "登录并添加账号"}
                </button>
                {authUrl && (
                  <p className="hint">
                    浏览器没自动打开？把这行地址复制到浏览器里：
                    <br />
                    <code style={{ wordBreak: "break-all", userSelect: "all" }}>{authUrl}</code>
                  </p>
                )}

              </>
            ) : (
              <>
                {localStatus ? (
                  <>
                    <p
                      className={
                        localStatus.available || localStatus.needs_key ? "hint" : "hint warn"
                      }
                    >
                      {localStatus.detail}
                    </p>
                    <p className="hint warn">
                      {webLoginInApp
                        ? "豆包工作的 Cookie 数据库被客户端独占：导入前请先在托盘退出「豆包工作」，导入后再打开即可。"
                        : "账号在本机客户端退出登录后，令牌可能会同步失效；多个账号要长期同时使用，推荐优先使用网页登录。"}
                    </p>
                    {(localStatus.available || localStatus.needs_key) && (
                      <>
                        <LocalImportSteps />
                        <button
                          className="btn primary block"
                          onClick={() => void startLocalImport(Boolean(localStatus.needs_key))}
                          disabled={importing || busy !== null}
                        >
                          {importing ? "正在导入…" : `从本机导入 ${cap?.display ?? vendor}`}
                        </button>
                      </>
                    )}
                  </>
                ) : (
                  <p className="hint">正在检查本机客户端…</p>
                )}
              </>
            )}

            <button className="link-btn" onClick={() => onOpenSettings("data")}>
              凭据存在哪？去「设置 → 数据与安全 → 数据位置」查看
            </button>
          </div>
        </section>
      </div>

      {target && (
        <Modal onClose={() => setTarget(null)} title={`删除「${target.label}」`}>
          <p className="modal-text">
            这会同时删除该账号的加密凭据，且不可恢复。签到历史会保留（用于趋势统计）。
          </p>
          <div className="modal-actions">
            <button className="btn" onClick={() => setTarget(null)}>
              取消
            </button>
            <button className="btn danger" onClick={() => remove(target)}>
              确认删除
            </button>
          </div>
        </Modal>
      )}
    </>
  );
}

/// 本机导入的说明步骤。三个平台共用同一份，避免某个平台因为“需要先授权”
/// 就退化成一行警告，面板结构和其它平台对不上。
function LocalImportSteps() {
  return (
    <ol className="steps">
      <li>
        只读取本机已登录客户端的登录态，<strong>不改动</strong>客户端文件
      </li>
      <li>导入前会联网验证一次余额；验证不过不会留下账号</li>
      <li>导入后由本应用负责签到，同一账号不要在两处同时签到</li>
      <li>同一个账号重复导入会自动更新凭据，不会出现两条记录</li>
    </ol>
  );
}

function NavItem({
  active,
  onClick,
  label,
  badge,
  icon,
}: {
  active: boolean;
  onClick: () => void;
  label: string;
  badge?: number;
  icon: ReactNode;
}) {
  return (
    <button className={`nav ${active ? "on" : ""}`} onClick={onClick}>
      <span className="nav-ico">{icon}</span>
      <span>{label}</span>
      {badge !== undefined && badge > 0 && <span className="cnt">{badge}</span>}
    </button>
  );
}

function IconTrash() {
  return (
    <svg viewBox="0 0 20 20" width="15" height="15" fill="none" stroke="currentColor" strokeWidth="1.5">
      <path d="M4 6h12M8 6V4.5h4V6M6 6l.7 9.2c.05.7.6 1.3 1.3 1.3h4c.7 0 1.25-.6 1.3-1.3L14 6" />
    </svg>
  );
}

/// 明细入口：三行流水，和「统计」的折线图标区分开。
function IconList() {
  return (
    <svg viewBox="0 0 20 20" width="17" height="17" fill="none" stroke="currentColor" strokeWidth="1.5">
      <path d="M3.5 5.5h13M3.5 10h13M3.5 14.5h8" />
    </svg>
  );
}


function clock(ts: number): string {
  const d = new Date(ts * 1000);
  const hhmm = d.toLocaleTimeString("zh-CN", { hour: "2-digit", minute: "2-digit" });
  const today = new Date();
  if (d.toDateString() === today.toDateString()) return hhmm;
  const yesterday = new Date(today.getTime());
  yesterday.setDate(today.getDate() - 1);
  // 只写时分会被误读成今天，跨天的记录必须带上「昨天」或日期。
  if (d.toDateString() === yesterday.toDateString()) return `昨天 ${hhmm}`;
  return `${d.getMonth() + 1}/${d.getDate()} ${hhmm}`;
}
