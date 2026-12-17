import { useEffect, useState } from "react";
import { BRAND_ICON } from "./assets";

/// 是否运行在 Tauri 里。纯浏览器预览没有窗口 API，按钮要藏起来而不是变成死按钮。
function inTauri(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

/// 自绘标题栏：拖拽区 + 最小化 / 最大化 / 关闭。
///
/// 主窗口已关闭系统边框（`decorations: false`），这一条同时承担窗口拖动与按钮；
/// 颜色全部取自主题变量，切换深浅色时与界面一起变化。
export function TitleBar({
  title,
  version,
  updateVersion,
  updateCanApply = false,
  updateBusy = false,
  updatePercent = null,
  onOpenUpdate,
  onApplyUpdate,
}: {
  title: string;
  version?: string;
  /** 已发现的新版本号；null/空时不显示更新胶囊 */
  updateVersion?: string | null;
  /** 该版本是否有本平台安装包；没有时更新按钮置灰 */
  updateCanApply?: boolean;
  updateBusy?: boolean;
  updatePercent?: number | null;
  onOpenUpdate?: () => void;
  onApplyUpdate?: () => void;
}) {
  const tauri = inTauri();
  const [maximized, setMaximized] = useState(false);

  useEffect(() => {
    if (!tauri) return;
    let alive = true;
    let unlisten: (() => void) | undefined;
    (async () => {
      try {
        const { getCurrentWindow } = await import("@tauri-apps/api/window");
        const win = getCurrentWindow();
        const sync = async () => {
          try {
            const m = await win.isMaximized();
            if (alive) setMaximized(m);
          } catch {
            /* 移动端没有最大化概念 */
          }
        };
        await sync();
        const un = await win.onResized(() => void sync());
        if (alive) unlisten = un;
        else un();
      } catch {
        /* 没有窗口 API 时保持普通标题栏 */
      }
    })();
    return () => {
      alive = false;
      unlisten?.();
    };
  }, [tauri]);

  const act = async (action: "minimize" | "toggleMaximize" | "close") => {
    if (!tauri) return;
    try {
      const { getCurrentWindow } = await import("@tauri-apps/api/window");
      const win = getCurrentWindow();
      if (action === "minimize") await win.minimize();
      else if (action === "toggleMaximize") await win.toggleMaximize();
      else await win.close();
    } catch {
      /* 窗口操作失败不打扰用户 */
    }
  };

  return (
    <header className="titlebar">
      <div className="tb-drag" data-tauri-drag-region>
        <img className="tb-logo" src={BRAND_ICON} alt="" aria-hidden="true" />
        <span className="tb-title">
          {title}
          {version ? <span className="tb-ver">v{version}</span> : null}
        </span>
      </div>
      {updateVersion && (
        <div className="tb-update">
          <button
            type="button"
            className="tb-update-pill"
            title={`发现新版本 v${updateVersion}，点击查看更新内容`}
            onClick={onOpenUpdate}
          >
            新版本 v{updateVersion}
          </button>
          <button
            type="button"
            className="tb-update-btn"
            title={
              updateCanApply
                ? "下载并安装更新"
                : "这个版本没有本平台的安装包，点击左侧提示查看详情"
            }
            onClick={onApplyUpdate}
            disabled={updateBusy || !updateCanApply}
          >
            {updateBusy
              ? updatePercent != null
                ? `更新中 ${updatePercent}%`
                : "更新中…"
              : "更新"}
          </button>
        </div>
      )}
      <div
        className="tb-drag tb-drag-fill"
        data-tauri-drag-region
        aria-hidden="true"
      />
      {tauri && (
        <div className="tb-controls">
          <button
            className="tb-btn"
            title="最小化"
            aria-label="最小化"
            onClick={() => void act("minimize")}
          >
            <svg viewBox="0 0 10 10" aria-hidden="true">
              <path d="M2 5h6" />
            </svg>
          </button>
          <button
            className="tb-btn"
            title={maximized ? "还原" : "最大化"}
            aria-label={maximized ? "还原" : "最大化"}
            onClick={() => void act("toggleMaximize")}
          >
            {maximized ? (
              <svg viewBox="0 0 10 10" aria-hidden="true">
                {/* 还原：后面一个方框 + 前面一个错位方框，与 Windows 习惯一致 */}
                <path d="M3.4 3.4V1.8h4.4v4.4H6.2" />
                <path d="M1.8 3.4h4.4v4.4H1.8z" />
              </svg>
            ) : (
              <svg viewBox="0 0 10 10" aria-hidden="true">
                <path d="M2.2 2.2h5.6v5.6H2.2z" />
              </svg>
            )}
          </button>
          <button
            className="tb-btn close"
            title="关闭"
            aria-label="关闭"
            onClick={() => void act("close")}
          >
            <svg viewBox="0 0 10 10" aria-hidden="true">
              <path d="M2.5 2.5l5 5M7.5 2.5l-5 5" />
            </svg>
          </button>
        </div>
      )}
    </header>
  );
}
