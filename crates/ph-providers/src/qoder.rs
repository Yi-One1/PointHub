//! Qoder CN（阿里）适配器。
//!
//! ## 机制（2026-11-26 用真实账号实测确认）
//!
//! Qoder 的每日 100 Credits 走「活动」模型，而不是一个固定的 checkin 端点：
//!
//! 1. `GET /sash/api/v1/me/campaigns` 取活动列表，里面每条带
//!    `actionType / claimStatus / startAt / endAt / benefit.amount`；
//! 2. 只处理 `actionType == CLAIM_BENEFIT` 且当前时间落在 `[startAt, endAt)` 的活动；
//! 3. `POST /sash/api/v1/me/campaigns/{campaignId}/claim`（空对象）领取；
//! 4. 余额取 `GET /sash/api/v2/me/usage` 里各配额桶的 `remaining` 之和。
//!
//! 免费账号也能领：用户 2026-11-26 的实测账号就是新注册的免费号（D07 已修正）。
//! 因此**不按套餐猜资格**，一律以接口返回为准。
//!
//! 鉴权用 `Authorization: Bearer <access_token>`，令牌来自客户端登录态。
//! 带 `refresh_token` 时走 `POST /api/v1/deviceToken/refresh` 续期（capabilities
//! 里 `token_refresh = true`）；本机导入拿不到 refresh token 的，约 30 天后重新导入。
//!
//! ## 积分明细（G3）
//!
//! Qoder 没有「用令牌读完整消耗流水」的接口：`/sash/api/v1/me/usages/.../histories`
//! 强制要求 `businessID`，只能查单次对话。因此分两种模式：
//!
//! 1. **导入即可用**：`credits-heatmap` 返回每个自然日的消耗合计，界面按天展示，
//!    不需要额外登录；
//! 2. **网页登录后**：带上 `qoder.com.cn` 的 Cookie 与页面里的 `window.csrfToken`，
//!    调 `/api/v1/me/usages/big_model_credits/histories` 拿到按对话的流水，
//!    并从 `/api/v1/me/quotas/big_model_credits/histories` 读取官方获得记录。

use crate::http;
use crate::oauth;
use crate::{Capabilities, Provider};
use async_trait::async_trait;
use chrono::TimeZone as _;
use ph_core::{
    Account, CheckinOutcome, CheckinStatus, Credential, Error, Result, UsageItem, UsagePage,
    Vendor, VendorSnapshot,
};
use serde_json::{json, Value};

const QODER_BASE: &str = "https://openapi.qoder.com.cn";
const WEB_BASE: &str = "https://qoder.com.cn";
const CAMPAIGNS_PATH: &str = "/sash/api/v1/me/campaigns";
const USAGE_PATH: &str = "/sash/api/v2/me/usage";
const DEVICE_LOGIN_PATH: &str = "/device/selectAccounts";
const DEVICE_POLL_PATH: &str = "/api/v1/deviceToken/poll";
const DEVICE_REFRESH_PATH: &str = "/api/v1/deviceToken/refresh";
/// 每日消耗合计（令牌鉴权，导入即可用）。
const HEATMAP_PATH: &str = "/sash/api/v1/ai-conversations/credits-heatmap";
/// 网页端按对话的消耗流水（Cookie + CSRF）。
const WEB_USAGE_PATH: &str = "/api/v1/me/usages/big_model_credits/histories";
/// 网页端官方获得记录（积分包 / 活动发放）。
const WEB_GRANTS_PATH: &str = "/api/v1/me/quotas/big_model_credits/histories";
/// 网页端当前用户信息（身份比对用）。
const WEB_ME_PATH: &str = "/api/v1/me";
/// 网页端余额接口；它的 `qoderUsage.userId` 与导入令牌里的 `user_id` 同源，
/// 比 `/api/v1/me` 的 `id` 更适合做身份比对。
const WEB_BALANCE_PATH: &str = "/api/v2/me/usages/big_model_credits";
/// 网页 CSRF 令牌所在的页面。
const WEB_CSRF_PAGE: &str = "/account/usage";
/// 网页会话对 UA 敏感，用常见桌面浏览器 UA。
const WEB_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
(KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
/// 领取窗口是每天 10:00 刷新，到次日 10:00 结束；文案按这个口径写。
const WINDOW_HINT: &str = "每天 10:00 刷新，领取窗口到次日 10:00";
/// 平台没有给该账号任何签到活动时的说明（官方客户端同样没有签到入口）。
const NO_ACTIVITY: &str = "该账号没有签到活动（官方客户端也没有签到入口）";

/// 网页登录账号信息。
#[derive(Debug, Clone, Default)]
pub struct WebUser {
    pub name: Option<String>,
    pub uid: Option<String>,
}

/// 浏览器授权会话。`verifier` / `nonce` 只在内存里，不落盘、不下发界面。
#[derive(Debug, Clone)]
pub struct AuthSession {
    pub id: String,
    pub auth_url: String,
    verifier: String,
    nonce: String,
    machine_id: String,
    created_at: i64,
}

impl AuthSession {
    pub fn is_expired(&self, now: i64) -> bool {
        now - self.created_at > 300
    }
}

/// 单条活动的领取结果。
enum ClaimResult {
    /// 本次领到了。
    Claimed,
    /// 服务端说此前已经领过。
    Already,
    /// 服务端回了空响应，需要以最终活动状态判定。
    Unknown,
}

pub struct QoderCnProvider {
    client: reqwest::Client,
}

impl QoderCnProvider {
    pub fn new() -> Self {
        Self {
            client: http::build_client(None).expect("默认客户端一定可构建"),
        }
    }

    /// 发起一次设备码授权（PKCE S256）。返回需要在浏览器里打开的地址。
    ///
    /// `machine_id` 用调用方持久化的设备码；没有就现生成一个，之后的续期沿用同一个。
    pub fn begin_auth(machine_id: Option<String>) -> Result<AuthSession> {
        let machine_id = machine_id
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(Ok)
            .unwrap_or_else(oauth::random_id)?;
        let verifier = oauth::b64url(&oauth::random_bytes(32)?);
        let challenge = oauth::code_challenge(&verifier);
        let nonce = oauth::random_id()?;
        let auth_url = format!(
            "{WEB_BASE}{DEVICE_LOGIN_PATH}?challenge={}&challenge_method=S256&machine_id={}&nonce={}",
            oauth::url_encode(&challenge),
            oauth::url_encode(&machine_id),
            oauth::url_encode(&nonce)
        );
        Ok(AuthSession {
            id: oauth::random_id()?,
            auth_url,
            verifier,
            nonce,
            machine_id,
            created_at: chrono::Local::now().timestamp(),
        })
    }

    /// 轮询一次授权结果；`Pending` 表示用户还没在浏览器里确认。
    pub async fn poll_auth(&self, session: &AuthSession) -> Result<crate::oauth::AuthPoll> {
        use crate::oauth::AuthPoll;

        if session.is_expired(chrono::Local::now().timestamp()) {
            return Err(Error::Auth("授权会话已超过 5 分钟，请重新发起".into()));
        }
        let url = format!(
            "{QODER_BASE}{DEVICE_POLL_PATH}?nonce={}&verifier={}&challenge_method=S256",
            oauth::url_encode(&session.nonce),
            oauth::url_encode(&session.verifier)
        );
        let resp = self
            .client
            .get(url)
            .header("Accept", "application/json")
            .header("Cosy-Version", "1.0.1")
            .header("Cosy-ClientType", "5")
            .header("User-Agent", "qoder-local-proxy")
            .send()
            .await?;
        let status = resp.status().as_u16();
        if status == 202 || status == 404 {
            return Ok(AuthPoll::Pending);
        }
        let body: Value = resp.json().await.unwrap_or_else(|_| json!({}));
        if status >= 400 {
            return Err(Error::Upstream(format!(
                "Qoder 授权失败（HTTP {status}）：{}",
                http::msg_of(&body)
            )));
        }

        // 这个接口的响应没有 data 包装层，token 直接在顶层。
        let mut cred = match parse_token_body(&body, &session.machine_id) {
            Some(c) => c,
            None => return Ok(AuthPoll::Pending),
        };
        if cred.platform_uid.is_none() {
            cred.platform_uid = self.resolve_user_id(&cred).await;
        }
        Ok(AuthPoll::Ready(cred))
    }

    /// 拿不到 user_id 时用 userinfo 兜底；失败就返回 None（不阻断授权）。
    async fn resolve_user_id(&self, cred: &Credential) -> Option<String> {
        let token = cred.access_token.as_deref()?;
        let resp = self
            .client
            .get(format!("{QODER_BASE}/api/v1/userinfo"))
            .bearer_auth(token)
            .header("Accept", "application/json")
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let body: Value = resp.json().await.ok()?;
        crate::http::pick_str(
            &body,
            &["user_id", "userId", "uid", "id", "sub"],
        )
        .or_else(|| {
            body.get("data")
                .and_then(|d| crate::http::pick_str(d, &["user_id", "userId", "uid", "id"]))
        })
    }

    /// 用 refresh_token 续期（Qoder 设备授权支持），失败时保留旧令牌让上层判断。
    async fn refresh_with_token(&self, cred: &mut Credential) -> Result<()> {
        let refresh = cred
            .refresh_token
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| Error::Auth("Qoder 凭据缺少 refresh token".into()))?;
        let resp = self
            .client
            .post(format!("{QODER_BASE}{DEVICE_REFRESH_PATH}"))
            .header("Accept", "application/json")
            .json(&json!({ "refresh_token": refresh }))
            .send()
            .await?;
        let status = resp.status().as_u16();
        let body: Value = resp.json().await.unwrap_or_else(|_| json!({}));
        if status == 401 || status == 403 {
            return Err(Error::Auth(format!(
                "Qoder 续期被拒绝（HTTP {status}），请重新授权"
            )));
        }
        if status >= 400 {
            return Err(Error::Upstream(format!(
                "Qoder 续期失败（HTTP {status}）：{}",
                http::msg_of(&body)
            )));
        }
        let fresh = parse_token_body(&body, cred.machine_id.as_deref().unwrap_or(""))
            .ok_or_else(|| Error::Upstream("Qoder 续期响应里没有新令牌".into()))?;
        if let (Some(old), Some(new)) = (
            cred.platform_uid.as_deref().filter(|s| !s.is_empty()),
            fresh.platform_uid.as_deref().filter(|s| !s.is_empty()),
        ) {
            if old != new {
                return Err(Error::Auth("Qoder 续期返回了不同的账号身份".into()));
            }
        }
        let new_refresh = fresh.refresh_token.clone();
        *cred = Credential {
            access_token: fresh.access_token,
            expires_at: fresh.expires_at,
            platform_uid: fresh.platform_uid.or_else(|| cred.platform_uid.clone()),
            machine_id: cred.machine_id.clone().or(fresh.machine_id),
            refresh_token_id: fresh.refresh_token_id.or_else(|| cred.refresh_token_id.clone()),
            ..cred.clone()
        };
        if let Some(rt) = new_refresh {
            cred.refresh_token = Some(rt);
        }
        Ok(())
    }

    fn token(cred: &Credential) -> Result<&str> {
        cred.access_token
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| Error::Auth("Qoder CN 需要 access_token，请先在本机导入登录态".into()))
    }

    /// 默认用官方域名；`domain` 给了完整地址时按自定义端点走（内网代理等场景）。
    fn base(cred: &Credential) -> String {
        cred.domain
            .as_deref()
            .map(str::trim)
            .filter(|s| s.starts_with("http"))
            .map(|s| s.trim_end_matches('/').to_string())
            .unwrap_or_else(|| QODER_BASE.to_string())
    }

    fn signed(rb: reqwest::RequestBuilder, cred: &Credential) -> Result<reqwest::RequestBuilder> {
        let token = Self::token(cred)?;
        let mut rb = rb
            .header("Authorization", format!("Bearer {token}"))
            .header("Accept", "application/json")
            .header("User-Agent", "Qoder/claim")
            .header("Cosy-ClientType", "10");
        if let Some(cookie) = cred.cookie.as_deref().filter(|s| !s.is_empty()) {
            rb = rb.header("Cookie", cookie);
        }
        Ok(rb)
    }

    /// 是否已经保存了网页登录态（Cookie 与 CSRF 必须同时存在）。
    fn has_web_session(cred: &Credential) -> bool {
        cred.cookie
            .as_deref()
            .map(str::trim)
            .is_some_and(|s| !s.is_empty())
            && cred
                .web_csrf
                .as_deref()
                .map(str::trim)
                .is_some_and(|s| !s.is_empty())
    }

    /// 带网页登录态的 GET。
    fn web_get(&self, cred: &Credential, path: &str) -> Result<reqwest::RequestBuilder> {
        let cookie = cred
            .cookie
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| Error::Auth("Qoder 网页登录态已失效，请重新登录网页账号".into()))?;
        let csrf = cred
            .web_csrf
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| Error::Auth("Qoder 网页登录态缺少 CSRF，请重新登录网页账号".into()))?;
        Ok(self
            .client
            .get(format!("{WEB_BASE}{path}"))
            .header("Cookie", cookie)
            .header("X-CSRF-TOKEN", csrf)
            .header("X-Requested-With", "XMLHttpRequest")
            .header("X-Timezone", "Asia/Shanghai")
            .header("Accept", "application/json")
            .header("User-Agent", WEB_UA))
    }

    /// 网页端按对话的消耗流水。
    async fn web_usage_page(
        &self,
        cred: &Credential,
        from: chrono::NaiveDate,
        to: chrono::NaiveDate,
        page: u32,
        page_size: u32,
    ) -> Result<UsagePage> {
        let resp = self
            .web_get(cred, WEB_USAGE_PATH)?
            .query(&[
                ("page", page.max(1).to_string()),
                ("page_size", page_size.max(1).to_string()),
                ("start_time", ist_millis(from, false).to_string()),
                ("end_time", ist_millis(to, true).to_string()),
                ("order_by", "begin_at".to_string()),
                ("order", "-1".to_string()),
            ])
            .send()
            .await?;
        let status = resp.status().as_u16();
        let body: Value = resp.json().await.unwrap_or_else(|_| json!({}));
        if status == 401 || status == 403 {
            return Err(Error::Auth(
                "Qoder 网页登录态已失效，请重新登录网页账号".into(),
            ));
        }
        if let Some(e) = http::map_status(status, &body) {
            return Err(e);
        }
        let (items, total, has_more) = parse_web_usage(&body, page.max(1));
        Ok(UsagePage {
            items,
            total,
            has_more,
            official: true,
            identity_mismatch: false,
            daily_aggregate: false,
            // provider 侧不判定登录态，失效由引擎根据错误类型置位。
            web_auth_failed: false,
            spent: 0.0,
            gained: 0.0,
            note: None,
            stale: false,
            // 网页会话时间点由引擎合并时填（这里只是中间结果）。
            has_web_cookie: false,
            web_login_at: None,
            web_last_ok_at: None,
        })
    }

    /// 令牌鉴权的「每日消耗合计」。
    ///
    /// 这是没有网页登录态时的默认明细：导入账号即可看到，粒度到天。
    async fn daily_usage_page(
        &self,
        cred: &Credential,
        from: chrono::NaiveDate,
        to: chrono::NaiveDate,
        page: u32,
        page_size: u32,
    ) -> Result<UsagePage> {
        let today = chrono::Local::now().date_naive();
        let days = (today - from).num_days() + 1;
        let days = days.clamp(1, 365);
        let url = format!(
            "{}{}?organization_id=&days={days}",
            Self::base(cred),
            HEATMAP_PATH
        );
        let resp = Self::signed(self.client.get(&url), cred)?.send().await?;
        let status = resp.status().as_u16();
        let body: Value = resp.json().await.unwrap_or_else(|_| json!({}));
        if let Some(e) = http::map_status(status, &body) {
            return Err(e);
        }

        let mut items = parse_heatmap(&body, from, to);
        items.sort_by(|a, b| b.at.unwrap_or(0).cmp(&a.at.unwrap_or(0)));
        let total = items.len();
        let page = page.max(1) as usize;
        let size = page_size.max(1) as usize;
        let start = ((page - 1) * size).min(total);
        let end = (start + size).min(total);
        Ok(UsagePage {
            items: items[start..end].to_vec(),
            total,
            has_more: end < total,
            official: true,
            identity_mismatch: false,
            daily_aggregate: true,
            web_auth_failed: false,
            spent: 0.0,
            gained: 0.0,
            note: None,
            stale: false,
            has_web_cookie: false,
            web_login_at: None,
            web_last_ok_at: None,
        })
    }

    /// 网页端官方获得记录（积分包 / 活动发放）。
    async fn fetch_web_grants(
        &self,
        cred: &Credential,
        from: chrono::NaiveDate,
        to: chrono::NaiveDate,
    ) -> Result<Vec<UsageItem>> {
        let mut rows = Vec::new();
        let mut page = 1u32;
        loop {
            let resp = self
                .web_get(cred, WEB_GRANTS_PATH)?
                .query(&[
                    ("page", page.to_string()),
                    ("page_size", "100".to_string()),
                    ("quota_key", "big_model_credits".to_string()),
                    ("start_time", ist_millis(from, false).to_string()),
                    ("end_time", ist_millis(to, true).to_string()),
                    ("order_by", "begin_at".to_string()),
                    ("order", "-1".to_string()),
                ])
                .send()
                .await?;
            let status = resp.status().as_u16();
            let body: Value = resp.json().await.unwrap_or_else(|_| json!({}));
            if status == 401 || status == 403 {
                return Err(Error::Auth(
                    "Qoder 网页登录态已失效，请重新登录网页账号".into(),
                ));
            }
            if let Some(e) = http::map_status(status, &body) {
                return Err(e);
            }
            rows.extend(parse_web_grants(&body, page));
            let (_, has_more) = page_meta(&body, page);
            if !has_more || page >= 10 {
                break;
            }
            page += 1;
        }
        Ok(rows)
    }

    async fn fetch_campaigns(&self, cred: &Credential) -> Result<Value> {
        let url = format!("{}{}", Self::base(cred), CAMPAIGNS_PATH);
        let resp = Self::signed(self.client.get(&url), cred)?.send().await?;
        let status = resp.status().as_u16();
        let body: Value = resp.json().await.unwrap_or_else(|_| json!({}));
        if let Some(e) = http::map_status(status, &body) {
            return Err(e);
        }
        if let Some(code) = http::code_of(&body) {
            if code != 0 {
                let msg = http::msg_of(&body);
                return Err(Error::Upstream(if msg.is_empty() {
                    format!("Qoder 活动接口返回 code={code}")
                } else {
                    msg
                }));
            }
        }
        Ok(body)
    }

    async fn fetch_balance(&self, cred: &Credential) -> Result<Option<f64>> {
        let url = format!("{}{}", Self::base(cred), USAGE_PATH);
        let resp = Self::signed(self.client.get(&url), cred)?.send().await?;
        let status = resp.status().as_u16();
        let body: Value = resp.json().await.unwrap_or_else(|_| json!({}));
        if let Some(e) = http::map_status(status, &body) {
            return Err(e);
        }
        Ok(balance_from_usage(&body))
    }

    /// 领取一条活动。
    async fn claim(&self, cred: &Credential, campaign_id: &str) -> Result<ClaimResult> {
        let url = format!(
            "{}{}/{}/claim",
            Self::base(cred),
            CAMPAIGNS_PATH,
            campaign_id
        );
        let rb = Self::signed(self.client.post(&url), cred)?.json(&json!({}));
        let resp = rb.send().await?;
        let status = resp.status().as_u16();
        let body: Value = resp.json().await.unwrap_or_else(|_| json!({}));
        let code = http::code_of(&body);
        let msg = http::msg_of(&body);
        let lowered = msg.to_lowercase();

        if status == 401 || status == 403 {
            return Err(Error::Auth(if msg.is_empty() {
                "Qoder 令牌被拒绝".into()
            } else {
                msg
            }));
        }
        if status == 429 || status >= 500 {
            return Err(Error::Upstream(format!(
                "Qoder 服务暂时不可用（HTTP {status}）"
            )));
        }
        if (400..500).contains(&status) {
            if code == Some(10001) || msg.contains('已') || lowered.contains("already") {
                return Ok(ClaimResult::Already);
            }
            return Err(Error::Upstream(format!(
                "领取 Qoder Credits 失败（HTTP {status}）：{}",
                if msg.is_empty() { "未知错误" } else { &msg }
            )));
        }
        if code == Some(0) {
            return Ok(ClaimResult::Claimed);
        }
        if let Some(data) = body.get("data") {
            if data.is_object() && data.as_object().map_or(false, |o| !o.is_empty()) {
                return Ok(ClaimResult::Claimed);
            }
        }
        if msg.contains('已') || lowered.contains("already") {
            return Ok(ClaimResult::Already);
        }
        // 服务端可能回一个空对象；最终以活动状态为准，不在这里判失败。
        Ok(ClaimResult::Unknown)
    }
}

impl Default for QoderCnProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Provider for QoderCnProvider {
    fn vendor(&self) -> Vendor {
        Vendor::QoderCn
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            checkin: true,
            travel: false,
            balance: true,
            token_refresh: true,
            usage: true,
            verified: true,
        }
    }

    async fn refresh(&self, cred: &mut Credential) -> Result<()> {
        self.refresh_with_token(cred).await
    }

    /// 本机导入 / 手动令牌没有 user_id 时，用 userinfo 补一个。
    async fn identity(&self, cred: &Credential) -> Result<Option<String>> {
        if let Some(uid) = cred
            .platform_uid
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Ok(Some(uid.to_string()));
        }
        Ok(self.resolve_user_id(cred).await)
    }

    /// Qoder 的令牌不是 JWT，昵称只能问 userinfo。
    ///
    /// 失败一律当作「没有昵称」：取名不该阻断导入。
    async fn nickname(&self, cred: &Credential) -> Result<Option<String>> {
        let Some(token) = cred.access_token.as_deref() else {
            return Ok(None);
        };
        let resp = match self
            .client
            .get(format!("{QODER_BASE}/api/v1/userinfo"))
            .bearer_auth(token)
            .header("Accept", "application/json")
            .send()
            .await
        {
            Ok(r) => r,
            Err(_) => return Ok(None),
        };
        if !resp.status().is_success() {
            return Ok(None);
        }
        let body: Value = match resp.json().await {
            Ok(v) => v,
            Err(_) => return Ok(None),
        };
        let keys = [
            "nickname",
            "nickName",
            "name",
            "displayName",
            "userName",
            "user_name",
        ];
        if let Some(v) = crate::http::pick_str(&body, &keys) {
            return Ok(Some(v));
        }
        if let Some(data) = body.get("data") {
            if let Some(v) = crate::http::pick_str(data, &keys) {
                return Ok(Some(v));
            }
        }
        Ok(None)
    }

    /// 有网页登录态时按对话读取；没有（或已失效）时退回官方每日合计。
    async fn usage_page(
        &self,
        _account: &Account,
        cred: &Credential,
        from: chrono::NaiveDate,
        to: chrono::NaiveDate,
        page: u32,
        page_size: u32,
    ) -> Result<UsagePage> {
        if Self::has_web_session(cred) {
            match self.web_usage_page(cred, from, to, page, page_size).await {
                Ok(p) => return Ok(p),
                Err(Error::Auth(_)) => {
                    let mut p = self.daily_usage_page(cred, from, to, page, page_size).await?;
                    p.note = Some(
                        "网页登录态已失效，已退回官方每日合计；重新登录网页后可查看对话明细"
                            .into(),
                    );
                    return Ok(p);
                }
                Err(e) => return Err(e),
            }
        }
        self.daily_usage_page(cred, from, to, page, page_size)
            .await
    }

    /// 官方获得记录只有网页接口提供；没有网页登录态时不能把空结果当「获得 0」。
    fn usage_grants_ready(&self, cred: &Credential) -> bool {
        Self::has_web_session(cred)
    }

    /// 官方获得记录只有网页接口提供；没有网页登录态时由本机签到补齐。
    async fn usage_grants(
        &self,
        _account: &Account,
        cred: &Credential,
        from: chrono::NaiveDate,
        to: chrono::NaiveDate,
    ) -> Result<Vec<UsageItem>> {
        if !Self::has_web_session(cred) {
            return Ok(Vec::new());
        }
        self.fetch_web_grants(cred, from, to).await
    }

    async fn snapshot(&self, account: &Account, cred: &Credential) -> Result<VendorSnapshot> {
        Self::token(cred)?;
        let now = chrono::Local::now().timestamp();
        let mut snap = VendorSnapshot::empty(account, now);
        let mut notes: Vec<String> = Vec::new();

        match self.fetch_campaigns(cred).await {
            Ok(payload) => {
                let has_claim = has_claim_campaigns(&payload);
                snap.checkin_available = Some(has_claim);
                let active = active_campaigns(&payload, now);
                if active.is_empty() {
                    notes.push(no_active_note(&payload));
                } else {
                    let claimed = active.iter().all(|c| claim_status(c) == "CLAIMED");
                    snap.checked_in_today = Some(claimed);
                    snap.daily_credit = Some(active.iter().map(|c| claim_amount(c)).sum());
                    if let Some(end) = active.iter().filter_map(|c| as_i64(c.get("endAt"))).max() {
                        notes.push(format!("本次窗口至 {}", fmt_local(end)));
                    }
                }
            }
            Err(Error::Auth(m)) => return Err(Error::Auth(m)),
            Err(e) => notes.push(format!("签到状态查询失败：{}", e.user_message())),
        }

        match self.fetch_balance(cred).await {
            Ok(Some(b)) => snap.balance = Some(b),
            Ok(None) => notes.push("余额接口没有返回可识别的配额字段".into()),
            Err(Error::Auth(m)) => return Err(Error::Auth(m)),
            Err(e) => notes.push(format!("余额查询失败：{}", e.user_message())),
        }

        if !notes.is_empty() {
            snap.note = Some(notes.join("；"));
        }
        Ok(snap)
    }

    async fn checkin(&self, account: &Account, cred: &Credential) -> Result<CheckinOutcome> {
        Self::token(cred)?;
        let now = chrono::Local::now().timestamp();
        let payload = self.fetch_campaigns(cred).await?;
        let has_claim = has_claim_campaigns(&payload);
        let active = active_campaigns(&payload, now);

        if active.is_empty() {
            return Ok(CheckinOutcome {
                account_id: account.id.clone(),
                vendor: Vendor::QoderCn,
                status: CheckinStatus::NotEligible,
                credit: None,
                streak_days: None,
                message: if has_claim {
                    format!("当前不在 Qoder 领取窗口（{WINDOW_HINT}）")
                } else {
                    NO_ACTIVITY.into()
                },
                at: now,
            });
        }

        let claimable: Vec<&Value> = active
            .iter()
            .copied()
            .filter(|c| claim_status(c) == "CLAIMABLE")
            .collect();
        if claimable.is_empty() {
            if active.iter().all(|c| claim_status(c) == "CLAIMED") {
                return Ok(CheckinOutcome {
                    account_id: account.id.clone(),
                    vendor: Vendor::QoderCn,
                    status: CheckinStatus::AlreadyDone,
                    credit: None,
                    streak_days: None,
                    message: "今日已签到，无需重复操作".into(),
                    at: now,
                });
            }
            let states: Vec<String> = active.iter().map(|c| claim_status(c).to_string()).collect();
            return Ok(CheckinOutcome {
                account_id: account.id.clone(),
                vendor: Vendor::QoderCn,
                status: CheckinStatus::Failed,
                credit: None,
                streak_days: None,
                message: format!("活动状态异常（{}）", states.join("/")),
                at: now,
            });
        }

        let mut total = 0i64;
        let mut submitted = false;
        let mut already = 0usize;
        for campaign in &claimable {
            let Some(id) = campaign.get("campaignId").and_then(Value::as_str) else {
                return Err(Error::Upstream("Qoder 活动缺少 campaignId".into()));
            };
            match self.claim(cred, id).await? {
                ClaimResult::Claimed | ClaimResult::Unknown => {
                    submitted = true;
                    total += claim_amount(campaign);
                }
                ClaimResult::Already => already += 1,
            }
        }

        // 以服务端最终状态为准：领取请求成功不代表马上可查，但状态必须能收敛。
        let final_claimed = self
            .fetch_campaigns(cred)
            .await
            .ok()
            .map(|p| {
                let rows = active_campaigns(&p, chrono::Local::now().timestamp());
                !rows.is_empty() && rows.iter().all(|c| claim_status(c) == "CLAIMED")
            })
            .unwrap_or(false);
        let now = chrono::Local::now().timestamp();

        if submitted && final_claimed {
            let mut message = format!("领取成功，+{total} Credits");
            if already > 0 {
                message.push_str(&format!("（另有 {already} 条此前已领）"));
            }
            return Ok(CheckinOutcome {
                account_id: account.id.clone(),
                vendor: Vendor::QoderCn,
                status: CheckinStatus::Claimed,
                credit: Some(total),
                streak_days: None,
                message,
                at: now,
            });
        }
        if submitted {
            return Ok(CheckinOutcome {
                account_id: account.id.clone(),
                vendor: Vendor::QoderCn,
                status: CheckinStatus::Failed,
                credit: None,
                streak_days: None,
                message: "领取请求已发送，但服务端仍显示未领取，请稍后重试".into(),
                at: now,
            });
        }
        if final_claimed {
            return Ok(CheckinOutcome {
                account_id: account.id.clone(),
                vendor: Vendor::QoderCn,
                status: CheckinStatus::AlreadyDone,
                credit: None,
                streak_days: None,
                message: "今日已签到，无需重复操作".into(),
                at: now,
            });
        }
        Ok(CheckinOutcome {
            account_id: account.id.clone(),
            vendor: Vendor::QoderCn,
            status: CheckinStatus::Failed,
            credit: None,
            streak_days: None,
            message: "领取后活动状态未更新，请稍后重试".into(),
            at: now,
        })
    }
}

// ---------------------------------------------------------------- JSON 小工具

fn as_i64(v: Option<&Value>) -> Option<i64> {
    match v? {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

/// 授权 / 续期响应里的令牌字段（兼容 `data` 包装与顶层两种形态）。
fn parse_token_body(body: &Value, machine_id: &str) -> Option<Credential> {
    let data = body
        .get("data")
        .filter(|d| d.is_object())
        .unwrap_or(body);
    let pick = |keys: &[&str]| -> Option<String> {
        for source in [data, body] {
            for key in keys {
                if let Some(v) = source.get(*key).and_then(Value::as_str) {
                    let v = v.trim();
                    if !v.is_empty() {
                        return Some(v.to_string());
                    }
                }
            }
        }
        None
    };

    let token = pick(&["token", "access_token", "device_token"])?;
    let mut cred = Credential::from_access_token(token);
    cred.refresh_token = pick(&["refresh_token", "refreshToken"]);
    cred.refresh_token_id = pick(&["refresh_token_id", "refreshTokenId"]);
    cred.platform_uid = pick(&["user_id", "userId"]);
    cred.machine_id = (!machine_id.trim().is_empty()).then(|| machine_id.trim().to_string());
    cred.expires_at = pick(&["expires_at", "expiresAt"])
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(&s).ok())
        .map(|d| d.timestamp());
    Some(cred)
}

fn campaign_rows(payload: &Value) -> &[Value] {
    let rows = payload
        .get("campaigns")
        .or_else(|| payload.get("data").and_then(|d| d.get("campaigns")));
    rows.and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[])
}

fn action_type(c: &Value) -> &str {
    c.get("actionType").and_then(Value::as_str).unwrap_or("")
}

fn claim_status(c: &Value) -> &str {
    c.get("claimStatus").and_then(Value::as_str).unwrap_or("")
}

fn claim_amount(c: &Value) -> i64 {
    c.get("benefit")
        .and_then(|b| b.get("amount"))
        .and_then(|a| a.as_i64().or_else(|| a.as_f64().map(|f| f as i64)))
        .unwrap_or(100)
}

/// 这个账号有没有「可领取 Credits」的活动（不看时间窗口）。
///
/// 与 [`active_campaigns`] 的区别：返回 `false` 表示平台压根没给这个账号
/// 签到任务（例如官方客户端里没有签到入口），应显示「无签到活动」并暂停调度；
/// 只有 `true` 且窗口外才说「不在领取窗口」。
fn has_claim_campaigns(payload: &Value) -> bool {
    campaign_rows(payload)
        .iter()
        .any(|c| action_type(c) == "CLAIM_BENEFIT")
}

/// 没有「当前窗口内」活动时的说明：区分「本来就没有活动」与「只是还没到窗口」。
fn no_active_note(payload: &Value) -> String {
    if has_claim_campaigns(payload) {
        format!("当前不在领取窗口（{WINDOW_HINT}）")
    } else {
        NO_ACTIVITY.into()
    }
}

/// 当前窗口内、可领取 Credits 的活动。
fn active_campaigns<'a>(payload: &'a Value, now: i64) -> Vec<&'a Value> {
    campaign_rows(payload)
        .iter()
        .filter(|c| action_type(c) == "CLAIM_BENEFIT")
        .filter(|c| {
            let (Some(start), Some(end)) = (as_i64(c.get("startAt")), as_i64(c.get("endAt"))) else {
                return false;
            };
            start <= now && now < end
        })
        .collect()
}

/// 各配额桶 `remaining` 之和；拿不到任何一桶就返回 None（不填 0）。
fn balance_from_usage(payload: &Value) -> Option<f64> {
    let usage = payload.get("qoderUsage").unwrap_or(payload);
    let mut total = 0.0;
    let mut found = false;

    let mut add = |bucket: &Value| {
        let Some(obj) = bucket.as_object() else { return };
        let remaining = obj
            .get("remaining")
            .and_then(Value::as_f64)
            .or_else(|| match (obj.get("total"), obj.get("used")) {
                (Some(t), Some(u)) => Some(t.as_f64()? - u.as_f64()?),
                _ => None,
            });
        if let Some(r) = remaining {
            total += r;
            found = true;
        }
    };

    for key in ["userQuota", "addOnQuota", "orgResourcePackage"] {
        if let Some(bucket) = usage.get(key) {
            add(bucket);
        }
    }
    match usage.get("dedicatedResourcePackages") {
        Some(Value::Array(items)) => items.iter().for_each(&mut add),
        Some(Value::Object(map)) => map.values().for_each(&mut add),
        _ => {}
    }

    found.then(|| (total * 100.0).round() / 100.0)
}

fn fmt_local(epoch: i64) -> String {
    chrono::Local
        .timestamp_opt(epoch, 0)
        .single()
        .map(|d| d.format("%m-%d %H:%M").to_string())
        .unwrap_or_else(|| epoch.to_string())
}

// ---------------------------------------------------------------- 网页 / 明细小工具

/// 网页接口用的是 UTC+8 当天 0 点 / 23:59:59.999 的毫秒时间戳。
fn ist_millis(d: chrono::NaiveDate, end: bool) -> i64 {
    let offset = chrono::FixedOffset::east_opt(8 * 3600).expect("UTC+8 固定存在");
    let naive = if end {
        d.and_hms_milli_opt(23, 59, 59, 999)
    } else {
        d.and_hms_opt(0, 0, 0)
    };
    naive
        .and_then(|t| offset.from_local_datetime(&t).single())
        .map(|dt| dt.timestamp_millis())
        .unwrap_or(0)
}

/// 毫秒或秒时间戳统一转成 epoch 秒。
fn epoch_sec(v: Option<&Value>) -> Option<i64> {
    let n = as_i64(v)?;
    Some(if n > 1_000_000_000_000 { n / 1000 } else { n })
}

fn fmt_at(epoch: i64) -> String {
    chrono::Local
        .timestamp_opt(epoch, 0)
        .single()
        .map(|d| d.format("%Y-%m-%d %H:%M:%S").to_string())
        .unwrap_or_default()
}

/// `items: [{date:"2026-11-25", value:29.95}]` → 每天一条消耗行。
fn parse_heatmap(body: &Value, from: chrono::NaiveDate, to: chrono::NaiveDate) -> Vec<UsageItem> {
    let rows = body
        .get("items")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    rows.iter()
        .filter_map(|row| {
            let date = row.get("date").and_then(Value::as_str)?.trim();
            let d = chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").ok()?;
            if d < from || d > to {
                return None;
            }
            let value = row.get("value").and_then(Value::as_f64).unwrap_or(0.0);
            if value <= 0.0 {
                return None;
            }
            let at = d
                .and_hms_opt(0, 0, 0)
                .and_then(|t| chrono::Local.from_local_datetime(&t).single())
                .map(|dt| dt.timestamp())
                .unwrap_or(0);
            Some(UsageItem {
                id: format!("qoder-day-{date}"),
                at: Some(at),
                time_text: Some(date.to_string()),
                delta: -value,
                kind: "usage".into(),
                title: "官方每日消耗".into(),
                detail: Some("Qoder 官方每日合计；登录网页可按对话查看".into()),
                source: "official".into(),
            })
        })
        .collect()
}

/// `page_result` 里的总条数与是否还有下一页。
fn page_meta(body: &Value, page: u32) -> (usize, bool) {
    let pr = body.get("page_result");
    let total = pr
        .and_then(|p| p.get("total_size"))
        .and_then(|v| as_i64(Some(v)))
        .filter(|n| *n > 0)
        .unwrap_or(0) as usize;
    let next = pr
        .and_then(|p| p.get("next_page"))
        .and_then(|v| as_i64(Some(v)))
        .unwrap_or(0);
    (total, next > page as i64)
}

fn parse_web_usage(body: &Value, page: u32) -> (Vec<UsageItem>, usize, bool) {
    let rows = body
        .get("data")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut items = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        let credits = http::pick_f64(row, &["credits", "credit"]).unwrap_or(0.0);
        if credits == 0.0 {
            continue;
        }
        let at = epoch_sec(row.get("begin_at"));
        let model = http::pick_str(
            row,
            &["model_category", "model", "model_name", "model_tier"],
        );
        let kind = http::pick_str(row, &["kind"]);
        let operation = http::pick_str(row, &["operation"]);
        let source = http::pick_str(row, &["source"]);
        let title = model
            .clone()
            .or_else(|| kind.clone())
            .unwrap_or_else(|| "Qoder 对话".into());
        // 官方没有对话标题，只有客户端 / 操作 / 类型这些元信息。
        // 用中文标签明确写出来，避免看起来像对话内容。
        let mut parts: Vec<String> = Vec::new();
        if let Some(source) = source.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            parts.push(format!("客户端：{}", localize_qoder_source(source)));
        }
        if let Some(op) = operation.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            parts.push(format!("操作：{}", localize_qoder_operation(op)));
        }
        if let Some(k) = kind.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            // 操作与类型经常是同一个词，重复时只保留操作。
            let same = operation
                .as_deref()
                .is_some_and(|op| op.eq_ignore_ascii_case(k));
            if !same {
                parts.push(format!("类型：{}", localize_qoder_operation(k)));
            }
        }
        // 同一个会话的所有行共用 `aggregation_id`，单用它会让整页 id 相同；
        // 前端按 id 做 React key，重复 key 会残留上一账号的行、并让每页条数错乱。
        // 这里把页码与行号一起编进去，保证同会话、跨页都唯一。
        let id = http::pick_str(row, &["aggregation_id", "session_id", "id"])
            .unwrap_or_else(|| format!("{}-{i}", at.unwrap_or(0)));
        items.push(UsageItem {
            id: format!("qoder-{id}-p{page}-{i}"),
            at,
            time_text: at.map(fmt_at),
            delta: -credits.abs(),
            kind: "usage".into(),
            title,
            detail: (!parts.is_empty()).then(|| parts.join(" · ")),
            source: "official".into(),
        });
    }
    let (total, has_more) = page_meta(body, page);
    (items, total, has_more)
}

fn parse_web_grants(body: &Value, page: u32) -> Vec<UsageItem> {
    let rows = body
        .get("quota_histories")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    rows.iter()
        .enumerate()
        .filter_map(|(i, row)| {
            let amount = http::pick_f64(row, &["change_amount", "amount", "credits"])?;
            if amount <= 0.0 {
                return None;
            }
            let at = epoch_sec(row.get("effective_at"));
            let description = http::pick_str(row, &["description", "title", "reason"])
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .map(|s| localize_grant(&s))
                .unwrap_or_else(|| "Qoder 发放".into());
            Some(UsageItem {
                // 跨页可能撞上同一毫秒与行号，页码同样要编进 id。
                id: format!("qoder-grant-p{page}-{}-{i}", at.unwrap_or(0)),
                at,
                time_text: at.map(fmt_at),
                delta: amount,
                kind: "grant".into(),
                title: description,
                detail: None,
                source: "official".into(),
            })
        })
        .collect()
}

/// 官方返回值里的英文客户端名转成界面能看懂的中文/通用名。
fn localize_qoder_source(v: &str) -> String {
    let key = v.trim().to_ascii_lowercase().replace([' ', '-'], "_");
    match key.as_str() {
        "vscode" | "vscode_extension" | "vs_code" => "VS Code".into(),
        "jetbrains" | "jetbrains_ide" => "JetBrains".into(),
        "cli" | "qoder_cli" => "命令行".into(),
        "web" | "web_ide" => "网页".into(),
        "ide" => "IDE".into(),
        _ => v.trim().to_string(),
    }
}

/// 操作 / 类型的中文名；认不出来的保留原值，避免瞎猜。
fn localize_qoder_operation(v: &str) -> String {
    let key = v.trim().to_ascii_lowercase().replace([' ', '-'], "_");
    match key.as_str() {
        "chat" => "对话".into(),
        "agent" => "智能体".into(),
        "completion" | "code_completion" => "代码补全".into(),
        "inline_chat" => "行内对话".into(),
        "apply" => "应用代码".into(),
        "explain" => "解释代码".into(),
        "terminal" => "终端".into(),
        "edit" => "编辑".into(),
        "review" => "代码审查".into(),
        _ => v.trim().to_string(),
    }
}

/// 官方发放记录是英文描述（如 `Daily check-in Bonus`）；常见项在本地翻成中文。
///
/// 认不出来的保留原文，避免把平台活动名翻译错。
fn localize_grant(desc: &str) -> String {
    let t = desc.trim();
    let low = t.to_ascii_lowercase();
    let exact = match low.as_str() {
        "daily check-in bonus" | "daily checkin bonus" => Some("每日签到奖励"),
        "new user bonus" | "new user reward" => Some("新用户福利"),
        "welcome bonus" => Some("欢迎奖励"),
        "sign-up bonus" | "signup bonus" => Some("注册奖励"),
        "monthly bonus" | "monthly reward" => Some("每月奖励"),
        "invite bonus" | "referral bonus" => Some("邀请奖励"),
        _ => None,
    };
    if let Some(v) = exact {
        return v.into();
    }
    if low.contains("check-in") || low.contains("checkin") || low.contains("check in") {
        return "每日签到奖励".into();
    }
    if low.contains("new user") {
        return "新用户福利".into();
    }
    if low.contains("invite") || low.contains("referral") {
        return "邀请奖励".into();
    }
    if low.contains("monthly") {
        return "每月奖励".into();
    }
    t.to_string()
}

/// 从账号页 HTML 里取 `window.csrfToken`。
fn extract_csrf(html: &str) -> Option<String> {
    let start = html.find("window.csrfToken")?;
    let rest = &html[start..];
    let eq = rest.find('=')?;
    let after = rest[eq + 1..].trim_start();
    let quote = after.chars().next()?;
    if quote != '\'' && quote != '"' {
        return None;
    }
    let end = after[1..].find(quote)?;
    let value = &after[1..1 + end];
    (!value.trim().is_empty()).then(|| value.trim().to_string())
}

/// 用网页 Cookie 打开账号页，取当前会话的 CSRF 令牌。
pub async fn web_csrf(cookie: &str) -> Result<String> {
    let client = http::build_client(None)?;
    let resp = client
        .get(format!("{WEB_BASE}{WEB_CSRF_PAGE}"))
        .header("Cookie", cookie)
        .header("Accept", "text/html,application/xhtml+xml")
        .header("User-Agent", WEB_UA)
        .send()
        .await?;
    if !resp.status().is_success() {
        return Err(Error::Upstream(format!(
            "Qoder 网页账号页打开失败（HTTP {}）",
            resp.status().as_u16()
        )));
    }
    let html = resp.text().await.unwrap_or_default();
    extract_csrf(&html).ok_or_else(|| {
        Error::Upstream("Qoder 网页页面里没有找到 CSRF 令牌，请重新登录网页账号".into())
    })
}

/// 网页当前登录账号的信息，用于身份比对与提示。
///
/// 唯一 id 优先从余额接口的 `qoderUsage.userId` 取：它与导入令牌里的
/// `user_id` 同源；`/api/v1/me` 只用来补昵称，字段口径不一致时不至于误判。
///
/// 网页登录态失效时返回 `Error::Auth`；其他异常返回 `Ok(None)`，不阻断保存。
pub async fn web_user_info(cookie: &str, csrf: Option<&str>) -> Result<Option<WebUser>> {
    let client = http::build_client(None)?;
    let web_get = |path: &str| -> reqwest::RequestBuilder {
        let mut rb = client
            .get(format!("{WEB_BASE}{path}"))
            .header("Cookie", cookie)
            .header("Accept", "application/json")
            .header("X-Requested-With", "XMLHttpRequest")
            .header("User-Agent", WEB_UA);
        if let Some(csrf) = csrf.map(str::trim).filter(|s| !s.is_empty()) {
            rb = rb.header("X-CSRF-TOKEN", csrf);
        }
        rb
    };

    let resp = web_get(WEB_ME_PATH).send().await?;
    let status = resp.status().as_u16();
    if status == 401 || status == 403 {
        return Err(Error::Auth(
            "Qoder 网页登录态已失效，请重新登录网页账号".into(),
        ));
    }
    let body: Value = if resp.status().is_success() {
        resp.json().await.unwrap_or_else(|_| json!({}))
    } else {
        json!({})
    };
    let data = body.get("data").filter(|d| d.is_object()).unwrap_or(&body);
    let keys_name = [
        "name",
        "nickname",
        "nickName",
        "displayName",
        "username",
        "email",
    ];
    let name = http::pick_str(data, &keys_name).or_else(|| http::pick_str(&body, &keys_name));

    // 余额接口拿唯一 id；失败就退回 `/api/v1/me` 的 id 字段。
    let mut uid = None;
    if let Ok(resp) = web_get(WEB_BALANCE_PATH).send().await {
        if resp.status().is_success() {
            let body: Value = resp.json().await.unwrap_or_else(|_| json!({}));
            let keys_uid = ["userId", "user_id", "uid", "id"];
            uid = body
                .get("qoderUsage")
                .and_then(|u| http::pick_str(u, &keys_uid))
                .or_else(|| {
                    body.get("data")
                        .and_then(|d| d.get("qoderUsage"))
                        .and_then(|u| http::pick_str(u, &keys_uid))
                })
                .or_else(|| http::pick_str(&body, &keys_uid));
        }
    }
    if uid.is_none() {
        let keys_uid = ["id", "user_id", "userId", "uid", "sub"];
        uid = http::pick_str(data, &keys_uid).or_else(|| http::pick_str(&body, &keys_uid));
    }
    if uid.is_none() && name.is_none() {
        return Ok(None);
    }
    Ok(Some(WebUser { name, uid }))
}


#[cfg(test)]
mod tests {
    use super::*;

    fn campaign(id: &str, start: i64, end: i64, status: &str, amount: i64) -> Value {
        json!({
            "campaignId": id,
            "campaignKey": format!("act-{id}"),
            "actionType": "CLAIM_BENEFIT",
            "claimStatus": status,
            "startAt": start,
            "endAt": end,
            "benefit": { "kind": "CREDITS", "amount": amount }
        })
    }

    #[test]
    fn picks_only_active_claim_benefit_campaigns() {
        let now = 1_000_000;
        let payload = json!({
            "campaigns": [
                campaign("open", now - 60, now + 60, "CLAIMABLE", 100),
                campaign("future", now + 60, now + 3600, "CLAIMABLE", 100),
                campaign("expired", now - 3600, now - 60, "CLAIMABLE", 100),
                { "campaignId": "banner", "actionType": "SHOW_BANNER", "startAt": now - 1, "endAt": now + 1 }
            ]
        });
        let picked = active_campaigns(&payload, now);
        assert_eq!(picked.len(), 1, "只应命中窗口内的 CLAIM_BENEFIT");
        assert_eq!(picked[0]["campaignId"], "open");
        assert_eq!(claim_amount(picked[0]), 100);
    }

    #[test]
    fn balance_sums_quota_buckets_and_ignores_missing() {
        let payload = json!({
            "qoderUsage": {
                "userQuota": { "remaining": 900.5, "total": 1000, "used": 99.5 },
                "addOnQuota": { "remaining": 8.5 },
                "orgResourcePackage": null,
                "dedicatedResourcePackages": [ { "remaining": 1.0 }, { "total": 3, "used": 1 } ]
            }
        });
        assert_eq!(balance_from_usage(&payload), Some(912.0));
        assert_eq!(balance_from_usage(&json!({ "qoderUsage": {} })), None);
        assert_eq!(balance_from_usage(&json!({})), None);
    }

    #[test]
    fn missing_token_is_auth_error() {
        assert!(matches!(
            QoderCnProvider::token(&Credential::default()),
            Err(Error::Auth(_))
        ));
    }

    #[test]
    fn parses_authorization_token_payload() {
        let body = json!({
            "token": "dt-abc",
            "refresh_token": "rt-xyz",
            "refresh_token_id": "rid-1",
            "user_id": "user-9",
            "expires_at": "2099-01-01T00:00:00Z"
        });
        let cred = parse_token_body(&body, "machine-1").unwrap();
        assert_eq!(cred.access_token.as_deref(), Some("dt-abc"));
        assert_eq!(cred.refresh_token.as_deref(), Some("rt-xyz"));
        assert_eq!(cred.refresh_token_id.as_deref(), Some("rid-1"));
        assert_eq!(cred.platform_uid.as_deref(), Some("user-9"));
        assert_eq!(cred.machine_id.as_deref(), Some("machine-1"));
        assert!(cred.expires_at.unwrap() > 4_000_000_000);

        let wrapped = json!({ "data": { "device_token": "dt-wrapped" } });
        assert_eq!(
            parse_token_body(&wrapped, "").unwrap().access_token.as_deref(),
            Some("dt-wrapped")
        );
        assert!(parse_token_body(&json!({ "message": "waiting" }), "").is_none());
    }

    #[test]
    fn heatmap_rows_become_daily_usage() {        let body = json!({
            "items": [
                { "date": "2026-11-20", "value": 0 },
                { "date": "2026-11-25", "value": 29.95 },
                { "date": "2026-11-27", "value": 18.8 },
                { "date": "2026-12-02", "value": 5 }
            ]
        });
        let from = chrono::NaiveDate::from_ymd_opt(2026, 11, 20).unwrap();
        let to = chrono::NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();
        let rows = parse_heatmap(&body, from, to);
        assert_eq!(rows.len(), 2, "0 与范围外都要过滤");
        assert_eq!(rows[0].title, "官方每日消耗");
        assert_eq!(rows[0].time_text.as_deref(), Some("2026-11-25"));
        assert!((rows[0].delta + 29.95).abs() < 1e-9);
        assert_eq!(rows[0].kind, "usage");
        assert_eq!(rows[0].source, "official");
    }

    #[test]
    fn web_usage_parses_rows_and_pagination() {
        let body = json!({
            "data": [
                {
                    "begin_at": 1_795_000_000_000i64,
                    "credits": 12.5,
                    "model_category": "advanced",
                    "kind": "chat",
                    "operation": "agent",
                    "source": "IDE",
                    "aggregation_id": "agg-1"
                },
                { "begin_at": 1_795_000_000_000i64, "credits": 0, "kind": "chat" }
            ],
            "page_result": { "next_page": 2, "total_size": 30 }
        });
        let (items, total, more) = parse_web_usage(&body, 1);
        assert_eq!(items.len(), 1, "0 消耗行忽略");
        assert_eq!(total, 30);
        assert!(more);
        assert!(items[0].id.starts_with("qoder-agg-1-p1-"), "同会话行 id 必须带页码与行号");
        assert!((items[0].delta + 12.5).abs() < 1e-9);
        assert_eq!(items[0].title, "advanced");
        assert!(items[0]
            .detail
            .as_deref()
            .unwrap_or_default()
            .contains("客户端：IDE"));
        assert!(items[0]
            .detail
            .as_deref()
            .unwrap_or_default()
            .contains("操作：智能体"));
    }

    #[test]
    fn english_grant_description_becomes_chinese() {
        assert_eq!(localize_grant("Daily check-in Bonus"), "每日签到奖励");
        assert_eq!(localize_grant("New User Bonus"), "新用户福利");
        assert_eq!(localize_grant("Invite a friend"), "邀请奖励");
        assert_eq!(localize_grant("Some special event"), "Some special event");
    }

    #[test]
    fn web_usage_rows_share_session_but_ids_are_unique() {
        // 真实接口里同一会话的每一行都带同一个 aggregation_id；
        // id 不能只取它，否则 React 的 key 会重复。
        let body = json!({
            "data": [
                { "begin_at": 1_795_000_000_000i64, "credits": 1.0, "aggregation_id": "agg-x" },
                { "begin_at": 1_795_000_000_000i64, "credits": 2.0, "aggregation_id": "agg-x" },
                { "begin_at": 1_795_000_060_000i64, "credits": 3.0, "aggregation_id": "agg-x" }
            ],
            "page_result": { "next_page": 2, "total_size": 3 }
        });
        let (first, _, _) = parse_web_usage(&body, 1);
        let (second, _, _) = parse_web_usage(&body, 2);
        assert_eq!(first.len(), 3);
        let mut ids: Vec<String> = first.iter().chain(second.iter()).map(|i| i.id.clone()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), 6, "同会话、跨页的明细行 id 必须两两不同");
    }

    #[test]
    fn web_grants_rows_are_unique_across_pages() {
        let body = json!({
            "quota_histories": [
                { "effective_at": 1_795_000_000_000i64, "change_amount": 100, "description": "每日签到" },
                { "effective_at": 1_795_000_000_000i64, "change_amount": 300, "description": "每日签到" }
            ]
        });
        let first = parse_web_grants(&body, 1);
        let second = parse_web_grants(&body, 2);
        assert_eq!(first.len(), 2);
        let mut ids: Vec<String> = first.iter().chain(second.iter()).map(|i| i.id.clone()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), 4, "同毫秒的发放行、跨页都必须有不同 id");
    }

    #[test]
    fn web_grants_keep_positive_amounts_only() {
        let body = json!({
            "quota_histories": [
                { "effective_at": 1_795_000_000_000i64, "change_amount": 100, "description": "每日签到" },
                { "effective_at": 1_795_000_000_000i64, "change_amount": -20, "description": "过期" }
            ]
        });
        let rows = parse_web_grants(&body, 1);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].title, "每日签到");
        assert_eq!(rows[0].kind, "grant");
        assert_eq!(rows[0].source, "official");
        assert!((rows[0].delta - 100.0).abs() < 1e-9);
    }

    #[test]
    fn extracts_csrf_from_account_page() {
        assert_eq!(
            extract_csrf("window.csrfToken = 'abc123';\nwindow.env='cn';").as_deref(),
            Some("abc123")
        );
        assert_eq!(extract_csrf("window.csrfToken=\"x\";").as_deref(), Some("x"));
        assert!(extract_csrf("no token here").is_none());
    }

    #[test]
    fn ist_millis_uses_utc8_day_bounds() {
        let d = chrono::NaiveDate::from_ymd_opt(2026, 11, 25).unwrap();
        let start = ist_millis(d, false);
        let end = ist_millis(d, true);
        assert_eq!(end - start, 86_400_000 - 1);
        assert_eq!(start.rem_euclid(86_400_000), 16 * 3600 * 1000);
    }

    #[test]
    fn begin_auth_builds_pkce_url() {
        let session = QoderCnProvider::begin_auth(Some("machine-42".into())).unwrap();
        assert!(session
            .auth_url
            .starts_with("https://qoder.com.cn/device/selectAccounts?"));
        assert!(session.auth_url.contains("challenge_method=S256"));
        assert!(session.auth_url.contains("machine_id=machine-42"));
        assert!(!session.verifier.is_empty());
        assert!(!session.is_expired(chrono::Local::now().timestamp()));
        assert!(session.is_expired(chrono::Local::now().timestamp() + 301));
    }

    #[test]
    fn empty_campaigns_mean_no_checkin_activity() {
        let body = json!({ "campaigns": [] });
        assert!(!has_claim_campaigns(&body), "空活动列表不能当成有签到任务");
        assert!(
            no_active_note(&body).contains("没有签到活动"),
            "没有活动时要明确说是「无签到活动」，而不是「不在窗口」"
        );
    }

    #[test]
    fn claim_campaign_outside_window_is_not_reported_as_missing() {
        let body = json!({
            "campaigns": [{
                "actionType": "CLAIM_BENEFIT",
                "startAt": 2_000_000_000_000i64,
                "endAt": 2_000_086_400_000i64,
                "claimStatus": "CLAIMABLE"
            }]
        });
        assert!(has_claim_campaigns(&body), "有可领取活动时不能误报无活动");
        assert!(
            no_active_note(&body).contains("不在领取窗口"),
            "有活动但窗口未到时，应提示窗口而不是无活动"
        );
    }
}
