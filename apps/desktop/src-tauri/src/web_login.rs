//! 软件内网页登录：打开平台官网，等登录完成后读取网页会话 Cookie。
//!
//! 网页版把登录态放在 HttpOnly 的 `sessionid` Cookie 里，IDE 令牌读不到官方明细。
//! 这里用一个独立 WebView 打开官网，轮询读取该窗口的 Cookie，
//! 拿到 `sessionid` 后只把 Cookie 写进当前账号的加密凭据仓（不新建账号）。
//!
//! 注意：
//! - Cookie 绝不写日志，也不回传前端；
//! - 用户关闭窗口或超时都发一条失败事件，界面据此恢复按钮；
//! - 读 Cookie 必须放在异步任务里（Windows 上同步读会死锁）。

use crate::SharedState;
use ph_core::{Account, Credential, Error, Vendor};
use ph_providers::provider_for;
use serde::Serialize;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State};

/// 登录窗口的固定 id：同一时间只允许一个，避免多个窗口互相覆盖 Cookie。
const WINDOW: &str = "web-login";
/// 直接打开登录页，避免用户还要在官网右上角找一次「登录」。
const LOGIN_URL: &str = "https://www.trae.cn/login";
const POLL_EVERY: Duration = Duration::from_millis(1500);
const DEADLINE: Duration = Duration::from_secs(300);

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct WebLoginEvent {
    account_id: String,
    ok: bool,
    message: String,
}

fn announce(app: &AppHandle, account_id: &str, ok: bool, message: &str) {
    let _ = app.emit(
        "ph://web-login",
        WebLoginEvent {
            account_id: account_id.to_string(),
            ok,
            message: message.to_string(),
        },
    );
}

/// 打开网页登录窗口，登录成功后把 Cookie 保存到指定账号。
#[tauri::command]
pub async fn web_login(
    app: AppHandle,
    state: State<'_, SharedState>,
    account_id: String,
) -> Result<(), String> {
    crate::commands::remote_guard(state.inner()).await?;

    let account = {
        let engine = state.engine.lock().await;
        engine
            .accounts()
            .iter()
            .find(|a| a.id == account_id)
            .cloned()
            .ok_or_else(|| format!("账号不存在：{account_id}"))?
    };
    if account.vendor != Vendor::TraeCn {
        return Err("目前只支持 Trae 网页登录读取官方明细".into());
    }

    #[cfg(desktop)]
    {
        start(app, account)
    }
    #[cfg(mobile)]
    {
        let _ = (app, account);
        Err("手机端暂不支持网页登录读取明细，请在电脑上操作".into())
    }
}

#[cfg(desktop)]
fn start(app: AppHandle, account: Account) -> Result<(), String> {
    use tauri::{WebviewUrl, WebviewWindowBuilder};

    let account_id = account.id.clone();
    let label = account.label.clone();

    // 上一次没关的窗口先关掉，保证 Cookie 来自这一次登录。
    if let Some(old) = app.get_webview_window(WINDOW) {
        let _ = old.close();
    }
    let url: tauri::Url = LOGIN_URL
        .parse()
        .map_err(|e| format!("登录地址不合法：{e}"))?;
    let window = WebviewWindowBuilder::new(&app, WINDOW, WebviewUrl::External(url.clone()))
        .title(format!("登录 Trae · {label}"))
        .inner_size(1120.0, 780.0)
        .min_inner_size(860.0, 600.0)
        .center()
        .build()
        .map_err(|e| format!("登录窗口打开失败：{e}"))?;

    // 窗口可能还留着上一次的网页登录态：登错账号时用户点「重新登录」必须能换号，
    // 所以每次打开都先清掉这个窗口的浏览数据，再回到登录页。
    if let Err(e) = window.clear_all_browsing_data() {
        crate::login::logln(&app, &format!("清理网页登录窗口数据失败：{e}"));
    }
    if let Err(e) = window.navigate(url) {
        crate::login::logln(&app, &format!("打开登录页失败：{e}"));
    }

    crate::login::logln(&app, "已打开 Trae 网页登录窗口，等待登录完成");

    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        let deadline = Instant::now() + DEADLINE;
        loop {
            tokio::time::sleep(POLL_EVERY).await;
            if handle.get_webview_window(WINDOW).is_none() {
                crate::login::logln(&handle, "网页登录窗口已关闭，未保存新的登录态");
                announce(&handle, &account_id, false, "已取消网页登录");
                return;
            }
            if Instant::now() > deadline {
                crate::login::logln(&handle, "网页登录超时（5 分钟），未完成登录");
                announce(&handle, &account_id, false, "网页登录超时，请重新尝试");
                if let Some(w) = handle.get_webview_window(WINDOW) {
                    let _ = w.close();
                }
                return;
            }

            // Windows 上该调用会阻塞到 WebView2 线程返回，所以必须在异步任务里做。
            let cookies = match window.cookies() {
                Ok(v) => v,
                Err(_) => continue,
            };
            let Some(cookie) = cookie_header(&cookies) else {
                continue;
            };

            // 只看 `sessionid` 不够：登录页刚打开时会有匿名会话。先拿它查一次明细，
            // 只有接口认可（200）才保存；401/1001 说明还没真正登录完，继续等。
            let candidate = Credential {
                cookie: Some(cookie.clone()),
                ..Default::default()
            };
            let today = chrono::Local::now().date_naive();
            let from = today - chrono::Duration::days(6);
            if let Err(Error::Auth(_)) =
                provider_for(Vendor::TraeCn)
                    .usage_page(&account, &candidate, from, today, 1, 10)
                    .await
            {
                continue;
            }

            // 仪表盘 SSR 里有网页账号昵称，用它和导入账号的昵称比对；
            // 拿不到就退回 uid 比对，不阻塞保存登录态。
            let web_user = ph_providers::trae::web_user_info(&cookie)
                .await
                .ok()
                .flatten();
            let (web_name, web_uid) = match web_user {
                Some(u) => (u.name, u.uid),
                None => (None, None),
            };
            let shown_name = web_name.clone();

            let saved = {
                let state = handle.state::<SharedState>();
                let mut engine = state.engine.lock().await;
                engine.set_web_cookie(&account_id, cookie, web_name, web_uid)
            };
            match saved {
                Ok(matches) => {
                    crate::login::logln(&handle, "已保存 Trae 网页登录态");
                    let message = match matches {
                        Some(true) => match shown_name {
                            Some(name) => format!("网页登录成功，网页账号「{name}」与导入账号一致"),
                            None => "网页登录成功，网页账号与导入账号一致".into(),
                        },
                        Some(false) => match shown_name {
                            Some(name) => format!(
                                "网页登录成功，但网页账号「{name}」与导入账号不一致，请确认是否登错号"
                            ),
                            None => {
                                "网页登录成功，但网页账号与导入账号不一致，请确认是否登错号"
                                    .into()
                            }
                        },
                        None => "网页登录成功，已开始读取官方明细".into(),
                    };
                    announce(&handle, &account_id, true, &message);
                }
                Err(e) => {
                    crate::login::logln(
                        &handle,
                        &format!("保存网页登录态失败：{}", e.user_message()),
                    );
                    announce(
                        &handle,
                        &account_id,
                        false,
                        &format!("保存登录态失败：{}", e.user_message()),
                    );
                }
            }
            let _ = window.close();
            return;
        }
    });

    Ok(())
}

/// 从窗口 Cookie 里拼出请求头；没有登录会话（`sessionid`）时返回 None。
///
/// 只取 Trae 域下的 Cookie，避免把埋点/安全 SDK 的无关 Cookie 一起发出去。
#[cfg(desktop)]
fn cookie_header(cookies: &[tauri::webview::Cookie<'static>]) -> Option<String> {
    let mut has_session = false;
    let mut has_user = false;
    let mut parts = Vec::new();
    for c in cookies {
        if let Some(domain) = c.domain() {
            if !domain.to_ascii_lowercase().contains("trae.cn") {
                continue;
            }
        }
        let name = c.name();
        if name.is_empty() {
            continue;
        }
        if name == "sessionid" || name == "sessionid_ss" {
            has_session = true;
        }
        // `uid_tt` 只在真正登录成功后才会下发；登录页刚打开时的匿名 sessionid
        // 没有它，看到 sessionid 就保存会把未登录态写进账号。
        if name == "uid_tt" || name == "uid_tt_ss" || name == "sid_tt" {
            has_user = true;
        }
        parts.push(format!("{name}={}", c.value()));
    }
    if has_session && has_user && !parts.is_empty() {
        Some(parts.join("; "))
    } else {
        None
    }
}

#[cfg(all(test, desktop))]
mod tests {
    use super::*;
    use tauri::webview::cookie::{Cookie, SameSite};

    fn cookie(name: &'static str, value: &'static str, domain: &'static str) -> Cookie<'static> {
        Cookie::build((name, value))
            .domain(domain)
            .path("/")
            .same_site(SameSite::Lax)
            .build()
    }

    #[test]
    fn joins_only_trae_cookies() {
        let cookies = vec![
            cookie("sessionid", "abc", ".trae.cn"),
            cookie("sid_tt", "def", ".trae.cn"),
            cookie("_ga", "track", ".google.com"),
        ];
        assert_eq!(
            cookie_header(&cookies).as_deref(),
            Some("sessionid=abc; sid_tt=def")
        );
    }

    #[test]
    fn requires_session_cookie() {
        let cookies = vec![cookie("_ga", "track", ".trae.cn")];
        assert!(cookie_header(&cookies).is_none());
        assert!(cookie_header(&[]).is_none());
    }
}
