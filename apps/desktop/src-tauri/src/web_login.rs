//! 软件内网页登录：打开平台官网，等登录完成后读取网页会话 Cookie。
//!
//! 网页版把登录态放在 HttpOnly Cookie 里，IDE 令牌读不到完整的官方明细。
//! 这里用一个独立 WebView 打开官网，轮询读取该窗口的 Cookie：
//!
//! - Trae：需要 `sessionid` + `uid_tt`，再用明细接口确认真正登录；
//! - Qoder：读取 `qoder.com.cn` 的 Cookie 与页面里的 `window.csrfToken`，
//!   用网页明细接口确认真正登录。
//!
//! 拿到有效会话后只把凭据写进当前账号的加密凭据仓（不新建账号）。
//!
//! 窗口数据目录按平台分开：豆包工作再按账号分开——重登时保留该账号的登录态，
//! 添加新账号仍从干净窗口开始，保证能在同一个入口下添加多个豆包账号。
//! 其余平台每次清空，保证给已有账号「补会话」时能换号。
//!
//! 注意：
//! - Cookie / CSRF 绝不写日志，也不回传前端；
//! - 用户关闭窗口或超时都发一条失败事件，界面据此恢复按钮；
//! - 读 Cookie 必须放在异步任务里（Windows 上同步读会死锁）。

use crate::SharedState;
use ph_core::{Account, Credential, Error, Vendor};
use ph_providers::provider_for;
use serde::Serialize;
#[cfg(desktop)]
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State};

/// 登录窗口的固定 id：同一时间只允许一个，避免多个窗口互相覆盖 Cookie。
const WINDOW: &str = "web-login";
const POLL_EVERY: Duration = Duration::from_millis(1500);
const DEADLINE: Duration = Duration::from_secs(300);

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct WebLoginEvent {
    account_id: String,
    ok: bool,
    message: String,
}

/// 各平台的网页登录入口。
struct WebLoginConfig {
    /// 直接打开登录页/账号页，避免用户还要在官网里找一次「登录」。
    login_url: &'static str,
    /// Cookie 域名里必须包含的片段。
    domain_marker: &'static str,
    /// 窗口标题与提示里用的平台名。
    name: &'static str,
}

fn config_for(vendor: Vendor) -> Option<WebLoginConfig> {
    match vendor {
        Vendor::TraeCn => Some(WebLoginConfig {
            login_url: "https://www.trae.cn/login",
            domain_marker: "trae.cn",
            name: "Trae",
        }),
        Vendor::QoderCn => Some(WebLoginConfig {
            // 未登录时会自动跳到 SSO，登录后回到账号用量页。
            login_url: "https://qoder.com.cn/account/usage",
            domain_marker: "qoder.com.cn",
            name: "Qoder",
        }),
        Vendor::HuaweiCodeArts => Some(WebLoginConfig {
            // 直接打开「设置 → 用量」，登录后就是官方使用明细/获取明细。
            login_url:
                "https://codearts.huaweicloud.com/portal/settings/personal-usage?locale=zh-cn",
            domain_marker: "huaweicloud.com",
            name: "华为云码道",
        }),
        Vendor::DoubaoWork => Some(WebLoginConfig {
            // 豆包工作的签到状态与额度都在网页端；登录后会话长期有效（客户端同源）。
            login_url: ph_providers::doubao::LOGIN_URL,
            domain_marker: "doubao.com",
            name: "豆包工作",
        }),
        _ => None,
    }
}

/// 登录窗口是否保留上次的登录态（不清浏览数据）。
///
/// 豆包给**已有账号重登**时保留该账号的专属目录，下次不用再输密码；**添加账号**
/// 必须从干净窗口开始，否则窗口会识别到当前已登录的豆包账号、瞬间建号关窗，
/// 用户没机会换号。其余平台的网页登录窗口是给已有账号「补会话」用的，
/// 每次清空，登错账号时可以干净重来。
pub(crate) fn keeps_login_state(vendor: Vendor, adding: bool) -> bool {
    vendor == Vendor::DoubaoWork && !adding
}

/// 豆包工作按账号分开的窗口数据目录。
///
/// `account_id` 为 `None` 表示「添加账号」用的临时目录；成功建号后再认领为该账号
/// 的专属目录（见 `adopt_doubao_profile`），下次重登就能免密。
#[cfg(desktop)]
fn doubao_profile(data_dir: &Path, account_id: Option<&str>) -> PathBuf {
    let base = crate::auth_window::profile_dir_under(data_dir, Vendor::DoubaoWork);
    match account_id {
        Some(id) => base.join("accounts").join(id),
        None => base.join("new"),
    }
}

/// 把「添加账号」用的临时目录认领为新账号的专属目录。
///
/// 动作用在窗口关闭之后：WebView2 释放数据目录需要一点时间，失败就重试几次；
/// 仍失败只影响「下次重登要不要再输密码」，不影响账号本身。
#[cfg(desktop)]
async fn adopt_doubao_profile(app: &AppHandle, account_id: &str) {
    let data_dir = app.state::<SharedState>().data_dir.clone();
    let base = crate::auth_window::profile_dir_under(&data_dir, Vendor::DoubaoWork);
    let from = base.join("new");
    if !from.exists() {
        return;
    }
    let to = base.join("accounts").join(account_id);
    if let Some(parent) = to.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    // Windows 下目标目录已存在时 rename 会失败；旧登录态已过期或被替换，先删掉。
    if to.exists() {
        let _ = std::fs::remove_dir_all(&to);
    }
    for attempt in 0..4 {
        match std::fs::rename(&from, &to) {
            Ok(()) => {
                crate::login::logln(app, "已保存豆包账号的独立登录态");
                return;
            }
            Err(e) if attempt == 3 => {
                crate::login::logln(
                    app,
                    &format!("保存豆包独立登录态失败（下次重登需再输一次密码）：{e}"),
                );
                return;
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(500)).await,
        }
    }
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
    let config = config_for(account.vendor)
        .ok_or_else(|| "该平台暂不支持网页登录读取官方明细".to_string())?;

    #[cfg(desktop)]
    {
        start(app, LoginTarget::Existing(account), config)
    }
    #[cfg(mobile)]
    {
        let _ = (app, account, config);
        Err("手机端暂不支持网页登录读取明细，请在电脑上操作".into())
    }
}

/// 没有 OAuth 授权页的平台（豆包工作）用：登录成功后直接建账号。
///
/// 与 `web_login` 的区别只有落库方式——窗口、轮询、身份校验都是同一套代码，
/// 避免两条登录路径慢慢长歪。
#[tauri::command]
pub async fn web_login_new(
    app: AppHandle,
    state: State<'_, SharedState>,
    vendor: String,
) -> Result<(), String> {
    crate::commands::remote_guard(state.inner()).await?;
    let v = Vendor::parse(&vendor).ok_or_else(|| format!("不认识的平台：{vendor}"))?;
    let config = config_for(v)
        .ok_or_else(|| format!("{} 不支持网页登录", v.display()))?;

    #[cfg(desktop)]
    {
        start(app, LoginTarget::New(v), config)
    }
    #[cfg(mobile)]
    {
        let _ = (app, v, config);
        Err("手机端暂不支持网页登录，请在电脑上操作".into())
    }
}

/// 网页登录的目标：给已有账号补会话，还是登录后直接建一个新账号。
///
/// 后者用于没有 OAuth 授权页的平台（豆包工作）：它给不出可换令牌的授权码，
/// 只能在本应用的登录窗口里登一次，把网页会话落库。
#[cfg(desktop)]
enum LoginTarget {
    Existing(Account),
    New(Vendor),
}

#[cfg(desktop)]
fn start(app: AppHandle, target: LoginTarget, config: WebLoginConfig) -> Result<(), String> {
    use tauri::{WebviewUrl, WebviewWindowBuilder};

    let vendor = match &target {
        LoginTarget::Existing(a) => a.vendor,
        LoginTarget::New(v) => *v,
    };
    let account_id = match &target {
        LoginTarget::Existing(a) => a.id.clone(),
        LoginTarget::New(_) => String::new(),
    };
    let title_suffix = match &target {
        LoginTarget::Existing(a) => format!(" · {}", a.label),
        LoginTarget::New(_) => String::new(),
    };

    // 上一次没关的窗口先关掉，保证 Cookie 来自这一次登录。
    if let Some(old) = app.get_webview_window(WINDOW) {
        let _ = old.close();
        // 换数据目录时 WebView2 需要一点时间释放旧实例，否则会拒绝建窗。
        std::thread::sleep(Duration::from_millis(300));
    }
    let url: tauri::Url = config
        .login_url
        .parse()
        .map_err(|e| format!("登录地址不合法：{e}"))?;

    let adding = matches!(&target, LoginTarget::New(_));
    let keep_login = keeps_login_state(vendor, adding);
    let mut builder = WebviewWindowBuilder::new(&app, WINDOW, WebviewUrl::External(url.clone()))
        .title(format!("登录 {}{title_suffix}", config.name))
        .inner_size(1120.0, 780.0)
        .min_inner_size(860.0, 600.0)
        .center();
    if vendor == Vendor::DoubaoWork {
        let profile = doubao_profile(
            &app.state::<SharedState>().data_dir,
            (!adding).then_some(account_id.as_str()),
        );
        if let Err(e) = std::fs::create_dir_all(&profile) {
            return Err(format!("无法准备登录数据目录：{e}"));
        }
        // 重登用账号专属目录；添加账号用干净的临时目录，成功后再认领。
        builder = builder.data_directory(profile);
    }
    let window = builder
        .build()
        .map_err(|e| format!("登录窗口打开失败：{e}"))?;

    // 豆包重登保留该账号的专属目录；添加账号与其它平台一样从干净窗口开始。
    if !keep_login {
        if let Err(e) = window.clear_all_browsing_data() {
            crate::login::logln(&app, &format!("清理网页登录窗口数据失败：{e}"));
        }
    }
    if let Err(e) = window.navigate(url) {
        crate::login::logln(&app, &format!("打开登录页失败：{e}"));
    }

    crate::login::logln(
        &app,
        &format!("已打开 {} 网页登录窗口，等待登录完成", config.name),
    );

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
            let cookie = match vendor {
                // Trae 只看 sessionid 不够：登录页刚打开时会有匿名会话，
                // 必须等 `uid_tt` 下发才算真正登录。
                Vendor::TraeCn => trae_cookie_header(&cookies),
                // 豆包与 Trae 同属字节账号体系：只有匿名的 ttwid 不算登录，
                // 必须同时拿到 sessionid 与 uid_tt/sid_tt。
                Vendor::DoubaoWork => doubao_cookie_header(&cookies),
                _ => cookie_header(&cookies, config.domain_marker),
            };
            let Some(cookie) = cookie else {
                continue;
            };

            // Qoder 的网页接口还要求 CSRF；没有它 Cookie 会被网关直接拒绝。
            let csrf = match vendor {
                Vendor::QoderCn => match ph_providers::qoder::web_csrf(&cookie).await {
                    Ok(v) => Some(v),
                    Err(_) => continue,
                },
                _ => None,
            };

            // 先拿当前时间范围查一次明细，只有接口认可（200）才保存；
            // 401/1001 说明还没真正登录完，继续等。
            let candidate = Credential {
                cookie: Some(cookie.clone()),
                web_csrf: csrf.clone(),
                ..Default::default()
            };
            let today = chrono::Local::now().date_naive();
            let from = today - chrono::Duration::days(6);
            // 验证接口需要一个 Account：新账号模式还没建号，用同平台的临时壳就够了
            // （明细接口只认 vendor 与 id，不读账号名）。
            let probe = match &target {
                LoginTarget::Existing(a) => a.clone(),
                LoginTarget::New(v) => Account::new(*v, "probe", "probe"),
            };
            let valid = match vendor {
                // 华为云码道：门户未登录会返回 804 字节跳转页，有内容才算登录成功。
                Vendor::HuaweiCodeArts => {
                    ph_providers::codearts::web_session_ok(&cookie).await
                }
                // 豆包工作没有明细页可探，直接问账号信息：拿得到 uid 才算登录。
                Vendor::DoubaoWork => {
                    matches!(
                        ph_providers::doubao::web_user_info(&cookie).await,
                        Ok(Some(u)) if u.uid.is_some()
                    )
                }
                _ => !matches!(
                    provider_for(vendor)
                        .usage_page(&probe, &candidate, from, today, 1, 10)
                        .await,
                    Err(Error::Auth(_))
                ),
            };
            if !valid {
                continue;
            }

            // 网页账号昵称用于提示；唯一 id 用于和导入账号比对，不阻塞保存。
            let (web_name, web_uid) = match vendor {
                Vendor::TraeCn => match ph_providers::trae::web_user_info(&cookie).await {
                    Ok(Some(u)) => (u.name, u.uid),
                    _ => (None, None),
                },
                Vendor::QoderCn => match ph_providers::qoder::web_user_info(
                    &cookie,
                    csrf.as_deref(),
                )
                .await
                {
                    Ok(Some(u)) => (u.name, u.uid),
                    _ => (None, None),
                },
                Vendor::HuaweiCodeArts => {
                    match ph_providers::codearts::web_user_info(&cookie).await {
                        Ok(Some(u)) => (u.name, u.uid),
                        _ => (None, None),
                    }
                }
                Vendor::DoubaoWork => match ph_providers::doubao::web_user_info(&cookie).await {
                    Ok(Some(u)) => (u.name, u.uid),
                    _ => (None, None),
                },
                _ => (None, None),
            };
            let shown_name = web_name.clone();

            // 两种目标走不同的落库方式：已有账号补会话，或直接建一个新账号。
            enum Saved {
                Updated(Option<bool>),
                Created { id: String, label: String, existed: bool },
            }
            let saved: Result<Saved, ph_core::Error> = {
                let state = handle.state::<SharedState>();
                let mut engine = state.engine.lock().await;
                match &target {
                    LoginTarget::Existing(_) => engine
                        .set_web_cookie(&account_id, cookie, web_name, web_uid, csrf)
                        .map(Saved::Updated),
                    LoginTarget::New(v) => engine
                        .create_web_account(*v, None, cookie, web_name, web_uid, csrf)
                        .map(|(acc, existed)| Saved::Created {
                            id: acc.id,
                            label: acc.label,
                            existed,
                        }),
                }
            };
            match saved {
                Ok(saved) => {
                    crate::login::logln(
                        &handle,
                        &format!("已保存 {} 网页登录态", config.name),
                    );
                    // 只记名字与有效期，不记值：下次「能撑多久」就有据可查。
                    log_cookie_lifetimes(&handle, &cookies, config.domain_marker);
                    let (target_id, message) = match saved {
                        Saved::Updated(matches) => {
                            let message = match matches {
                                Some(true) => match shown_name {
                                    Some(name) => {
                                        format!("网页登录成功，网页账号「{name}」与导入账号一致")
                                    }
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
                            (account_id.clone(), message)
                        }
                        // 新账号：直接把新 id 交给界面，前端据此刷新并高亮。
                        Saved::Created { id, label, existed } => {
                            let message = if existed {
                                format!("已更新账号「{label}」的网页登录态")
                            } else {
                                format!("已添加账号「{label}」")
                            };
                            (id, message)
                        }
                    };
                    announce(&handle, &target_id, true, &message);
                    // 新建账号时主界面还不知道多了这一条：让它重拉一次状态。
                    let _ = handle.emit("ph://changed", ());

                    // 添加账号成功后，把干净窗口的数据认领为该账号的专属目录，
                    // 下次从明细页重登就不用再输密码。
                    if adding && vendor == Vendor::DoubaoWork {
                        let handle = handle.clone();
                        let id = target_id.clone();
                        tauri::async_runtime::spawn(async move {
                            // 等窗口真正关闭、WebView2 释放目录后再改名。
                            tokio::time::sleep(Duration::from_millis(800)).await;
                            adopt_doubao_profile(&handle, &id).await;
                        });
                    }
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

/// 从窗口 Cookie 里拼出请求头；没有该域名下的 Cookie 时返回 None。
#[cfg(desktop)]
pub(crate) fn cookie_header(
    cookies: &[tauri::webview::Cookie<'static>],
    domain_marker: &str,
) -> Option<String> {
    let mut parts = Vec::new();
    for c in cookies {
        if let Some(domain) = c.domain() {
            if !domain.to_ascii_lowercase().contains(domain_marker) {
                continue;
            }
        }
        let name = c.name();
        if name.is_empty() {
            continue;
        }
        parts.push(format!("{name}={}", c.value()));
    }
    (!parts.is_empty()).then(|| parts.join("; "))
}

/// Cookie 有效期的说明文本（**只有名字与时间，不含值**）。
///
/// 用途只有一个：下次「昨天登录今天就不行」时，日志里能直接看出这批 Cookie
/// 是会话 Cookie 还是有明确期限，省得再猜。`None` 表示会话 Cookie。
fn cookie_lifetime_note(items: &[(String, Option<i64>)]) -> String {
    items
        .iter()
        .map(|(name, exp)| match exp {
            None => format!("{name}=会话"),
            Some(ts) => {
                let stamp = match chrono::DateTime::from_timestamp(*ts, 0) {
                    Some(d) => d
                        .with_timezone(&chrono::Local)
                        .format("%m-%d %H:%M")
                        .to_string(),
                    None => "?".to_string(),
                };
                format!("{name}=至{stamp}")
            }
        })
        .collect::<Vec<_>>()
        .join("，")
}

/// `cookie::Expiration` → epoch 秒；会话 Cookie（无明确期限）返回 None。
#[cfg(desktop)]
fn cookie_expiry_epoch(exp: Option<tauri::webview::cookie::Expiration>) -> Option<i64> {
    match exp? {
        tauri::webview::cookie::Expiration::DateTime(t) => Some(t.unix_timestamp()),
        tauri::webview::cookie::Expiration::Session => None,
    }
}

/// 把本次登录拿到的 Cookie 名字与有效期写进 `logs/login.log`。
#[cfg(desktop)]
fn log_cookie_lifetimes(
    app: &AppHandle,
    cookies: &[tauri::webview::Cookie<'static>],
    domain_marker: &str,
) {
    let items: Vec<(String, Option<i64>)> = cookies
        .iter()
        .filter(|c| {
            c.domain()
                .map(|d| d.to_ascii_lowercase().contains(domain_marker))
                .unwrap_or(true)
        })
        .filter(|c| !c.name().is_empty())
        .map(|c| (c.name().to_string(), cookie_expiry_epoch(c.expires())))
        .collect();
    if items.is_empty() {
        return;
    }
    crate::login::logln(app, &format!("网页 Cookie 有效期：{}", cookie_lifetime_note(&items)));
}

/// Trae 专用：必须同时看到会话与登录后才下发的 `uid_tt`。///
/// 只看 `sessionid` 会把登录页刚打开时的匿名会话一起保存进账号。
#[cfg(desktop)]
pub(crate) fn trae_cookie_header(cookies: &[tauri::webview::Cookie<'static>]) -> Option<String> {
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

#[cfg(desktop)]
fn doubao_cookie_header(cookies: &[tauri::webview::Cookie<'static>]) -> Option<String> {
    let mut has_session = false;
    let mut has_user = false;
    let mut parts = Vec::new();
    for c in cookies {
        if let Some(domain) = c.domain() {
            if !domain.to_ascii_lowercase().contains("doubao.com") {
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
    use std::path::Path;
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
            trae_cookie_header(&cookies).as_deref(),
            Some("sessionid=abc; sid_tt=def")
        );
    }

    #[test]
    fn requires_session_cookie() {
        let cookies = vec![cookie("_ga", "track", ".trae.cn")];
        assert!(trae_cookie_header(&cookies).is_none());
        assert!(trae_cookie_header(&[]).is_none());
    }

    #[test]
    fn joins_qoder_cookies_by_domain() {
        let cookies = vec![
            cookie("qoder_session", "abc", ".qoder.com.cn"),
            cookie("cna", "track", ".aliyun.com"),
        ];
        assert_eq!(
            cookie_header(&cookies, "qoder.com.cn").as_deref(),
            Some("qoder_session=abc")
        );
        assert!(cookie_header(&cookies, "qoder.com.cn").is_some());
        assert!(cookie_header(&[], "qoder.com.cn").is_none());
    }

    #[test]
    fn cookie_lifetime_note_marks_session_cookies() {
        // 会话 Cookie 没有明确期限，必须写成「会话」而不是编一个时间。
        let note = cookie_lifetime_note(&[
            ("HWSID".to_string(), None),
            ("tgw_l7_route".to_string(), Some(1_800_000_000)),
        ]);
        assert!(note.contains("HWSID=会话"), "{note}");
        assert!(note.contains("tgw_l7_route=至"), "{note}");
        // 只记名字与期限：调用方传进来就只有这两样，值是拿不到的。
        assert_eq!(note.matches('=').count(), 2, "{note}");
    }

    #[test]
    fn only_doubao_relogin_keeps_the_login_window_state() {
        // 豆包重登保留该账号的专属目录，下次不用再输密码。
        assert!(keeps_login_state(Vendor::DoubaoWork, false));
        // 但「添加账号」必须从干净窗口开始，否则会直接占用当前已登录的账号、没机会换号。
        assert!(!keeps_login_state(Vendor::DoubaoWork, true));
        // 其余平台是给已有账号「补会话」，登错号时必须能清干净重来。
        for vendor in [
            Vendor::TraeCn,
            Vendor::QoderCn,
            Vendor::HuaweiCodeArts,
            Vendor::WorkBuddy,
        ] {
            assert!(
                !keeps_login_state(vendor, false),
                "{} 的网页登录窗口应每次清空",
                vendor.display()
            );
        }
    }

    #[test]
    fn doubao_profiles_are_per_account() {
        let base = Path::new("data");
        let a = doubao_profile(base, Some("acc-a"));
        let b = doubao_profile(base, Some("acc-b"));
        let new = doubao_profile(base, None);
        // 与三个应用内授权平台同一套目录约定：data/web-login/<平台>/accounts/<账号>。
        assert!(a.starts_with(base));
        assert!(a.to_string_lossy().contains("web-login"));
        assert!(a.to_string_lossy().contains("doubao-work"));
        assert!(a.ends_with(Path::new("accounts").join("acc-a")));
        assert_ne!(a, b, "不同豆包账号不能共用窗口数据");
        assert_ne!(a, new, "添加账号的临时目录不能和已有账号共用");
        assert!(new.to_string_lossy().ends_with("new"));
    }
}
