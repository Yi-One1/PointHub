//! 应用内授权窗口：**一次登录，同时拿到令牌与网页会话**。
//!
//! 以前导入账号要在系统浏览器里授权（换令牌），看官方明细还要在应用内窗口里
//! 再登一次网页（换 Cookie）。两类凭据平台分开给、换不出彼此，于是同一个号
//! 要输两次密码。
//!
//! 这里把授权页搬进应用内窗口：
//!
//! 1. 窗口打开平台的授权地址（与网页登录同一个域名，渲染早已验证过）；
//! 2. 用户在窗口里登录一次，本地回调 / 轮询拿到授权码；
//! 3. 换令牌 -> 立刻落库建账号；
//! 4. **同一个窗口**已经在登录态里了，顺手把 Cookie 取回来存进同一份凭据。
//!
//! 两个刻意的设计：
//!
//! - **登录态要留住**：窗口用平台自己的数据目录（`web-login/<平台>`），关窗不丢。
//!   要换号必须显式清（`switch_account`），否则重登一次就过、不用再输密码。
//! - **Cookie 阶段失败不算导入失败**：令牌已经落库，账号能签到、能看余额；
//!   只是明细还得再登一次。失败要如实说清楚，不能假装成功（D51 的同一口径）。

use crate::SharedState;
use ph_core::{Account, Credential, Vendor};
use ph_providers::provider_for;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
use tokio::net::TcpListener;

/// 窗口 id：同一时间只允许一个授权窗口，避免两个流程抢同一个 Cookie 容器。
const WINDOW: &str = "ph-auth";
/// 轮询间隔：Cookie 阶段比授权阶段轻，可以密一点。
const POLL_EVERY: Duration = Duration::from_millis(1500);
/// 授权阶段上限（Trae 授权页要求 5 分钟内完成）。
const AUTH_DEADLINE: Duration = Duration::from_secs(300);
/// Cookie 阶段上限：登录态已经在窗口里了，正常几秒内就能读到。
const COOKIE_DEADLINE: Duration = Duration::from_secs(60);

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
fn profile_dir_under(data_dir: &Path, vendor: Vendor) -> PathBuf {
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
/// 返回 `Err` 只表示「这次用不了应用内窗口」（平台不支持 / 窗口建不起来），
/// 调用方据此退回系统浏览器那条老路；窗口建好之后的一切结果都走事件。
pub fn start(app: AppHandle, vendor: Vendor, switch_account: bool) -> Result<(), String> {
    if cookie_landing(vendor).is_none() {
        return Err(format!("{} 暂不支持应用内授权", vendor.display()));
    }
    // G1 只接 Trae；Qoder / 华为按同一骨架接入后续补齐。
    if vendor != Vendor::TraeCn {
        return Err(format!("{} 的应用内授权还在接入中", vendor.display()));
    }
    start_trae(app, switch_account)
}

// ---------------------------------------------------------------- Trae CN

fn start_trae(app: AppHandle, switch_account: bool) -> Result<(), String> {
    use tauri::{WebviewUrl, WebviewWindowBuilder};

    let data_dir = app.state::<SharedState>().data_dir.clone();
    let profile = profile_dir_under(&data_dir, Vendor::TraeCn);

    // 先关掉上一次没关的窗口：它占着数据目录，不关就删不掉（删不掉就换不了号）。
    if let Some(old) = app.get_webview_window(WINDOW) {
        let _ = old.close();
        // WebView2 释放目录要一点时间，等一拍再删；删不掉要留痕，不能静默失败。
        std::thread::sleep(Duration::from_millis(400));
    }
    if switch_account {
        // 换号：只清这一个平台，别的平台的登录态不受影响。
        if profile.exists() {
            if let Err(e) = std::fs::remove_dir_all(&profile) {
                crate::login::logln(
                    &app,
                    &format!(
                        "清理 {} 登录态失败（可能仍会认成上一个账号）：{e}",
                        Vendor::TraeCn.display()
                    ),
                );
            }
        }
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
        .title("登录 Trae（一次登录，账号与明细一起就位）")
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
            Ok(id) => id,
            Err(e) => {
                crate::login::logln(&app, &format!("Trae 导入账号失败：{e}"));
                finish(&app, Vendor::TraeCn, "partial", &format!("导入账号失败：{e}"));
                let _ = window.close();
                return;
            }
        };

        progress(&app, Vendor::TraeCn, "cookie", "账号已就位，正在读取官方明细…");

        // 同窗口打开明细页：把该域名下的会话坐实，再取 Cookie。
        if let Some((landing, _)) = cookie_landing(Vendor::TraeCn) {
            if let Ok(u) = landing.parse() {
                let _ = window.navigate(u);
            }
        }

        let saved = collect_cookie(&app, &window, &account_id).await;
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

/// 在已经登录的窗口里把 Cookie 取回来并落库。
///
/// 每轮都拿一次 Cookie 并探一次明细接口：只认「接口真的认可」，
/// 不认「Cookie 看起来像登录了」——登录页刚打开时的匿名会话就是这样混进来的。
async fn collect_cookie(
    app: &AppHandle,
    window: &tauri::WebviewWindow,
    account_id: &str,
) -> Result<(Option<String>, Option<String>), String> {
    let deadline = Instant::now() + COOKIE_DEADLINE;
    let today = chrono::Local::now().date_naive();
    let from = today - chrono::Duration::days(6);
    let probe = Account::new(Vendor::TraeCn, "probe", "probe");
    let mut last_note = String::new();

    loop {
        tokio::time::sleep(POLL_EVERY).await;
        // Windows 上读 Cookie 会阻塞到 WebView2 线程返回，必须在异步任务里做。
        let cookies = window.cookies().unwrap_or_default();
        let header = crate::web_login::trae_cookie_header(&cookies);
        let expired = Instant::now() > deadline;

        let mut probe_ok = false;
        if let Some(cookie) = header.as_deref() {
            let candidate = Credential {
                cookie: Some(cookie.to_string()),
                ..Default::default()
            };
            probe_ok = !matches!(
                provider_for(Vendor::TraeCn)
                    .usage_page(&probe, &candidate, from, today, 1, 10)
                    .await,
                Err(ph_core::Error::Auth(_))
            );
        }

        match verdict(header.is_some(), probe_ok, expired) {
            Verdict::Save => {
                let cookie = header.expect("verdict 判定可保存时 Cookie 一定存在");
                let (name, uid) = match ph_providers::trae::web_user_info(&cookie).await {
                    Ok(Some(u)) => (u.name, u.uid),
                    _ => (None, None),
                };
                let state = app.state::<SharedState>();
                let mut engine = state.engine.lock().await;
                engine
                    .set_web_cookie(account_id, cookie, name.clone(), uid.clone(), None)
                    .map_err(|e| e.user_message())?;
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
        let doubao = profile_dir_under(base, Vendor::DoubaoWork);
        assert_ne!(trae, doubao, "不同平台不能共用网页数据目录");
        assert!(trae.starts_with(base));
        assert!(trae.to_string_lossy().ends_with("trae-cn"));
    }

    #[test]
    fn cookie_landing_matches_web_login_domain_marker() {
        // 落地页域名必须与取 Cookie 时用的域名片段一致，否则永远读不到。
        for (url, marker) in [cookie_landing(Vendor::TraeCn)].into_iter().flatten() {
            assert!(url.starts_with("https://"), "{url}");
            assert!(url.contains(marker), "落地页 {url} 不含域名片段 {marker}");
        }
        // 豆包没有 OAuth 授权页，走不到 Cookie 阶段。
        assert!(cookie_landing(Vendor::DoubaoWork).is_none());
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
            "保留登录态：只有 switch_account 时才清，不能每次都清"
        );
    }
}
