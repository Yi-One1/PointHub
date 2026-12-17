//! Trae CN（字节国内版）适配器。
//!
//! ## 接口事实（2026-11-26 用真实账号实测确认）
//!
//! - 鉴权头是 `Authorization: Cloud-IDE-JWT <token>`（**不是**自定义头）；
//! - 必须带真机 `X-Device-Id`，设备 id 不一致会返回业务码 9074；
//! - 必须带 `X-User-Region: CN`，否则可能被路由到国际站；
//! - 签到状态 / 领取都是 `POST`：
//!   `/trae/api/v2/ug/checkin_credits/status`、`/trae/api/v2/ug/checkin_credits/claim`；
//! - 余额取 `POST /trae/api/v2/pay/ide_user_ent_usage` 的 `total_balance`。
//!
//! 令牌来自本机客户端登录态（`iCubeAuthInfo://icube.cloudide`），有效期约一周；
//! 续期需要对设备私钥签名（v3 ExchangeToken），本版不做，过期后重新导入即可。

use crate::http;
use crate::{Capabilities, Provider};
use async_trait::async_trait;
use ph_core::{
    Account, CheckinOutcome, CheckinStatus, Credential, Error, Result, UsageItem, UsagePage, Vendor,
    VendorSnapshot,
};
use serde_json::{json, Value};

const TRAE_BASE: &str = "https://api.trae.cn";
const TRAE_WEB: &str = "https://www.trae.cn/authorization";
const STATUS_PATH: &str = "/trae/api/v2/ug/checkin_credits/status";
const CLAIM_PATH: &str = "/trae/api/v2/ug/checkin_credits/claim";
const BALANCE_PATH: &str = "/trae/api/v2/pay/ide_user_ent_usage";
const EXCHANGE_PATH: &str = "/trae/api/v3/oauth/ExchangeToken";
/// 网页端「积分明细」接口：必须用网页登录态（sessionid）调用，IDE 令牌不行。
/// 接口请求要发到 API 域名（`TRAE_BASE`）；`www.trae.cn` 只用于 Origin / Referer，
/// 它的同路径是另一套网关路由，会返回纯文本 403「路由已封禁」。
const WEB_BASE: &str = "https://www.trae.cn";
const USAGE_PATH: &str = "/trae/api/v1/pay/query_user_usage_group_by_session";
/// 实测：`page_size` 超过 50 会直接返回 9004「订单参数不正确」。
const USAGE_MAX_PAGE: u32 = 50;
/// 网页会话对 UA 敏感，用一个常见的桌面浏览器 UA，避免被网关当成脚本。
const WEB_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
(KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
/// IDE 版客户端 id（SOLO 版是另一套，本版只接 IDE）。
const CLIENT_ID_IDE: &str = "ono9krqynydwx5";
const FALLBACK_CLIENT_VERSION: &str = "3.4.25";
const FALLBACK_TRON_VERSION: &str = "2.3.108162";

/// 浏览器授权会话：私钥只留在内存，授权成功后随凭据一起加密保存。
#[derive(Debug, Clone)]
pub struct AuthSession {
    pub id: String,
    pub auth_url: String,
    pub login_trace: String,
    pub device_id: String,
    pub machine_id: String,
    verifier: String,
    private_pem: String,
    public_pem: String,
    client_id: String,
    client_version: String,
    created_at: i64,
}

impl AuthSession {
    pub fn is_expired(&self, now: i64) -> bool {
        now - self.created_at > 300
    }
}

pub struct TraeCnProvider {
    client: reqwest::Client,
}

impl TraeCnProvider {
    pub fn new() -> Self {
        Self {
            client: http::build_client(None).expect("默认客户端一定可构建"),
        }
    }

    /// 发起浏览器授权。`callback_url` 由桌面端监听（形如 `http://127.0.0.1:PORT/authorize`）。
    pub fn begin_auth(callback_url: &str) -> Result<AuthSession> {
        let (private_pem, public_pem) = generate_keypair()?;
        let verifier = crate::oauth::b64url(&crate::oauth::random_bytes(48)?);
        let challenge = crate::oauth::code_challenge(&verifier);
        let login_trace = crate::oauth::random_hex(32)?;
        let device_id = random_device_id()?;
        let machine_id = stable_machine_id();
        let (client_version, tron_version) = detect_client_version();

        let auth_url = format!(
            "{TRAE_WEB}?login_version=1&auth_from=trae&login_channel=native_ide&plugin_version={}\
&auth_type=local&client_id={}&redirect=0&login_trace_id={}&auth_callback_url={}\
&machine_id={}&device_id={}&x_device_id={}&x_machine_id={}&x_device_brand=PC&x_device_type=PC\
&x_os_version=10.0&x_app_version={}&x_app_type=stable&code_challenge={}&code_challenge_method=S256",
            crate::oauth::url_encode(&tron_version),
            CLIENT_ID_IDE,
            login_trace,
            crate::oauth::url_encode(callback_url),
            machine_id,
            device_id,
            device_id,
            machine_id,
            crate::oauth::url_encode(&client_version),
            crate::oauth::url_encode(&challenge)
        );

        Ok(AuthSession {
            id: crate::oauth::random_id()?,
            auth_url,
            login_trace,
            device_id,
            machine_id,
            verifier,
            private_pem,
            public_pem,
            client_id: CLIENT_ID_IDE.to_string(),
            client_version,
            created_at: chrono::Local::now().timestamp(),
        })
    }

    /// 用回调里的 AuthCode 换令牌。`user_info` 来自回调，用于补昵称 / 邮箱。
    pub async fn exchange(
        &self,
        session: &AuthSession,
        auth_code: &str,
        verifier: Option<&str>,
        user_info: &Value,
    ) -> Result<Credential> {
        let body = json!({
            "ClientID": session.client_id,
            "AuthCode": auth_code,
            "CodeVerifier": verifier.filter(|s| !s.is_empty()).unwrap_or(&session.verifier),
            "DeviceInfo": {
                "DeviceID": session.device_id,
                "MachineID": session.machine_id,
                "PlatformCode": "IDE_PC",
                "DeviceType": "PC",
                "DeviceName": hostname(),
                "DeviceModel": "",
                "ClientVersion": session.client_version,
                "DevicePublicKey": session.public_pem,
                "DeviceBrand": "",
                "DeviceCPU": "",
                "OSInfo": "Windows",
                "OSVersion": "10.0",
            },
            "IDEVersion": session.client_version,
        });
        let resp = self
            .client
            .post(format!("{TRAE_BASE}{EXCHANGE_PATH}"))
            .header("Content-Type", "application/json")
            .header("x-cloudide-token", "")
            .json(&body)
            .send()
            .await?;
        let status = resp.status().as_u16();
        let body: Value = resp.json().await.unwrap_or_else(|_| json!({}));
        if status == 401 || status == 403 {
            return Err(Error::Auth("Trae 授权码已失效，请重新发起授权".into()));
        }
        if status >= 400 {
            return Err(Error::Upstream(format!(
                "Trae 授权失败（HTTP {status}）：{}",
                http::msg_of(&body)
            )));
        }
        let tokens = parse_token_response(&body)
            .ok_or_else(|| Error::Upstream("Trae 授权响应里没有令牌".into()))?;
        let uid = tokens
            .user_id
            .or_else(|| pick_user_field(user_info, &["UserID", "userId", "uid"]))
            .ok_or_else(|| Error::Upstream("Trae 授权响应里没有 user_id".into()))?;
        // 回调里的 ScreenName 就是平台昵称：浏览器授权导入时用它给账号起名，
        // 否则新建的账号只能叫「Trae CN 网页」。
        let nickname = pick_user_field(
            user_info,
            &[
                "ScreenName",
                "screenName",
                "NickName",
                "nickName",
                "UserName",
                "userName",
                "username",
                "name",
            ],
        );

        Ok(Credential {
            access_token: Some(tokens.access_token),
            refresh_token: tokens.refresh_token,
            expires_at: tokens.expires_at,
            platform_uid: Some(uid),
            device_id: Some(session.device_id.clone()),
            machine_id: Some(session.machine_id.clone()),
            device_key: Some(session.private_pem.clone()),
            nickname,
            ..Default::default()
        })
    }

    /// 用设备私钥签名，把 refresh_token 换成新令牌。
    async fn refresh_with_key(&self, cred: &mut Credential) -> Result<()> {
        let refresh_token = cred
            .refresh_token
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| Error::Auth("Trae 凭据缺少 refresh token".into()))?
            .to_string();
        let private_pem = cred
            .device_key
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| Error::Auth("Trae 凭据缺少设备私钥，请重新授权".into()))?;
        let public_pem = public_pem_from_private(private_pem)?;
        let client_id = CLIENT_ID_IDE;

        let timestamp = chrono::Local::now().timestamp();
        let nonce = crate::oauth::random_hex(16)?;
        let canonical = format!(
            "POST\n{EXCHANGE_PATH}\n{client_id}\n{refresh_token}\n{timestamp}\n{nonce}"
        );
        let signature = sign_der_b64(private_pem, canonical.as_bytes())?;

        let body = json!({
            "ClientID": client_id,
            "ClientSecret": "",
            "RefreshToken": refresh_token,
            "DeviceInfo": {
                "DeviceID": cred.device_id.as_deref().unwrap_or(""),
                "MachineID": cred.machine_id.as_deref().unwrap_or(""),
                "PlatformCode": "IDE_PC",
                "DeviceType": "PC",
                "DeviceName": hostname(),
                "DeviceModel": "",
                "ClientVersion": detect_client_version().0,
                "DevicePublicKey": public_pem,
                "DeviceBrand": "",
                "DeviceCPU": "",
                "OSInfo": "Windows",
                "OSVersion": "10.0",
            },
            "DeviceProof": {
                "Signature": signature,
                "Timestamp": timestamp,
                "Nonce": nonce,
            },
            "IDEVersion": detect_client_version().0,
        });
        let resp = self
            .client
            .post(format!("{TRAE_BASE}{EXCHANGE_PATH}"))
            .header("Content-Type", "application/json")
            .header(
                "x-cloudide-token",
                cred.access_token.as_deref().unwrap_or_default(),
            )
            .json(&body)
            .send()
            .await?;
        let status = resp.status().as_u16();
        let body: Value = resp.json().await.unwrap_or_else(|_| json!({}));
        if status == 401 || status == 403 {
            return Err(Error::Auth("Trae refresh token 已失效，请重新授权".into()));
        }
        if status == 404 || status == 405 || status == 501 {
            return Err(Error::Unsupported(
                "Trae 令牌续期接口不可用，请重新授权".into(),
            ));
        }
        if status >= 400 {
            return Err(Error::Upstream(format!(
                "Trae 令牌续期失败（HTTP {status}）：{}",
                http::msg_of(&body)
            )));
        }
        let tokens = parse_token_response(&body)
            .ok_or_else(|| Error::Upstream("Trae 续期响应里没有新令牌".into()))?;
        if let (Some(old), Some(new)) = (
            cred.platform_uid.as_deref().filter(|s| !s.is_empty()),
            tokens.user_id.as_deref(),
        ) {
            if old != new {
                return Err(Error::Auth("Trae 续期返回了不同的账号身份".into()));
            }
        }
        cred.access_token = Some(tokens.access_token);
        if let Some(rt) = tokens.refresh_token {
            cred.refresh_token = Some(rt);
        }
        if let Some(exp) = tokens.expires_at {
            cred.expires_at = Some(exp);
        }
        if let Some(uid) = tokens.user_id {
            cred.platform_uid = Some(uid);
        }
        Ok(())
    }

    fn base(cred: &Credential) -> String {
        cred.domain
            .as_deref()
            .map(str::trim)
            .filter(|s| s.starts_with("http"))
            .map(|s| s.trim_end_matches('/').to_string())
            .unwrap_or_else(|| TRAE_BASE.to_string())
    }

    fn headers(rb: reqwest::RequestBuilder, cred: &Credential) -> reqwest::RequestBuilder {
        let mut rb = rb
            .header("Accept", "application/json")
            .header("Content-Type", "application/json")
            .header("X-User-Region", "CN");
        if let Some(jwt) = cred.access_token.as_deref().filter(|s| !s.is_empty()) {
            rb = rb.header("Authorization", format!("Cloud-IDE-JWT {jwt}"));
        }
        if let Some(dev) = cred.device_id.as_deref().filter(|s| !s.is_empty()) {
            rb = rb.header("X-Device-Id", dev);
        }
        if let Some(cookie) = cred.cookie.as_deref().filter(|s| !s.is_empty()) {
            rb = rb.header("Cookie", cookie);
        }
        rb
    }

    fn check_prereq(cred: &Credential) -> Result<()> {
        if cred.access_token.as_deref().unwrap_or("").trim().is_empty() {
            return Err(Error::Auth(
                "Trae CN 需要 Cloud-IDE-JWT 令牌，请先在本机导入登录态".into(),
            ));
        }
        if cred.device_id.as_deref().unwrap_or("").trim().is_empty() {
            return Err(Error::Auth(
                "Trae CN 需要原始设备 id（X-Device-Id），缺失会被判 9074。请重新导入。".into(),
            ));
        }
        Ok(())
    }

    async fn post_json(&self, cred: &Credential, path: &str) -> Result<(u16, Value)> {
        let url = format!("{}{}", Self::base(cred), path);
        let resp = Self::headers(self.client.post(&url), cred)
            .json(&json!({}))
            .send()
            .await?;
        let status = resp.status().as_u16();
        let body: Value = resp.json().await.unwrap_or_else(|_| json!({}));
        Ok((status, body))
    }

    /// 只带网页 Cookie 调 API。
    ///
    /// IDE 令牌过期后，余额/积分包接口会返回 1001；此时同一份 Cookie 仍可能
    /// 有效（网页明细就是靠它读的）。这里刻意不带 `Authorization`，避免服务端
    /// 优先校验过期的 JWT。
    async fn post_cookie_json(&self, cred: &Credential, path: &str) -> Result<(u16, Value)> {
        let cookie = cred
            .cookie
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                Error::Auth("Trae 官方明细需要网页登录态，请重新登录该账号".into())
            })?;
        let url = format!("{}{}", Self::base(cred), path);
        let mut rb = self
            .client
            .post(&url)
            .header("Accept", "application/json, text/plain, */*")
            .header("Content-Type", "application/json")
            .header("X-User-Region", "CN")
            .header("Origin", WEB_BASE)
            .header("Referer", format!("{WEB_BASE}/profile/plans-usage"))
            .header("Cookie", cookie);
        if let Some(dev) = cred.device_id.as_deref().filter(|s| !s.is_empty()) {
            rb = rb.header("X-Device-Id", dev);
        }
        let resp = rb.json(&json!({})).send().await?;
        let status = resp.status().as_u16();
        let body: Value = resp.json().await.unwrap_or_else(|_| json!({}));
        Ok((status, body))
    }

    /// 调用网页端接口。网页会话只认 Cookie，不认 IDE 令牌，
    /// 因此这里不复用 `headers()`（那会带上 Authorization 并失去浏览器特征）。
    async fn post_web_json(
        &self,
        cred: &Credential,
        path: &str,
        payload: &Value,
    ) -> Result<(u16, Value)> {
        let cookie = cred
            .cookie
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                Error::Auth("Trae 官方明细需要网页登录态，请重新登录该账号".into())
            })?;
        let client = http::build_client(Some(WEB_UA))?;
        let url = web_api_url(path);
        let resp = client
            .post(&url)
            .header("Accept", "application/json, text/plain, */*")
            .header("Content-Type", "application/json")
            .header("Origin", WEB_BASE)
            .header("Referer", format!("{WEB_BASE}/profile/plans-usage"))
            .header("Cookie", cookie)
            .json(payload)
            .send()
            .await?;
        let status = resp.status().as_u16();
        // 网关拦截时返回的是纯文本（例如「路由已封禁」），保留成 Null，
        // 调用方才能把这类 403 和业务侧的登录失效区分开。
        let text = resp.text().await.unwrap_or_default();
        let body: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        Ok((status, body))
    }

    fn surface(status: u16, body: &Value) -> Option<Error> {
        if http::code_of(body) == Some(9074) {
            return Some(Error::Auth(
                "Trae 判定设备指纹不一致（9074），请用该账号原设备导出的 device id".into(),
            ));
        }
        http::map_status(status, body)
    }

    /// 状态接口返回业务码时的分类。
    ///
    /// 业务码必须**先于** `enable` 判断：令牌过期时接口仍会带 `enable=false`，
    /// 若先看 `enable` 会把「登录态失效」误判成「活动未开启」。
    fn classify_status_reply(body: &Value) -> Option<(CheckinStatus, String)> {
        match http::code_of(body) {
            None | Some(0) => None,
            Some(1001) => Some((
                CheckinStatus::AuthFailed,
                "Trae 登录态已失效：本机导入的令牌会随客户端切换账号失效，\
请改用浏览器授权，或切回该账号后重新导入（code=1001）"
                    .into(),
            )),
            Some(code) => Some((
                CheckinStatus::Failed,
                format!(
                    "签到状态查询失败（code={code}）：{}",
                    http::msg_of(body)
                ),
            )),
        }
    }

    /// 余额是失败可忽略的附加信息：拿不到就留空，不影响签到。
    async fn balance(&self, cred: &Credential) -> Result<Option<f64>> {
        let (status, body) = self.post_json(cred, BALANCE_PATH).await?;
        if let Some(e) = Self::surface(status, &body) {
            return Err(e);
        }
        let data = body.get("data").unwrap_or(&body);
        Ok(http::pick_f64(data, &["total_balance", "total_balance_credits", "balance"])
            .or_else(|| http::pick_f64(&body, &["total_balance", "balance"])))
    }
}

impl Default for TraeCnProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Provider for TraeCnProvider {
    fn vendor(&self) -> Vendor {
        Vendor::TraeCn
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

    /// IDEA 令牌读不了网页明细：必须先在软件内登录 Trae 网页并保存 Cookie。
    fn usage_ready(&self, cred: &Credential) -> bool {
        cred.cookie
            .as_deref()
            .map(str::trim)
            .is_some_and(|s| !s.is_empty())
    }

    async fn refresh(&self, cred: &mut Credential) -> Result<()> {
        self.refresh_with_key(cred).await
    }

    /// 官方积分明细（网页端「按会话分组的用量」）。
    ///
    /// 接口要求网页登录态；网页把会话放在 HttpOnly 的 `sessionid` Cookie 里，
    /// 所以凭据必须由账号页的「登录 Trae」授权流程顺带写入。
    ///
    /// 实测约定：时间用**秒**；不能带 `usage_type`；`page_size` 最大 50。
    /// 超过 50 会返回 9004「订单参数不正确」，看起来像登录问题，其实是分页参数。
    fn usage_page_size(&self) -> u32 {
        USAGE_MAX_PAGE
    }

    async fn usage_page(
        &self,
        _account: &Account,
        cred: &Credential,
        from: chrono::NaiveDate,
        to: chrono::NaiveDate,
        page: u32,
        page_size: u32,
    ) -> Result<UsagePage> {
        let page = page.max(1);
        let page_size = page_size.clamp(1, USAGE_MAX_PAGE);

        let body = usage_body(from, to, page, page_size);
        let (status, body) = self.post_web_json(cred, USAGE_PATH, &body).await?;
        if let Some(e) = web_usage_status_error(status, &body) {
            return Err(e);
        }
        parse_usage_page(&body, page, page_size)
    }

    /// 官方「获得」流水：积分包的发放记录。
    ///
    /// 余额接口的 `user_entitlement_pack_list` 里，每个积分包都带
    /// `quota.credits_limit`（发放额度）和 `start_time`（发放时间），
    /// 正好可以还原「每日签到 / 每月登录 / 新用户福利」等获得记录。
    async fn usage_grants(
        &self,
        _account: &Account,
        cred: &Credential,
        from: chrono::NaiveDate,
        to: chrono::NaiveDate,
    ) -> Result<Vec<UsageItem>> {
        let (status, body) = self.post_json(cred, BALANCE_PATH).await?;
        let token_error = Self::surface(status, &body);
        if token_error.is_none() {
            let rows = parse_entitlement_grants(&body, from, to);
            if !rows.is_empty() {
                return Ok(rows);
            }
        }
        // IDE 令牌过期（常见于旧的本机导入）时，余额接口会返回 1001；
        // 只要网页登录态还在，就用 Cookie 再试一次，别让明细只剩消耗。
        if cred
            .cookie
            .as_deref()
            .map(str::trim)
            .is_some_and(|s| !s.is_empty())
        {
            if let Ok((status, body)) = self.post_cookie_json(cred, BALANCE_PATH).await {
                if Self::surface(status, &body).is_none() {
                    let rows = parse_entitlement_grants(&body, from, to);
                    if !rows.is_empty() {
                        return Ok(rows);
                    }
                }
            }
        }
        match token_error {
            Some(e) => Err(e),
            None => Ok(Vec::new()),
        }
    }

    async fn identity(&self, cred: &Credential) -> Result<Option<String>> {
        if let Some(uid) = cred
            .platform_uid
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Ok(Some(uid.to_string()));
        }
        // 本机导入的 access token 是 JWT，用户 id 在 `data.id` 里（没有 `sub`）。
        if let Some(uid) = cred.access_token.as_deref().and_then(uid_from_jwt) {
            return Ok(Some(uid));
        }
        // 兜底：标准 `sub`。
        Ok(crate::identity::platform_uid(cred))
    }

    /// Trae 的登录态 JWT 里带昵称；取不到就交给界面兜底。
    ///
    /// 浏览器授权回调拿到的 `ScreenName` 存在凭据里，优先于 JWT 解析；
    /// 两者都没有时返回 None，账号名保持导入时的默认值。
    async fn nickname(&self, cred: &Credential) -> Result<Option<String>> {
        Ok(nickname_of(cred))
    }

    async fn snapshot(&self, account: &Account, cred: &Credential) -> Result<VendorSnapshot> {
        Self::check_prereq(cred)?;
        let (status, body) = self.post_json(cred, STATUS_PATH).await?;
        if let Some(e) = Self::surface(status, &body) {
            return Err(e);
        }
        // 令牌过期时接口仍会返回 `enable=false`，必须先把业务码翻译成可操作提示，
        // 否则采样失败会被总览显示成一句英文的「上次失败」。
        if let Some((status, message)) = Self::classify_status_reply(&body) {
            return Err(match status {
                CheckinStatus::AuthFailed => Error::Auth(message),
                _ => Error::Upstream(message),
            });
        }

        let data = body.get("data").unwrap_or(&body);
        let mut snap = VendorSnapshot::empty(account, chrono::Local::now().timestamp());
        snap.checked_in_today = http::pick_bool(data, &["checked_in", "today_checked_in"])
            .or_else(|| http::pick_bool(&body, &["checked_in", "today_checked_in"]));
        snap.daily_credit = http::pick_i64(
            data,
            &["credits", "daily_credit", "reward_credit", "extra_credits"],
        )
        .or_else(|| http::pick_i64(&body, &["credits", "daily_credit", "reward_credit"]));
        snap.streak_days = http::pick_i64(data, &["streak_days", "continuous_days"]);

        let mut notes: Vec<String> = Vec::new();
        if let Some(false) = body.get("enable").and_then(Value::as_bool) {
            notes.push("签到活动当前未开启".into());
        }
        match self.balance(cred).await {
            Ok(Some(b)) => snap.balance = Some(b),
            Ok(None) => notes.push("余额接口没有返回可识别的字段".into()),
            Err(Error::Auth(m)) => return Err(Error::Auth(m)),
            Err(e) => notes.push(format!("余额查询失败：{}", e.user_message())),
        }
        if !notes.is_empty() {
            snap.note = Some(notes.join("；"));
        }
        Ok(snap)
    }

    async fn checkin(&self, account: &Account, cred: &Credential) -> Result<CheckinOutcome> {
        Self::check_prereq(cred)?;
        let now = chrono::Local::now().timestamp();

        // 先查状态：Trae 的领取接口对「今天已领」不会报错，直接再点一次
        // 仍会返回成功，不预检就会天天显示「领取成功」。
        let (pre_status, pre_body) = self.post_json(cred, STATUS_PATH).await?;
        if let Some(e) = Self::surface(pre_status, &pre_body) {
            return Ok(CheckinOutcome {
                account_id: account.id.clone(),
                vendor: Vendor::TraeCn,
                status: CheckinStatus::AuthFailed,
                credit: None,
                streak_days: None,
                message: e.user_message(),
                at: now,
            });
        }
        if let Some((status, message)) = Self::classify_status_reply(&pre_body) {
            return Ok(CheckinOutcome {
                account_id: account.id.clone(),
                vendor: Vendor::TraeCn,
                status,
                credit: None,
                streak_days: None,
                message,
                at: now,
            });
        }
        if let Some(false) = pre_body.get("enable").and_then(Value::as_bool) {
            return Ok(CheckinOutcome {
                account_id: account.id.clone(),
                vendor: Vendor::TraeCn,
                status: CheckinStatus::NotEligible,
                credit: None,
                streak_days: None,
                message: "Trae 签到活动当前未开启".into(),
                at: now,
            });
        }
        let pre_data = pre_body.get("data").unwrap_or(&pre_body);
        let already = http::pick_bool(pre_data, &["checked_in", "today_checked_in"])
            .or_else(|| http::pick_bool(&pre_body, &["checked_in", "today_checked_in"]))
            .unwrap_or(false);
        if already {
            return Ok(CheckinOutcome {
                account_id: account.id.clone(),
                vendor: Vendor::TraeCn,
                status: CheckinStatus::AlreadyDone,
                credit: None,
                streak_days: None,
                message: "今天已签到，无需重复操作".into(),
                at: now,
            });
        }

        let (status, body) = self.post_json(cred, CLAIM_PATH).await?;
        if let Some(e) = Self::surface(status, &body) {
            return Ok(CheckinOutcome {
                account_id: account.id.clone(),
                vendor: Vendor::TraeCn,
                status: CheckinStatus::AuthFailed,
                credit: None,
                streak_days: None,
                message: e.user_message(),
                at: now,
            });
        }

        if let Some((status, message)) = Self::classify_status_reply(&body) {
            return Ok(CheckinOutcome {
                account_id: account.id.clone(),
                vendor: Vendor::TraeCn,
                status,
                credit: None,
                streak_days: None,
                message,
                at: now,
            });
        }

        let code = http::code_of(&body);
        let msg = http::msg_of(&body);
        let lowered = msg.to_lowercase();
        let data = body.get("data").unwrap_or(&body);
        let credits = http::pick_i64(data, &["credits", "daily_credit", "reward_credit"])
            .or_else(|| http::pick_i64(&body, &["credits", "daily_credit", "reward_credit"]));
        let extra = http::pick_i64(data, &["extra_credits"])
            .or_else(|| http::pick_i64(&body, &["extra_credits"]))
            .unwrap_or(0);

        if msg.contains('已') || lowered.contains("already") {
            return Ok(CheckinOutcome {
                account_id: account.id.clone(),
                vendor: Vendor::TraeCn,
                status: CheckinStatus::AlreadyDone,
                credit: None,
                streak_days: None,
                message: if msg.is_empty() { "今天已签到".into() } else { msg },
                at: now,
            });
        }

        if code.map_or(true, |c| c == 0) && status < 400 {
            let total = credits.unwrap_or(0) + extra;
            return Ok(CheckinOutcome {
                account_id: account.id.clone(),
                vendor: Vendor::TraeCn,
                status: CheckinStatus::Claimed,
                credit: (total > 0).then_some(total),
                streak_days: None,
                message: if total > 0 {
                    format!("领取成功，+{total} 积分")
                } else {
                    "领取成功".into()
                },
                at: now,
            });
        }

        Ok(CheckinOutcome {
            account_id: account.id.clone(),
            vendor: Vendor::TraeCn,
            status: CheckinStatus::Failed,
            credit: None,
            streak_days: None,
            message: format!(
                "未成功（HTTP {status}, code {}）：{}",
                code.map(|c| c.to_string()).unwrap_or_else(|| "-".into()),
                if msg.is_empty() { "平台未给出原因" } else { &msg }
            ),
            at: now,
        })
    }
}

// ---------------------------------------------------------------- 网页明细

/// 网页登录账号信息，用于和导入账号比对。
#[derive(Debug, Clone, Default)]
pub struct WebUser {
    pub name: Option<String>,
    pub email: Option<String>,
    pub uid: Option<String>,
}

/// 用网页登录态读仪表盘 SSR 里的 `userInfo`。
///
/// 该页面把用户信息直接写进 `_ROUTER_DATA`，不需要额外的用户接口；
/// 拿不到就返回 None，调用方退回 uid 比对或「无法确认」。
pub async fn web_user_info(cookie: &str) -> Result<Option<WebUser>> {
    let client = http::build_client(Some(WEB_UA))?;
    // 网页端自己的用户信息接口，和 Cookie 同域名，能直接读到昵称 / 用户 id。
    // 注意：网页的 axios baseURL 是 api.trae.cn（不是 www），路径仍是 /cloudide。
    let resp = client
        .post(format!("{TRAE_BASE}/cloudide/api/v3/trae/GetUserInfo"))
        .header("Accept", "application/json, text/plain, */*")
        .header("Content-Type", "application/json")
        .header("Origin", WEB_BASE)
        .header("Referer", format!("{WEB_BASE}/dashboard"))
        .header("Cookie", cookie)
        .json(&json!({
            "IfWebPage": true,
            "GetDetailProfile": true,
            "GetUIDFusionInfo": true,
            "ReqSource": "web"
        }))
        .send()
        .await?;
    if resp.status().is_success() {
        let body: Value = resp.json().await.unwrap_or_else(|_| json!({}));
        if let Some(user) = parse_web_user_api(&body) {
            return Ok(Some(user));
        }
    }
    // 接口异常时退回仪表盘 SSR，不影响保存登录态。
    let resp = client
        .get(format!("{WEB_BASE}/dashboard"))
        .header("Accept", "text/html,application/xhtml+xml")
        .header("Cookie", cookie)
        .send()
        .await?;
    if !resp.status().is_success() {
        return Ok(None);
    }
    let html = resp.text().await.unwrap_or_default();
    Ok(parse_web_user(&html))
}

fn parse_web_user_api(body: &Value) -> Option<WebUser> {
    let result = body
        .get("Result")
        .or_else(|| body.get("result"))
        .or_else(|| body.get("data").and_then(|d| d.get("Result")))
        .or_else(|| body.get("data"))?;
    if result.as_object().map_or(true, |o| o.is_empty()) {
        return None;
    }
    let info = result
        .get("UserInfo")
        .or_else(|| result.get("userInfo"))
        .unwrap_or(result);
    let name = http::pick_str(
        info,
        &[
            "ScreenName",
            "NickName",
            "Nickname",
            "nickname",
            "UserName",
            "userName",
            "username",
            "name",
        ],
    )
    .or_else(|| {
        http::pick_str(result, &["ScreenName", "NickName", "UserName", "name"])
    });
    let email =
        http::pick_str(info, &["Email", "email"]).or_else(|| {
            http::pick_str(result, &["Email", "email"])
        });
    let uid = http::pick_str(result, &["UserID", "UserId", "UID", "uid"]);
    if name.is_none() && email.is_none() && uid.is_none() {
        return None;
    }
    Some(WebUser { name, email, uid })
}

fn parse_web_user(html: &str) -> Option<WebUser> {
    let marker = "_ROUTER_DATA = ";
    let start = html.find(marker)? + marker.len();
    let end = html[start..].find("};")? + start;
    let data: Value = serde_json::from_str(&html[start..=end]).ok()?;
    let info = data
        .get("loaderData")?
        .get("layout")?
        .get("userInfo")?;
    if info.as_object().map_or(true, |o| o.is_empty()) {
        return None;
    }
    let name = http::pick_str(
        info,
        &[
            "ScreenName",
            "screenName",
            "username",
            "userName",
            "NickName",
            "nickname",
            "name",
        ],
    );
    let email = http::pick_str(info, &["Email", "email"]);
    let uid = http::pick_str(info, &["UserId", "userId", "UID", "uid", "id"]);
    if name.is_none() && email.is_none() && uid.is_none() {
        return None;
    }
    Some(WebUser { name, email, uid })
}

/// 网页端接口在 API 域名下（`api.trae.cn`），不能拼到 `www.trae.cn`。
fn web_api_url(path: &str) -> String {
    format!("{TRAE_BASE}{path}")
}

/// 构造网页明细请求体。实测只接受秒级时间戳，且不能带 `usage_type`。
fn usage_body(from: chrono::NaiveDate, to: chrono::NaiveDate, page: u32, page_size: u32) -> Value {
    json!({
        "start_time": day_epoch(from, false),
        "end_time": day_epoch(to, true),
        "page_size": page_size,
        "page_num": page,
        // 网页端固定按「积分」口径查询；[7] 是前端的 credits 类型。
        "usage_type": [7],
        "Request": {},
    })
}

/// 某天 0 点或 23:59:59 的本地 epoch 秒；时区异常时退回当天。
fn day_epoch(date: chrono::NaiveDate, end_of_day: bool) -> i64 {
    use chrono::TimeZone;
    let time = if end_of_day {
        date.and_hms_opt(23, 59, 59)
    } else {
        date.and_hms_opt(0, 0, 0)
    };
    time.and_then(|t| chrono::Local.from_local_datetime(&t).single())
        .map(|d| d.timestamp())
        .unwrap_or_else(|| chrono::Local::now().timestamp())
}

fn usage_total(body: &Value) -> Option<usize> {
    let data = body.get("data");
    let nested = data.and_then(|d| d.get("data"));
    for node in [Some(body), data, nested].into_iter().flatten() {
        if let Some(n) = http::pick_i64(
            node,
            &["total", "total_count", "totalCount", "count", "total_num", "totalNum"],
        ) {
            return Some(n.max(0) as usize);
        }
    }
    None
}

fn rows_of(body: &Value) -> Option<Vec<Value>> {
    const KEYS: &[&str] = &[
        "data",
        "list",
        "items",
        "records",
        "sessions",
        "usage_list",
        "usageList",
        // 实测无登录态时的响应字段名：行数组直接挂在顶层
        "user_usage_group_by_sessions",
        "userUsageGroupBySessions",
        "rows",
        "result",
        "Result",
    ];
    let data = body.get("data");
    let nested = data.and_then(|d| d.get("data"));
    for node in [Some(body), data, nested].into_iter().flatten() {
        if let Some(arr) = node.as_array() {
            return Some(arr.clone());
        }
        for key in KEYS {
            if let Some(arr) = node.get(*key).and_then(Value::as_array) {
                return Some(arr.clone());
            }
        }
    }
    // 总数为 0 时平台可能不返回空列表，这种情况是「没有记录」而不是「改版」。
    if usage_total(body) == Some(0) {
        return Some(Vec::new());
    }
    None
}

fn parse_usage_page(body: &Value, page: u32, page_size: u32) -> Result<UsagePage> {
    if let Some(code) = http::code_of(body).filter(|c| *c != 0 && *c != 200) {
        let msg = http::msg_of(body);
        return Err(Error::Upstream(format!(
            "Trae 明细接口返回错误（code {code}）：{}",
            if msg.is_empty() { "平台未给出原因" } else { &msg }
        )));
    }
    let rows = rows_of(body).ok_or_else(|| {
        Error::Upstream(
            "Trae 明细响应里没找到记录列表，平台可能已改版，或网页登录态不完整".into(),
        )
    })?;
    let total = usage_total(body).unwrap_or(rows.len());
    let items = rows
        .iter()
        .enumerate()
        .map(|(i, row)| parse_usage_row(row, i))
        .collect();
    Ok(UsagePage {
        items,
        total,
        has_more: (page as u64) * (page_size as u64) < total as u64,
        official: true,
        identity_mismatch: false,
        daily_aggregate: false,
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

fn parse_usage_row(row: &Value, index: usize) -> UsageItem {
    let (at, time_text) = parse_usage_time(row);
    let credit = http::pick_f64(
        row,
        &[
            "credits",
            "credit",
            "total_credits",
            "totalCredits",
            "credit_amount",
            "creditAmount",
            "used_credits",
            "usedCredits",
            "usage_credits",
            "usageCredits",
            "amount_float",
            "amountFloat",
            "cost",
            "amount",
        ],
    )
    .unwrap_or(0.0);
    let id = http::pick_str(
        row,
        &["session_id", "sessionId", "request_id", "requestId", "id"],
    )
    .unwrap_or_else(|| format!("trae-{}-{index}", at.unwrap_or(0)));
    let title = usage_title(row);
    // 「模型 / 对话」下方展示的是网页端的「使用详情」，即用户输入预览；
    // 不能拿 session_id 兜底，否则会显示一串无意义的会话 id。
    let detail = http::pick_str(
        row,
        &[
            "user_input_preview",
            "userInputPreview",
            "session_title",
            "sessionTitle",
            "summary",
            "description",
            "input",
        ],
    );
    UsageItem {
        id,
        at,
        time_text,
        // 网页明细全是消耗：统一记成负数，与获得行共用同一套符号。
        delta: -credit.abs(),
        kind: "usage".into(),
        title,
        detail,
        source: "official".into(),
    }
}

/// 网页明细接口的状态码分类。
///
/// Trae 网关的 403 有两种：登录态被拒（JSON 响应），以及 CDN 直接返回纯文本
/// （body 解析失败时为 Null）。后者不能报成「登录态失效」，否则用户重新登录也救不回来。
fn web_usage_status_error(status: u16, body: &Value) -> Option<Error> {
    const EXPIRED: &str = "Trae 网页登录态已失效，请重新登录该账号";
    match status {
        200..=299 => None,
        401 => Some(Error::Auth(EXPIRED.into())),
        403 if body.is_null() => Some(Error::Upstream(
            "Trae 明细接口被网关拒绝（403），请稍后重试；若持续出现，请重新登录该账号"
                .into(),
        )),
        403 => Some(Error::Auth(EXPIRED.into())),
        _ => http::map_status(status, body),
    }
}

/// 把积分包还原成「获得」行。
///
/// 只取积分类（`product_type == 2`）且 `quota.credits_limit > 0` 的包；
/// `start_time` 是发放时间，`display_desc`/`group_name` 是奖励名称。
fn parse_entitlement_grants(
    body: &Value,
    from: chrono::NaiveDate,
    to: chrono::NaiveDate,
) -> Vec<UsageItem> {
    let packs = body
        .get("user_entitlement_pack_list")
        .or_else(|| {
            body.get("data")
                .and_then(|d| d.get("user_entitlement_pack_list"))
        })
        .and_then(Value::as_array);
    let Some(packs) = packs else {
        return Vec::new();
    };
    packs
        .iter()
        .enumerate()
        .filter_map(|(i, pack)| {
            if pack
                .get("is_hide")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                return None;
            }
            let base = pack.get("entitlement_base_info")?;
            if base
                .get("product_type")
                .and_then(Value::as_i64)
                .is_some_and(|t| t != 2)
            {
                return None;
            }
            let quota = base.get("quota")?;
            let credits = http::pick_f64(quota, &["credits_limit", "creditsLimit"])?;
            if credits <= 0.0 {
                return None;
            }
            let raw_at = base.get("start_time").and_then(Value::as_i64)?;
            let at = if raw_at > 1_000_000_000_000 {
                raw_at / 1000
            } else {
                raw_at
            };
            let date = chrono::DateTime::from_timestamp(at, 0)
                .map(|d| d.with_timezone(&chrono::Local).date_naive())?;
            if date < from || date > to {
                return None;
            }
            let title = http::pick_str(pack, &["display_desc", "displayDesc", "group_name"])
                .unwrap_or_else(|| "官方发放".into());
            let group = http::pick_str(pack, &["group_name", "groupName"]);
            let detail = group
                .filter(|g| g != &title)
                .or_else(|| Some("官方发放".into()));
            Some(UsageItem {
                id: format!("trae-grant-{i}-{at}"),
                at: Some(at),
                time_text: None,
                delta: credits.abs(),
                kind: "grant".into(),
                title,
                detail,
                source: "official".into(),
            })
        })
        .collect()
}

/// 时间字段可能是秒/毫秒时间戳，也可能是 `2026-11-01 23:50:00` 文本。
fn parse_usage_time(row: &Value) -> (Option<i64>, Option<String>) {
    const KEYS: &[&str] = &[
        "usage_time",
        "usageTime",
        "request_time",
        "requestTime",
        "start_time",
        "startTime",
        "created_at",
        "createdAt",
        "timestamp",
        "time",
        "date",
    ];
    for key in KEYS {
        let Some(v) = row.get(*key) else { continue };
        if let Some(s) = v.as_str() {
            let text = s.trim();
            if text.is_empty() {
                continue;
            }
            return (parse_time_text(text), Some(text.to_string()));
        }
        if let Some(n) = v.as_i64() {
            return (epoch_guess(n), None);
        }
        if let Some(n) = v.as_f64() {
            return (epoch_guess(n as i64), None);
        }
    }
    (None, None)
}

fn parse_time_text(text: &str) -> Option<i64> {
    use chrono::TimeZone;
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(text) {
        return Some(dt.timestamp());
    }
    for fmt in [
        "%Y-%m-%d %H:%M:%S",
        "%Y/%m/%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M",
    ] {
        if let Ok(dt) = chrono::NaiveDateTime::parse_from_str(text, fmt) {
            return chrono::Local.from_local_datetime(&dt).single().map(|d| d.timestamp());
        }
    }
    None
}

/// 秒与毫秒都接受：小于一万亿按秒，否则按毫秒。
fn epoch_guess(n: i64) -> Option<i64> {
    if n <= 0 {
        None
    } else if n > 1_000_000_000_000 {
        Some(n / 1000)
    } else {
        Some(n)
    }
}

fn usage_title(row: &Value) -> String {
    // 网页端把模型放在 `usage_group_details[].model_display_name` 里。
    if let Some(details) = row.get("usage_group_details").and_then(Value::as_array) {
        let mut names: Vec<String> = details
            .iter()
            .filter_map(|d| {
                http::pick_str(
                    d,
                    &[
                        "model_display_name",
                        "modelDisplayName",
                        "model_name",
                        "modelName",
                        "model",
                    ],
                )
            })
            .collect();
        names.sort();
        names.dedup();
        if !names.is_empty() {
            return names.join(" / ");
        }
    }
    if let Some(s) = http::pick_str(
        row,
        &[
            "model",
            "model_name",
            "modelName",
            "session_title",
            "sessionTitle",
            "name",
        ],
    ) {
        return s;
    }
    for key in ["models", "model_list", "modelList"] {
        let Some(arr) = row.get(key).and_then(Value::as_array) else {
            continue;
        };
        let names: Vec<String> = arr
            .iter()
            .filter_map(|m| {
                m.as_str().map(str::to_string).or_else(|| {
                    http::pick_str(m, &["model_name", "modelName", "model", "name"])
                })
            })
            .collect();
        if !names.is_empty() {
            return names.join(" / ");
        }
    }
    "Trae".into()
}

// ---------------------------------------------------------------- 授权辅助

struct TokenSet {
    access_token: String,
    refresh_token: Option<String>,
    expires_at: Option<i64>,
    user_id: Option<String>,
}

/// Trae 的令牌响应统一包在 `Result` 里（授权码交换与续期同构）。
fn parse_token_response(body: &Value) -> Option<TokenSet> {
    let result = body.get("Result").unwrap_or(body);
    let access_token = http::pick_str(result, &["Token", "token", "access_token"])?;
    let refresh_token = http::pick_str(result, &["RefreshToken", "refresh_token"]);
    let expires_at = match http::pick_i64(result, &["TokenExpireAt", "expires_at"]) {
        Some(v) if v > 0 => Some(crate::oauth::ms_to_secs(v)),
        _ => http::pick_i64(result, &["TokenExpireDuration"])
            .filter(|s| *s > 0)
            .map(|secs| chrono::Local::now().timestamp() + secs),
    };
    Some(TokenSet {
        access_token,
        refresh_token,
        expires_at,
        user_id: http::pick_str(result, &["UserID", "user_id", "userId"]),
    })
}

fn pick_user_field(user_info: &Value, keys: &[&str]) -> Option<String> {
    for root in [
        Some(user_info),
        user_info.get("Result"),
        user_info.get("data"),
    ]
    .into_iter()
    .flatten()
    {
        if let Some(v) = http::pick_str(root, keys) {
            return Some(v);
        }
    }
    None
}

/// 账号昵称：浏览器授权回调里的 `ScreenName` 优先，其次 JWT 声明。
fn nickname_of(cred: &Credential) -> Option<String> {
    cred.nickname
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| crate::identity::jwt_nickname(cred))
}

fn hostname() -> String {
    std::env::var("COMPUTERNAME").unwrap_or_else(|_| "PC".to_string())
}

/// 与客户端同款格式的 16 位数字设备 id。
fn random_device_id() -> Result<String> {
    let bytes = crate::oauth::random_bytes(8)?;
    let mut n = u64::from_le_bytes(bytes.try_into().expect("8 字节"));
    n %= 1_000_000_000_000_000;
    Ok(format!("1{n:015}"))
}

/// 机器码：同一台机器上保持稳定（与客户端算法同构，但加了自己的种子）。
fn stable_machine_id() -> String {
    use sha2::{Digest, Sha256};
    let mut input = String::new();
    for key in ["COMPUTERNAME", "USERNAME", "APPDATA"] {
        input.push_str(&std::env::var(key).unwrap_or_default());
        input.push('|');
    }
    input.push_str("pointhub|trae");
    let digest = Sha256::digest(input.as_bytes());
    digest[..16].iter().map(|b| format!("{b:02x}")).collect()
}

fn install_roots() -> Vec<std::path::PathBuf> {
    let mut roots = Vec::new();
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let base = std::path::PathBuf::from(local).join("Programs");
        for name in ["Trae CN", "Trae"] {
            roots.push(base.join(name));
        }
    }
    if let Some(pf) = std::env::var_os("PROGRAMFILES") {
        let base = std::path::PathBuf::from(pf);
        for name in ["Trae CN", "Trae"] {
            roots.push(base.join(name));
        }
    }
    roots
}

/// 读本机安装的客户端版本；读不到就用兜底值（授权页对版本有下限）。
fn detect_client_version() -> (String, String) {
    for root in install_roots() {
        let path = root.join("resources").join("app").join("product.json");
        let Ok(raw) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        let app = v.get("appVersion").and_then(Value::as_str).unwrap_or("");
        let tron = v
            .get("tronBuildVersion")
            .and_then(Value::as_str)
            .unwrap_or("");
        if !app.is_empty() {
            return (
                app.to_string(),
                if tron.is_empty() {
                    FALLBACK_TRON_VERSION.to_string()
                } else {
                    tron.to_string()
                },
            );
        }
    }
    (
        FALLBACK_CLIENT_VERSION.to_string(),
        FALLBACK_TRON_VERSION.to_string(),
    )
}

fn generate_keypair() -> Result<(String, String)> {
    use p256::ecdsa::SigningKey;
    use p256::pkcs8::{EncodePrivateKey, EncodePublicKey, LineEnding};

    let bytes = crate::oauth::random_bytes(32)?;
    let key = SigningKey::from_slice(&bytes)
        .map_err(|e| Error::Format(format!("生成 Trae 设备密钥失败：{e}")))?;
    let private = key
        .to_pkcs8_pem(LineEnding::LF)
        .map_err(|e| Error::Format(format!("导出私钥失败：{e}")))?
        .to_string();
    let public = key
        .verifying_key()
        .to_public_key_pem(LineEnding::LF)
        .map_err(|e| Error::Format(format!("导出公钥失败：{e}")))?;
    Ok((private, public))
}

fn sign_der_b64(private_pem: &str, data: &[u8]) -> Result<String> {
    use p256::ecdsa::signature::Signer;
    use p256::ecdsa::SigningKey;
    use p256::pkcs8::DecodePrivateKey;

    let key = SigningKey::from_pkcs8_pem(private_pem)
        .map_err(|e| Error::Auth(format!("解析 Trae 设备私钥失败：{e}")))?;
    let signature: p256::ecdsa::Signature = key.sign(data);
    use base64::Engine as _;
    Ok(base64::engine::general_purpose::STANDARD.encode(signature.to_der().as_bytes()))
}

fn public_pem_from_private(private_pem: &str) -> Result<String> {
    use p256::ecdsa::SigningKey;
    use p256::pkcs8::{DecodePrivateKey, EncodePublicKey, LineEnding};

    let key = SigningKey::from_pkcs8_pem(private_pem)
        .map_err(|e| Error::Auth(format!("解析 Trae 设备私钥失败：{e}")))?;
    key.verifying_key()
        .to_public_key_pem(LineEnding::LF)
        .map_err(|e| Error::Format(format!("导出公钥失败：{e}")))
}

/// 从 Trae 的 access token（JWT）里取用户 id：`data.id` 优先，其次标准 `sub`。
fn uid_from_jwt(token: &str) -> Option<String> {
    use base64::Engine as _;

    let payload = token.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload)
        .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(payload))
        .ok()?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;

    let from_data = value.get("data").and_then(|data| match data {
        Value::Object(_) => http::pick_str(data, &["id", "userId", "user_id"]),
        Value::String(raw) => serde_json::from_str::<Value>(raw)
            .ok()
            .and_then(|v| http::pick_str(&v, &["id", "userId", "user_id"])),
        _ => None,
    });
    from_data.or_else(|| http::pick_str(&value, &["sub", "userId", "user_id", "uid"]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prereq_requires_token_and_device() {
        assert!(matches!(
            TraeCnProvider::check_prereq(&Credential::from_access_token("jwt")),
            Err(Error::Auth(_))
        ));
        let mut cred = Credential::from_access_token("jwt");
        cred.device_id = Some("dev-1".into());
        assert!(TraeCnProvider::check_prereq(&cred).is_ok());
    }

    #[test]
    fn device_mismatch_maps_to_auth() {
        let err = TraeCnProvider::surface(200, &json!({ "code": 9074, "message": "device" }))
            .expect("9074 必须判为凭据问题");
        assert!(matches!(err, Error::Auth(_)));
        assert!(TraeCnProvider::surface(200, &json!({ "code": 0 })).is_none());
    }

    #[test]
    fn auth_code_wins_over_disabled_campaign() {
        // 令牌过期时平台仍会带 enable=false；必须先认出 1001，不能误判为「活动未开启」。
        let (status, message) = TraeCnProvider::classify_status_reply(&json!({
            "enable": false,
            "code": 1001,
            "message": "We're sorry, but we are not able to authenticate you"
        }))
        .expect("1001 必须被识别");
        assert!(matches!(status, CheckinStatus::AuthFailed));
        assert!(
            message.contains("浏览器授权") && message.contains("重新导入"),
            "{message}"
        );
    }

    #[test]
    fn disabled_campaign_without_code_is_neutral() {
        assert!(TraeCnProvider::classify_status_reply(&json!({ "enable": false, "code": 0 })).is_none());
        assert!(TraeCnProvider::classify_status_reply(&json!({ "enable": false })).is_none());
    }

    #[test]
    fn other_codes_stay_failed_with_code_in_message() {
        let (status, message) = TraeCnProvider::classify_status_reply(&json!({
            "code": 5001,
            "message": "boom"
        }))
        .expect("非 0 业务码要被识别");
        assert!(matches!(status, CheckinStatus::Failed));
        assert!(message.contains("5001") && message.contains("boom"), "{message}");
    }

    #[test]
    fn auth_url_contains_pkce_device_and_callback() {
        let session = TraeCnProvider::begin_auth("http://127.0.0.1:4567/authorize").unwrap();
        assert!(session.auth_url.starts_with("https://www.trae.cn/authorization?"));
        assert!(session.auth_url.contains("code_challenge_method=S256"));
        assert!(session.auth_url.contains("client_id=ono9krqynydwx5"));
        assert!(session
            .auth_url
            .contains("auth_callback_url=http%3A%2F%2F127.0.0.1%3A4567%2Fauthorize"));
        assert_eq!(session.device_id.len(), 16);
        assert!(session.device_id.chars().all(|c| c.is_ascii_digit()));
        assert_eq!(session.machine_id.len(), 32);
        assert_eq!(session.login_trace.len(), 64);
        assert!(!session.verifier.is_empty());
    }

    #[test]
    fn keypair_signs_and_verifies() {
        use p256::ecdsa::signature::Verifier;
        use p256::ecdsa::{Signature, VerifyingKey};
        use p256::pkcs8::DecodePublicKey;

        let (private, public) = generate_keypair().unwrap();
        assert!(private.contains("BEGIN PRIVATE KEY"));
        assert!(public.contains("BEGIN PUBLIC KEY"));

        let sig_b64 = sign_der_b64(&private, b"POST\n/trae/api/v3/oauth/ExchangeToken").unwrap();
        use base64::Engine as _;
        let der = base64::engine::general_purpose::STANDARD
            .decode(sig_b64)
            .unwrap();
        let signature = Signature::from_der(&der).unwrap();
        let key = VerifyingKey::from_public_key_pem(&public).unwrap();
        key.verify(b"POST\n/trae/api/v3/oauth/ExchangeToken", &signature)
            .expect("签名必须能被公钥验证");
        assert!(key
            .verify(b"POST\n/trae/api/v3/oauth/Other", &signature)
            .is_err());
    }

    #[test]
    fn uid_from_jwt_reads_data_id() {
        use base64::Engine as _;
        let payload = json!({
            "iat": 1,
            "exp": 2,
            "data": { "id": "123456789012345", "type": "user", "source": "trae" }
        });
        let token = format!(
            "h.{}.s",
            base64::engine::general_purpose::URL_SAFE_NO_PAD
                .encode(serde_json::to_vec(&payload).unwrap())
        );
        assert_eq!(uid_from_jwt(&token).as_deref(), Some("123456789012345"));
        assert_eq!(uid_from_jwt("not-a-jwt"), None);

        let sub_token = format!(
            "h.{}.s",
            base64::engine::general_purpose::URL_SAFE_NO_PAD
                .encode(br#"{"sub":"sub-user"}"#)
        );
        assert_eq!(uid_from_jwt(&sub_token).as_deref(), Some("sub-user"));
    }

    #[test]
    fn oauth_callback_screen_name_becomes_nickname() {
        // 回调解码后的 userInfo 实测字段：UserID + ScreenName（参考项目同款结构）
        let user_info = json!({"UserID": "u-1", "ScreenName": "毅One"});
        let nick = pick_user_field(
            &user_info,
            &["ScreenName", "screenName", "NickName", "nickName", "name"],
        );
        assert_eq!(nick.as_deref(), Some("毅One"));

        // 凭据里存了昵称：昵称优先于 JWT（JWT 没有昵称时不至于退回空）
        let mut cred = Credential::default();
        cred.nickname = Some(" 毅One ".into());
        assert_eq!(nickname_of(&cred).as_deref(), Some("毅One"));

        // 空白昵称视为没有，不覆盖默认账号名
        cred.nickname = Some("   ".into());
        assert_eq!(nickname_of(&cred), None);
    }

    #[test]
    fn web_usage_page_parses_rows_and_total() {
        let body = json!({
            "code": 0,
            "data": {
                "total": 3,
                "data": [
                    {
                        "session_id": "s-1",
                        "request_time": "2026-11-28 10:20:30",
                        "credits": "1.25",
                        "model": "doubao-seed"
                    },
                    {
                        "session_id": "s-2",
                        "request_time": 1764260000000i64,
                        "credits": 2,
                        "models": ["glm-5", {"model_name": "kimi-k2"}]
                    }
                ]
            }
        });
        let page = parse_usage_page(&body, 1, 2).unwrap();
        assert!(page.official);
        assert_eq!(page.total, 3);
        assert!(page.has_more);
        assert_eq!(page.items.len(), 2);
        assert_eq!(page.items[0].delta, -1.25);
        assert_eq!(page.items[0].title, "doubao-seed");
        assert_eq!(page.items[0].time_text.as_deref(), Some("2026-11-28 10:20:30"));
        assert_eq!(page.items[1].title, "glm-5 / kimi-k2");
        assert!(page.items[1].at.unwrap() > 1_700_000_000);
    }

    #[test]
    fn entitlement_packs_become_grant_rows() {
        let body = json!({
            "user_entitlement_pack_list": [
                {
                    "display_desc": "签到奖励",
                    "group_name": "每日签到",
                    "is_hide": false,
                    "entitlement_base_info": {
                        "product_type": 2,
                        "quota": {"credits_limit": 100},
                        "start_time": 1764300000
                    }
                },
                {
                    "display_desc": "免费",
                    "group_name": "免费",
                    "is_hide": false,
                    "entitlement_base_info": {
                        "product_type": 0,
                        "quota": {"enable_solo": true},
                        "start_time": 1764300000
                    }
                }
            ]
        });
        let from = chrono::NaiveDate::from_ymd_opt(2025, 1, 1).unwrap();
        let to = chrono::NaiveDate::from_ymd_opt(2027, 1, 1).unwrap();
        let rows = parse_entitlement_grants(&body, from, to);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].delta, 100.0);
        assert_eq!(rows[0].kind, "grant");
        assert_eq!(rows[0].title, "签到奖励");
        assert_eq!(rows[0].detail.as_deref(), Some("每日签到"));
        assert_eq!(rows[0].source, "official");
    }

    #[test]
    fn entitlement_packs_keep_two_daily_checkin_grants() {
        // 11/28、11/29 各有一笔 100 的每日签到包；明细页必须两笔都能看到。
        use chrono::TimeZone;
        let at = |d: u32| {
            chrono::Local
                .with_ymd_and_hms(2026, 11, d, 9, 0, 0)
                .unwrap()
                .timestamp()
        };
        let body = json!({
            "user_entitlement_pack_list": [
                {
                    "display_desc": "签到奖励",
                    "group_name": "每日签到",
                    "is_hide": false,
                    "entitlement_base_info": {
                        "product_type": 2,
                        "quota": {"credits_limit": 100},
                        "start_time": at(28)
                    }
                },
                {
                    "display_desc": "签到奖励",
                    "group_name": "每日签到",
                    "is_hide": false,
                    "entitlement_base_info": {
                        "product_type": 2,
                        "quota": {"credits_limit": 100},
                        "start_time": at(29)
                    }
                }
            ]
        });
        let from = chrono::NaiveDate::from_ymd_opt(2026, 11, 23).unwrap();
        let to = chrono::NaiveDate::from_ymd_opt(2026, 11, 29).unwrap();
        let rows = parse_entitlement_grants(&body, from, to);
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|r| r.delta == 100.0));
        assert!(rows.iter().all(|r| r.title == "签到奖励"));
    }

    #[test]
    fn web_user_info_parses_api_result() {
        let body = json!({
            "Result": {
                "UserID": "123",
                "UserInfo": {"ScreenName": "Alice", "Email": "a@b.c"}
            }
        });
        let user = parse_web_user_api(&body).unwrap();
        assert_eq!(user.name.as_deref(), Some("Alice"));
        assert_eq!(user.email.as_deref(), Some("a@b.c"));
        assert_eq!(user.uid.as_deref(), Some("123"));

        // 线上实际是扁平结构：ScreenName / UserID 直接在 Result 下
        let flat = json!({"Result": {"UserID": "456", "ScreenName": "Bob"}});
        let user = parse_web_user_api(&flat).unwrap();
        assert_eq!(user.name.as_deref(), Some("Bob"));
        assert_eq!(user.uid.as_deref(), Some("456"));
    }

    #[test]
    fn web_user_info_ignores_api_error() {
        let body = json!({"Result": {"Error": {"Code": "1001"}}});
        assert!(parse_web_user_api(&body).is_none());
    }

    #[test]
    fn web_user_info_parses_dashboard_ssr() {
        let html = r#"<script>_ROUTER_DATA = {"loaderData":{"layout":{"userInfo":{"ScreenName":"Alice","Email":"a@b.c","UserId":"123"}}},"errors":null};</script>"#;
        let user = parse_web_user(html).unwrap();
        assert_eq!(user.name.as_deref(), Some("Alice"));
        assert_eq!(user.email.as_deref(), Some("a@b.c"));
        assert_eq!(user.uid.as_deref(), Some("123"));
    }

    #[test]
    fn web_user_info_ignores_guest() {
        let html = r#"<script>_ROUTER_DATA = {"loaderData":{"layout":{"userInfo":{}}}};</script>"#;
        assert!(parse_web_user(html).is_none());
    }

    #[test]
    fn web_usage_page_accepts_real_empty_shape() {
        // 真实响应（无记录时）：列表字段在顶层，且没有 code 字段。
        let page = parse_usage_page(
            &json!({"total": 0, "user_usage_group_by_sessions": []}),
            1,
            10,
        )
        .unwrap();
        assert!(page.items.is_empty());
        assert_eq!(page.total, 0);
        assert!(!page.has_more);
        assert!(page.official);
    }

    #[test]
    fn web_usage_page_parses_dashboard_row() {
        // 网页 dashboard 的真实行结构：金额在 amount_float，模型在 usage_group_details。
        let body = json!({
            "total": 1,
            "user_usage_group_by_sessions": [{
                "session_id": "s-1",
                "usage_time": 1764300000,
                "amount_float": 12.5,
                "user_input_preview": "本地读取文件出现问题，请检查网络连接",
                "usage_group_details": [
                    {"model_display_name": "Doubao-Seed"},
                    {"model_display_name": "Trae-Fast"}
                ]
            }]
        });
        let page = parse_usage_page(&body, 1, 50).unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].delta, -12.5);
        assert_eq!(page.items[0].title, "Doubao-Seed / Trae-Fast");
        assert_eq!(
            page.items[0].detail.as_deref(),
            Some("本地读取文件出现问题，请检查网络连接")
        );
        assert!(page.items[0].at.is_some());
    }

    #[test]
    fn web_usage_page_parses_real_rows() {
        let body = json!({
            "total": "1",
            "user_usage_group_by_sessions": [{
                "session_id": "real-1",
                "request_time": 1764300000,
                "credits": 3,
                "model": "trae-fast"
            }]
        });
        let page = parse_usage_page(&body, 1, 50).unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.total, 1);
        assert_eq!(page.items[0].delta, -3.0);
        assert_eq!(page.items[0].title, "trae-fast");
        assert!(!page.has_more);
    }

    #[test]
    fn web_usage_page_surfaces_upstream_error() {
        let err = parse_usage_page(&json!({"code": 401, "msg": "未登录"}), 1, 10).unwrap_err();
        assert!(matches!(err, Error::Upstream(_)));
        let err = parse_usage_page(&json!({"code": 0, "data": {}}), 1, 10).unwrap_err();
        assert!(matches!(err, Error::Upstream(_)));
    }

    #[test]
    fn web_usage_requests_api_host() {
        assert_eq!(
            web_api_url(USAGE_PATH),
            "https://api.trae.cn/trae/api/v1/pay/query_user_usage_group_by_session"
        );
        // www.trae.cn 的同路径网关会返回「路由已封禁」，不能把请求拼到那。
        assert!(!web_api_url(USAGE_PATH).contains("://www."));
    }

    #[test]
    fn web_usage_gateway_403_is_retryable_not_auth_failure() {
        // 纯文本 403（网关限流/封禁）不能当登录失效，否则登录窗口会拒绝保存新 Cookie。
        let err = web_usage_status_error(403, &Value::Null).unwrap();
        assert!(matches!(err, Error::Upstream(_)), "{err:?}");
        assert!(web_usage_status_error(403, &Value::Null)
            .unwrap()
            .user_message()
            .contains("重新登录该账号"));
        // 真失效仍按凭据问题处理。
        let err = web_usage_status_error(401, &json!({})).unwrap();
        assert!(matches!(err, Error::Auth(_)));
        let err = web_usage_status_error(403, &json!({"code": 401, "msg": "未登录"})).unwrap();
        assert!(matches!(err, Error::Auth(_)));
        let err = web_usage_status_error(429, &json!({})).unwrap();
        assert!(matches!(err, Error::Upstream(_)));
        assert!(web_usage_status_error(200, &json!({})).is_none());
    }

    #[test]
    fn web_usage_ready_requires_cookie() {
        let provider = TraeCnProvider::new();
        let mut cred = Credential::from_access_token("jwt");
        assert!(!provider.usage_ready(&cred));
        cred.cookie = Some("sessionid=abc".into());
        assert!(provider.usage_ready(&cred));
    }

    #[test]
    fn web_usage_body_uses_seconds_and_credits_type() {
        let from = chrono::NaiveDate::from_ymd_opt(2026, 11, 21).unwrap();
        let to = chrono::NaiveDate::from_ymd_opt(2026, 11, 28).unwrap();
        let body = usage_body(from, to, 2, 50);
        assert_eq!(body["page_num"], 2);
        assert_eq!(body["page_size"], 50);
        // 网页端积分口径固定传 [7]；之前不传会返回 0 条
        assert_eq!(body["usage_type"], json!([7]));
        assert_eq!(
            body["end_time"].as_i64().unwrap(),
            body["start_time"].as_i64().unwrap() + 7 * 86_400 + 86_399
        );
        // 秒级时间戳（约 1.7e9），不是毫秒
        assert!(body["start_time"].as_i64().unwrap() < 10_000_000_000);
    }

    #[test]
    fn token_response_parses_result_wrapper() {
        let body = json!({
            "Result": {
                "Token": "jwt-abc",
                "RefreshToken": "rt-xyz",
                "UserID": "user-9",
                "TokenExpireDuration": 3600
            }
        });
        let t = parse_token_response(&body).unwrap();
        assert_eq!(t.access_token, "jwt-abc");
        assert_eq!(t.refresh_token.as_deref(), Some("rt-xyz"));
        assert_eq!(t.user_id.as_deref(), Some("user-9"));
        assert!(t.expires_at.unwrap() > chrono::Local::now().timestamp());
        assert!(parse_token_response(&json!({})).is_none());
    }
}
