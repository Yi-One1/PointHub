//! 应用内授权窗口：**一次登录，同时拿到令牌与网页会话**。
//!
//! 以前导入账号要在系统浏览器里授权（换令牌），看官方明细还要在应用内窗口里
//! 再登一次网页（换 Cookie）。两类凭据平台分开给、换不出彼此，于是同一个号
//! 要输两次密码。
//!
//! 这里把授权页搬进应用内窗口：
//!
//! 1. 窗口打开平台的授权地址（与网页登录同一个域名，渲染早已验证过）；
//! 2. 用户在窗口里登录一次，本地回调（Trae）/ 设备码轮询（Qoder）拿到授权结果；
//! 3. 换令牌 -> 立刻落库建账号；
//! 4. **同一个窗口**已经在登录态里了，顺手把 Cookie 取回来存进同一份凭据。
//!
//! 已接入：Trae（本地回调）、Qoder（设备码轮询）、华为云码道（PKCE + DPoP）、
//! WorkBuddy（插件授权轮询，只拿令牌、不需要网页 Cookie）。
//!
//! 两个刻意的设计：
//!
//! - **登录态要留住**：窗口用平台自己的数据目录（`web-login/<平台>`），关窗不丢，
//!   重登一般不用再输密码。要换账号，用网页自己的「切换账号」——那是平台原生的，
//!   比软件另造一个清除入口更靠得住。
//! - **Cookie 阶段失败不算导入失败**：令牌已经落库，账号能签到、能看余额；
//!   只是明细还得再登一次。失败要如实说清楚，不能假装成功（D51 的同一口径）。

use crate::SharedState;
use ph_core::{Account, Credential, Vendor};
use ph_providers::provider_for;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
use tokio::io::AsyncReadExt;
use tokio::net::TcpListener;

/// 窗口 id：同一时间只允许一个授权窗口，避免两个流程抢同一个 Cookie 容器。
const WINDOW: &str = "ph-auth";
/// 轮询间隔：Cookie 阶段比授权阶段轻，可以密一点。
const POLL_EVERY: Duration = Duration::from_millis(1500);
/// 授权阶段上限（Trae 授权页要求 5 分钟内完成）。
const AUTH_DEADLINE: Duration = Duration::from_secs(300);
/// Qoder 设备码授权上限：与设备码有效期保持一致（10 分钟）。
const QODER_AUTH_DEADLINE: Duration = Duration::from_secs(600);
/// 华为云码道授权上限：与 `AuthSession::is_expired` 的会话有效期一致（10 分钟）。
const HUAWEI_AUTH_DEADLINE: Duration = Duration::from_secs(600);
/// WorkBuddy 插件授权上限：与旧系统浏览器流程保持一致（10 分钟）。
const WORKBUDDY_AUTH_DEADLINE: Duration = Duration::from_secs(600);
/// Cookie 阶段上限：登录态已经在窗口里了，正常几秒内就能读到；
/// 留 90 秒是给「明细页要跳几次才肯把会话落地」这种情况的余量。
const COOKIE_DEADLINE: Duration = Duration::from_secs(90);

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Progress {
    vendor: String,
    /// `authorizing` / `cookie` / `done` / `partial`
    phase: &'static str,
    message: String,
}

fn progress(app: &AppHandle, vendor: Vendor, phase: &'static str, message: &str) {
    let _ = app.emit(
        "ph://auth-progress",
        Progress {
            vendor: vendor.id().to_string(),
            phase,
            message: message.to_string(),
        },
    );
}

/// 平台自己的网页数据目录。
///
/// 一个平台一个目录：留住登录态的同时，清掉某个平台的换号不会把别的平台踢下线
/// （`clear_all_browsing_data` 清的是整个数据目录，共享目录会一锅端）。
pub(crate) fn profile_dir_under(data_dir: &Path, vendor: Vendor) -> PathBuf {
    data_dir.join("web-login").join(vendor.id())
}

/// 授权完成后要去哪个页面把网页会话「坐实」。
///
/// 授权页与明细页可能不同主机（华为的授权在门户、明细也在门户，但 Trae 的
/// 授权页登录后还会跳一下），所以统一在授权成功后再打开一次明细页，
/// 让该域名下的 Cookie 落地，再取回来。
///
/// 返回 `(地址, Cookie 域名片段)`。`None` 表示该平台走不到 Cookie 阶段。
fn cookie_landing(vendor: Vendor) -> Option<(&'static str, &'static str)> {
    match vendor {
        Vendor::TraeCn => Some(("https://www.trae.cn", "trae.cn")),
        // Qoder 的授权页与明细页同域（qoder.com.cn），授权完成后跳一次账号用量页
        // 让会话落地，再连 Cookie 与 CSRF 一起取回。
        Vendor::QoderCn => Some(("https://qoder.com.cn/account/usage", "qoder.com.cn")),
        // 华为的授权页在门户（codearts.huaweicloud.com/portal/authorize），登录后
        // 回调到 127.0.0.1；再回到「设置 → 用量」把 huaweicloud.com 下的会话坐实。
        Vendor::HuaweiCodeArts => Some((
            "https://codearts.huaweicloud.com/portal/settings/personal-usage?locale=zh-cn",
            "huaweicloud.com",
        )),
        _ => None,
    }
}

/// 读 Cookie 阶段的判决：只有「拿到 Cookie 且接口认可」才落库。
///
/// 单独抽出来是因为三条分支都真的会发生：登录页刚打开时有匿名 Cookie（要等）、
/// 登录了但接口还没刷新（要等）、等太久（放弃并如实告知）。
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// 继续等下一轮
    Wait,
    /// Cookie 可用，落库
    Save,
    /// 等到上限了，放弃 Cookie 阶段（令牌已导入，不算失败）
    GiveUp,
}

pub(crate) fn verdict(cookie_ready: bool, probe_ok: bool, expired: bool) -> Verdict {
    if cookie_ready && probe_ok {
        return Verdict::Save;
    }
    if expired {
        return Verdict::GiveUp;
    }
    Verdict::Wait
}

/// 发起一次应用内授权。立刻返回，真正的流程在后台任务里。
///
/// 返回 `Err` 表示窗口没能开始（平台不支持 / 端口或目录准备失败），
/// 界面直接把它显示成错误——**不退回系统浏览器**：这条路径存在的意义就是
/// 让用户在一次登录里把账号和明细都办完，退回浏览器等于又变回登两次。
pub fn start(app: AppHandle, vendor: Vendor) -> Result<(), String> {
    match vendor {
        Vendor::TraeCn => start_trae(app),
        Vendor::QoderCn => start_qoder(app),
        Vendor::HuaweiCodeArts => start_huawei(app),
        Vendor::WorkBuddy => start_workbuddy(app),
        _ => Err(format!("{} 暂不支持应用内授权", vendor.display())),
    }
}

// ---------------------------------------------------------------- Trae CN

fn start_trae(app: AppHandle) -> Result<(), String> {
    use tauri::{WebviewUrl, WebviewWindowBuilder};

    let data_dir = app.state::<SharedState>().data_dir.clone();
    let profile = profile_dir_under(&data_dir, Vendor::TraeCn);

    // 先关掉上一次没关的窗口：两个窗口共用一个数据目录，WebView2 会直接拒绝。
    // 关窗后留一拍给 WebView2 释放目录。
    if let Some(old) = app.get_webview_window(WINDOW) {
        let _ = old.close();
        std::thread::sleep(Duration::from_millis(300));
    }
    if let Err(e) = std::fs::create_dir_all(&profile) {
        return Err(format!("无法准备登录数据目录：{e}"));
    }

    // 先申请回调端口：授权链接里要带这个端口，窗口打开后就没法改了。
    // 全程用同一个监听器（不 bind 后 drop 再 bind），否则中间那一瞬端口可能被别的进程抢走。
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))
        .map_err(|e| format!("无法监听本地回调端口：{e}"))?;
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("回调端口无法设为非阻塞：{e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("读取回调端口失败：{e}"))?
        .port();
    let callback = format!("http://127.0.0.1:{port}/authorize");

    let session = ph_providers::trae::TraeCnProvider::begin_auth(&callback)
        .map_err(|e| format!("发起 Trae 授权失败：{}", e.user_message()))?;

    let url: tauri::Url = session
        .auth_url
        .parse()
        .map_err(|e| format!("授权地址不合法：{e}"))?;
    let window = WebviewWindowBuilder::new(&app, WINDOW, WebviewUrl::External(url))
        .title("登录 Trae")
        .inner_size(1120.0, 780.0)
        .min_inner_size(860.0, 600.0)
        .center()
        // 登录态要留住：同一个平台下次重登往往一点就过。
        .data_directory(profile)
        .build()
        .map_err(|e| format!("登录窗口打开失败：{e}"))?;

    crate::login::logln(&app, "已打开 Trae 应用内授权窗口（登录态会保留）");
    progress(&app, Vendor::TraeCn, "authorizing", "请在窗口里登录并确认授权");

    tauri::async_runtime::spawn(async move {
        // 就是上面那个监听器：交给 tokio 接管，端口始终在手里。
        let listener = match TcpListener::from_std(listener) {
            Ok(l) => l,
            Err(e) => {
                crate::login::logln(&app, &format!("接管回调端口失败：{e}"));
                finish(&app, Vendor::TraeCn, "partial", "授权窗口已打开，但本地回调失败，请重试");
                let _ = window.close();
                return;
            }
        };

        let callback = match crate::browser_login::wait_trae_callback(listener, AUTH_DEADLINE).await
        {
            Ok(v) => v,
            Err(e) => {
                crate::login::logln(&app, &e);
                finish(&app, Vendor::TraeCn, "partial", "授权超时，账号未导入");
                let _ = window.close();
                return;
            }
        };
        if let Some(err) = callback.error {
            crate::login::logln(&app, &format!("Trae 授权被拒绝：{err}"));
            finish(&app, Vendor::TraeCn, "partial", &format!("授权被拒绝：{err}"));
            let _ = window.close();
            return;
        }
        let Some(auth_code) = callback.auth_code else {
            crate::login::logln(&app, "Trae 回调里没有 AuthCode");
            finish(&app, Vendor::TraeCn, "partial", "授权失败：回调缺少 AuthCode");
            let _ = window.close();
            return;
        };

        let new_provider = ph_providers::trae::TraeCnProvider::new();
        let cred = match new_provider
            .exchange(
                &session,
                &auth_code,
                callback.verifier.as_deref(),
                &callback.user_info,
            )
            .await
        {
            Ok(c) => c,
            Err(e) => {
                crate::login::logln(&app, &format!("Trae 换取令牌失败：{}", e.user_message()));
                finish(&app, Vendor::TraeCn, "partial", &format!("换取令牌失败：{}", e.user_message()));
                let _ = window.close();
                return;
            }
        };

        // 令牌先落库：即便后面 Cookie 没拿到，账号也能用（签到、余额不受影响）。
        let account_id = match crate::commands::import_credential(&app, Vendor::TraeCn, cred).await {
            Ok(crate::commands::ImportOutcome::Imported(id)) => id,
            Ok(crate::commands::ImportOutcome::KeptOld) => {
                finish(&app, Vendor::TraeCn, "done", "已保留原来的登录信息");
                let _ = window.close();
                return;
            }
            Err(e) => {
                crate::login::logln(&app, &format!("Trae 导入账号失败：{e}"));
                finish(&app, Vendor::TraeCn, "partial", &format!("导入账号失败：{e}"));
                let _ = window.close();
                return;
            }
        };

        progress(&app, Vendor::TraeCn, "cookie", "账号已就位，正在读取官方明细…");

        // 同窗口打开明细页：把该域名下的会话坐实，再取 Cookie。
        let landing = cookie_landing(Vendor::TraeCn).map(|(u, _)| u).unwrap_or_default();
        if let Ok(u) = landing.parse() {
            let _ = window.navigate(u);
        }

        let saved = collect_cookie(&app, &window, Vendor::TraeCn, &account_id, landing).await;
        match saved {
            Ok((name, uid)) => {
                crate::login::logln(&app, "已同时保存 Trae 网页登录态");
                let tail = name.map(|n| format!("（网页账号「{n}」）")).unwrap_or_default();
                let _ = uid;
                finish(
                    &app,
                    Vendor::TraeCn,
                    "done",
                    &format!("登录完成：账号与官方明细都已就位{tail}"),
                );
                let _ = app.emit("ph://web-login", serde_json::json!({
                    "accountId": account_id,
                    "ok": true,
                    "message": "网页登录成功，官方明细已可用",
                }));
            }
            Err(e) => {
                crate::login::logln(&app, &format!("Trae 网页会话没取到：{e}"));
                finish(
                    &app,
                    Vendor::TraeCn,
                    "partial",
                    "账号已导入，但官方明细的网页登录态没取到；再点一次登录即可补上",
                );
            }
        }
        let _ = app.emit("ph://changed", ());
        let _ = window.close();
    });

    Ok(())
}

// ---------------------------------------------------------------- Qoder CN

/// Qoder 的设备码授权：同一个窗口里确认，后台轮询，成功后顺手取 Cookie + CSRF。
fn start_qoder(app: AppHandle) -> Result<(), String> {
    use ph_providers::oauth::AuthPoll;
    use tauri::{WebviewUrl, WebviewWindowBuilder};

    let data_dir = app.state::<SharedState>().data_dir.clone();
    let profile = profile_dir_under(&data_dir, Vendor::QoderCn);

    if let Some(old) = app.get_webview_window(WINDOW) {
        let _ = old.close();
        std::thread::sleep(Duration::from_millis(300));
    }
    if let Err(e) = std::fs::create_dir_all(&profile) {
        return Err(format!("无法准备登录数据目录：{e}"));
    }

    let provider = ph_providers::qoder::QoderCnProvider::new();
    let session = ph_providers::qoder::QoderCnProvider::begin_auth(None)
        .map_err(|e| format!("发起 Qoder 授权失败：{}", e.user_message()))?;

    let url: tauri::Url = session
        .auth_url
        .parse()
        .map_err(|e| format!("授权地址不合法：{e}"))?;
    let window = WebviewWindowBuilder::new(&app, WINDOW, WebviewUrl::External(url))
        .title("登录 Qoder")
        .inner_size(1120.0, 780.0)
        .min_inner_size(860.0, 600.0)
        .center()
        // 登录态要留住：同一个平台下次重登往往一点就过。
        .data_directory(profile)
        .build()
        .map_err(|e| format!("登录窗口打开失败：{e}"))?;

    crate::login::logln(&app, "已打开 Qoder 应用内授权窗口（登录态会保留）");
    progress(&app, Vendor::QoderCn, "authorizing", "请在窗口里登录并确认授权");

    tauri::async_runtime::spawn(async move {
        let deadline = Instant::now() + QODER_AUTH_DEADLINE;
        loop {
            if app.get_webview_window(WINDOW).is_none() {
                crate::login::logln(&app, "Qoder 授权窗口已关闭，账号未导入");
                finish(&app, Vendor::QoderCn, "partial", "已取消登录，账号未导入");
                return;
            }
            if Instant::now() > deadline {
                crate::login::logln(&app, "等待 Qoder 授权超时（10 分钟）");
                finish(&app, Vendor::QoderCn, "partial", "授权超时，账号未导入");
                let _ = window.close();
                return;
            }
            tokio::time::sleep(POLL_EVERY).await;

            match provider.poll_auth(&session).await {
                Ok(AuthPoll::Pending) => {}
                Ok(AuthPoll::Ready(cred)) => {
                    crate::login::logln(&app, "Qoder 授权完成，拿到令牌，开始导入");
                    let account_id = match crate::commands::import_credential(
                        &app,
                        Vendor::QoderCn,
                        cred,
                    )
                    .await
                    {
                        Ok(crate::commands::ImportOutcome::Imported(id)) => id,
                        Ok(crate::commands::ImportOutcome::KeptOld) => {
                            finish(&app, Vendor::QoderCn, "done", "已保留原来的登录信息");
                            let _ = window.close();
                            return;
                        }
                        Err(e) => {
                            crate::login::logln(&app, &format!("Qoder 导入账号失败：{e}"));
                            finish(
                                &app,
                                Vendor::QoderCn,
                                "partial",
                                &format!("导入账号失败：{e}"),
                            );
                            let _ = window.close();
                            return;
                        }
                    };

                    // 令牌先落库：即便后面 Cookie 没拿到，账号也能用（签到、余额不受影响）。
                    progress(
                        &app,
                        Vendor::QoderCn,
                        "cookie",
                        "账号已就位，正在读取官方明细…",
                    );
                    let landing = cookie_landing(Vendor::QoderCn)
                        .map(|(u, _)| u)
                        .unwrap_or_default();
                    if let Ok(u) = landing.parse() {
                        let _ = window.navigate(u);
                    }

                    match collect_cookie(&app, &window, Vendor::QoderCn, &account_id, landing)
                        .await
                    {
                        Ok((name, _uid)) => {
                            crate::login::logln(&app, "已同时保存 Qoder 网页登录态");
                            let tail = name
                                .map(|n| format!("（网页账号「{n}」）"))
                                .unwrap_or_default();
                            finish(
                                &app,
                                Vendor::QoderCn,
                                "done",
                                &format!("登录完成：账号与官方明细都已就位{tail}"),
                            );
                            let _ = app.emit(
                                "ph://web-login",
                                serde_json::json!({
                                    "accountId": account_id,
                                    "ok": true,
                                    "message": "网页登录成功，官方明细已可用",
                                }),
                            );
                        }
                        Err(e) => {
                            // Cookie 失败不算导入失败：令牌已落库，账号仍能签到、看余额。
                            crate::login::logln(&app, &format!("Qoder 网页会话没取到：{e}"));
                            finish(
                                &app,
                                Vendor::QoderCn,
                                "partial",
                                "账号已导入，但官方明细的网页登录态没取到；再点一次登录即可补上",
                            );
                        }
                    }
                    let _ = app.emit("ph://changed", ());
                    let _ = window.close();
                    return;
                }
                Err(e) => {
                    let msg = e.user_message();
                    if msg.contains("超过 5 分钟") {
                        crate::login::logln(&app, &msg);
                        finish(&app, Vendor::QoderCn, "partial", "授权已过期，请重新发起");
                        let _ = window.close();
                        return;
                    }
                    crate::login::logln(
                        &app,
                        &format!("轮询 Qoder 授权结果出错（会继续重试）：{msg}"),
                    );
                }
            }
        }
    });

    Ok(())
}

// ---------------------------------------------------------------- 华为云码道

/// 华为云码道的 PKCE + DPoP 授权：同一个窗口里登录，回调拿到授权码后换 IAM 凭据，
/// 再跳门户明细页把网页会话坐实（官方明细只认门户 Cookie）。
fn start_huawei(app: AppHandle) -> Result<(), String> {
    use ph_providers::codearts::HuaweiCodeArtsProvider;
    use tauri::{WebviewUrl, WebviewWindowBuilder};

    let data_dir = app.state::<SharedState>().data_dir.clone();
    let profile = profile_dir_under(&data_dir, Vendor::HuaweiCodeArts);

    if let Some(old) = app.get_webview_window(WINDOW) {
        let _ = old.close();
        std::thread::sleep(Duration::from_millis(300));
    }
    if let Err(e) = std::fs::create_dir_all(&profile) {
        return Err(format!("无法准备登录数据目录：{e}"));
    }

    // 先申请回调端口：授权链接里要带这个端口，窗口打开后就没法改了。
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))
        .map_err(|e| format!("无法监听本地回调端口：{e}"))?;
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("回调端口无法设为非阻塞：{e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("读取回调端口失败：{e}"))?
        .port();

    let session = HuaweiCodeArtsProvider::begin_auth(port)
        .map_err(|e| format!("发起华为云码道授权失败：{}", e.user_message()))?;

    let url: tauri::Url = session
        .auth_url
        .parse()
        .map_err(|e| format!("授权地址不合法：{e}"))?;
    let window = WebviewWindowBuilder::new(&app, WINDOW, WebviewUrl::External(url))
        .title("登录华为云码道")
        .inner_size(1120.0, 780.0)
        .min_inner_size(860.0, 600.0)
        .center()
        // 登录态要留住：同一个平台下次重登往往一点就过。
        .data_directory(profile)
        .build()
        .map_err(|e| format!("登录窗口打开失败：{e}"))?;

    crate::login::logln(&app, "已打开华为云码道应用内授权窗口（登录态会保留）");
    progress(&app, Vendor::HuaweiCodeArts, "authorizing", "请在窗口里登录并确认授权");

    tauri::async_runtime::spawn(async move {
        // 就是上面那个监听器：交给 tokio 接管，端口始终在手里。
        let listener = match TcpListener::from_std(listener) {
            Ok(l) => l,
            Err(e) => {
                crate::login::logln(&app, &format!("接管回调端口失败：{e}"));
                finish(
                    &app,
                    Vendor::HuaweiCodeArts,
                    "partial",
                    "授权窗口已打开，但本地回调失败，请重试",
                );
                let _ = window.close();
                return;
            }
        };

        let callback = match wait_codearts_callback(&app, listener, HUAWEI_AUTH_DEADLINE).await {
            Ok(v) => v,
            Err(e) => {
                crate::login::logln(&app, &e);
                // 用户主动关窗与超时要分开说，否则会让人以为「等一等就能好」。
                let message = if app.get_webview_window(WINDOW).is_none() {
                    "已取消登录，账号未导入"
                } else {
                    "授权超时，账号未导入"
                };
                finish(&app, Vendor::HuaweiCodeArts, "partial", message);
                let _ = window.close();
                return;
            }
        };
        if let Some(err) = callback.error {
            crate::login::logln(&app, &format!("华为云码道授权被拒绝：{err}"));
            finish(
                &app,
                Vendor::HuaweiCodeArts,
                "partial",
                &format!("授权被拒绝：{err}"),
            );
            let _ = window.close();
            return;
        }
        let Some(code) = callback.code else {
            crate::login::logln(&app, "华为云码道回调里没有授权码");
            finish(&app, Vendor::HuaweiCodeArts, "partial", "授权失败：回调缺少授权码");
            let _ = window.close();
            return;
        };

        let provider = HuaweiCodeArtsProvider::new();
        let cred = match provider.exchange_code(&session, &code).await {
            Ok(c) => c,
            Err(e) => {
                crate::login::logln(
                    &app,
                    &format!("华为云码道换取凭据失败：{}", e.user_message()),
                );
                finish(
                    &app,
                    Vendor::HuaweiCodeArts,
                    "partial",
                    &format!("换取凭据失败：{}", e.user_message()),
                );
                let _ = window.close();
                return;
            }
        };

        // 令牌先落库：即便后面 Cookie 没拿到，账号也能用来签到、看余额。
        let account_id =
            match crate::commands::import_credential(&app, Vendor::HuaweiCodeArts, cred).await {
                Ok(crate::commands::ImportOutcome::Imported(id)) => id,
                Ok(crate::commands::ImportOutcome::KeptOld) => {
                    finish(&app, Vendor::HuaweiCodeArts, "done", "已保留原来的登录信息");
                    let _ = window.close();
                    return;
                }
                Err(e) => {
                    crate::login::logln(&app, &format!("华为云码道导入账号失败：{e}"));
                    finish(
                        &app,
                        Vendor::HuaweiCodeArts,
                        "partial",
                        &format!("导入账号失败：{e}"),
                    );
                    let _ = window.close();
                    return;
                }
            };

        progress(
            &app,
            Vendor::HuaweiCodeArts,
            "cookie",
            "账号已就位，正在读取官方明细…",
        );

        // 同窗口打开门户明细页：把 huaweicloud.com 下的会话坐实，再取 Cookie。
        let landing = cookie_landing(Vendor::HuaweiCodeArts)
            .map(|(u, _)| u)
            .unwrap_or_default();
        if let Ok(u) = landing.parse() {
            let _ = window.navigate(u);
        }

        match collect_cookie(&app, &window, Vendor::HuaweiCodeArts, &account_id, landing).await {
            Ok((name, _uid)) => {
                crate::login::logln(&app, "已同时保存华为云码道网页登录态");
                let tail = name.map(|n| format!("（网页账号「{n}」）")).unwrap_or_default();
                finish(
                    &app,
                    Vendor::HuaweiCodeArts,
                    "done",
                    &format!("登录完成：账号与官方明细都已就位{tail}"),
                );
                let _ = app.emit(
                    "ph://web-login",
                    serde_json::json!({
                        "accountId": account_id,
                        "ok": true,
                        "message": "网页登录成功，官方明细已可用",
                    }),
                );
            }
            Err(e) => {
                // Cookie 失败不算导入失败：令牌已落库，账号仍能签到、看余额。
                crate::login::logln(&app, &format!("华为云码道网页会话没取到：{e}"));
                finish(
                    &app,
                    Vendor::HuaweiCodeArts,
                    "partial",
                    "账号已导入，但官方明细的网页登录态没取到；再点一次登录即可补上",
                );
            }
        }
        let _ = app.emit("ph://changed", ());
        let _ = window.close();
    });

    Ok(())
}

struct CodeArtsCallback {
    code: Option<String>,
    error: Option<String>,
}

/// 等华为云码道的本地回调（`/oauth/callback?code=...`）。
///
/// 每 500 毫秒看一次窗口是否被关掉，避免关窗后还要空等到 10 分钟上限。
async fn wait_codearts_callback(
    app: &AppHandle,
    listener: TcpListener,
    limit: Duration,
) -> Result<CodeArtsCallback, String> {
    use ph_providers::codearts::AUTH_REDIRECT_PATH;

    let deadline = tokio::time::Instant::now() + limit;
    loop {
        if app.get_webview_window(WINDOW).is_none() {
            return Err("登录窗口已关闭，账号未导入".into());
        }
        let now = tokio::time::Instant::now();
        if now >= deadline {
            return Err("等待华为云码道授权回调超时（10 分钟），请重新发起".into());
        }
        let wait = (deadline - now).min(Duration::from_millis(500));
        let accept = tokio::time::timeout(wait, listener.accept()).await;
        let (mut stream, _) = match accept {
            Ok(Ok(pair)) => pair,
            Ok(Err(e)) => return Err(format!("接收授权回调失败：{e}")),
            Err(_) => continue,
        };
        let mut buf = [0u8; 8192];
        let read = match tokio::time::timeout(Duration::from_secs(5), stream.read(&mut buf)).await {
            Ok(Ok(n)) => n,
            _ => continue,
        };
        let request = String::from_utf8_lossy(&buf[..read]).to_string();
        let Some(target) = request
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
        else {
            continue;
        };
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        if path != AUTH_REDIRECT_PATH {
            crate::browser_login::respond(&mut stream, "PointHub 已收到请求").await;
            continue;
        }

        let params = ph_providers::oauth::parse_query(query);
        let get = |key: &str| {
            params
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.clone())
                .filter(|v| !v.is_empty())
        };
        let error = get("error").map(|code| {
            let msg = get("error_description").unwrap_or_default();
            if msg.is_empty() {
                code
            } else {
                format!("{code}：{msg}")
            }
        });

        crate::browser_login::respond(&mut stream, "华为云码道授权完成，正在返回…").await;
        return Ok(CodeArtsCallback {
            code: get("code"),
            error,
        });
    }
}

// ---------------------------------------------------------------- WorkBuddy

/// WorkBuddy 的官方插件授权：授权页搬进应用内窗口，后台轮询 `state` 拿令牌。
///
/// 它没有本地回调，也没有网页明细要求（官方明细直接用令牌），所以**没有 Cookie 阶段**：
/// 一次授权只落令牌，签到、余额、明细都走令牌接口。
fn start_workbuddy(app: AppHandle) -> Result<(), String> {
    use ph_providers::workbuddy::{AuthPoll, WorkBuddyProvider};
    use tauri::{WebviewUrl, WebviewWindowBuilder};

    let data_dir = app.state::<SharedState>().data_dir.clone();
    let profile = profile_dir_under(&data_dir, Vendor::WorkBuddy);

    if let Some(old) = app.get_webview_window(WINDOW) {
        let _ = old.close();
        std::thread::sleep(Duration::from_millis(300));
    }
    if let Err(e) = std::fs::create_dir_all(&profile) {
        return Err(format!("无法准备登录数据目录：{e}"));
    }

    // `begin_auth` 要先请求平台换授权链接，是异步的；窗口只能拿到链接后再建，
    // 所以整段放进后台任务。返回 `Ok` 只代表流程已启动，失败会通过事件与日志说明。
    tauri::async_runtime::spawn(async move {
        let provider = WorkBuddyProvider::new();
        let start = match provider.begin_auth().await {
            Ok(v) => v,
            Err(e) => {
                crate::login::logln(
                    &app,
                    &format!("发起 WorkBuddy 授权失败：{}", e.user_message()),
                );
                finish(
                    &app,
                    Vendor::WorkBuddy,
                    "partial",
                    &format!("发起授权失败：{}", e.user_message()),
                );
                return;
            }
        };

        let url: tauri::Url = match start.auth_url.parse() {
            Ok(u) => u,
            Err(e) => {
                crate::login::logln(&app, &format!("WorkBuddy 授权地址不合法：{e}"));
                finish(&app, Vendor::WorkBuddy, "partial", "授权地址不合法，请重试");
                return;
            }
        };
        let window = match WebviewWindowBuilder::new(&app, WINDOW, WebviewUrl::External(url))
            .title("登录 WorkBuddy")
            .inner_size(1120.0, 780.0)
            .min_inner_size(860.0, 600.0)
            .center()
            // 登录态要留住：同一个平台下次重登往往一点就过。
            .data_directory(profile)
            .build()
        {
            Ok(w) => w,
            Err(e) => {
                crate::login::logln(&app, &format!("登录窗口打开失败：{e}"));
                finish(&app, Vendor::WorkBuddy, "partial", "登录窗口打开失败，请重试");
                return;
            }
        };

        crate::login::logln(&app, "已打开 WorkBuddy 应用内授权窗口（登录态会保留）");
        progress(&app, Vendor::WorkBuddy, "authorizing", "请在窗口里登录并确认授权");

        let deadline = Instant::now() + WORKBUDDY_AUTH_DEADLINE;
        loop {
            if app.get_webview_window(WINDOW).is_none() {
                crate::login::logln(&app, "WorkBuddy 授权窗口已关闭，账号未导入");
                finish(&app, Vendor::WorkBuddy, "partial", "已取消登录，账号未导入");
                return;
            }
            if Instant::now() > deadline {
                crate::login::logln(&app, "等待 WorkBuddy 授权超时（10 分钟）");
                finish(&app, Vendor::WorkBuddy, "partial", "授权超时，账号未导入");
                let _ = window.close();
                return;
            }
            tokio::time::sleep(POLL_EVERY).await;

            match provider.poll_auth(&start.state).await {
                Ok(AuthPoll::Pending) => {}
                Ok(AuthPoll::Expired) => {
                    crate::login::logln(&app, "WorkBuddy 授权会话已失效");
                    finish(
                        &app,
                        Vendor::WorkBuddy,
                        "partial",
                        "授权链接已失效，请重新发起",
                    );
                    let _ = window.close();
                    return;
                }
                Ok(AuthPoll::Ready(cred)) => {
                    crate::login::logln(&app, "WorkBuddy 授权完成，拿到令牌，开始导入");
                    let auth = crate::login::CapturedAuth {
                        v: 2,
                        token: cred.access_token,
                        refresh_token: cred.refresh_token,
                        expires_at: cred.expires_at,
                        ua: String::new(),
                        origin: cred
                            .domain
                            .map(|d| format!("https://{d}"))
                            .unwrap_or_default(),
                    };
                    let credential =
                        crate::login::build_credential(Vendor::WorkBuddy, &auth);
                    match crate::commands::import_credential(
                        &app,
                        Vendor::WorkBuddy,
                        credential,
                    )
                    .await
                    {
                        Ok(crate::commands::ImportOutcome::Imported(_)) => finish(
                            &app,
                            Vendor::WorkBuddy,
                            "done",
                            "登录完成：账号已就位",
                        ),
                        Ok(crate::commands::ImportOutcome::KeptOld) => {
                            finish(&app, Vendor::WorkBuddy, "done", "已保留原来的登录信息");
                        }
                        Err(e) => {
                            crate::login::logln(
                                &app,
                                &format!("WorkBuddy 导入账号失败：{e}"),
                            );
                            finish(
                                &app,
                                Vendor::WorkBuddy,
                                "partial",
                                &format!("导入账号失败：{e}"),
                            );
                        }
                    }
                    let _ = window.close();
                    return;
                }
                Err(e) => {
                    crate::login::logln(
                        &app,
                        &format!(
                            "轮询 WorkBuddy 授权结果出错（会继续重试）：{}",
                            e.user_message()
                        ),
                    );
                }
            }
        }
    });

    Ok(())
}

/// 从窗口 Cookie 里取出该平台的会话头。
///
/// 域名片段直接复用 `cookie_landing`，保证「落地页域名」与「读 Cookie 的域名」
/// 永远一致；Trae 另有一套必需项判断（匿名会话不算登录）。
fn session_cookie(
    vendor: Vendor,
    cookies: &[tauri::webview::Cookie<'static>],
) -> Option<String> {
    match vendor {
        Vendor::TraeCn => crate::web_login::trae_cookie_header(cookies),
        _ => cookie_landing(vendor)
            .and_then(|(_, marker)| crate::web_login::cookie_header(cookies, marker)),
    }
}

/// 在已经登录的窗口里把 Cookie 取回来并落库。
///
/// 每轮都拿一次 Cookie 并探一次明细接口：只认「接口真的认可」，
/// 不认「Cookie 看起来像登录了」——登录页刚打开时的匿名会话就是这样混进来的。
async fn collect_cookie(
    app: &AppHandle,
    window: &tauri::WebviewWindow,
    vendor: Vendor,
    account_id: &str,
    landing: &str,
) -> Result<(Option<String>, Option<String>), String> {
    let deadline = Instant::now() + COOKIE_DEADLINE;
    let today = chrono::Local::now().date_naive();
    let from = today - chrono::Duration::days(6);
    let probe = Account::new(vendor, "probe", "probe");
    let mut last_note = String::new();
    let mut last_nav = Instant::now();

    loop {
        tokio::time::sleep(POLL_EVERY).await;
        // Windows 上读 Cookie 会阻塞到 WebView2 线程返回，必须在异步任务里做。
        let cookies = window.cookies().unwrap_or_default();
        let header = session_cookie(vendor, &cookies);
        let expired = Instant::now() > deadline;

        // 明细页是单页应用，第一次跳转有可能还停在半路（会话没落地）。
        // 隔十秒重新打开一次，别让「一次没跳成功」直接变成「明细读不到」。
        if header.is_none() && last_nav.elapsed() > Duration::from_secs(10) {
            if let Ok(u) = landing.parse() {
                let _ = window.navigate(u);
            }
            last_nav = Instant::now();
        }

        let mut csrf = None;
        let mut probe_ok = false;
        if let Some(cookie) = header.as_deref() {
            probe_ok = match vendor {
                // Qoder 的网页接口还要求 CSRF；没有它 Cookie 会被网关直接拒绝。
                Vendor::QoderCn => {
                    csrf = ph_providers::qoder::web_csrf(cookie).await.ok();
                    match csrf.as_deref() {
                        Some(token) => {
                            let candidate = Credential {
                                cookie: Some(cookie.to_string()),
                                web_csrf: Some(token.to_string()),
                                ..Default::default()
                            };
                            !matches!(
                                provider_for(vendor)
                                    .usage_page(&probe, &candidate, from, today, 1, 10)
                                    .await,
                                Err(ph_core::Error::Auth(_))
                            )
                        }
                        None => false,
                    }
                }
                // 华为门户未登录时返回跳转页；有内容才算登录成功（与网页登录同一口径）。
                Vendor::HuaweiCodeArts => ph_providers::codearts::web_session_ok(cookie).await,
                _ => {
                    let candidate = Credential {
                        cookie: Some(cookie.to_string()),
                        ..Default::default()
                    };
                    !matches!(
                        provider_for(vendor)
                            .usage_page(&probe, &candidate, from, today, 1, 10)
                            .await,
                        Err(ph_core::Error::Auth(_))
                    )
                }
            };
        }

        match verdict(header.is_some(), probe_ok, expired) {
            Verdict::Save => {
                let cookie = header.expect("verdict 判定可保存时 Cookie 一定存在");
                let (name, uid) = match vendor {
                    Vendor::TraeCn => match ph_providers::trae::web_user_info(&cookie).await {
                        Ok(Some(u)) => (u.name, u.uid),
                        _ => (None, None),
                    },
                    Vendor::QoderCn => {
                        match ph_providers::qoder::web_user_info(&cookie, csrf.as_deref()).await {
                            Ok(Some(u)) => (u.name, u.uid),
                            _ => (None, None),
                        }
                    }
                    Vendor::HuaweiCodeArts => {
                        match ph_providers::codearts::web_user_info(&cookie).await {
                            Ok(Some(u)) => (u.name, u.uid),
                            _ => (None, None),
                        }
                    }
                    _ => (None, None),
                };
                let state = app.state::<SharedState>();
                let mut engine = state.engine.lock().await;
                let matched = engine
                    .set_web_cookie(account_id, cookie, name.clone(), uid.clone(), csrf)
                    .map_err(|e| e.user_message())?;
                // 身份校验由引擎按平台唯一 id 完成；不一致不阻塞保存，但要留痕。
                if matched == Some(false) {
                    crate::login::logln(app, "网页账号与导入账号不一致，请确认是否登错号");
                }
                return Ok((name, uid));
            }
            Verdict::GiveUp => {
                return Err(if last_note.is_empty() {
                    "登录后一直读不到可用的网页会话".into()
                } else {
                    last_note
                });
            }
            Verdict::Wait => {
                if last_note.is_empty() && header.is_some() {
                    last_note = "网页会话已出现，但明细接口还没认可".into();
                }
            }
        }
    }
}

fn finish(app: &AppHandle, vendor: Vendor, phase: &'static str, message: &str) {
    progress(app, vendor, phase, message);
    let _ = app.emit("ph://login", message);
}

#[cfg(all(test, desktop))]
mod tests {
    use super::*;

    #[test]
    fn verdict_only_saves_when_probe_agrees() {
        // Cookie 拿到了、接口也认可：才允许落库。
        assert_eq!(verdict(true, true, false), Verdict::Save);
        // 匿名会话：有 Cookie 但接口还是 401，必须继续等。
        assert_eq!(verdict(true, false, false), Verdict::Wait);
        // 还没登录：继续等。
        assert_eq!(verdict(false, false, false), Verdict::Wait);
        // 到点了：放弃 Cookie 阶段，不能假装成功。
        assert_eq!(verdict(true, false, true), Verdict::GiveUp);
        assert_eq!(verdict(false, false, true), Verdict::GiveUp);
    }

    #[test]
    fn each_vendor_gets_its_own_profile_dir() {
        let base = Path::new("D:\\data");
        let trae = profile_dir_under(base, Vendor::TraeCn);
        let qoder = profile_dir_under(base, Vendor::QoderCn);
        let huawei = profile_dir_under(base, Vendor::HuaweiCodeArts);
        let workbuddy = profile_dir_under(base, Vendor::WorkBuddy);
        let doubao = profile_dir_under(base, Vendor::DoubaoWork);
        assert_ne!(trae, qoder, "不同平台不能共用网页数据目录");
        assert_ne!(trae, huawei, "不同平台不能共用网页数据目录");
        assert_ne!(qoder, huawei, "不同平台不能共用网页数据目录");
        assert_ne!(trae, workbuddy, "不同平台不能共用网页数据目录");
        assert_ne!(trae, doubao, "不同平台不能共用网页数据目录");
        assert!(trae.starts_with(base));
        assert!(trae.to_string_lossy().ends_with("trae-cn"));
        assert!(qoder.to_string_lossy().ends_with("qoder-cn"));
        assert!(huawei.to_string_lossy().ends_with("huawei-codedao"));
        assert!(workbuddy.to_string_lossy().ends_with("workbuddy"));
    }

    #[test]
    fn cookie_landing_matches_web_login_domain_marker() {
        // 落地页域名必须与取 Cookie 时用的域名片段一致，否则永远读不到。
        for (vendor, expected) in [
            (Vendor::TraeCn, "trae.cn"),
            (Vendor::QoderCn, "qoder.com.cn"),
            (Vendor::HuaweiCodeArts, "huaweicloud.com"),
        ] {
            let (url, marker) = cookie_landing(vendor).expect("已接入的平台必须有落地页");
            assert_eq!(marker, expected);
            assert!(url.starts_with("https://"), "{url}");
            assert!(url.contains(marker), "落地页 {url} 不含域名片段 {marker}");
        }
        // 豆包没有 OAuth 授权页，走的是应用内网页登录（`web_login`），没有落地页。
        assert!(cookie_landing(Vendor::DoubaoWork).is_none());
        // WorkBuddy 的官方明细用令牌，不需要网页会话，所以没有 Cookie 落地页。
        assert!(cookie_landing(Vendor::WorkBuddy).is_none());
    }

    #[test]
    fn qoder_is_not_sent_back_to_the_system_browser() {
        // 不降级：Qoder 的旧系统浏览器授权流程必须整段删除，只留一句明确的报错。
        let src = include_str!("browser_login.rs");
        assert!(src.contains("Qoder 请用应用内登录窗口"));
        assert!(
            !src.contains("fn start_qoder("),
            "系统浏览器授权路径不能留后门"
        );
    }

    #[test]
    fn huawei_is_not_sent_back_to_the_system_browser() {
        // 与 Trae / Qoder 同一口径：旧系统浏览器授权整段删除，只留一句明确的报错。
        let src = include_str!("browser_login.rs");
        assert!(src.contains("华为云码道请用应用内登录窗口"));
        assert!(
            !src.contains("fn start_codearts("),
            "系统浏览器授权路径不能留后门"
        );
        assert!(
            !src.contains("fn wait_codearts_callback("),
            "回调解析只留在应用内授权窗口里"
        );
    }

    #[test]
    fn workbuddy_is_not_sent_back_to_the_system_browser() {
        // WorkBuddy 的授权页也必须搬进应用内窗口；系统浏览器路径整段删除。
        let src = include_str!("browser_login.rs");
        assert!(src.contains("WorkBuddy 请用应用内登录窗口"));
        assert!(
            !src.contains("fn start_workbuddy("),
            "系统浏览器授权路径不能留后门"
        );
        assert!(!src.contains("open_in_browser"), "调起系统浏览器的工具应已删除");
    }

    #[test]
    fn workbuddy_has_no_cookie_stage() {
        // 它的官方明细用令牌，不需要网页会话；别为了「统一」硬塞一段 Cookie 流程。
        let src = include_str!("auth_window.rs");
        assert!(src.contains("Vendor::WorkBuddy => start_workbuddy(app)"));
        assert!(src.contains(".title(\"登录 WorkBuddy\")"));
        let body = src
            .split("fn start_workbuddy(")
            .nth(1)
            .and_then(|s| s.split("/// 从窗口 Cookie 里取出该平台的会话头。").next())
            .expect("start_workbuddy 应该存在");
        assert!(
            !body.contains("collect_cookie"),
            "WorkBuddy 没有网页明细要求，不该有 Cookie 阶段"
        );
    }

    #[test]
    fn huawei_landing_and_cookie_use_the_same_domain() {
        // 授权在门户、回调在 127.0.0.1，会话却落在 huaweicloud.com；
        // 落地页与取 Cookie 的域名片段必须是同一个，否则永远读不到。
        let (url, marker) = cookie_landing(Vendor::HuaweiCodeArts).unwrap();
        assert_eq!(marker, "huaweicloud.com");
        assert!(url.contains("/portal/settings/personal-usage"), "{url}");
        let src = include_str!("auth_window.rs");
        assert!(
            src.contains("Vendor::HuaweiCodeArts => ph_providers::codearts::web_session_ok"),
            "华为的 Cookie 判决必须和网页登录同一口径"
        );
    }

    #[test]
    fn token_is_saved_before_cookie() {
        // 顺序错了就直接失败：set_web_cookie 要求账号已有凭据。
        let src = include_str!("auth_window.rs");
        let import = src.find("import_credential(").expect("必须先导入令牌");
        let save = src.find("set_web_cookie(").expect("Cookie 阶段要落库");
        assert!(import < save, "必须先落令牌，再落 Cookie");
    }

    #[test]
    fn keeps_the_login_session_instead_of_wiping_it() {
        // 用户明确要「保留窗口登录态」：应用内授权窗口不能无条件清浏览数据，
        // 否则每次重登都要重新输密码。
        let src = include_str!("auth_window.rs");
        let body = src
            .split("fn start_trae(")
            .nth(1)
            .and_then(|s| s.split("async fn collect_cookie(").next())
            .expect("start_trae 应该存在");
        assert!(
            !body.contains("clear_all_browsing_data"),
            "保留登录态：不能每次都清浏览数据，换账号交给网页自带的「切换账号」"
        );
    }
}
