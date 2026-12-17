//! 积分枢纽 PointHub —— 桌面端 / 移动端共用的外壳。
//!
//! 这一层只做三件事：把引擎装进状态、把能力暴露成命令、把窗口摆好。
//! 业务判断一律在 `ph-engine` 里，这里不写「签到该怎么重试」这类逻辑。
//!
//! **平台差异集中在这里**：托盘、悬浮球、开机自启只有桌面有；
//! 安卓没有「关窗口到托盘」这个概念。用 `cfg(desktop)` / `cfg(mobile)`
//! 显式分叉，而不是靠运行时判断——编不过就早点暴露，别等到用户手机上白屏。

pub mod browser_login;
pub mod client_app;
pub mod lan;
pub mod firewall;
pub mod commands;
pub mod login;
pub mod ops;
pub mod web_login;
/// 应用内授权窗口：一次登录同时拿令牌与网页会话（仅桌面）。
#[cfg(desktop)]
pub mod auth_window;
#[cfg(target_os = "android")]
pub mod android_worker;
#[cfg(target_os = "android")]
pub mod android_apk;
#[cfg(target_os = "android")]
pub mod android_vault;
#[cfg(all(desktop, windows))]
pub mod purge;

#[cfg_attr(mobile, allow(unused_imports))]
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
#[cfg_attr(mobile, allow(unused_imports))]
use tauri::Manager;

use ph_engine::Engine;
use serde::{Deserialize, Serialize};

/// 主窗口顶层页面的标识（只在本次运行内记忆；进程重启回到 overview）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MainPage {
    #[default]
    Overview,
    Accounts,
    Trends,
    Usage,
}

/// 关闭到托盘时所在的界面：顶层页面 + 设置是否打开。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MainViewState {
    pub page: MainPage,
    pub settings_open: bool,
}

/// 重建主窗口时把上次页面带在 URL 上，前端首帧直接画出正确页面，不先闪总览。
#[cfg(desktop)]
fn main_view_path(view: &MainViewState) -> String {
    if view.page == MainPage::Overview && !view.settings_open {
        return "index.html".into();
    }
    let page = match view.page {
        MainPage::Overview => "overview",
        MainPage::Accounts => "accounts",
        MainPage::Trends => "trends",
        MainPage::Usage => "usage",
    };
    format!(
        "index.html?page={page}&settings={}",
        if view.settings_open { 1 } else { 0 }
    )
}

/// 全局状态。
///
/// 为什么不把 settings 也放进 tokio 锁：窗口关闭事件是同步回调，
/// 那里 `await` 不了。用原子标志单独承载「关闭时是隐藏到托盘还是退出」，
/// 是这一层唯一允许的冗余。
pub struct AppState {
    pub engine: tokio::sync::Mutex<Engine>,
    /// 远程模式下的客户端（配对信息 + HTTP 调用）。
    pub client: tokio::sync::Mutex<ph_client::Client>,
    /// 数据目录。发布版没有控制台，诊断信息要落到这里的 `logs/`。
    pub data_dir: std::path::PathBuf,
    pub minimize_to_tray: AtomicBool,
    /// 托盘左键单击 / 双击是否打开软件界面；设置里可改，改完立刻生效。
    pub tray_single_open: AtomicBool,
    pub tray_double_open: AtomicBool,
    /// 关闭到托盘时所在的页面（只在本次运行内保留，重启回总览）。
    pub last_view: std::sync::Mutex<MainViewState>,
    /// 主窗口刚因为「隐藏到托盘」被主动销毁：Tauri 在所有窗口销毁时会请求退出，
    /// 这个标记用来区分「主动隐藏」和「用户真的要退出程序」。
    pub tray_destroying_main: AtomicBool,
    /// 这次启动是否静默进托盘（开机自启 + 设置里打开了「启动时最小化」）。
    ///
    /// 在 setup 里一次性算好：窗口要不要弹出来，必须在建窗之后、跑任何网络任务之前
    /// 就有答案。
    pub launch_hidden: bool,
    pub ball_enabled: AtomicBool,
    /// 局域网服务开关与端口（从设置里同步过来，供同步上下文的 setup 读取）。
    pub sync_enabled: AtomicBool,
    pub sync_port: std::sync::atomic::AtomicU16,
    /// 运行中的局域网服务；未启动时为 None。
    pub lan: std::sync::Mutex<Option<Arc<lan::LanCtx>>>,
    /// 启动补明细是否正在后台跑。`bootstrap` 会被界面反复调用（含事件触发的
    /// 那次），没有这个闸门就会叠出一堆相同请求（D47）。
    pub boot_refreshing: AtomicBool,
}

pub type SharedState = Arc<AppState>;

/// 安卓上的数据目录。
///
/// 必须问系统要（`app_data_dir()` 返回应用私有目录）。早期版本写死了
/// `/data/data/com.pointhub.app/files`——包名其实是 `cn.pointhub.desktop`，
/// 目录建不出来，`Engine::open` 失败后直接 `exit(1)`，表现就是**一打开就闪退**。
fn mobile_data_dir(app: &tauri::AppHandle) -> Option<std::path::PathBuf> {
    #[cfg(mobile)]
    {
        return app.path().app_data_dir().ok();
    }
    #[cfg(desktop)]
    {
        let _ = app;
        None
    }
}

// 这个宏负责生成 `Java_..._Rust_onCreate` 之类的 JNI 导出。
// 少了它，so 能加载但找不到入口，安卓一启动就是 UnsatisfiedLinkError。
#[cfg_attr(mobile, tauri::mobile_entry_point)]
#[cfg_attr(mobile, allow(unused_variables))]
pub fn run() {
    // 安装完成后：由安装包钩子带参数启动本 exe，给当前安装路径补防火墙放行规则。
    // 已放行时直接返回，原地升级不会重复弹 UAC。
    #[cfg(all(desktop, windows))]
    if std::env::args().any(|a| a == "--firewall-install") {
        let quiet = std::env::args().any(|a| a == "--quiet");
        // `--elevated` 表示本进程就是被提权拉起来的那个，直接执行、避免二次 UAC。
        let elevated = std::env::args().any(|a| a == "--elevated");
        std::process::exit(match firewall::install(quiet, elevated) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("{e}");
                1
            }
        });
    }

    // 卸载清理：安装包钩子会在删程序文件前带参数启动本 exe。
    // 必须在 Engine::open 之前退出，否则打开引擎会重新创建数据目录。
    #[cfg(all(desktop, windows))]
    if let Some(mode) = purge_mode_arg() {
        // 静默卸载没有交互界面，无法弹 UAC 清理防火墙规则。
        let quiet = std::env::args().any(|a| a == "--quiet");
        let elevated = std::env::args().any(|a| a == "--elevated");
        std::process::exit(purge::run(mode, quiet, elevated));
    }

    #[allow(unused_mut)]
    let mut builder = tauri::Builder::default();

    // 单实例插件必须最先注册：第二次启动时把已有窗口唤到前台，本进程随后退出。
    #[cfg(desktop)]
    {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            bring_main_window(app);
        }));
    }

    let mut builder = builder
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            commands::bootstrap,
            commands::current_state,
            commands::refresh_all,
            commands::checkin,
            commands::open_client_checkin,
            commands::travel,
            commands::local_import_scan,
            commands::local_import,
            commands::confirm_reimport,
            commands::browser_login,
            commands::remove_account,
            commands::rename_account,
            commands::credit_days,
            commands::credit_first_change,
            commands::credit_year_months,
            commands::credit_scope_days,
            commands::credit_scope_months,
            commands::credit_scope_both,
            commands::usage_detail,
            web_login::web_login,
            web_login::web_login_new,
            commands::set_account_enabled,
            commands::save_settings,
            commands::set_platform_order,
            commands::set_account_order,
            commands::default_settings,
            commands::open_data_dir,
            commands::relocate_data,
            commands::reset_data_dir,
            commands::default_data_dir,
            commands::pick_data_dir,
            commands::set_ball,
            commands::set_ball_expanded,
            commands::set_ball_account,
            commands::show_main,
            commands::set_main_view,
            commands::resume_main_view,
            commands::quit_app,
            commands::lan_info,
            commands::client_status,
            commands::client_pair,
            commands::client_unpair,
            commands::update_check,
            commands::update_apply,
            commands::update_run_installer,
            commands::update_open_page,
            commands::open_project_link,
        ])
        .setup(|app| {
            // 数据目录：命令行指定 > 安卓应用私有目录 > 各平台默认。
            // 引擎放在这里建，是因为安卓的目录只有拿到 AppHandle 才问得到。
            let engine = match Engine::open(data_dir_arg().or_else(|| mobile_data_dir(app.handle()))) {
                Ok(e) => e,
                Err(e) => {
                    let msg = format!("数据目录初始化失败：{}", e.user_message());
                    eprintln!("{msg}");
                    return Err(msg.into());
                }
            };
            // 上次换过数据目录的话，现在引擎已经在新目录上，可以安全清理旧目录了。
            if let Some(report) = ph_store::locate::run_pending_cleanup(engine.data_dir()) {
                if !report.failed.is_empty() {
                    eprintln!(
                        "旧数据目录有 {} 项未能删除，将在下次启动时重试",
                        report.failed.len()
                    );
                }
            }
            let state: SharedState = Arc::new(AppState {
                data_dir: engine.data_dir().to_path_buf(),
                minimize_to_tray: AtomicBool::new(engine.settings().minimize_to_tray),
                tray_single_open: AtomicBool::new(
                    engine.settings().tray_single_click == ph_core::TrayAction::Open,
                ),
                tray_double_open: AtomicBool::new(
                    engine.settings().tray_double_click == ph_core::TrayAction::Open,
                ),
                last_view: std::sync::Mutex::new(MainViewState::default()),
                tray_destroying_main: AtomicBool::new(false),
                // 只有「开机自启那一次」且开关打开时才不弹窗口；手动双击永远出窗口。
                launch_hidden: engine.settings().launch_without_window(is_autostart_launch()),
                // 移动端没有悬浮球，标志位保留但不起作用。
                ball_enabled: AtomicBool::new(engine.settings().ball.enabled),
                sync_enabled: AtomicBool::new(engine.settings().sync.enabled),
                sync_port: std::sync::atomic::AtomicU16::new(engine.settings().sync.port),
                lan: std::sync::Mutex::new(None),
                boot_refreshing: AtomicBool::new(false),
                client: match ph_client::Client::open(engine.data_dir()) {
                    Ok(c) => tokio::sync::Mutex::new(c),
                    Err(e) => {
                        return Err(format!("客户端配对信息初始化失败：{}", e.user_message()).into())
                    }
                },
                engine: tokio::sync::Mutex::new(engine),
            });
            let data_dir_for_icons = state.data_dir.clone();
            app.manage(state);
            ops::log(
                app.handle(),
                format!("软件已启动 v{}", env!("CARGO_PKG_VERSION")),
            );

            // 快捷方式沿用安装包的 `PointHub.lnk`，首次启动改名成中文；
            // 先改名再刷新图标，新名字的 .lnk 才会进入刷新列表。
            #[cfg(desktop)]
            migrate_shortcut_names(app.handle());

            // 覆盖升级后桌面图标可能还停在旧版本（Explorer 缓存 .lnk 图标）。
            // 放在 manage 之后执行：路径取自真实数据目录，失败也不影响启动。
            #[cfg(desktop)]
            refresh_shortcut_icons(&data_dir_for_icons);

            // 双端都要：发现新版本发一条系统通知，不自动安装。
            spawn_update_check(app.handle().clone());

            // 安卓没有常驻调度循环：打开 App 时补一次今天漏掉的签到（D17）。
            #[cfg(mobile)]
            spawn_mobile_catchup(app.handle().clone());

            #[cfg(desktop)]
            {
                // 窗口/任务栏图标固定取 icons/icon.png，不依赖 codegen 的挑选规则；
                // include_bytes! 也让 cargo 在图标变化时必然重编。
                if let Some(window) = app.get_webview_window("main") {
                    apply_main_window_icon(&window);
                }

                build_tray(app.handle())?;
                // 主窗口要不要弹出来，由这里决定（tauri.conf.json 里 visible=false）：
                // 静默启动时只留托盘，其余情况立即显示。放在建托盘之后，
                // 保证「不显示窗口」时用户仍有入口，不会变成没有界面的进程。
                if app.state::<SharedState>().launch_hidden {
                    eprintln!("开机自启：按设置静默进入托盘，界面从托盘图标打开");
                    ops::log(app.handle(), "开机自启：按设置静默进入托盘");
                } else if let Some(window) = app.get_webview_window("main") {
                    let _ = window.show();
                }
                if app.state::<SharedState>().ball_enabled.load(Ordering::Relaxed) {
                    if let Err(e) = open_ball(app.handle()) {
                        // 悬浮球失败不能拖垮主窗口。
                        eprintln!("悬浮球创建失败（不影响主窗口）：{e}");
                        ops::log(app.handle(), format!("悬浮球创建失败：{e}"));
                    }
                }
                sync_autostart(app.handle());
                spawn_scheduler(app.handle().clone());
                spawn_auto_refresh(app.handle().clone());
                spawn_web_keepalive(app.handle().clone());

                // 局域网服务：手机和电脑同一个 Wi-Fi 时，手机浏览器就能看账本。
                if app.state::<SharedState>().sync_enabled.load(Ordering::Relaxed) {
                    match lan::start(app.handle().clone()) {
                        Ok(ctx) => {
                            if let Ok(mut slot) = app.state::<SharedState>().lan.lock() {
                                *slot = Some(ctx);
                            }
                        }
                        Err(e) => eprintln!("局域网服务未启动：{e}"),
                    }
                }

                // 调试入口：`--login <平台>` 启动即发起授权。
                // 界面自动化要按坐标点按钮，窗口位置一变就会点空；直接给个入口，
                // 排查「授权到底卡在哪一步」时不必先跟坐标较劲。
                // 走哪条路必须与导入面板一致：除豆包外四个平台都是应用内窗口，不能还指回系统浏览器。
                if let Some(v) = login_arg() {
                    #[cfg(desktop)]
                    if matches!(
                        v,
                        ph_core::Vendor::TraeCn
                            | ph_core::Vendor::QoderCn
                            | ph_core::Vendor::HuaweiCodeArts
                            | ph_core::Vendor::WorkBuddy
                    ) {
                        if let Err(e) = auth_window::start(app.handle().clone(), v) {
                            eprintln!("打开应用内登录窗口失败：{e}");
                        }
                    } else if let Err(e) = browser_login::start(app.handle().clone(), v) {
                        eprintln!("打开浏览器登录失败：{e}");
                    }
                    #[cfg(mobile)]
                    if let Err(e) = browser_login::start(app.handle().clone(), v) {
                        eprintln!("打开浏览器登录失败：{e}");
                    }
                }
            }
            Ok(())
        });

    #[cfg(desktop)]
    {
        builder = builder
            .plugin(tauri_plugin_autostart::init(
                tauri_plugin_autostart::MacosLauncher::LaunchAgent,
                Some(vec!["--autostart"]),
            ))
            .on_window_event(|window, event| {
                if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                    let state = window.state::<SharedState>();
                    if window.label() == "main" {
                        if state.minimize_to_tray.load(Ordering::Relaxed) {
                            ops::log(window.app_handle(), "关闭窗口：隐藏到托盘");
                            api.prevent_close();
                            // 隐藏到托盘时销毁主窗口的 WebView2，释放它占用的渲染进程与内存；
                            // 重新打开软件界面时由 `bring_main_window` 按需重建窗口。
                            // 如果此时没有悬浮球窗口，所有窗口销毁会触发 Tauri 退出请求，
                            // 由下面的 `tray_destroying_main` 标记拦下，只隐藏不退出。
                            state.tray_destroying_main.store(true, Ordering::Relaxed);
                            let _ = window.destroy();
                        } else {
                            ops::log(window.app_handle(), "关闭窗口：退出程序");
                        }
                    }
                }
            });
    }

    let app = builder
        .build(tauri::generate_context!())
        .expect("Tauri 启动失败");
    app.run(|_app_handle, event| {
        if matches!(&event, tauri::RunEvent::Exit) {
            ops::log(_app_handle, "软件已退出");
        }
        #[cfg(desktop)]
        if let tauri::RunEvent::ExitRequested { api, code: None, .. } = event {
            // 主窗口隐藏到托盘后会销毁窗口；没有悬浮球时这是最后一个窗口，
            // Tauri 会以 code=None 请求退出，这里拦下，让托盘与后台任务继续运行。
            let state = _app_handle.state::<SharedState>();
            if state.tray_destroying_main.swap(false, Ordering::Relaxed) {
                api.prevent_exit();
            }
        }
        #[cfg(not(desktop))]
        let _ = event;
    });
}

// ------------------------------------------------------------------ 启动参数

/// 解析 `--data-dir <路径>` / `--data-dir=<路径>`。
///
/// 用途有两个：便携版把数据放在自己旁边，以及开发时用演示数据看界面——
/// 不必为了看一眼截图去动用户真正的数据目录。
fn data_dir_arg() -> Option<std::path::PathBuf> {
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        if a == "--data-dir" {
            return it.next().map(std::path::PathBuf::from);
        }
        if let Some(rest) = a.strip_prefix("--data-dir=") {
            if !rest.trim().is_empty() {
                return Some(std::path::PathBuf::from(rest));
            }
        }
    }
    None
}

/// 这次启动是不是开机自启拉起来的。
///
/// 自启插件在注册时带了 `--autostart`（见 `tauri_plugin_autostart::init`），
/// 用它区分「开机自启」和「用户手动双击」——「启动时最小化」只对前者生效。
/// 移动端没有自启参数，恒为 false。
fn is_autostart_launch() -> bool {
    std::env::args().any(|a| a == "--autostart")
}

/// 安装包按 `productName` 创建的快捷方式名。
#[cfg(all(desktop, windows))]
const SHORTCUT_INSTALL_NAME: &str = "PointHub.lnk";

/// 用户可见的快捷方式文件名。首次启动时把上面的旧名迁移成它。
///
/// 不直接把 `productName` 改成中文：它还决定安装目录、卸载注册表项和
/// `HKCU\Software\pointhub\PointHub` 里的安装路径记录（无感更新靠它），
/// 改中文名会让旧安装无法原地升级。只在快捷方式这一层改名，内部产品名不动。
#[cfg(all(desktop, windows))]
const SHORTCUT_NAME: &str = "积分枢纽PointHub.lnk";

/// 把安装包创建的 `PointHub.lnk` 迁移成中文名。
///
/// 三处都覆盖：当前用户桌面（可能被重定向到别的盘）、公共桌面、开始菜单。
#[cfg(all(desktop, windows))]
fn migrate_shortcut_names(app: &tauri::AppHandle) {
    let mut dirs = Vec::new();
    if let Ok(d) = app.path().desktop_dir() {
        dirs.push(d);
    }
    if let Ok(public) = std::env::var("PUBLIC") {
        if !public.trim().is_empty() {
            dirs.push(std::path::Path::new(&public).join("Desktop"));
        }
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        if !appdata.trim().is_empty() {
            dirs.push(
                std::path::Path::new(&appdata)
                    .join("Microsoft")
                    .join("Windows")
                    .join("Start Menu")
                    .join("Programs"),
            );
        }
    }
    for dir in dirs {
        rename_shortcut_in(&dir);
    }
}

#[cfg(all(desktop, not(windows)))]
fn migrate_shortcut_names(_: &tauri::AppHandle) {}

/// 单条迁移：只处理确实指向 PointHub 程序的快捷方式。
///
/// 用户可能把别的入口（例如一键预览脚本）也命名为 `PointHub.lnk`，不能只看文件名
/// 就改名或删除。旧名存在、新名不存在 → 改名；新名也是 PointHub → 删掉重复的旧名。
/// 覆盖升级时安装包会再建一个 `PointHub.lnk`，不删就会在桌面留下两个入口。
#[cfg(all(desktop, windows))]
fn rename_shortcut_in(dir: &std::path::Path) -> bool {
    let old = dir.join(SHORTCUT_INSTALL_NAME);
    let new = dir.join(SHORTCUT_NAME);
    if !old.is_file() || !shortcut_is_pointhub(&old) {
        return false;
    }
    if new.exists() {
        // 只有新名也确实指向 PointHub 才把旧名当重复项删掉；新名若是用户自己
        // 的同名文件，旧快捷方式留着不动。
        if shortcut_is_pointhub(&new) {
            let _ = std::fs::remove_file(&old);
        }
        return false;
    }
    std::fs::rename(&old, &new).is_ok()
}

/// `.lnk` 二进制里的目标路径可能是 ANSI 或 UTF-16LE，两种都查一遍 `pointhub.exe`。
#[cfg(all(desktop, windows))]
pub(crate) fn shortcut_is_pointhub(path: &std::path::Path) -> bool {
    let Ok(bytes) = std::fs::read(path) else {
        return false;
    };
    let ascii = b"pointhub.exe";
    if bytes
        .windows(ascii.len())
        .any(|w| w.eq_ignore_ascii_case(ascii))
    {
        return true;
    }
    let utf16: Vec<u8> = ascii.iter().flat_map(|b| [*b, 0]).collect();
    bytes
        .windows(utf16.len())
        .any(|w| w.eq_ignore_ascii_case(&utf16))
}

/// 覆盖升级后 Explorer 会继续用旧的 `.lnk` 图标缓存，桌面看起来还是上个版本。
/// 版本变化时通知 shell 重读这几个快捷方式；每个版本只做一次，避免每次启动闪图标。
#[cfg(all(desktop, windows))]
fn refresh_shortcut_icons(data_dir: &std::path::Path) {
    let marker = data_dir.join(".icons-version");
    let current = env!("CARGO_PKG_VERSION");
    if std::fs::read_to_string(&marker).ok().as_deref() == Some(current) {
        return;
    }

    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::{
        SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNE_UPDATEITEM, SHCNF_IDLIST, SHCNF_PATHW,
    };

    for p in shortcut_paths() {
        if !p.exists() {
            continue;
        }
        let wide: Vec<u16> = p.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        // SAFETY: 宽字符串以 NUL 结尾，且在调用期间保持有效。
        unsafe {
            SHChangeNotify(
                SHCNE_UPDATEITEM as i32,
                SHCNF_PATHW,
                wide.as_ptr().cast(),
                std::ptr::null(),
            )
        };
    }
    // 再通知一次关联变更：部分系统只认这条路径。
    unsafe {
        SHChangeNotify(
            SHCNE_ASSOCCHANGED as i32,
            SHCNF_IDLIST,
            std::ptr::null(),
            std::ptr::null(),
        )
    };

    let _ = std::fs::write(marker, current);
}

/// 其它桌面平台没有这个问题，保留空实现让调用点不用加 cfg。
#[cfg(all(desktop, not(windows)))]
fn refresh_shortcut_icons(_: &std::path::Path) {}

#[cfg(all(desktop, windows))]
fn shortcut_paths() -> Vec<std::path::PathBuf> {
    shortcut_paths_from(
        std::env::var("USERPROFILE").unwrap_or_default(),
        std::env::var("PUBLIC").unwrap_or_default(),
        std::env::var("APPDATA").unwrap_or_default(),
    )
}

/// 桌面（当前用户 / 公共）+ 开始菜单，三处都是安装包会创建的位置。
#[cfg(all(desktop, windows))]
fn shortcut_paths_from(user: String, public: String, appdata: String) -> Vec<std::path::PathBuf> {
    let p = std::path::Path::new;
    vec![
        p(&user).join("Desktop").join(SHORTCUT_NAME),
        p(&public).join("Desktop").join(SHORTCUT_NAME),
        p(&appdata)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
            .join(SHORTCUT_NAME),
    ]
}

/// 解析卸载清理参数：`--purge-data` 删账号数据，`--purge-app` 只删应用痕迹。
#[cfg(all(desktop, windows))]
fn purge_mode_arg() -> Option<purge::Mode> {
    for a in std::env::args().skip(1) {
        match a.as_str() {
            "--purge-data" => return Some(purge::Mode::Data),
            "--purge-app" => return Some(purge::Mode::AppOnly),
            _ => {}
        }
    }
    None
}

/// 解析 `--login <平台>`：启动后立刻打开该平台的登录窗口。
///
/// 只在桌面端有意义（安卓没有多窗口），值不合法时静默忽略，
/// 免得一个手误把启动流程带崩。
fn login_arg() -> Option<ph_core::Vendor> {
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        if a == "--login" {
            return it.next().and_then(|v| ph_core::Vendor::parse(v.trim()));
        }
        if let Some(rest) = a.strip_prefix("--login=") {
            return ph_core::Vendor::parse(rest.trim());
        }
    }
    None
}

// ------------------------------------------------------------------ 桌面专属

#[cfg(desktop)]
const TRAY_LIGHT_ICON: &[u8] = include_bytes!("../icons/tray-32.png");
#[cfg(desktop)]
const TRAY_DARK_ICON: &[u8] = include_bytes!("../icons/tray-dark-32.png");

/// 托盘用透明底的品牌标记：浅绿底板在浅色任务栏上看不清，看起来像个空白方块。
/// 深色任务栏换成提亮版，绿色才不会发闷。
#[cfg(desktop)]
fn tray_image(dark: bool) -> Option<tauri::image::Image<'static>> {
    let bytes = if dark { TRAY_DARK_ICON } else { TRAY_LIGHT_ICON };
    tauri::image::Image::from_bytes(bytes).ok()
}

/// 给主窗口补上任务栏/标题栏图标；初始窗口与重建窗口共用。
#[cfg(desktop)]
fn apply_main_window_icon(window: &tauri::WebviewWindow) {
    if let Ok(icon) = tauri::image::Image::from_bytes(include_bytes!("../icons/icon.png")) {
        let _ = window.set_icon(icon);
    }
}

/// 系统切换深浅色时同步托盘图标；窗口重建后要重新挂一次。
#[cfg(desktop)]
fn attach_tray_theme_sync(app: &tauri::AppHandle, window: &tauri::WebviewWindow) {
    // 窗口重建时托盘图标可能停在旧的深浅版本，先按当前主题对齐一次。
    if let Ok(theme) = window.theme() {
        if let (Some(tray), Some(icon)) = (
            app.tray_by_id("main"),
            tray_image(theme == tauri::Theme::Dark),
        ) {
            let _ = tray.set_icon(Some(icon));
        }
    }
    let handle = app.clone();
    window.on_window_event(move |event| {
        if let tauri::WindowEvent::ThemeChanged(theme) = event {
            if let (Some(tray), Some(icon)) = (
                handle.tray_by_id("main"),
                tray_image(*theme == tauri::Theme::Dark),
            ) {
                let _ = tray.set_icon(Some(icon));
            }
        }
    });
}

/// 关闭到托盘销毁窗口之后，按需重建主窗口。
///
/// 尺寸、无边框、居中与 `tauri.conf.json` 里的主窗口声明保持一致；
/// 默认 visible=false，由调用方显示，避免重建时闪一帧。
#[cfg(desktop)]
fn build_main_window(app: &tauri::AppHandle) -> tauri::Result<tauri::WebviewWindow> {
    use tauri::{WebviewUrl, WebviewWindowBuilder};

    let view = app
        .state::<SharedState>()
        .last_view
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();
    let url = WebviewUrl::App(main_view_path(&view).into());
    let w = WebviewWindowBuilder::new(app, "main", url)
        .title("积分枢纽 PointHub")
        .inner_size(1180.0, 830.0)
        .min_inner_size(940.0, 620.0)
        .resizable(true)
        .decorations(false)
        .center()
        .visible(false)
        .build()?;
    apply_main_window_icon(&w);
    attach_tray_theme_sync(app, &w);
    Ok(w)
}

#[cfg(desktop)]
fn build_tray(app: &tauri::AppHandle) -> tauri::Result<()> {
    use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

    let checkin = MenuItem::with_id(app, "checkin", "一键签到", true, None::<&str>)?;
    let show = MenuItem::with_id(app, "show", "打开软件界面", true, None::<&str>)?;
    let version = MenuItem::with_id(
        app,
        "version",
        format!("版本 v{}", env!("CARGO_PKG_VERSION")),
        false,
        None::<&str>,
    )?;
    let sep = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&checkin, &show, &version, &sep, &quit])?;

    let mut builder = TrayIconBuilder::with_id("main")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .tooltip("积分枢纽 PointHub")
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => {
                ops::log(app, "托盘菜单：打开软件界面");
                bring_main_window(app);
            }
            "checkin" => {
                ops::log(app, "托盘菜单：一键签到");
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    let _ = commands::run_checkin_inner(&app, None).await;
                });
            }
            "quit" => {
                ops::log(app, "托盘菜单：退出软件");
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            let app = tray.app_handle();
            let state = app.state::<SharedState>();
            match event {
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } => {
                    let open = state.tray_single_open.load(Ordering::Relaxed)
                        || (!cfg!(windows) && state.tray_double_open.load(Ordering::Relaxed));
                    if open {
                        ops::log(app, "托盘左键单击：打开软件界面");
                        bring_main_window(app);
                    }
                }
                TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                } if cfg!(windows) => {
                    if state.tray_double_open.load(Ordering::Relaxed) {
                        ops::log(app, "托盘左键双击：打开软件界面");
                        bring_main_window(app);
                    }
                }
                _ => {}
            }
        });

    let window = app.get_webview_window("main");
    let dark = window
        .as_ref()
        .and_then(|w| w.theme().ok())
        .map(|t| t == tauri::Theme::Dark)
        .unwrap_or(false);

    let tray_icon = tray_image(dark).or_else(|| app.default_window_icon().cloned());
    if let Some(icon) = tray_icon {
        builder = builder.icon(icon);
    }
    builder.build(app)?;

    // 系统切换深浅色时同步托盘图标；不监听的话只有重启才更新。
    if let Some(window) = app.get_webview_window("main") {
        attach_tray_theme_sync(app, &window);
    }
    Ok(())
}

#[cfg(desktop)]
pub fn bring_main_window(app: &tauri::AppHandle) {
    let w = match app.get_webview_window("main") {
        Some(w) => w,
        None => {
            // 之前的「隐藏到托盘销毁」标记到此为止：主窗口已经回来了。
            app.state::<SharedState>()
                .tray_destroying_main
                .store(false, Ordering::Relaxed);
            match build_main_window(app) {
                Ok(w) => w,
                Err(e) => {
                    eprintln!("重新创建主窗口失败：{e}");
                    return;
                }
            }
        }
    };
    let _ = w.show();
    let _ = w.unminimize();
    let _ = w.set_focus();
}

#[cfg(mobile)]
pub fn bring_main_window(_app: &tauri::AppHandle) {
    // 移动端只有一个窗口，且总是前台。
}

/// 悬浮胶囊当前是否展开；桌面指针轮询线程据此决定窗口是否接收鼠标。
#[cfg(desktop)]
pub(crate) static BALL_EXPANDED: AtomicBool = AtomicBool::new(false);

/// 打开（或聚焦）悬浮球窗口。移动端无此概念，调用即为空操作。
#[cfg(desktop)]
pub fn open_ball(app: &tauri::AppHandle) -> tauri::Result<()> {
    use tauri::{WebviewUrl, WebviewWindowBuilder};

    if let Some(w) = app.get_webview_window("ball") {
        let _ = w.show();
        return Ok(());
    }
    let w = WebviewWindowBuilder::new(app, "ball", WebviewUrl::App("index.html?ball=1".into()))
        .title("PointHub Ball")
        // 窗口固定为展开尺寸 360×512：透明 WebView2 窗口只要 resize 就会整窗闪一下，
        // 所以展开 / 收起绝不再改窗口尺寸；收起态靠点击穿透把胶囊之外的透明区域让出去。
        .inner_size(commands::BALL_WINDOW_W, commands::BALL_WINDOW_H)
        .resizable(false)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(false)
        .build()?;
    // 默认贴右上角；窗口右边缘与屏幕保持 24px，胶囊在窗口右侧再留 14px 投影留白，
    // 屏幕位置与旧版 304×100 收起窗口完全一致。
    //
    // 位置必须按**窗口实际尺寸**算，不能按常量算：WebView 实际尺寸
    // 可能和请求值有出入，按常量算会让胶囊贴出屏幕边缘（被裁掉一条）。
    if let Ok(Some(monitor)) = w.current_monitor() {
        let size = monitor.size();
        let origin = monitor.position();
        let scale = monitor.scale_factor();
        let win_w = w
            .outer_size()
            .map(|s| s.width as i32)
            .unwrap_or((commands::BALL_WINDOW_W * scale) as i32);
        let margin = (24.0 * scale) as i32;
        let x = origin.x + size.width as i32 - win_w - margin;
        let y = origin.y + (60.0 * scale) as i32;
        let _ = w.set_position(tauri::PhysicalPosition::new(x, y));
    }
    #[cfg(windows)]
    {
        BALL_EXPANDED.store(false, Ordering::Relaxed);
        // 收起态先整窗忽略鼠标，指针进入胶囊区域后由轮询线程放开。
        let _ = w.set_ignore_cursor_events(true);
        if let Ok(hwnd) = w.hwnd() {
            spawn_ball_pointer_watcher(app.clone(), hwnd.0 as isize);
        }
    }
    Ok(())
}

/// 轮询全局光标，只在指针位于胶囊（收起）或面板（展开）时让窗口接收鼠标。
///
/// 为什么不直接改窗口尺寸 / 设窗口区域 / 拦 WM_NCHITTEST：
/// - 透明 WebView2 窗口 resize 会闪（这是展开闪烁的根因）；
/// - WebView2 自绘子窗口，父窗口的 WM_NCHITTEST 收不到鼠标，SetWindowRgn 也可能破坏自绘；
/// - Tauri 官方 `set_ignore_cursor_events` + 光标轮询是同类 Windows 桌面挂件验证过的做法。
#[cfg(windows)]
fn spawn_ball_pointer_watcher(app: tauri::AppHandle, hwnd: isize) {
    use std::thread;
    use std::time::Duration;
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetClientRect, GetCursorPos, IsWindow,
    };

    thread::spawn(move || {
        let mut ignoring = true;
        loop {
            if unsafe { IsWindow(hwnd) } == 0 {
                return;
            }
            let expanded = BALL_EXPANDED.load(Ordering::Relaxed);
            // 按住左键时不切穿透：拖动窗口（startDragging）期间 cursor 可能短暂移出胶囊，
            // 若这时把窗口设成忽略鼠标，系统拖动会被打断。
            let button_down = unsafe { GetAsyncKeyState(VK_LBUTTON as i32) } < 0;
            let mut want_ignore = false;
            if !expanded && !button_down {
                let mut pt = POINT { x: 0, y: 0 };
                let mut client = RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                };
                let ok = unsafe { GetCursorPos(&mut pt) } != 0
                    && unsafe { ScreenToClient(hwnd, &mut pt) } != 0
                    && unsafe { GetClientRect(hwnd, &mut client) } != 0;
                if !ok {
                    want_ignore = true;
                } else {
                    let cw = client.right - client.left;
                    let ch = client.bottom - client.top;
                    let scale = cw as f64 / commands::BALL_WINDOW_W;
                    let hit_w = (commands::BALL_HIT_W * scale).round() as i32;
                    let hit_h = (commands::BALL_HIT_H * scale).round() as i32;
                    // 胶囊在固定窗口右上角：右侧 276+14×2=304、顶部 72+14×2=100 逻辑像素。
                    let inside = cw > 0
                        && ch > 0
                        && pt.x >= cw - hit_w
                        && pt.x < cw
                        && pt.y >= 0
                        && pt.y < hit_h;
                    want_ignore = !inside;
                }
            }
            if want_ignore != ignoring {
                let Some(w) = app.get_webview_window("ball") else {
                    return;
                };
                if w.set_ignore_cursor_events(want_ignore).is_ok() {
                    ignoring = want_ignore;
                    // Tao 切换该样式时会整体重写扩展样式，这里补一次跳过任务栏，
                    // 防止指针进出胶囊后窗口又出现在任务栏。
                    let _ = w.set_skip_taskbar(true);
                }
            }
            thread::sleep(Duration::from_millis(16));
        }
    });
}

#[cfg(mobile)]
pub fn open_ball(_app: &tauri::AppHandle) -> tauri::Result<()> {
    Ok(())
}

#[cfg(desktop)]
pub fn close_ball(app: &tauri::AppHandle) {
    BALL_EXPANDED.store(false, Ordering::Relaxed);
    if let Some(w) = app.get_webview_window("ball") {
        let _ = w.close();
    }
}

#[cfg(mobile)]
pub fn close_ball(_app: &tauri::AppHandle) {}

/// 把系统的开机自启项对齐到设置。
///
/// 四条规则都是踩出来的：
///
/// 1. **预览版（debug 构建）只许关、不许开**。预览跑的是 `target\debug\pointhub.exe`，
///    写进 `HKCU\...\Run` 后开机拉起的是调试版、而且不带 `--data-dir`（另一套空数据），
///    等于把正式安装版的入口顶掉——本机实测已经出现过这种值。反过来，「关」只是删掉
///    我们自己写的值，不会让系统多做任何事，所以预览版照做；不然在预览里关掉自启，
///    机器上其实还在自启。
/// 2. **要开就无条件重写一次**（`enable()` 只是覆盖写同名值，幂等）。只在
///    「现在是关的」时才写，会让「自启项指向旧路径」永远修不回来：换版本、
///    便携版换位置之后 `is_enabled()` 依然是 true，于是再也不会纠正。
/// 3. 要关且当前是开的才去删，避免在注册表里刷无意义的操作。
#[cfg(desktop)]
pub fn apply_autostart(app: &tauri::AppHandle, wanted: bool) {
    use tauri_plugin_autostart::ManagerExt;
    let manager = app.autolaunch();
    if wanted {
        if cfg!(debug_assertions) {
            eprintln!("预览版（debug 构建）不写系统自启项：避免把调试路径塞进 Run 键");
            return;
        }
        let _ = manager.enable();
    } else if manager.is_enabled().unwrap_or(false) {
        let _ = manager.disable();
    }
}

#[cfg(desktop)]
fn sync_autostart(app: &tauri::AppHandle) {
    let state = app.state::<SharedState>();
    // 只读设置，用 try_lock 避免阻塞启动流程。
    let wanted = match state.engine.try_lock() {
        Ok(engine) => engine.settings().autostart,
        // 拿不到锁就这次不同步。**不能当成 false**：那会在「开机自启默认开」之后，
        // 偶尔因为引擎正忙而把用户的自启项悄悄删掉。
        Err(_) => return,
    };
    apply_autostart(app, wanted);
}

// ------------------------------------------------------------------ 常驻调度

/// 今天该签、且已过执行时间的账号 id。
///
/// 桌面常驻循环与安卓「打开时补签」共用这一条规则，
/// 避免两边对「补签窗口」的理解慢慢分叉。
fn due_ids(engine: &ph_engine::Engine, now: chrono::NaiveDateTime) -> Vec<String> {
    let s = engine.settings();
    if !s.scheduler_enabled || s.mode != ph_core::AppMode::Local {
        return Vec::new();
    }
    let catch_up = s.catch_up_missed;
    engine
        .due_accounts(now)
        .into_iter()
        .filter(|a| {
            if catch_up {
                return true;
            }
            // 不补签时只认「刚过点 30 分钟内」的窗口。
            let slot = a.schedule.slot_on(now.date(), &a.id);
            now.signed_duration_since(slot) <= chrono::Duration::minutes(30)
        })
        .map(|a| a.id)
        .collect()
}

/// 安卓启动补签：没有常驻循环，打开 App 时补一次今天漏掉的（D17）。
#[cfg(mobile)]
fn spawn_mobile_catchup(app: tauri::AppHandle) {
    use std::time::Duration;

    tauri::async_runtime::spawn(async move {
        // 首屏先读数据；补签晚十几秒没有影响。
        tokio::time::sleep(Duration::from_secs(12)).await;
        let ids = {
            let state = app.state::<SharedState>();
            let engine = state.engine.lock().await;
            due_ids(&engine, chrono::Local::now().naive_local())
        };
        if !ids.is_empty() {
            let _ = commands::run_checkin_inner(&app, Some(ids)).await;
        }
    });
}

/// 后台签到循环。
///
/// 设计取舍：
/// - **45 秒一轮**。签到时间本身带 0~5 分钟确定性抖动，秒级精度没有意义；
///   轮询太密只是在空转锁。
/// - 每轮只做「判断谁该走了」这一件小事，真正签到复用 `run_checkin_inner`，
///   保证手动点按钮和自动跑走的是同一条代码路径（含通知）。
/// - 跑完 emit 一次 `ph://changed`，界面收到就重拉状态，不靠前端轮询。
#[cfg(desktop)]
fn spawn_scheduler(app: tauri::AppHandle) {
    use std::time::Duration;
    use tauri::Emitter;

    tauri::async_runtime::spawn(async move {
        // 起步先等一会：首屏正在读数据，没必要抢同一把锁。
        tokio::time::sleep(Duration::from_secs(10)).await;
        loop {
            let now = chrono::Local::now().naive_local();
            let ids: Vec<String> = {
                let state = app.state::<SharedState>();
                let engine = state.engine.lock().await;
                due_ids(&engine, now)
            };

            if !ids.is_empty() {
                let _ = commands::run_checkin_inner(&app, Some(ids)).await;
                let _ = app.emit("ph://changed", ());
            }
            tokio::time::sleep(Duration::from_secs(45)).await;
        }
    });
}

// ------------------------------------------------------------------ 自动刷新

/// 到点没有：关闭或间隔为 0 都是关闭，否则看距上次采样是否已过设定秒数（D63）。
#[cfg(desktop)]
fn auto_refresh_due(enabled: bool, interval_secs: u32, elapsed: std::time::Duration) -> bool {
    if !enabled || interval_secs == 0 {
        return false;
    }
    elapsed >= std::time::Duration::from_secs(u64::from(interval_secs))
}

/// 后台按设置间隔自动刷新余额与明细（D63）。
///
/// 两条计时彼此独立：余额默认 1 分钟、明细默认 30 分钟，各自可关闭；
/// 无论主窗口是否可见 / 是否最小化，进程活着就运行。每 5 秒只判断一次到点没有，
/// 真正采样分别复用 `run_balance_refresh_inner` / `run_usage_refresh_inner`。
#[cfg(desktop)]
fn spawn_auto_refresh(app: tauri::AppHandle) {
    use std::time::{Duration, Instant};
    use tauri::Emitter;

    tauri::async_runtime::spawn(async move {
        // 首屏自己会补一次明细，这里从启动时刻起算，避免重复请求。
        let mut last_balance = Instant::now();
        let mut last_usage = Instant::now();
        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;

            let (balance_enabled, balance_secs, usage_enabled, usage_secs) = {
                let state = app.state::<SharedState>();
                let engine = state.engine.lock().await;
                let s = engine.settings();
                (
                    s.auto_balance_refresh_enabled,
                    s.auto_balance_refresh_secs,
                    s.auto_usage_refresh_enabled,
                    s.auto_usage_refresh_secs,
                )
            };

            if auto_refresh_due(balance_enabled, balance_secs, last_balance.elapsed()) {
                if commands::run_balance_refresh_inner(&app).await.is_ok() {
                    let _ = app.emit("ph://changed", ());
                }
                last_balance = Instant::now();
            }

            if auto_refresh_due(usage_enabled, usage_secs, last_usage.elapsed()) {
                if let Ok(applied) = commands::run_usage_refresh_inner(&app).await {
                    if applied > 0 {
                        let _ = app.emit("ph://usage-refreshed", ());
                        let _ = app.emit("ph://changed", ());
                    }
                }
                last_usage = Instant::now();
            }
        }
    });
}

/// 网页登录态的保活探测间隔。
///
/// 华为云码道的门户会话是「一段时间没人动就失效」，实测两个账号分别撑了
/// 5~16 小时（2026-12-04）。20 分钟一次的轻量请求（就是打开一次门户页面）
/// 让它保持活跃，同时把这个失效点提前暴露到日志里，而不是等用户发现明细空了。
const WEB_KEEPALIVE_SECS: u64 = 20 * 60;

/// 定期用已存的 Cookie 访问一次门户，尽量把网页会话续住。
///
/// 只处理华为云码道：Trae / Qoder 的明细靠令牌或 CSRF，会话失效的表现不同，
/// 等真的遇到再各自处理，避免一次改三个平台却只验过一个（D32：网络不持锁）。
#[cfg(desktop)]
fn spawn_web_keepalive(app: tauri::AppHandle) {
    use std::collections::HashSet;
    use std::time::Duration;

    tauri::async_runtime::spawn(async move {
        // 启动后先等一会儿：开机自启时正忙着补明细，不要抢网络。
        tokio::time::sleep(Duration::from_secs(60)).await;
        let mut reported: HashSet<String> = HashSet::new();
        loop {
            let targets: Vec<ph_engine::WebCookieRef> = {
                let state = app.state::<SharedState>();
                let engine = state.engine.lock().await;
                engine
                    .web_session_cookies()
                    .into_iter()
                    .filter(|t| t.vendor == ph_core::Vendor::HuaweiCodeArts)
                    .collect()
            };
            for t in targets {
                if ph_providers::codearts::web_session_ok(&t.cookie).await {
                    reported.remove(&t.account_id);
                    continue;
                }
                // 失效只记一次：每 20 分钟刷一条同样的日志会淹掉别的东西。
                if reported.insert(t.account_id.clone()) {
                    crate::login::logln(
                        &app,
                        &format!(
                            "网页登录态已失效：华为云码道 / {}（明细需要重新登录网页）",
                            t.label
                        ),
                    );
                }
            }
            tokio::time::sleep(Duration::from_secs(WEB_KEEPALIVE_SECS)).await;
        }
    });
}

#[cfg(test)]
mod keepalive_tests {
    const SRC: &str = include_str!("lib.rs");

    fn body() -> &'static str {
        let start = SRC.find("fn spawn_web_keepalive(").expect("保活任务应存在");
        let end = SRC[start..].find("mod auto_refresh_tests").expect("后面应是测试模块");
        &SRC[start..start + end]
    }

    /// 网络请求必须在锁外：拿完 Cookie 就放锁（D32）。
    #[test]
    fn keepalive_does_not_hold_the_engine_lock_while_probing() {
        let b = body();
        let lock_at = b.find("engine.lock().await").expect("要读设置/凭据");
        let probe_at = b.find("web_session_ok").expect("要探测会话");
        assert!(lock_at < probe_at, "必须先放锁再发请求");
    }

    /// 只处理华为：Trae / Qoder 的会话形态不同，一次改三个平台只会有一个能验。
    #[test]
    fn keepalive_is_scoped_to_huawei() {
        assert!(
            body().contains("Vendor::HuaweiCodeArts"),
            "保活目前只覆盖华为云码道"
        );
    }

    /// 失效只记一次：每 20 分钟刷同一条日志会淹掉别的东西。
    #[test]
    fn keepalive_reports_expiry_once() {
        let b = body();
        assert!(b.contains("reported.insert("), "要用集合去重");
        assert!(b.contains("reported.remove("), "恢复后要允许下次再报");
        assert!(SRC.contains("const WEB_KEEPALIVE_SECS: u64 = 20 * 60;"));
    }

    #[test]
    fn keepalive_is_started_at_setup() {
        assert!(
            SRC.contains("spawn_web_keepalive(app.handle().clone());"),
            "setup 里要启动保活任务"
        );
    }
}

#[cfg(all(test, desktop))]
mod auto_refresh_tests {
    use super::auto_refresh_due;
    use std::time::Duration;

    #[test]
    fn disabled_or_zero_interval_means_off() {
        assert!(!auto_refresh_due(false, 60, Duration::from_secs(24 * 3600)));
        assert!(!auto_refresh_due(true, 0, Duration::from_secs(24 * 3600)));
    }

    #[test]
    fn balance_waits_for_its_interval() {
        assert!(!auto_refresh_due(true, 30, Duration::from_secs(29)));
        assert!(auto_refresh_due(true, 30, Duration::from_secs(30)));
        assert!(!auto_refresh_due(true, 60, Duration::from_secs(59)));
        assert!(auto_refresh_due(true, 60, Duration::from_secs(60)));
        assert!(auto_refresh_due(true, 300, Duration::from_secs(300)));
        assert!(auto_refresh_due(true, 600, Duration::from_secs(600)));
    }

    #[test]
    fn usage_waits_for_its_interval() {
        assert!(!auto_refresh_due(true, 1800, Duration::from_secs(1799)));
        assert!(auto_refresh_due(true, 1800, Duration::from_secs(1800)));
        assert!(auto_refresh_due(true, 7200, Duration::from_secs(7200)));
    }

    #[test]
    fn runs_in_background_regardless_of_window_visibility() {
        let src = include_str!("lib.rs");
        let start = src.find("fn spawn_auto_refresh(").expect("自动刷新任务应存在");
        let end = src[start..]
            .find("const WEB_KEEPALIVE_SECS")
            .expect("自动刷新后面应是保活常量");
        let body = &src[start..start + end];
        assert!(!body.contains("is_visible"), "不能再按主窗口可见性暂停");
        assert!(!body.contains("is_minimized"), "最小化时也要运行");
        assert!(body.contains("run_balance_refresh_inner"), "余额走独立刷新");
        assert!(body.contains("run_usage_refresh_inner"), "明细走独立刷新");
    }
}

#[cfg(all(test, desktop))]
mod main_view_tests {
    use super::{main_view_path, MainPage, MainViewState};

    #[test]
    fn defaults_to_overview_with_settings_closed() {
        let v = MainViewState::default();
        assert_eq!(v.page, MainPage::Overview);
        assert!(!v.settings_open);
    }

    #[test]
    fn rebuild_url_starts_on_remembered_page() {
        let v = MainViewState {
            page: MainPage::Usage,
            settings_open: true,
        };
        assert_eq!(main_view_path(&v), "index.html?page=usage&settings=1");
        let accounts = MainViewState {
            page: MainPage::Accounts,
            settings_open: false,
        };
        assert_eq!(main_view_path(&accounts), "index.html?page=accounts&settings=0");
        let overview_settings = MainViewState {
            page: MainPage::Overview,
            settings_open: true,
        };
        assert_eq!(
            main_view_path(&overview_settings),
            "index.html?page=overview&settings=1"
        );
        assert_eq!(main_view_path(&MainViewState::default()), "index.html");
    }

    #[test]
    fn round_trips_through_json_lowercase() {
        let v: MainViewState =
            serde_json::from_str(r#"{"page":"usage","settings_open":true}"#).unwrap();
        assert_eq!(v.page, MainPage::Usage);
        assert!(v.settings_open);
        let text = serde_json::to_string(&v).unwrap();
        assert!(text.contains(r#""page":"usage""#), "{text}");
        assert!(text.contains(r#""settings_open":true"#), "{text}");
    }
}

// ------------------------------------------------------------------ 更新提示

/// 启动后查一次更新。
///
/// 只发通知、不自动下载：装不装由用户决定。失败不打扰用户（写 stderr 即可），
/// 因为断网、GitHub 被墙都属于日常情况，弹窗只会制造噪音。
pub fn spawn_update_check(app: tauri::AppHandle) {
    use std::time::Duration;

    tauri::async_runtime::spawn(async move {
        // 让首屏把本地数据读完；更新不是启动链路的一部分。
        tokio::time::sleep(Duration::from_secs(15)).await;
        let settings = {
            let state = app.state::<SharedState>();
            let engine = state.engine.lock().await;
            engine.settings().update.clone()
        };
        if !settings.enabled {
            return;
        }
        match ph_update::check(ph_core::VERSION, &settings).await {
            Ok(Some(r)) => {
                use tauri_plugin_notification::NotificationExt;
                let _ = app
                    .notification()
                    .builder()
                    .title("积分枢纽 · 发现新版本")
                    .body(format!("v{} 已发布，打开「设置 → 更新」下载", r.version))
                    .show();
            }
            Ok(None) => {}
            Err(e) => eprintln!("更新检查失败：{}", e.user_message()),
        }
    });
}

#[cfg(test)]
mod single_instance_tests {
    #[test]
    fn plugin_registered_and_focuses_main_window() {
        let src = include_str!("lib.rs");
        let si = src.find("tauri_plugin_single_instance::init").expect("未注册单实例插件");
        let other = src.find("tauri_plugin_notification::init").unwrap();
        assert!(si < other, "单实例插件必须先于其它插件注册");
        assert!(
            src.contains("bring_main_window(app)"),
            "第二次启动没有唤起主窗口"
        );
    }
}

#[cfg(test)]
mod autostart_tests {
    const SRC: &str = include_str!("lib.rs");

    /// 预览版绝不许「开」自启，但「关」要照做。
    ///
    /// 预览跑的是 `target\debug\pointhub.exe`，写进 Run 键之后开机拉起的是调试版、
    /// 而且不带 `--data-dir`（另一套空数据）。用户机器上真出现过
    /// `PointHub = ...\target\debug\pointhub.exe --autostart` 这种值。
    /// 反过来，删掉自己写的值不会让系统多做任何事，所以关的时候不拦——
    /// 否则在预览里关掉自启，机器上其实还在自启。
    #[test]
    fn debug_build_may_disable_but_never_enable() {
        let body = {
            let start = SRC.find("pub fn apply_autostart(").expect("apply_autostart 应存在");
            let end = SRC[start..].find("fn sync_autostart(").expect("后面应是 sync_autostart");
            &SRC[start..start + end]
        };
        let wanted = body.find("if wanted {").expect("应区分开/关两条路径");
        let guard = body
            .find("cfg!(debug_assertions)")
            .expect("必须区分预览版与正式版");
        let enable = body.find("manager.enable()").expect("应有 enable");
        let disable = body.find("manager.disable()").expect("应有 disable");
        assert!(
            wanted < guard && guard < enable,
            "debug 判断必须在「开」这条分支里、enable 之前"
        );
        assert!(disable > enable, "「关」不能被同一道 debug 闸门挡住");
    }

    /// 要开就无条件重写：只在「现在是关的」才写，会让指向旧路径的自启项永远修不回来。
    #[test]
    fn enabling_rewrites_the_path_every_time() {
        let body = {
            let start = SRC.find("pub fn apply_autostart(").unwrap();
            let end = SRC[start..].find("fn sync_autostart(").unwrap();
            &SRC[start..start + end]
        };
        assert!(
            !body.contains("let current"),
            "不能再按 is_enabled() 短路，否则旧路径永远修不回来"
        );
        assert!(
            body.contains("if wanted {") && body.contains("let _ = manager.enable();"),
            "wanted 为真时应直接 enable（幂等覆盖写）"
        );
    }

    /// 读不到设置时不能把用户的自启关掉。
    #[test]
    fn lock_contention_skips_instead_of_disabling() {
        let start = SRC.find("fn sync_autostart(").unwrap();
        let end = SRC[start..]
            .find("常驻调度")
            .expect("sync_autostart 后面应是常驻调度段");
        let body = &SRC[start..start + end];
        assert!(
            body.contains("Err(_) => return"),
            "try_lock 失败必须这次跳过，不能当作 false 去 disable"
        );
    }
}

#[cfg(all(test, desktop, windows))]
mod icon_cache_tests {
    use super::shortcut_paths_from;
    use std::path::PathBuf;

    #[test]
    fn shortcuts_cover_both_desktops_and_start_menu() {
        let paths: Vec<PathBuf> = shortcut_paths_from(
            r"C:\Users\a".into(),
            r"C:\Users\Public".into(),
            r"C:\Users\a\AppData\Roaming".into(),
        );
        assert_eq!(paths.len(), 3);
        assert!(paths[0].ends_with(PathBuf::from(r"Desktop\积分枢纽PointHub.lnk")));
        assert!(paths[1].ends_with(PathBuf::from(r"Desktop\积分枢纽PointHub.lnk")));
        assert!(paths[2].ends_with(PathBuf::from(r"Start Menu\Programs\积分枢纽PointHub.lnk")));
    }
}

#[cfg(all(test, desktop, windows))]
mod shortcut_tests {
    use super::{rename_shortcut_in, shortcut_is_pointhub, SHORTCUT_INSTALL_NAME, SHORTCUT_NAME};
    use std::path::PathBuf;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ph-shortcut-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn pointhub_lnk() -> Vec<u8> {
        let mut bytes = b"L\x00\x00\x00".to_vec();
        bytes.extend("C:\\Apps\\PointHub\\PointHub.exe".encode_utf16().flat_map(|c| c.to_le_bytes()));
        bytes
    }

    #[test]
    fn detects_pointhub_target_in_ascii_and_utf16() {
        assert!(shortcut_is_pointhub_bytes(b"C:\\Apps\\pointhub.exe"));
        assert!(shortcut_is_pointhub_bytes(&pointhub_lnk()));
        assert!(!shortcut_is_pointhub_bytes("powershell.exe -File 1. 一鍵啟動預覽.ps1".as_bytes()));
    }

    fn shortcut_is_pointhub_bytes(bytes: &[u8]) -> bool {
        let dir = temp_dir("detect");
        let path = dir.join("x.lnk");
        std::fs::write(&path, bytes).unwrap();
        let hit = shortcut_is_pointhub(&path);
        std::fs::remove_dir_all(&dir).ok();
        hit
    }

    #[test]
    fn renames_the_installer_shortcut_once() {
        let dir = temp_dir("rename");
        std::fs::write(dir.join(SHORTCUT_INSTALL_NAME), pointhub_lnk()).unwrap();

        assert!(rename_shortcut_in(&dir), "首次启动应改名");
        assert!(dir.join(SHORTCUT_NAME).is_file());
        assert!(!dir.join(SHORTCUT_INSTALL_NAME).exists());

        // 幂等：名字已经改过，再跑一次什么都不做。
        assert!(!rename_shortcut_in(&dir));
        assert!(dir.join(SHORTCUT_NAME).is_file());

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn keeps_a_user_shortcut_with_the_same_name() {
        let dir = temp_dir("user");
        let user_lnk = "powershell.exe -File G:\\PointHub\\1. 一键启动预览.ps1";
        std::fs::write(dir.join(SHORTCUT_INSTALL_NAME), user_lnk).unwrap();

        assert!(!rename_shortcut_in(&dir), "不是 PointHub 程序的快捷方式不能迁移");
        assert!(dir.join(SHORTCUT_INSTALL_NAME).is_file(), "用户快捷方式必须保留");
        assert!(!dir.join(SHORTCUT_NAME).exists());

        // 新名已存在时，也不能把同名的用户快捷方式当重复项删掉。
        std::fs::write(dir.join(SHORTCUT_NAME), pointhub_lnk()).unwrap();
        assert!(!rename_shortcut_in(&dir));
        assert!(dir.join(SHORTCUT_INSTALL_NAME).is_file(), "同名的用户快捷方式不能被删");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn drops_the_duplicate_created_by_an_upgrade() {
        let dir = temp_dir("duplicate");
        std::fs::write(dir.join(SHORTCUT_INSTALL_NAME), pointhub_lnk()).unwrap();
        std::fs::write(dir.join(SHORTCUT_NAME), pointhub_lnk()).unwrap();

        assert!(!rename_shortcut_in(&dir));
        assert!(!dir.join(SHORTCUT_INSTALL_NAME).exists(), "重复的旧名应删除");
        assert!(dir.join(SHORTCUT_NAME).is_file());

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn keeps_the_old_shortcut_when_new_name_is_not_pointhub() {
        let dir = temp_dir("new-other");
        std::fs::write(dir.join(SHORTCUT_INSTALL_NAME), pointhub_lnk()).unwrap();
        std::fs::write(dir.join(SHORTCUT_NAME), b"user file").unwrap();

        assert!(!rename_shortcut_in(&dir));
        assert!(dir.join(SHORTCUT_INSTALL_NAME).is_file(), "新名不是 PointHub 时不能删旧快捷方式");
        assert!(dir.join(SHORTCUT_NAME).is_file());

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn missing_shortcut_is_a_no_op() {
        let dir = temp_dir("missing");
        assert!(!rename_shortcut_in(&dir));
        assert!(std::fs::read_dir(&dir).unwrap().next().is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn migration_runs_at_startup_before_icon_refresh() {
        let src = include_str!("lib.rs");
        let migrate = src
            .find("migrate_shortcut_names(app.handle());")
            .expect("启动时要迁移快捷方式名");
        let refresh = src
            .find("refresh_shortcut_icons(&data_dir_for_icons);")
            .expect("启动时要刷新快捷方式图标");
        assert!(migrate < refresh, "先改名再刷新图标，否则新名字不在刷新列表里");
    }
}
