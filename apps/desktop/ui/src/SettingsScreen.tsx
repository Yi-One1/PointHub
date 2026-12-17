import { useEffect, useRef, useState } from "react";
import type { ReactElement } from "react";
import { api } from "./api";
import {
  IconAbout,
  IconAppearance,
  IconBack,
  IconCheckin,
  IconData,
  IconGeneral,
  IconPhone,
  IconSearch,
  IconUpdate,
} from "./icons";
import {
  SETTINGS_FIELD_SECTIONS,
  SETTINGS_SECTIONS,
  type SettingsSectionId,
} from "./settings";
import { Modal, Switch } from "./ui";
import { VendorIcon } from "./VendorIcon";
import type {
  ClientStatus,
  LanInfo,
  Settings,
  StateView,
  ThemeMode,
  UpdateCheck,
  UpdateProgress,
} from "./types";

const SECTION_ICONS: Record<SettingsSectionId, () => ReactElement> = {
  general: IconGeneral,
  appearance: IconAppearance,
  checkin: IconCheckin,
  phone: IconPhone,
  update: IconUpdate,
  data: IconData,
  about: IconAbout,
};

/** Release 说明的轻量排版：只处理标题、列表、引用，并去掉行内 Markdown 记号。 */
function ReleaseNotes({ notes }: { notes: string }) {
  const clean = (s: string) => s.replace(/\*\*/g, "").replace(/`/g, "");
  return (
    <>
      {notes.split("\n").map((raw, i) => {
        const line = raw.trim();
        if (line === "") return <div className="un-gap" key={i} />;
        if (line.startsWith("## ")) {
          return (
            <div className="un-h" key={i}>
              {clean(line.slice(3))}
            </div>
          );
        }
        if (line.startsWith("- ")) {
          return (
            <div className="un-li" key={i}>
              • {clean(line.slice(2))}
            </div>
          );
        }
        if (line.startsWith("> ")) {
          return (
            <div className="un-note" key={i}>
              {clean(line.slice(2))}
            </div>
          );
        }
        return (
          <div className="un-p" key={i}>
            {clean(line)}
          </div>
        );
      })}
    </>
  );
}

/** 深比较：判断当前分区是否已经和默认值一致。 */
function deepEqual(a: unknown, b: unknown): boolean {
  if (a === b) return true;
  if (Array.isArray(a) || Array.isArray(b)) {
    return (
      Array.isArray(a) &&
      Array.isArray(b) &&
      a.length === b.length &&
      a.every((v, i) => deepEqual(v, b[i]))
    );
  }
  if (a && b && typeof a === "object" && typeof b === "object") {
    const left = a as Record<string, unknown>;
    const right = b as Record<string, unknown>;
    const keys = Object.keys(left);
    return (
      keys.length === Object.keys(right).length &&
      keys.every((k) => deepEqual(left[k], right[k]))
    );
  }
  return false;
}

/** 路径比较：忽略末尾分隔符与大小写（Windows 盘符/目录名不区分大小写）。 */
function samePath(a: string, b: string): boolean {
  const norm = (s: string) => s.trim().replace(/[\\/]+$/, "").toLowerCase();
  return norm(a) === norm(b);
}

/** 进度文案里的字节数：1.3 MB / 480 KB。 */
function formatBytes(n: number): string {
  if (n >= 1024 * 1024) return `${(n / 1024 / 1024).toFixed(1)} MB`;
  if (n >= 1024) return `${Math.round(n / 1024)} KB`;
  return `${n} B`;
}

/**
 * 独立设置页：左侧分类、右侧分区卡片（参考 Trae / QQ 电脑端）。
 *
 * 改动即改即存；关闭定时签到、补签、托盘、局域网、手机签到和搬迁数据目录
 * 这类有副作用的操作会再确认一次。
 */
export default function SettingsScreen({
  view,
  onSave,
  notify,
  onClose,
  initialSection,
  initialAnchor,
  update,
  checkingUpdate,
  onCheckUpdate,
  onUpdateApplied,
}: {
  view: StateView;
  onSave: (s: Settings, silent?: boolean) => Promise<boolean>;
  notify: (t: string, k?: "ok" | "warn") => void;
  onClose: () => void;
  /** 从总览「有新版本」进来时直接落在更新分区 */
  initialSection?: SettingsSectionId;
  /** 从账号页「凭据存在哪」进来时滚到数据位置 */
  initialAnchor?: "data-location";
  /** 检查结果由 App 层持有，总览和设置页共用 */
  update: UpdateCheck | null;
  checkingUpdate: boolean;
  onCheckUpdate: () => void;
  onUpdateApplied: () => void;
}) {
  const [active, setActive] = useState<SettingsSectionId>(
    initialSection ?? SETTINGS_SECTIONS[0].id,
  );
  useEffect(() => {
    if (!initialAnchor) return;
    const timer = window.setTimeout(() => {
      document.getElementById(initialAnchor)?.scrollIntoView({ block: "center", behavior: "smooth" });
    }, 0);
    return () => window.clearTimeout(timer);
  }, [initialAnchor, active]);
  const [query, setQuery] = useState("");
  const [draft, setDraft] = useState<Settings>(view.settings);
  const [defaults, setDefaults] = useState<Settings | null>(null);
  const [defaultDir, setDefaultDir] = useState<string | null>(null);
  const [pending, setPending] = useState<{
    title: string;
    message: string;
    confirmText: string;
    run: () => void;
  } | null>(null);
  const mirrorTimer = useRef<number | undefined>(undefined);
  const [editingMirror, setEditingMirror] = useState(false);
  // 配对码会过期，隔一会儿拉一次；界面停留时保持最新
  const [lan, setLan] = useState<LanInfo | null>(null);
  // 安卓端自己就是手机，再显示「手机访问」没有意义
  const isPhone = /Android|iPhone|iPad|iPod/i.test(navigator.userAgent);

  // 远程连接状态与配对表单
  const [client, setClient] = useState<ClientStatus | null>(null);
  const [baseUrl, setBaseUrl] = useState("");
  const [code, setCode] = useState("");
  const [connecting, setConnecting] = useState(false);

  // 下载/安装状态；检查结果本身在 App 层。
  const [applying, setApplying] = useState(false);
  const [updateMsg, setUpdateMsg] = useState<string | null>(null);
  const [progress, setProgress] = useState<UpdateProgress | null>(null);
  const [installerPath, setInstallerPath] = useState<string | null>(null);
  const [runningInstaller, setRunningInstaller] = useState(false);
  // 旧后端没有这个字段时按安装版处理，保持原有行为。
  const installForm = update?.install_form ?? "installed";
  const isSetupAsset =
    update?.latest?.asset?.name.toLowerCase().endsWith("-setup.exe") ?? false;

  const applyUpdate = async () => {
    setApplying(true);
    setUpdateMsg(null);
    setInstallerPath(null);
    setProgress(null);
    notify("开始下载更新…", "ok");
    try {
      const r = await api.updateApply();
      setUpdateMsg(r.detail);
      if (r.action === "latest") {
        notify("已经是最新版本", "ok");
        onUpdateApplied();
      } else if (r.action === "installing") {
        notify("安装包已启动，应用即将重新打开", "ok");
      } else if (r.action === "downloaded") {
        // 只有安装包可以「运行」；便携包是 zip，需要用户自己解压替换。
        if (isSetupAsset) setInstallerPath(r.path);
        notify(isSetupAsset ? "更新包已下载" : "便携包已下载", "ok");
      } else if (r.action === "permission") {
        notify("需要先允许安装未知应用", "warn");
      } else {
        notify("安装器已打开，请按提示完成安装", "ok");
      }
      // 静默安装会结束当前进程：先保持「更新中」；万一安装器没起来，超时后再放开。
      if (r.action === "installing") {
        window.setTimeout(() => setApplying(false), 15000);
      } else {
        setApplying(false);
        setProgress(null);
      }
    } catch (e) {
      const msg = String(e);
      setUpdateMsg(msg);
      notify(`更新失败：${msg}`, "warn");
      setApplying(false);
      setProgress(null);
    }
  };

  /** 拉起已下载的安装包（安装向导由用户自己点）。 */
  const runInstaller = async () => {
    if (!installerPath) return;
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
  };

  // 后端下载时逐块发进度；浏览器预览没有 Tauri 事件，忽略即可。
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let alive = true;
    (async () => {
      try {
        const { listen } = await import("@tauri-apps/api/event");
        const un = await listen<UpdateProgress>("ph://update-progress", (e) => {
          if (alive) setProgress(e.payload);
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

  useEffect(() => {
    if (!isPhone) return;
    api
      .clientStatus()
      .then((c) => {
        setClient(c);
        if (c.base_url) setBaseUrl(c.base_url);
      })
      .catch(() => undefined);
  }, [isPhone]);

  const connect = async () => {
    setConnecting(true);
    try {
      const c = await api.clientPair(baseUrl.trim(), code.trim());
      setClient(c);
      void apply({ ...draft, mode: "remote" });
      setCode("");
      notify(`已连接 ${c.server_name ?? "电脑"}`, "ok");
    } catch (e) {
      notify(String(e), "warn");
    } finally {
      setConnecting(false);
    }
  };

  const disconnect = async () => {
    setConnecting(true);
    try {
      const c = await api.clientUnpair();
      setClient(c);
      void apply({ ...draft, mode: "local" });
      notify("已断开，回到本机模式", "ok");
    } catch (e) {
      notify(String(e), "warn");
    } finally {
      setConnecting(false);
    }
  };

  useEffect(() => {
    let alive = true;
    const pull = () => {
      api
        .lanInfo()
        .then((v) => {
          if (alive) setLan(v);
        })
        .catch(() => undefined);
    };
    pull();
    const timer = setInterval(pull, 5000);
    return () => {
      alive = false;
      clearInterval(timer);
    };
  }, []);

  // Esc 退出设置页，和常见桌面软件一致。
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  useEffect(() => {
    api
      .defaultSettings()
      .then(setDefaults)
      .catch(() => undefined);
    api
      .defaultDataDir()
      .then(setDefaultDir)
      .catch(() => undefined);
  }, []);

  useEffect(
    () => () => {
      if (mirrorTimer.current) window.clearTimeout(mirrorTimer.current);
    },
    [],
  );

  const apply = async (next: Settings) => {
    setDraft(next);
    await onSave(next, true);
  };

  const change = (next: Settings, confirm?: { title: string; message: string }) => {
    if (confirm) {
      setPending({
        ...confirm,
        confirmText: "确认",
        run: () => {
          void apply(next);
        },
      });
    } else {
      void apply(next);
    }
  };

  // 镜像地址是输入框：先更新界面，停顿 500ms 再落盘，避免每敲一个字都保存。
  const patchMirror = (mirror: string) => {
    const next = { ...draft, update: { ...draft.update, mirror } };
    setDraft(next);
    if (mirrorTimer.current) window.clearTimeout(mirrorTimer.current);
    mirrorTimer.current = window.setTimeout(() => {
      void apply(next);
    }, 500);
  };

  const current = SETTINGS_SECTIONS.find((s) => s.id === active) ?? SETTINGS_SECTIONS[0];
  const sectionKeys = (Object.keys(SETTINGS_FIELD_SECTIONS) as (keyof Settings)[]).filter(
    (key) => SETTINGS_FIELD_SECTIONS[key] === active,
  );
  // 数据目录不是 Settings 字段：它与默认位置不同时才算「有改动」。
  const dirDiffers = defaultDir !== null && !samePath(view.data_dir, defaultDir);
  const sectionDiffers =
    defaults !== null && sectionKeys.some((key) => !deepEqual(draft[key], defaults[key]));
  const canReset = active === "data" ? dirDiffers : sectionDiffers;
  const resetHint =
    active === "data"
      ? defaultDir === null
        ? "默认位置读取中"
        : dirDiffers
          ? "把数据搬回程序默认位置"
          : "数据目录已经是默认位置"
      : sectionKeys.length === 0
        ? "本分区没有可恢复的设置"
        : canReset
          ? "恢复到出厂默认值"
          : "当前已是默认设置";

  const resetSection = () => {
    if (active === "data") {
      if (!defaultDir || !dirDiffers) return;
      setPending({
        title: "恢复默认数据目录？",
        message: `数据会复制回 ${defaultDir}，重启应用后生效并清理旧目录。`,
        confirmText: "恢复默认",
        run: () => {
          void (async () => {
            try {
              notify(await api.resetDataDir());
            } catch (e) {
              notify(String(e), "warn");
            }
          })();
        },
      });
      return;
    }
    if (!defaults || !canReset) return;
    setPending({
      title: `恢复「${current.label}」默认设置？`,
      message: "只重置本分区的设置，其他分区不受影响；恢复后立即生效。",
      confirmText: "恢复默认",
      run: () => {
        const next = { ...draft };
        const target = next as unknown as Record<string, unknown>;
        const source = defaults as unknown as Record<string, unknown>;
        for (const key of sectionKeys) target[key] = source[key];
        void apply(next);
      },
    });
  };

  const pickDataDir = async () => {
    try {
      const dir = await api.pickDataDir();
      if (!dir || dir === view.data_dir) return;
      setPending({
        title: "更换数据目录？",
        message: `会把现有数据复制到 ${dir}，重启应用后生效并清理旧目录。`,
        confirmText: "开始搬迁",
        run: () => {
          void (async () => {
            try {
              notify(await api.relocateData(dir));
            } catch (e) {
              notify(String(e), "warn");
            }
          })();
        },
      });
    } catch (e) {
      notify(String(e), "warn");
    }
  };

  const q = query.trim().toLowerCase();
  const visibleSections = q
    ? SETTINGS_SECTIONS.filter(
        (s) =>
          s.label.toLowerCase().includes(q) ||
          s.keywords.some((k) => k.toLowerCase().includes(q)),
      )
    : SETTINGS_SECTIONS;

  return (
    <div className="settings-screen" role="dialog" aria-modal="true" aria-label="设置">
      <div className="settings-main">
        <aside className="settings-nav" aria-label="设置分类">
          <button className="settings-back" onClick={onClose}>
            <IconBack />
            <span>返回应用</span>
          </button>

          <label className="settings-search">
            <IconSearch />
            <input
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="搜索设置…"
              spellCheck={false}
            />
          </label>

          <div className="settings-nav-list">
            {visibleSections.map((s) => {
              const SectionIcon = SECTION_ICONS[s.id];
              return (
                <button
                  key={s.id}
                  className={`settings-nav-item ${active === s.id ? "on" : ""}`}
                  onClick={() => setActive(s.id)}
                >
                  <span className="settings-nav-ico">
                    <SectionIcon />
                  </span>
                  <span>{s.label}</span>
                </button>
              );
            })}
            {visibleSections.length === 0 && (
              <div className="settings-nav-empty">没有匹配的分类</div>
            )}
          </div>
        </aside>

        <section className="settings-body">
          <div className="settings-body-head">
            <div>
              <h1>{current.label}</h1>
              <p className="sub">{current.hint}</p>
            </div>
            <div className="acts">
              <button
                className="btn"
                onClick={resetSection}
                disabled={!canReset}
                title={resetHint}
              >
                恢复默认设置
              </button>
            </div>
          </div>

          {active === "general" && (
            <>
              <h2 className="settings-group">启动与关闭</h2>
              <section className="panel">
              {isPhone ? (
                <div className="row">
                  <div className="row-desc">
                    这一分区只在电脑端可用；手机端由系统负责启动与后台运行。
                  </div>
                </div>
              ) : (
                <>
                  <div className="row">
                    <div>
                      <div className="row-title">开机自启动</div>
                    </div>
                    <Switch
                      checked={draft.autostart}
                      onChange={(v) => change({ ...draft, autostart: v })}
                      label="开机自启"
                    />
                  </div>

                  <div className="row">
                    <div>
                      <div className="row-title">启动时最小化</div>
                      <div className="row-desc">
                        只在开机自启时生效：开机后静默进托盘，不弹窗口。手动打开仍显示窗口。
                      </div>
                    </div>
                    <Switch
                      checked={draft.startup_minimized}
                      onChange={(v) => change({ ...draft, startup_minimized: v })}
                      label="启动时最小化"
                      disabled={!draft.autostart}
                    />
                  </div>

                  <div className="row">
                    <div>
                      <div className="row-title">左键单击托盘图标</div>
                    </div>
                    <div className="seg">
                      {([
                        ["none", "无操作"],
                        ["open", "打开软件界面"],
                      ] as const).map(([v, label]) => (
                        <button
                          key={v}
                          className={`seg-item ${draft.tray_single_click === v ? "active" : ""}`}
                          onClick={() => change({ ...draft, tray_single_click: v })}
                        >
                          {label}
                        </button>
                      ))}
                    </div>
                  </div>

                  <div className="row">
                    <div>
                      <div className="row-title">左键双击托盘图标</div>
                    </div>
                    <div className="seg">
                      {([
                        ["none", "无操作"],
                        ["open", "打开软件界面"],
                      ] as const).map(([v, label]) => (
                        <button
                          key={v}
                          className={`seg-item ${draft.tray_double_click === v ? "active" : ""}`}
                          onClick={() => change({ ...draft, tray_double_click: v })}
                        >
                          {label}
                        </button>
                      ))}
                    </div>
                  </div>

                  <div className="row">
                    <div>
                      <div className="row-title">关闭窗口时</div>
                    </div>
                    <div className="seg">
                      <button
                        className={`seg-item ${draft.minimize_to_tray ? "active" : ""}`}
                        onClick={() => change({ ...draft, minimize_to_tray: true })}
                      >
                        隐藏到托盘
                      </button>
                      <button
                        className={`seg-item ${!draft.minimize_to_tray ? "active" : ""}`}
                        onClick={() => {
                          if (!draft.minimize_to_tray) return;
                          change(
                            { ...draft, minimize_to_tray: false },
                            {
                              title: "关闭窗口时改为「退出程序」？",
                              message:
                                "改为退出程序后，点窗口右上角 × 会直接退出程序，自动签到也会停止。",
                            },
                          );
                        }}
                      >
                        退出程序
                      </button>
                    </div>
                  </div>
                </>
              )}
              </section>
            </>
          )}

          {active === "appearance" && (
            <>
              <h2 className="settings-group">主题与桌面</h2>
              <section className="panel">

              <div className="row">
                <div>
                  <div className="row-title">主题</div>
                </div>
                <div className="seg">
                  {(["light", "dark", "system"] as ThemeMode[]).map((m) => (
                    <button
                      key={m}
                      className={`seg-item ${draft.theme === m ? "active" : ""}`}
                      onClick={() => change({ ...draft, theme: m })}
                    >
                      {m === "light" ? (isPhone ? "正常" : "浅色") : m === "dark" ? "深色" : "跟随系统"}
                    </button>
                  ))}
                </div>
              </div>

              {!isPhone && (
                <>
                  <div className="row">
                    <div>
                      <div className="row-title">桌面悬浮球</div>
                    </div>
                    <Switch
                      checked={draft.ball.enabled}
                      onChange={(v) => change({ ...draft, ball: { ...draft.ball, enabled: v } })}
                      label="悬浮球"
                    />
                  </div>

                  <div className="row">
                    <div>
                      <div className="row-title">球面显示账号</div>
                    </div>
                    <select
                      className="select"
                      value={draft.ball.selected ?? ""}
                      onChange={(e) =>
                        change({ ...draft, ball: { ...draft.ball, selected: e.target.value || null } })
                      }
                      disabled={view.accounts.length === 0}
                    >
                      <option value="">全部合计</option>
                      {view.accounts.map((a) => (
                        <option key={a.id} value={a.id}>
                          {a.vendor_display} · {a.label}
                        </option>
                      ))}
                    </select>
                  </div>

                  <div className="row">
                    <div>
                      <div className="row-title">球面显示内容</div>
                    </div>
                    <div className="seg">
                      <button
                        className={`seg-item ${draft.ball.show === "total_credits" ? "active" : ""}`}
                        onClick={() => change({ ...draft, ball: { ...draft.ball, show: "total_credits" } })}
                      >
                        积分
                      </button>
                      <button
                        className={`seg-item ${draft.ball.show === "pending_count" ? "active" : ""}`}
                        onClick={() => change({ ...draft, ball: { ...draft.ball, show: "pending_count" } })}
                      >
                        待签数
                      </button>
                    </div>
                  </div>

                  <div className="row">
                    <div>
                      <div className="row-title">左键单击悬浮胶囊</div>
                    </div>
                    <div className="seg">
                      {([
                        ["none", "无操作"],
                        ["toggle", "展开/收起卡片"],
                        ["open", "打开软件界面"],
                      ] as const).map(([v, label]) => (
                        <button
                          key={v}
                          className={`seg-item ${draft.ball.single_click === v ? "active" : ""}`}
                          onClick={() => change({ ...draft, ball: { ...draft.ball, single_click: v } })}
                        >
                          {label}
                        </button>
                      ))}
                    </div>
                  </div>

                  <div className="row">
                    <div>
                      <div className="row-title">左键双击悬浮胶囊</div>
                    </div>
                    <div className="seg">
                      {([
                        ["none", "无操作"],
                        ["toggle", "展开/收起卡片"],
                        ["open", "打开软件界面"],
                      ] as const).map(([v, label]) => (
                        <button
                          key={v}
                          className={`seg-item ${draft.ball.double_click === v ? "active" : ""}`}
                          onClick={() => change({ ...draft, ball: { ...draft.ball, double_click: v } })}
                        >
                          {label}
                        </button>
                      ))}
                    </div>
                  </div>
                </>
              )}
              </section>
            </>
          )}

          {active === "checkin" && (
            <>
              <h2 className="settings-group">签到与提醒</h2>
              <section className="panel">

              <div className="row">
                <div>
                  <div className="row-title">定时自动签到</div>
                </div>
                <Switch
                  checked={draft.scheduler_enabled}
                  onChange={(v) =>
                    change(
                      { ...draft, scheduler_enabled: v },
                      v
                        ? undefined
                        : {
                            title: "关闭定时自动签到？",
                            message: "关闭后所有账号都不再自动签到，只能手动点「签到」。",
                          },
                    )
                  }
                  label="定时签到"
                />
              </div>

              <div className="row">
                <div>
                  <div className="row-title">错过当天补签</div>
                </div>
                <Switch
                  checked={draft.catch_up_missed}
                  onChange={(v) =>
                    change(
                      { ...draft, catch_up_missed: v },
                      v
                        ? undefined
                        : {
                            title: "关闭错过补签？",
                            message: "关闭后当天错过的签到窗口不再自动补签。",
                          },
                    )
                  }
                  label="补签"
                />
              </div>

              {!isPhone && (
                <>
                  <div className="row">
                    <div>
                      <div className="row-title">积分余额自动刷新</div>
                      <div className="hint">后台运行，主界面隐藏或最小化时也不停</div>
                    </div>
                    <div className="row-controls">
                      <div
                        className={`seg ${draft.auto_balance_refresh_enabled ? "" : "is-disabled"}`}
                      >
                        {[
                          { v: 30, label: "30 秒" },
                          { v: 60, label: "1 分钟" },
                          { v: 300, label: "5 分钟" },
                          { v: 600, label: "10 分钟" },
                        ].map((o) => (
                          <button
                            key={o.v}
                            className={`seg-item ${draft.auto_balance_refresh_secs === o.v ? "active" : ""}`}
                            disabled={!draft.auto_balance_refresh_enabled}
                            onClick={() =>
                              change({ ...draft, auto_balance_refresh_secs: o.v })
                            }
                          >
                            {o.label}
                          </button>
                        ))}
                      </div>
                      <Switch
                        checked={draft.auto_balance_refresh_enabled}
                        onChange={(v) =>
                          change({ ...draft, auto_balance_refresh_enabled: v })
                        }
                        label="积分余额自动刷新"
                      />
                    </div>
                  </div>

                  <div className="row">
                    <div>
                      <div className="row-title">积分明细自动刷新</div>
                      <div className="hint">后台运行，主界面隐藏或最小化时也不停</div>
                    </div>
                    <div className="row-controls">
                      <div
                        className={`seg ${draft.auto_usage_refresh_enabled ? "" : "is-disabled"}`}
                      >
                        {[
                          { v: 600, label: "10 分钟" },
                          { v: 1800, label: "30 分钟" },
                          { v: 3600, label: "1 小时" },
                          { v: 7200, label: "2 小时" },
                        ].map((o) => (
                          <button
                            key={o.v}
                            className={`seg-item ${draft.auto_usage_refresh_secs === o.v ? "active" : ""}`}
                            disabled={!draft.auto_usage_refresh_enabled}
                            onClick={() =>
                              change({ ...draft, auto_usage_refresh_secs: o.v })
                            }
                          >
                            {o.label}
                          </button>
                        ))}
                      </div>
                      <Switch
                        checked={draft.auto_usage_refresh_enabled}
                        onChange={(v) =>
                          change({ ...draft, auto_usage_refresh_enabled: v })
                        }
                        label="积分明细自动刷新"
                      />
                    </div>
                  </div>
                </>
              )}

              <div className="row">
                <div className="row-title">系统通知</div>
                <Switch
                  checked={draft.notify_on_checkin || draft.notify_on_failure}
                  onChange={(v) =>
                    change({ ...draft, notify_on_checkin: v, notify_on_failure: v })
                  }
                  label="系统通知"
                />
              </div>
            </section>

            {/* 账号时间 = 平台基准 + 同平台分段错峰 + 段内按日浮动；这里只改平台基准与窗口。
                保存即改即存，后端会把该平台所有账号按新规则重算。 */}
            <h2 className="settings-group">各平台签到时间</h2>
            {draft.mode === "remote" ? (
              // 客户端模式下签到由电脑执行，这里的时间只写进本机设置，
              // 对电脑上的调度没有任何影响——与其给一个看着能改其实无效的控件，不如直说。
              <section className="panel">
                <p className="hint psched-foot">
                  客户端模式下签到由电脑执行，时间以电脑端设置为准；要改请到电脑上操作。
                </p>
              </section>
            ) : (
            <section className="panel">
              {(draft.platform_schedules ?? [])
                .slice()
                .sort(
                  (a, b) =>
                    view.platforms.findIndex((x) => x.vendor === a.vendor) -
                    view.platforms.findIndex((x) => x.vendor === b.vendor),
                )
                .map((p) => {
                const accounts = view.accounts.filter((a) => a.vendor === p.vendor);
                // 平台显示名沿用能力表（总览/关于页同一份），不在设置页另造一张表。
                const display =
                  view.platforms.find((x) => x.vendor === p.vendor)?.display ?? p.vendor;
                // 预览用后端算好的「今天实际时刻」：每个账号在窗口里各占一段，
                // 段内每天还会浮动，所以显示的是今天这一刻而不是固定基准。
                const preview =
                  accounts.length === 0
                    ? "还没有账号"
                    : accounts.length === 1
                      ? `1 个账号 · 今天 ${accounts[0].schedule_hhmm}`
                      : `${accounts.length} 个账号 · 今天 ${accounts
                          .map((a) => a.schedule_hhmm)
                          .join(" / ")}`;
                const hhmm = `${String(p.hour).padStart(2, "0")}:${String(p.minute).padStart(2, "0")}`;
                return (
                  <div className="row" key={p.vendor}>
                    <div>
                      <div className="row-title psched-title">
                        <VendorIcon vendor={p.vendor} size={16} />
                        <span>{display}</span>
                      </div>
                      <div className="row-desc" style={{ fontVariant: "numeric" }}>
                        {preview}
                      </div>
                      {accounts.length >= p.spread_minutes + 1 && (
                        <div className="hint warn">
                          账号数达到「窗口 + 1」，分钟不够分，部分账号会落在同一分钟。
                        </div>
                      )}
                    </div>
                    <div className="psched">
                      <label className="psched-col">
                        <span className="psched-label">签到时刻</span>
                        <input
                          className="psched-input"
                          type="time"
                          value={hhmm}
                          onChange={(e) => {
                            const v = e.target.value;
                            // 清空/半输入的中间态不写回：type=time 会给出空串。
                            if (!v) return;
                            const [h, m] = v.split(":").map((x) => Number(x));
                            if (!Number.isInteger(h) || h < 0 || h > 23) return;
                            if (!Number.isInteger(m) || m < 0 || m > 59) return;
                            change({
                              ...draft,
                              platform_schedules: draft.platform_schedules.map((x) =>
                                x.vendor === p.vendor ? { ...x, hour: h, minute: m } : x,
                              ),
                            });
                          }}
                        />
                      </label>
                      <label className="psched-col">
                        <span className="psched-label">浮动窗口</span>
                        <span className="psched-unit">
                          <input
                            className="psched-input psched-num"
                            type="number"
                            min={0}
                            max={30}
                            step={1}
                            value={p.spread_minutes}
                            onChange={(e) => {
                              const raw = e.target.value.trim();
                              if (raw === "") return;
                              const n = Number(raw);
                              if (!Number.isInteger(n) || n < 0 || n > 30) return;
                              change({
                                ...draft,
                                platform_schedules: draft.platform_schedules.map((x) =>
                                  x.vendor === p.vendor ? { ...x, spread_minutes: n } : x,
                                ),
                              });
                            }}
                          />
                          分钟
                        </span>
                      </label>
                    </div>
                  </div>
                );
              })}
              <p className="hint psched-foot">
                浮动窗口由同平台账号平分：每个账号各占一段、每天在自己那段里浮动，
                窗口够宽时多账号不会撞在同一分钟；只有一个账号时整段窗口都归它。
              </p>
            </section>
            )}
            </>
          )}

          {active === "phone" &&
            (isPhone ? (
              <>
                <h2 className="settings-group">连接方式</h2>
                <section className="panel">

                <div className="row">
                  <div>
                    <div className="row-title">运行模式</div>
                  </div>
                  <div className="seg">
                    <button
                      className={`seg-item ${draft.mode === "local" ? "active" : ""}`}
                      onClick={() => change({ ...draft, mode: "local" })}
                    >
                      本机模式
                    </button>
                    <button
                      className={`seg-item ${draft.mode === "remote" ? "active" : ""}`}
                      onClick={() => change({ ...draft, mode: "remote" })}
                    >
                      连接电脑
                    </button>
                  </div>
                </div>

                {draft.mode === "remote" &&
                  (client?.paired ? (
                    <>
                      <div className="row">
                        <div>
                          <div className="row-title">已连接</div>
                          <div className="row-desc">
                            {client.server_name ?? "电脑"} · {client.base_url}
                          </div>
                        </div>
                        <button className="btn" onClick={disconnect} disabled={connecting}>
                          {connecting ? "处理中…" : "断开"}
                        </button>
                      </div>
                    </>
                  ) : (
                    <>
                      <div className="field">
                        <label>电脑地址</label>
                        <input
                          value={baseUrl}
                          onChange={(e) => setBaseUrl(e.target.value)}
                          placeholder="192.168.1.5:47821"
                          spellCheck={false}
                        />
                      </div>

                      <div className="field">
                        <label>配对码</label>
                        <input
                          value={code}
                          onChange={(e) => setCode(e.target.value)}
                          placeholder="6 位数字"
                          inputMode="numeric"
                          maxLength={6}
                        />
                        <p className="hint">配对码 5 分钟有效，用过一次就换新码。</p>
                      </div>

                      <button
                        className="btn primary block"
                        onClick={connect}
                        disabled={connecting || !baseUrl.trim() || !code.trim()}
                      >
                        {connecting ? "连接中…" : "连接电脑"}
                      </button>
                    </>
                  ))}
                </section>
              </>
            ) : (
              <>
                <h2 className="settings-group">手机访问</h2>
                <section className="panel">

                <div className="row">
                  <div>
                    <div className="row-title">局域网访问</div>
                  </div>
                  <Switch
                    checked={draft.sync.enabled}
                    onChange={(v) =>
                    change(
                      { ...draft, sync: { ...draft.sync, enabled: v } },
                      v
                        ? undefined
                        : {
                            title: "关闭局域网访问？",
                            message: "关闭后手机将立即无法连接这台电脑。",
                          },
                    )
                  }
                    label="局域网访问"
                  />
                </div>

                {lan?.running ? (
                  <>
                    <div className="row">
                      <div>
                        <div className="row-title">访问地址</div>
                        <div className="row-desc">
                          {lan.url ?? "没取到本机内网地址，检查是否连着 Wi-Fi"}
                        </div>
                      </div>
                      {lan.url && (
                        <button
                          className="btn"
                          onClick={() => {
                            navigator.clipboard?.writeText(lan.url!).then(
                              () => notify("地址已复制", "ok"),
                              () => notify("复制失败，手动抄一下", "warn"),
                            );
                          }}
                        >
                          复制
                        </button>
                      )}
                    </div>

                    <div className="row">
                      <div>
                        <div className="row-title">配对码</div>
                        <div className="row-desc">
                          {`手机上输这 6 位数字即可连接；约 ${Math.max(
                            1,
                            Math.round((lan.code_left_secs || 0) / 60),
                          )} 分钟后换新码，配对过的手机不受影响`}
                        </div>
                      </div>
                      <div className="pin">{lan.code ?? "······"}</div>
                    </div>
                  </>
                ) : (
                  <div className="row">
                    <div className="row-desc">
                      {lan?.enabled
                        ? `服务没起来，端口 ${lan.port} 可能被别的程序占了`
                        : "局域网访问已关闭，打开开关后立即生效"}
                    </div>
                  </div>
                )}

                <div className="row">
                  <div>
                    <div className="row-title">允许手机签到</div>
                  </div>
                  <Switch
                    checked={draft.sync.allow_remote_checkin}
                    onChange={(v) =>
                    change(
                      { ...draft, sync: { ...draft.sync, allow_remote_checkin: v } },
                      v
                        ? undefined
                        : {
                            title: "关闭手机签到？",
                            message: "关闭后手机只能查看账本，不能替你点签到。",
                          },
                    )
                  }
                    label="允许手机签到"
                  />
                </div>
                </section>
              </>
            ))}

          {active === "update" && (
            <>
              <h2 className="settings-group">更新</h2>
              <section className="panel">

              <div className="row">
                <div>
                  <div className="row-title">启动时检查更新</div>
                </div>
                <Switch
                  checked={draft.update.enabled}
                  onChange={(v) => change({ ...draft, update: { ...draft.update, enabled: v } })}
                  label="自动检查"
                />
              </div>

              <div className="row">
                <div>
                  <div className="row-title">更新来源</div>
                  <div className="row-desc">
                    {draft.update.source === "github" ? (
                      <span className="addr-text">
                        https://github.com/Yi-One1/PointHub/releases/latest
                      </span>
                    ) : editingMirror ? (
                      <input
                        className="addr-input"
                        autoFocus
                        value={draft.update.mirror}
                        onChange={(e) => patchMirror(e.target.value)}
                        onBlur={() => setEditingMirror(false)}
                        onKeyDown={(e) => {
                          if (e.key === "Enter") setEditingMirror(false);
                        }}
                        placeholder="https://ghfast.top/"
                        spellCheck={false}
                      />
                    ) : (
                      <button
                        className="addr-link"
                        onClick={() => setEditingMirror(true)}
                        title="点击修改镜像地址"
                      >
                        {draft.update.mirror || "点此填写镜像地址"}
                      </button>
                    )}
                  </div>
                </div>
                <div className="seg">
                  <button
                    className={`seg-item ${draft.update.source === "github" ? "active" : ""}`}
                    onClick={() => change({ ...draft, update: { ...draft.update, source: "github" } })}
                  >
                    GitHub
                  </button>
                  <button
                    className={`seg-item ${draft.update.source === "mirror" ? "active" : ""}`}
                    onClick={() => change({ ...draft, update: { ...draft.update, source: "mirror" } })}
                  >
                    镜像
                  </button>
                </div>
              </div>

              <div className="row">
                <div>
                  <div className="row-title">检查最新版本</div>
                  <div className="row-desc">
                    {checkingUpdate
                      ? "正在查询…"
                      : update === null
                        ? "点右侧按钮查询发布记录"
                        : update.latest
                          ? `发现 v${update.latest.version}`
                          : "已是最新版本"}
                  </div>
                  {update?.latest && (
                    <div className="row-desc">
                      {update.latest.asset
                        ? `安装包：${update.latest.asset.name}`
                        : "这个版本没有本平台的安装包，请用「手动下载」"}
                    </div>
                  )}
                  {update?.latest && installForm === "installed" && isSetupAsset && (
                    <div className="row-desc">
                      安装版点「更新」后会自动下载、静默安装并重新打开，不再弹出安装向导。
                    </div>
                  )}
                  {update?.latest && installForm === "preview" && (
                    <div className="row-desc">
                      当前是预览版，不会自动覆盖安装；下载后用「运行安装包」按提示安装。
                    </div>
                  )}
                  {update?.latest && installForm === "portable" && (
                    <div className="row-desc">
                      当前是便携版，不会自动覆盖安装；下载后用「运行安装包」按提示安装。
                    </div>
                  )}
                  {updateMsg && <div className="row-desc">{updateMsg}</div>}
                </div>
                <div style={{ display: "flex", gap: 8, flexShrink: 0 }}>
                  <button
                    className="btn"
                    onClick={() =>
                      api.updateOpenPage().catch((e) => notify(String(e), "warn"))
                    }
                  >
                    手动下载
                  </button>
                  {update?.latest ? (
                    <button
                      className="btn primary"
                      onClick={applyUpdate}
                      disabled={applying || !update.latest.asset}
                      title={update.latest.asset ? undefined : "这个版本没有本平台的安装包"}
                    >
                      {applying ? "更新中…" : "更新"}
                    </button>
                  ) : (
                    <button
                      className="btn primary"
                      onClick={onCheckUpdate}
                      disabled={checkingUpdate}
                    >
                      {checkingUpdate ? "查询中…" : "检查"}
                    </button>
                  )}
                </div>
              </div>

              {(applying || progress) && (
                <div className="row row-block">
                  <div className="row-title">
                    正在下载{update?.latest ? ` v${update.latest.version}` : "更新"}
                  </div>
                  <div className="update-progress">
                    <div className="update-progress-track">
                      <div
                        className={`update-progress-fill${
                          progress?.percent == null ? " is-indeterminate" : ""
                        }`}
                        style={
                          progress?.percent == null
                            ? undefined
                            : { width: `${progress.percent}%` }
                        }
                      />
                    </div>
                    <div className="update-progress-meta">
                      {progress?.percent != null
                        ? `${progress.percent}% · ${formatBytes(progress.downloaded)}${
                            progress.total
                              ? ` / ${formatBytes(progress.total)}`
                              : ""
                          }`
                        : "正在连接更新源…"}
                    </div>
                  </div>
                </div>
              )}

              {installerPath && (
                <div className="row row-block">
                  <div className="row-title">安装包已下载</div>
                  <div className="row-desc mono" title={installerPath}>
                    {installerPath}
                  </div>
                  <div style={{ display: "flex", gap: 8, marginTop: 8 }}>
                    <button
                      className="btn primary"
                      onClick={runInstaller}
                      disabled={runningInstaller}
                    >
                      {runningInstaller ? "启动中…" : "运行安装包"}
                    </button>
                  </div>
                </div>
              )}

              {update?.latest && update.latest.notes.trim() !== "" && (
                <div className="row row-block">
                  <div className="row-title">更新内容</div>
                  <div className="update-notes">
                    <ReleaseNotes notes={update.latest.notes} />
                  </div>
                </div>
              )}
              </section>
            </>
          )}

          {active === "data" && (
            <>
              <h2 className="settings-group">数据位置</h2>
              <section className="panel">
                <div className="row" id="settings-data-location">
                  <div>
                    <div className="row-title">数据目录</div>
                    <div className="row-desc">重启后生效，并自动清理旧目录</div>
                  </div>
                  <div className="dir-picker">
                    <span className="dir-path" title={view.data_dir}>
                      {view.data_dir}
                    </span>
                    <button className="btn" onClick={pickDataDir}>
                      更改
                    </button>
                  </div>
                </div>
              </section>

              <h2 className="settings-group">安全</h2>
              <section className="panel">
                <div className="row">
                  <div>
                    <div className="row-title">数据只在本机</div>
                    <div className="row-desc">
                      账号、凭据与历史只保存在这台设备，不上传任何服务器。
                    </div>
                  </div>
                  <span className="tag tag-ok">仅本机</span>
                </div>

                <div className="row">
                  <div>
                    <div className="row-title">凭据保护</div>
                  <div className="row-desc">
                    {isPhone
                      ? `${view.vault_kind}，卸载或清除数据后需重新导入`
                      : `${view.vault_kind}，绑定当前 Windows 用户；换机后需重新导入`}
                  </div>
                </div>
                <span className="tag tag-ok">已加密</span>
              </div>
              </section>
            </>
          )}

          {active === "about" && (
            <>
              <h2 className="settings-group">平台能力</h2>
              <section className="panel">
                <table className="cap-table">
                  <thead>
                    <tr>
                      <th>平台</th>
                      <th>签到</th>
                      <th>余额</th>
                      <th>令牌续期</th>
                      <th>派对活动</th>
                      <th>验证状态</th>
                    </tr>
                  </thead>
                  <tbody>
                    {view.platforms.map((p) => (
                      <tr key={p.vendor}>
                        <td className="cap-vendor">
                          <VendorIcon vendor={p.vendor} size={15} />
                          {p.display}
                        </td>
                        <td>{yes(p.checkin)}</td>
                        <td>{yes(p.balance)}</td>
                        <td>{yes(p.token_refresh)}</td>
                        <td>{yes(p.travel)}</td>
                        <td>
                          {p.verified ? (
                            <span className="tag tag-ok">已实机验证</span>
                          ) : (
                            <span className="tag tag-muted">待实测</span>
                          )}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </section>

              <h2 className="settings-group">关于</h2>
              <section className="panel">
                <div className="row">
                  <div>
                    <div className="row-title">积分枢纽 PointHub v{view.version}</div>
                    <div className="row-desc">
                      使用非公开接口，可能因平台改版失效；请仅管理本人持有的账号。
                    </div>
                  </div>
                </div>
                <div className="row">
                  <div>
                    <div className="row-title">作者</div>
                    <div className="row-desc">毅One</div>
                  </div>
                </div>
                <div className="row">
                  <div>
                    <div className="row-title">GitHub 仓库</div>
                    <div className="row-desc">Yi-One1/PointHub</div>
                  </div>
                  <button
                    className="btn"
                    onClick={() =>
                      api.openProjectLink("repo").catch((e) => notify(String(e), "warn"))
                    }
                  >
                    打开仓库
                  </button>
                </div>
                <div className="row">
                  <div>
                    <div className="row-title">问题反馈</div>
                    <div className="row-desc">遇到问题或有建议，到 GitHub Issues 反馈</div>
                  </div>
                  <button
                    className="btn"
                    onClick={() =>
                      api.openProjectLink("issues").catch((e) => notify(String(e), "warn"))
                    }
                  >
                    打开 Issues
                  </button>
                </div>
                <div className="row">
                  <div>
                    <div className="row-title">开源许可</div>
                    <div className="row-desc">MIT License</div>
                  </div>
                </div>
              </section>
            </>
          )}
        </section>
      </div>

      {pending && (
        <Modal title={pending.title} onClose={() => setPending(null)}>
          <p className="modal-text">{pending.message}</p>
          <div className="modal-actions">
            <button className="btn" onClick={() => setPending(null)}>
              取消
            </button>
            <button
              className="btn primary"
              onClick={() => {
                const run = pending.run;
                setPending(null);
                run();
              }}
            >
              {pending.confirmText}
            </button>
          </div>
        </Modal>
      )}
    </div>
  );
}

function yes(b: boolean) {
  return b ? "支持" : "—";
}
