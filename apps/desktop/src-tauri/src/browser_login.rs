//! 用**你自己的浏览器**完成登录授权，再回到软件里用。
//!
//! 这里是还没搬到应用内窗口的平台在用；Trae 已经改走 `auth_window`
//! （同一次登录连官方明细要的网页会话一起拿）。
//!
//! | 平台 | 流程 |
//! |---|---|
//! | WorkBuddy | 官方插件授权：`auth/state` 换链接 → 轮询 `auth/token` |
//! | Qoder CN | 设备码 + PKCE：浏览器里确认 → 轮询 `deviceToken/poll` |
//! | 华为云码道 | PKCE + DPoP + 本地回调：127.0.0.1 收回调 → 用 code 换 IAM 临时凭据 |
//!
//! 不去读浏览器里存的令牌：网页版的登录态是 **HttpOnly 的 session cookie**，
//! `localStorage` 里只有埋点数据；而 cookie 是短命会话，拷出来用不了几次就失效。
//! 官方授权给的是 **refreshToken**，可以长期自续期。
//!
//! `wait_trae_callback` 也留在这里：应用内授权窗口走的是同一个本地回调端口，
//! 只是打开授权页的位置从系统浏览器换成了应用内窗口。

use ph_core::Vendor;
use ph_providers::codearts::{HuaweiCodeArtsProvider, AUTH_REDIRECT_PATH};
use ph_providers::qoder::QoderCnProvider;
use ph_providers::workbuddy::{AuthPoll, WorkBuddyProvider};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use tauri::AppHandle;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::login::CapturedAuth;

/// 授权链接有效期有限，等太久也没意义。
const DEADLINE: Duration = Duration::from_secs(600);
/// 轮询间隔：太密没必要，太疏用户会觉得「点完没反应」。
const POLL_EVERY: Duration = Duration::from_secs(2);

/// 用系统默认浏览器打开一个链接。
///
/// 不走 `cmd /C start`：URL 里的 `&`、`?` 会被 cmd 当成命令分隔符，得自己加引号，
/// 而且引号里再嵌引号很容易翻车。这几个协议处理器都不经过 shell，参数是原样的。
fn open_in_browser(url: &str) -> Result<(), String> {
    let (cmd, args): (&str, Vec<&str>) = if cfg!(target_os = "windows") {
        ("rundll32.exe", vec!["url.dll,FileProtocolHandler", url])
    } else if cfg!(target_os = "macos") {
        ("open", vec![url])
    } else {
        ("xdg-open", vec![url])
    };
    let status = Command::new(cmd)
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("没能调起浏览器（{cmd}）：{e}"))?;
    if !status.success() {
        return Err("没能调起浏览器，可以手动复制授权链接打开".into());
    }
    Ok(())
}

/// 发起一次授权登录。立刻返回，真正的等待在后台任务里。
pub fn start(app: AppHandle, vendor: Vendor) -> Result<(), String> {
    match vendor {
        Vendor::WorkBuddy => start_workbuddy(app),
        Vendor::QoderCn => start_qoder(app),
        Vendor::HuaweiCodeArts => start_codearts(app),
        // Trae 已改走应用内授权窗口（`auth_window`）：同一次登录连网页会话一起拿。
        // 留这条分支只是为了让报错话说清楚，不提供退回系统浏览器的路。
        Vendor::TraeCn => Err(
            "Trae 请用应用内登录窗口：浏览器授权拿不到官方明细需要的网页会话".into(),
        ),
        // 豆包工作没有官方 OAuth 授权页：只能网页登录或读本机客户端会话。
        Vendor::DoubaoWork => Err(
            "豆包工作不支持浏览器授权：请用「网页登录」登录 doubao.com，或先退出客户端再用「本机导入」"
                .into(),
        ),
    }
}

fn announce(app: &AppHandle, url: &str) {
    let _ = tauri::Emitter::emit(app, "ph://auth-url", url);
}

// ---------------------------------------------------------------- WorkBuddy

fn start_workbuddy(app: AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn(async move {
        let vendor = Vendor::WorkBuddy;
        let provider = WorkBuddyProvider::new();
        let start = match provider.begin_auth().await {
            Ok(v) => v,
            Err(e) => {
                crate::login::logln(&app, &format!("发起授权失败：{}", e.user_message()));
                return;
            }
        };

        crate::login::logln(&app, &format!("授权链接已就绪：{}", start.auth_url));
        if let Err(e) = open_in_browser(&start.auth_url) {
            crate::login::logln(&app, &e);
            announce(&app, &start.auth_url);
            return;
        }
        announce(&app, &start.auth_url);
        crate::login::logln(&app, "已在你平时的浏览器里打开授权页，等待确认");

        let deadline = Instant::now() + DEADLINE;
        let mut last_note = String::new();
        loop {
            if Instant::now() > deadline {
                crate::login::logln(&app, "等待授权超时（10 分钟），未拿到令牌");
                return;
            }
            tokio::time::sleep(POLL_EVERY).await;

            match provider.poll_auth(&start.state).await {
                Ok(AuthPoll::Pending) => {
                    if last_note.is_empty() {
                        last_note = "等待你在浏览器里确认授权".into();
                        crate::login::logln(&app, &last_note);
                    }
                }
                Ok(AuthPoll::Expired) => {
                    crate::login::logln(&app, "授权会话已失效，请重新发起");
                    let _ = tauri::Emitter::emit(
                        &app,
                        "ph://login",
                        "授权链接已失效，请重新点一次登录",
                    );
                    return;
                }
                Ok(AuthPoll::Ready(cred)) => {
                    crate::login::logln(&app, "浏览器已确认授权，拿到令牌，开始导入");
                    let auth = CapturedAuth {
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
                    let _ = crate::commands::import_from_browser(&app, vendor, auth).await;
                    return;
                }
                Err(e) => {
                    crate::login::logln(
                        &app,
                        &format!("轮询授权结果出错（会继续重试）：{}", e.user_message()),
                    );
                }
            }
        }
    });

    Ok(())
}

// ---------------------------------------------------------------- Qoder CN

fn start_qoder(app: AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn(async move {
        let provider = QoderCnProvider::new();
        let session = match QoderCnProvider::begin_auth(None) {
            Ok(s) => s,
            Err(e) => {
                crate::login::logln(&app, &format!("发起 Qoder 授权失败：{}", e.user_message()));
                return;
            }
        };

        crate::login::logln(&app, &format!("Qoder 授权链接已就绪：{}", session.auth_url));
        if let Err(e) = open_in_browser(&session.auth_url) {
            crate::login::logln(&app, &e);
        }
        announce(&app, &session.auth_url);
        crate::login::logln(&app, "已在你平时的浏览器里打开 Qoder 授权页，等待确认");

        let deadline = Instant::now() + DEADLINE;
        let mut last_note = String::new();
        loop {
            if Instant::now() > deadline {
                crate::login::logln(&app, "等待 Qoder 授权超时（10 分钟）");
                let _ = tauri::Emitter::emit(&app, "ph://login", "Qoder 授权超时，请重新发起");
                return;
            }
            tokio::time::sleep(POLL_EVERY).await;

            match provider.poll_auth(&session).await {
                Ok(ph_providers::oauth::AuthPoll::Pending) => {
                    if last_note.is_empty() {
                        last_note = "等待你在 Qoder 授权页里确认".into();
                        crate::login::logln(&app, &last_note);
                    }
                }
                Ok(ph_providers::oauth::AuthPoll::Ready(cred)) => {
                    crate::login::logln(&app, "Qoder 授权完成，拿到令牌，开始导入");
                    let _ =
                        crate::commands::import_credential(&app, Vendor::QoderCn, cred).await;
                    return;
                }
                Err(e) => {
                    let msg = e.user_message();
                    if msg.contains("超过 5 分钟") {
                        crate::login::logln(&app, &msg);
                        let _ = tauri::Emitter::emit(
                            &app,
                            "ph://login",
                            "Qoder 授权已超时，请重新发起",
                        );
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

pub(crate) struct TraeCallback {
    pub(crate) auth_code: Option<String>,
    pub(crate) verifier: Option<String>,
    pub(crate) user_info: serde_json::Value,
    pub(crate) error: Option<String>,
}

/// 等 Trae 的本地回调（最多 300 秒），返回 AuthCode 等参数。
///
/// 应用内授权窗口（`auth_window`）也复用这一段：回调走的是同一个本地端口，
/// 只是发起方从系统浏览器换成了应用内窗口。
pub(crate) async fn wait_trae_callback(
    listener: TcpListener,
    limit: Duration,
) -> Result<TraeCallback, String> {
    let deadline = tokio::time::Instant::now() + limit;
    loop {
        let accept = tokio::time::timeout_at(deadline, listener.accept()).await;
        let (mut stream, _) = match accept {
            Ok(Ok(pair)) => pair,
            Ok(Err(e)) => return Err(format!("接收授权回调失败：{e}")),
            Err(_) => return Err("等待 Trae 授权回调超时（5 分钟），请重新发起".into()),
        };
        let mut buf = [0u8; 8192];
        let read = match tokio::time::timeout(Duration::from_secs(5), stream.read(&mut buf)).await
        {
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
        let Some((path, query)) = target.split_once('?') else {
            respond(&mut stream, "Trae 授权回调缺少参数").await;
            continue;
        };
        if path != "/authorize" {
            respond(&mut stream, "PointHub 已收到请求").await;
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
        let error = get("error_code").map(|code| {
            let msg = get("error_msg").unwrap_or_default();
            if msg.is_empty() {
                code
            } else {
                format!("{code}：{msg}")
            }
        });
        let auth_code = get("authCodeInfo")
            .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
            .and_then(|v| {
                v.get("AuthCode")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string)
            });
        let user_info = get("userInfo")
            .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
            .unwrap_or(serde_json::Value::Null);

        respond(&mut stream, "Trae 授权完成，可以关闭此页面。").await;
        return Ok(TraeCallback {
            auth_code,
            verifier: get("codeVerifier"),
            user_info,
            error,
        });
    }
}

// ---------------------------------------------------------------- 华为云码道

fn start_codearts(app: AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn(async move {
        let listener = match TcpListener::bind(("127.0.0.1", 0)).await {
            Ok(l) => l,
            Err(e) => {
                crate::login::logln(&app, &format!("无法监听本地回调端口：{e}"));
                return;
            }
        };
        let port = match listener.local_addr() {
            Ok(addr) => addr.port(),
            Err(e) => {
                crate::login::logln(&app, &format!("读取回调端口失败：{e}"));
                return;
            }
        };
        let session = match HuaweiCodeArtsProvider::begin_auth(port) {
            Ok(s) => s,
            Err(e) => {
                crate::login::logln(&app, &format!("发起华为云码道授权失败：{}", e.user_message()));
                return;
            }
        };

        crate::login::logln(
            &app,
            &format!("华为云码道授权链接已就绪：{}", session.auth_url),
        );
        if let Err(e) = open_in_browser(&session.auth_url) {
            crate::login::logln(&app, &e);
        }
        announce(&app, &session.auth_url);
        crate::login::logln(&app, "已在你平时的浏览器里打开华为云码道授权页，等待确认");

        let callback = match wait_codearts_callback(listener, DEADLINE).await {
            Ok(v) => v,
            Err(e) => {
                crate::login::logln(&app, &e);
                let _ = tauri::Emitter::emit(&app, "ph://login", "华为云码道授权超时，请重新发起");
                return;
            }
        };
        if let Some(err) = callback.error {
            crate::login::logln(&app, &format!("华为云码道授权被拒绝：{err}"));
            let _ = tauri::Emitter::emit(
                &app,
                "ph://login",
                format!("华为云码道授权失败：{err}"),
            );
            return;
        }
        let Some(code) = callback.code else {
            crate::login::logln(&app, "华为云码道回调里没有授权码");
            let _ = tauri::Emitter::emit(&app, "ph://login", "华为云码道授权失败：回调缺少授权码");
            return;
        };

        let provider = HuaweiCodeArtsProvider::new();
        match provider.exchange_code(&session, &code).await {
            Ok(cred) => {
                crate::login::logln(&app, "华为云码道授权完成，拿到凭据，开始导入");
                let _ = crate::commands::import_credential(&app, Vendor::HuaweiCodeArts, cred)
                    .await;
            }
            Err(e) => {
                crate::login::logln(
                    &app,
                    &format!("华为云码道换取凭据失败：{}", e.user_message()),
                );
                let _ = tauri::Emitter::emit(
                    &app,
                    "ph://login",
                    format!("华为云码道授权失败：{}", e.user_message()),
                );
            }
        }
    });

    Ok(())
}

struct CodeArtsCallback {
    code: Option<String>,
    error: Option<String>,
}

/// 等华为云码道的本地回调（`/oauth/callback?code=...`）。
async fn wait_codearts_callback(
    listener: TcpListener,
    limit: Duration,
) -> Result<CodeArtsCallback, String> {
    let deadline = tokio::time::Instant::now() + limit;
    loop {
        let accept = tokio::time::timeout_at(deadline, listener.accept()).await;
        let (mut stream, _) = match accept {
            Ok(Ok(pair)) => pair,
            Ok(Err(e)) => return Err(format!("接收授权回调失败：{e}")),
            Err(_) => return Err("等待华为云码道授权回调超时（10 分钟），请重新发起".into()),
        };
        let mut buf = [0u8; 8192];
        let read = match tokio::time::timeout(Duration::from_secs(5), stream.read(&mut buf)).await
        {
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
            respond(&mut stream, "PointHub 已收到请求").await;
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

        respond(&mut stream, "华为云码道授权完成，可以关闭此页面。").await;
        return Ok(CodeArtsCallback {
            code: get("code"),
            error,
        });
    }
}

async fn respond(stream: &mut tokio::net::TcpStream, body: &str) {
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.as_bytes().len(),
        body
    );
    let _ = stream.write_all(response.as_bytes()).await;
    let _ = stream.shutdown().await;
}
