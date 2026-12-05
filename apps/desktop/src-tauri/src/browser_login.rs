//! 用**你自己的浏览器**完成登录授权，再回到软件里用。
//!
//! 五个平台都已改走应用内授权窗口（`auth_window`）：系统浏览器授权路径整段删除，
//! **不保留降级**。这里只剩应用内窗口复用的本地回调工具。
//!
//! 不去读浏览器里存的令牌：网页版的登录态是 **HttpOnly 的 session cookie**，
//! `localStorage` 里只有埋点数据；而 cookie 是短命会话，拷出来用不了几次就失效。
//! 官方授权给的是 **refreshToken**，可以长期自续期。
//!
//! `wait_trae_callback` 也留在这里：应用内授权窗口走的是同一个本地回调端口，
//! 只是打开授权页的位置从系统浏览器换成了应用内窗口。

use ph_core::Vendor;
use std::time::Duration;
use tauri::AppHandle;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// 发起一次授权登录。立刻返回，真正的等待在后台任务里。
pub fn start(_app: AppHandle, vendor: Vendor) -> Result<(), String> {
    match vendor {
        // 五个平台都已改走应用内授权窗口（`auth_window`）：留这几条分支只是
        // 为了让报错话说清楚，不提供退回系统浏览器的路。
        Vendor::WorkBuddy => Err(
            "WorkBuddy 请用应用内登录窗口：系统浏览器授权已移除".into(),
        ),
        Vendor::TraeCn => Err(
            "Trae 请用应用内登录窗口：浏览器授权拿不到官方明细需要的网页会话".into(),
        ),
        Vendor::QoderCn => Err(
            "Qoder 请用应用内登录窗口：浏览器授权拿不到官方明细需要的网页会话".into(),
        ),
        Vendor::HuaweiCodeArts => Err(
            "华为云码道请用应用内登录窗口：浏览器授权拿不到官方明细需要的网页会话".into(),
        ),
        // 豆包工作没有官方 OAuth 授权页：只能网页登录或读本机客户端会话。
        Vendor::DoubaoWork => Err(
            "豆包工作不支持浏览器授权：请用「网页登录」登录 doubao.com，或先退出客户端再用「本机导入」"
                .into(),
        ),
    }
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

pub(crate) async fn respond(stream: &mut tokio::net::TcpStream, body: &str) {
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.as_bytes().len(),
        body
    );
    let _ = stream.write_all(response.as_bytes()).await;
    let _ = stream.shutdown().await;
}
