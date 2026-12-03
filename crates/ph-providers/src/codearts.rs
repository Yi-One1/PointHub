//! 华为云码道（CodeArts）适配器。
//!
//! ## 机制（2026-12-02 用本机真实登录态 + 官方接口实测确认）
//!
//! 客户端的登录态不是 Bearer 令牌，而是华为云 IAM 的一整套临时凭据：
//! `accessKey` / `secretKey` / `securityToken`，请求用华为云
//! `SDK-HMAC-SHA256` 签名（见 [`sign`]）。
//!
//! 积分走「运营活动」模型：
//!
//! 1. `GET {snap}/v1/ops/delivery?channel=DESKTOP` 取福利列表，
//!    其中 `type == "USER_LOGIN"` 的就是「每日签到领 50 积分」；
//! 2. 余额取 `GET {snap}/snap-manager/v1/package/overview`
//!    里的 `all_credit_package.package_credit_remain`；
//! 3. 领取走 `POST {snap}/v1/ops/claim`（`campaignId` + `idempotentKey`），
//!    响应里有 `userBenefitId` 时再 `POST /v1/ops/confirm` 完成确认。
//!
//! ## 令牌续期
//!
//! `POST {sts}/v1/oauth2/tokens`（`grant_type=refresh_token`）需要一个
//! DPoP 头（ES256 JWT，私钥在客户端登录态的 `loginContext.dpopKeyPair` 里）。
//! 本机导入会把整个 `loginContext` 一起存进加密仓，续期时原样使用。
//!
//! ## 官方明细
//!
//! 客户端自己的 `/v1/ops/credit/usage` 只能按消息/会话 id 查单次消耗，没有
//! 「按时间段翻页」的能力；网页端「套餐与用量 → 使用明细 / 获取明细」走的是
//! 门户 BFF（`/portal/promptcenter/...`），只认网页 Cookie。因此：
//!
//! - 使用明细：`GET /portal/promptcenter/v1/ops/credit/admin/usage`
//!   （`startDate` / `endDate` / `type=msg` / `page`(0 起) / `size`）；
//! - 获取明细：`GET /portal/promptcenter/v1/ops/credit/overview` 拿活动分组，
//!   再按 `campaignId` 取 `/credit/campaign/{id}?pageNum=&pageSize=` 的发放记录；
//! - 未在软件内登录网页时 `usage_ready = false`，由引擎退回本机签到记录。

use crate::http;
use crate::oauth;
use crate::{Capabilities, Provider};
use async_trait::async_trait;
use chrono::TimeZone;
use ph_core::{
    Account, CheckinOutcome, CheckinStatus, Credential, Error, Result, UsageItem, UsagePage,
    Vendor, VendorSnapshot,
};
use serde_json::{json, Value};

/// 运营中心（福利 / 积分包 / 身份）。
const SNAP_BASE: &str = "https://snap-access.cn-north-4.myhuaweicloud.com";
/// IAM 临时凭据与续期。
const STS_BASE: &str = "https://sts.cn-north-4.myhuaweicloud.com";
/// 网页授权入口。
const PORTAL_AUTHORIZE: &str = "https://codearts.huaweicloud.com/portal/authorize";
const CLIENT_ID: &str = "codearts";
const PLUGIN_NAME: &str = "snap_AIIDE";
const PLUGIN_VERSION: &str = "5.1.0";
/// 客户端自己的回调路径；端口由桌面端选定后拼进授权地址。
pub const AUTH_REDIRECT_PATH: &str = "/oauth/callback";

/// 网页门户的 BFF 前缀：门户页面的接口都挂在 `/portal` 下，且只认 Cookie。
const PORTAL_BASE: &str = "https://codearts.huaweicloud.com/portal";
const PORTAL_USAGE_PATH: &str = "/promptcenter/v1/ops/credit/admin/usage";
const PORTAL_OVERVIEW_PATH: &str = "/promptcenter/v1/ops/credit/overview";
const PORTAL_CAMPAIGN_PATH: &str = "/promptcenter/v1/ops/credit/campaign";
/// 门户使用明细没有明确上限，按界面可选的最大页大小 100 请求。
const USAGE_MAX_PAGE: u32 = 100;

const DELIVERY_PATH: &str = "/v1/ops/delivery?channel=DESKTOP";
const CLAIM_PATH: &str = "/v1/ops/claim";
const CONFIRM_PATH: &str = "/v1/ops/confirm";
const OVERVIEW_PATH: &str = "/snap-manager/v1/package/overview";
const CALLER_IDENTITY_PATH: &str = "/v5/caller-identity";
const TOKEN_PATH: &str = "/v1/oauth2/tokens";

/// 每日签到活动的类型，官方客户端按这个字段识别。
const DAILY_TYPE: &str = "USER_LOGIN";

/// 一次浏览器授权会话。`code_verifier` / DPoP 私钥只在内存里，不落盘、不展示。
#[derive(Debug, Clone)]
pub struct AuthSession {
    pub id: String,
    pub auth_url: String,
    pub port: u16,
    code_verifier: String,
    dpop_private: String,
    dpop_public: String,
    created_at: i64,
}

impl AuthSession {
    pub fn is_expired(&self, now: i64) -> bool {
        now - self.created_at > 600
    }

    /// 续期所需的登录上下文，导入时随凭据一起存。
    pub fn login_context(&self) -> String {
        json!({
            "pkcePair": { "codeVerifier": self.code_verifier },
            "dpopKeyPair": {
                "privateKey": self.dpop_private,
                "publicKey": self.dpop_public,
            }
        })
        .to_string()
    }
}

pub struct HuaweiCodeArtsProvider {
    client: reqwest::Client,
}

impl HuaweiCodeArtsProvider {
    pub fn new() -> Self {
        Self {
            client: http::build_client(None).expect("默认客户端一定可构建"),
        }
    }

    // ------------------------------------------------------------ 浏览器授权

    /// 发起一次授权：生成 PKCE + DPoP，返回浏览器地址。
    pub fn begin_auth(port: u16) -> Result<AuthSession> {
        let code_verifier = oauth::random_hex(64)?;
        let challenge = oauth::code_challenge(&code_verifier);
        let (dpop_private, dpop_public) = generate_dpop_key()?;
        let ticket = oauth::random_hex(32)?;
        let auth_url = format!(
            "{PORTAL_AUTHORIZE}?theme=2&locale=zh-cn&uri_scheme=codearts&client_id={CLIENT_ID}\
&port={port}&code_challenge={}&code_challenge_method=SHA-256&ticket_id={ticket}\
&plugin-name={PLUGIN_NAME}&plugin-version={PLUGIN_VERSION}",
            oauth::url_encode(&challenge)
        );
        Ok(AuthSession {
            id: oauth::random_id()?,
            auth_url,
            port,
            code_verifier,
            dpop_private,
            dpop_public,
            created_at: chrono::Local::now().timestamp(),
        })
    }

    /// 用回调里的 `code` 换正式凭据，并补齐平台用户 id / 昵称。
    pub async fn exchange_code(&self, session: &AuthSession, code: &str) -> Result<Credential> {
        let redirect = format!("http://127.0.0.1:{}{AUTH_REDIRECT_PATH}", session.port);
        let context = session.login_context();
        let mut cred = self
            .token_request(
                &[
                    ("client_id", CLIENT_ID),
                    ("code", code),
                    ("code_verifier", &session.code_verifier),
                    ("grant_type", "authorization_code"),
                    ("redirect_uri", &redirect),
                ],
                &context,
            )
            .await?;
        if let Ok((uid, name)) = self.caller_identity(&cred).await {
            cred.platform_uid = uid;
            cred.nickname = name;
        }
        Ok(cred)
    }

    /// 用签名接口问一次「我是谁」，返回（用户 id, 用户名）。
    async fn caller_identity(&self, cred: &Credential) -> Result<(Option<String>, Option<String>)> {
        let url = format!("{STS_BASE}{CALLER_IDENTITY_PATH}");
        let resp = self
            .signed("GET", &url, "", cred)?
            .send()
            .await
            .map_err(map_reqwest)?;
        let body = parse_response(resp, "华为云码道").await?;
        let uid = http::pick_str(&body, &["principal_id", "user_id", "userId"]);
        let name = body
            .get("principal_urn")
            .and_then(Value::as_str)
            .map(|urn| urn.rsplit([':', '/']).next().unwrap_or(urn).to_string())
            .filter(|s| !s.is_empty());
        Ok((uid, name))
    }

    // ------------------------------------------------------------ Provider

    fn signed(
        &self,
        method: &str,
        url: &str,
        body: &str,
        cred: &Credential,
    ) -> Result<reqwest::RequestBuilder> {
        let headers = sign(method, url, body, cred)?;
        let rb = match method {
            "POST" => self.client.post(url),
            _ => self.client.get(url),
        };
        let mut rb = rb;
        for (k, v) in headers {
            rb = rb.header(k, v);
        }
        Ok(rb)
    }

    async fn get_json(&self, path: &str, cred: &Credential) -> Result<Value> {
        let url = format!("{SNAP_BASE}{path}");
        let resp = self
            .signed("GET", &url, "", cred)?
            .send()
            .await
            .map_err(map_reqwest)?;
        parse_response(resp, "华为云码道").await
    }

    async fn post_json(&self, path: &str, body: Value, cred: &Credential) -> Result<Value> {
        let url = format!("{SNAP_BASE}{path}");
        let text = body.to_string();
        // Content-Type 已由 sign() 写进 SignedHeaders；这里不能再 append，
        // 否则请求上出现两个值，网关按拼接值验签会直接 401。
        let resp = self
            .signed("POST", &url, &text, cred)?
            .body(text)
            .send()
            .await
            .map_err(map_reqwest)?;
        parse_response(resp, "华为云码道").await
    }

    /// 余额：`all_credit_package.package_credit_remain`。
    async fn fetch_balance(&self, cred: &Credential) -> Result<Option<f64>> {
        let body = self.get_json(OVERVIEW_PATH, cred).await?;
        let root = unwrap_data(&body);
        Ok(root
            .get("all_credit_package")
            .and_then(|p| {
                http::pick_f64(
                    p,
                    &[
                        "package_credit_remain",
                        "package_credit_user_remain",
                        "package_credit_available",
                    ],
                )
            })
            .or_else(|| http::pick_f64(root, &["package_credit_remain"])))
    }

    /// 调用网页门户接口。只认 Cookie，不签名、不带 IAM 头。
    async fn portal_get(&self, cred: &Credential, path: &str) -> Result<Value> {
        let cookie = cred
            .cookie
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                Error::Auth("华为云码道官方明细需要网页登录态，请点「登录网页读取官方明细」".into())
            })?;
        let resp = self
            .client
            .get(format!("{PORTAL_BASE}{path}"))
            .header("Accept", "application/json, text/plain, */*")
            .header("Cookie", cookie)
            .header("User-Agent", BROWSER_UA)
            .header("x-requested-with", "XMLHttpRequest")
            .header("language", "zh-cn")
            .header("x-language", "zh-cn")
            .send()
            .await
            .map_err(map_reqwest)?;
        let status = resp.status().as_u16();
        let text = resp.text().await.unwrap_or_default();
        let value = parse_portal_body(status, &text)?;
        if let Some(code) = http::code_of(&value) {
            if code != 0 && code != 200 {
                return Err(Error::Upstream(format!(
                    "华为云码道网页接口返回错误（{code}）：{}",
                    http::msg_of(&value)
                )));
            }
        }
        Ok(value)
    }

    /// 读取一页官方使用明细。
    async fn portal_usage_page(
        &self,
        cred: &Credential,
        from: chrono::NaiveDate,
        to: chrono::NaiveDate,
        page: u32,
        page_size: u32,
    ) -> Result<UsagePage> {
        let page = page.max(1);
        let size = page_size.clamp(1, USAGE_MAX_PAGE);
        let path = format!(
            "{PORTAL_USAGE_PATH}?startDate={}&endDate={}&type=msg&page={}&size={}",
            from.format("%Y-%m-%d"),
            to.format("%Y-%m-%d"),
            page - 1,
            size
        );
        let body = self.portal_get(cred, &path).await?;
        let data = portal_usage_root(&body)?;
        let total = data
            .get("totalElements")
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize;
        let rows = data
            .get("content")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut items: Vec<UsageItem> = rows
            .iter()
            .enumerate()
            .map(|(i, row)| parse_portal_usage_row(row, page, i))
            .collect();
        items.sort_by_key(|item| std::cmp::Reverse(item.at.unwrap_or(0)));
        Ok(UsagePage {
            items,
            total,
            has_more: (page as usize) * (size as usize) < total,
            official: true,
            spent: 0.0,
            gained: 0.0,
            ..Default::default()
        })
    }

    /// 读取官方「获得」记录：先拿活动分组，再逐组取发放明细。
    async fn portal_grants(
        &self,
        cred: &Credential,
        from: chrono::NaiveDate,
        to: chrono::NaiveDate,
    ) -> Result<Vec<UsageItem>> {
        let overview = self.portal_get(cred, PORTAL_OVERVIEW_PATH).await?;
        let campaigns = unwrap_data(&overview)
            .get("items")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut out = Vec::new();
        for campaign in campaigns {
            let Some(campaign_id) = campaign.get("campaignId").and_then(Value::as_i64) else {
                continue;
            };
            let title = campaign
                .get("campaignTitle")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if campaign
                .get("claimCount")
                .and_then(Value::as_i64)
                .unwrap_or(0)
                <= 0
            {
                continue;
            }
            let mut page = 1u32;
            loop {
                let path = format!(
                    "{PORTAL_CAMPAIGN_PATH}/{campaign_id}?pageNum={page}&pageSize={USAGE_MAX_PAGE}"
                );
                let body = self.portal_get(cred, &path).await?;
                let data = unwrap_data(&body);
                let benefits = data
                    .get("benefits")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let total = data.get("total").and_then(Value::as_i64).unwrap_or(0);
                for benefit in &benefits {
                    if let Some(item) = parse_portal_grant(benefit, &title, from, to) {
                        out.push(item);
                    }
                }
                if benefits.is_empty() || (page as i64) * (USAGE_MAX_PAGE as i64) >= total {
                    break;
                }
                page += 1;
            }
        }
        out.sort_by_key(|item| std::cmp::Reverse(item.at.unwrap_or(0)));
        Ok(out)
    }

    async fn delivery(&self, cred: &Credential) -> Result<Value> {
        let body = self.get_json(DELIVERY_PATH, cred).await?;
        if let Some(code) = http::code_of(&body) {
            if code != 0 && code != 200 {
                return Err(Error::Upstream(format!(
                    "华为云码道福利接口返回错误（{code}）：{}",
                    http::msg_of(&body)
                )));
            }
        }
        Ok(body)
    }

    /// 在福利列表里找「每日签到」活动。
    fn daily_campaign(delivery: &Value) -> Option<&Value> {
        let items = unwrap_data(delivery).get("items")?.as_array()?;
        items.iter().find(|item| {
            item.get("type").and_then(Value::as_str) == Some(DAILY_TYPE)
                || item
                    .get("title")
                    .and_then(Value::as_str)
                    .is_some_and(|t| t.contains("签到"))
        })
    }

    fn campaign_status(campaign: &Value) -> String {
        campaign
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_uppercase()
    }

    fn campaign_claimable(campaign: &Value) -> bool {
        campaign
            .get("claimable")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    fn claimed_today(campaign: &Value) -> bool {
        matches!(
            Self::campaign_status(campaign).as_str(),
            "CLAIMED" | "CONFIRMED" | "CONSUMED"
        )
    }

    /// 活动是否还在有效期内（`extra.startTime` / `extra.endTime`）。
    fn campaign_active(campaign: &Value, now: i64) -> bool {
        let extra = campaign.get("extra");
        let get = |key: &str| -> Option<i64> {
            extra
                .and_then(|e| e.get(key))
                .and_then(Value::as_str)
                .and_then(parse_rfc3339)
        };
        get("startTime").map_or(true, |s| s <= now) && get("endTime").map_or(true, |e| now < e)
    }

    fn campaign_credit(campaign: &Value) -> Option<i64> {
        campaign
            .get("benefitAmount")
            .and_then(|v| v.as_f64())
            .map(|f| f as i64)
    }

    /// 续期：优先重读本机客户端当前登录态；读不到再走 `grant_type=refresh_token` + DPoP。
    ///
    /// 临时凭据由客户端自己轮换，重读文件既是最快的恢复方式，也避免和客户端
    /// 抢同一个刷新令牌导致客户端掉线。
    async fn refresh_session(&self, cred: &mut Credential) -> Result<()> {
        let reloaded = crate::local_import::reload_codearts(cred.platform_uid.as_deref());
        if let Some(fresh) = reload_verdict(reloaded, chrono::Local::now().timestamp()) {
            *cred = fresh;
            return Ok(());
        }

        let refresh_token = cred
            .refresh_token
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| Error::Auth("华为云码道没有续期令牌，请重新导入".into()))?
            .to_string();
        let context = cred
            .login_context
            .as_deref()
            .ok_or_else(|| Error::Auth("华为云码道缺少续期上下文，请重新导入".into()))?;
        let verifier = login_parts(context).0;
        let updated = self
            .token_request(
                &[
                    ("client_id", CLIENT_ID),
                    ("code_verifier", &verifier),
                    ("grant_type", "refresh_token"),
                    ("refresh_token", &refresh_token),
                ],
                context,
            )
            .await?;
        cred.access_key = updated.access_key;
        cred.secret_key = updated.secret_key;
        cred.security_token = updated.security_token;
        cred.refresh_token = updated.refresh_token.or(cred.refresh_token.take());
        cred.expires_at = updated.expires_at;
        Ok(())
    }

    /// 换令牌 / 续期共用同一端点。
    async fn token_request(&self, form: &[(&str, &str)], context: &str) -> Result<Credential> {
        let url = format!("{STS_BASE}{TOKEN_PATH}");
        let form: Vec<(&str, &str)> = form.to_vec();
        let (_, private_jwk, public_jwk) = login_parts_full(context)?;
        let dpop = dpop_jwt(&private_jwk, &public_jwk, "POST", &url)?;
        let body = form
            .iter()
            .map(|(k, v)| format!("{}={}", oauth::url_encode(k), oauth::url_encode(v)))
            .collect::<Vec<_>>()
            .join("&");
        let resp = self
            .client
            .post(&url)
            .header("DPoP", dpop)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(body)
            .send()
            .await
            .map_err(map_reqwest)?;
        let status = resp.status().as_u16();
        let value: Value = resp.json().await.unwrap_or_else(|_| json!({}));
        if status >= 400 {
            return Err(Error::Auth(format!(
                "华为云码道登录已失效（HTTP {status}）：{}",
                http::msg_of(&value)
            )));
        }
        let creds = value.get("credentials").unwrap_or(&value);
        let access_key = http::pick_str(creds, &["access_key_id", "accessKeyId"])
            .ok_or_else(|| Error::Upstream("华为云码道换令牌响应缺少 Access Key".into()))?;
        let secret_key = http::pick_str(creds, &["secret_access_key", "secretAccessKey"])
            .ok_or_else(|| Error::Upstream("华为云码道换令牌响应缺少 Secret Key".into()))?;
        let security_token = http::pick_str(creds, &["security_token", "securityToken"])
            .ok_or_else(|| Error::Upstream("华为云码道换令牌响应缺少 Security Token".into()))?;
        let expires_at = http::pick_str(creds, &["expiration"])
            .and_then(|s| parse_rfc3339(&s))
            .map(|sec| sec);
        Ok(Credential {
            access_key: Some(access_key),
            secret_key: Some(secret_key),
            security_token: Some(security_token),
            refresh_token: http::pick_str(&value, &["refresh_token", "refreshToken"]),
            expires_at,
            login_context: Some(context.to_string()),
            ..Default::default()
        })
    }
}

impl Default for HuaweiCodeArtsProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Provider for HuaweiCodeArtsProvider {
    fn vendor(&self) -> Vendor {
        Vendor::HuaweiCodeArts
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            checkin: true,
            travel: false,
            balance: true,
            token_refresh: true,
            // 使用/获取明细走网页门户 BFF，需要先在软件内登录网页。
            usage: true,
            verified: true,
        }
    }

    async fn refresh(&self, cred: &mut Credential) -> Result<()> {
        self.refresh_session(cred).await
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
        Ok(self.caller_identity(cred).await?.0)
    }

    async fn nickname(&self, cred: &Credential) -> Result<Option<String>> {
        Ok(cred.nickname.clone())
    }

    fn usage_ready(&self, cred: &Credential) -> bool {
        cred.cookie
            .as_deref()
            .map(str::trim)
            .is_some_and(|s| !s.is_empty())
    }

    fn usage_grants_ready(&self, cred: &Credential) -> bool {
        self.usage_ready(cred)
    }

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
        self.portal_usage_page(cred, from, to, page, page_size)
            .await
    }

    async fn usage_grants(
        &self,
        _account: &Account,
        cred: &Credential,
        from: chrono::NaiveDate,
        to: chrono::NaiveDate,
    ) -> Result<Vec<UsageItem>> {
        self.portal_grants(cred, from, to).await
    }

    async fn snapshot(&self, account: &Account, cred: &Credential) -> Result<VendorSnapshot> {
        let now = chrono::Local::now().timestamp();
        let delivery = self.delivery(cred).await;
        let balance = self.fetch_balance(cred).await;
        build_snapshot(account, now, delivery, balance)
    }

    async fn checkin(&self, account: &Account, cred: &Credential) -> Result<CheckinOutcome> {
        let now = chrono::Local::now().timestamp();
        let delivery = self.delivery(cred).await?;
        let Some(campaign) = Self::daily_campaign(&delivery).cloned() else {
            return Ok(outcome(
                account,
                CheckinStatus::NotEligible,
                None,
                "该账号没有每日签到活动",
                now,
            ));
        };
        if Self::claimed_today(&campaign) {
            return Ok(outcome(
                account,
                CheckinStatus::AlreadyDone,
                Self::campaign_credit(&campaign),
                "今日已签到，无需重复操作",
                now,
            ));
        }
        if !Self::campaign_active(&campaign, now) {
            return Ok(outcome(
                account,
                CheckinStatus::NotEligible,
                None,
                "每日签到活动不在有效期内",
                now,
            ));
        }
        if !Self::campaign_claimable(&campaign) {
            return Ok(outcome(
                account,
                CheckinStatus::Failed,
                None,
                format!(
                    "活动状态异常（{}），暂不可领取",
                    Self::campaign_status(&campaign)
                ),
                now,
            ));
        }

        let Some(campaign_id) = campaign.get("campaignId").and_then(Value::as_i64) else {
            return Err(Error::Upstream("华为云码道签到活动缺少 campaignId".into()));
        };
        let credit = Self::campaign_credit(&campaign);
        let idempotent = format!("ph-{campaign_id}-{}", oauth::random_hex(16)?);
        let claim = self
            .post_json(
                CLAIM_PATH,
                json!({
                    "campaignId": campaign_id,
                    "idempotentKey": idempotent,
                    "channel": "DESKTOP",
                }),
                cred,
            )
            .await?;

        let data = unwrap_data(&claim);
        if let Some(user_benefit_id) = http::pick_str(data, &["userBenefitId", "user_benefit_id"]) {
            let _ = self
                .post_json(
                    CONFIRM_PATH,
                    json!({ "userBenefitId": user_benefit_id }),
                    cred,
                )
                .await;
        }

        // 以服务端最终状态为准：领取请求成功不代表马上可查。
        let claimed = self
            .delivery(cred)
            .await
            .ok()
            .and_then(|d| Self::daily_campaign(&d).map(|c| Self::claimed_today(c)))
            .unwrap_or(false);
        let at = chrono::Local::now().timestamp();
        if claimed {
            let amount = credit.map(|c| format!("+{c} 积分")).unwrap_or_default();
            return Ok(outcome(
                account,
                CheckinStatus::Claimed,
                credit,
                format!("签到成功{amount}"),
                at,
            ));
        }
        Ok(outcome(
            account,
            CheckinStatus::Failed,
            None,
            "领取请求已发送，但服务端仍显示未领取，请稍后重试",
            at,
        ))
    }
}

// ---------------------------------------------------------------- 签名

/// 华为云 `SDK-HMAC-SHA256` 签名，返回要随请求发送的全部头。
///
/// 逐行对齐官方客户端实现：规范化 URI/查询串 → 规范化头 → 规范请求 →
/// HMAC-SHA256(secret, "SDK-HMAC-SHA256\n时间\n规范请求摘要")。
pub fn sign(
    method: &str,
    url: &str,
    body: &str,
    cred: &Credential,
) -> Result<Vec<(String, String)>> {
    let access_key = cred
        .access_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| Error::Auth("华为云码道缺少 Access Key，请重新导入".into()))?;
    let secret_key = cred
        .secret_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| Error::Auth("华为云码道缺少 Secret Key，请重新导入".into()))?;
    let security_token = cred
        .security_token
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| Error::Auth("华为云码道缺少安全令牌，请重新导入".into()))?;

    let parsed =
        reqwest::Url::parse(url).map_err(|e| Error::Format(format!("接口地址无法解析：{e}")))?;
    let canonical_uri = canonical_uri(parsed.path());
    let canonical_query = canonical_query(parsed.query().unwrap_or(""));
    let host = parsed
        .host_str()
        .map(|h| match parsed.port() {
            Some(p) => format!("{h}:{p}"),
            None => h.to_string(),
        })
        .unwrap_or_default();
    let time = chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string();

    let mut headers = vec![
        ("content-type".to_string(), "application/json".to_string()),
        ("x-language".to_string(), "zh-cn".to_string()),
        ("agent-type".to_string(), "PromptCenter".to_string()),
        ("x-security-token".to_string(), security_token.to_string()),
        ("host".to_string(), host),
        ("x-sdk-date".to_string(), time.clone()),
    ];
    headers.sort_by(|a, b| a.0.cmp(&b.0));

    let canonical_headers = headers
        .iter()
        .map(|(k, v)| format!("{k}:{}", v.trim()))
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    let signed_headers = headers
        .iter()
        .map(|(k, _)| k.as_str())
        .collect::<Vec<_>>()
        .join(";");

    let body_hash = hex(&sha256(body.as_bytes()));
    let canonical_request = format!(
        "{}\n{}\n{}\n{}\n{}\n{}",
        method.to_ascii_uppercase(),
        canonical_uri,
        canonical_query,
        canonical_headers,
        signed_headers,
        body_hash
    );
    let string_to_sign = format!(
        "SDK-HMAC-SHA256\n{time}\n{}",
        hex(&sha256(canonical_request.as_bytes()))
    );
    let signature = hex(&hmac_sha256(
        secret_key.as_bytes(),
        string_to_sign.as_bytes(),
    ));
    let authorization = format!(
        "SDK-HMAC-SHA256 Access={access_key}, SignedHeaders={signed_headers}, Signature={signature}"
    );

    let mut out: Vec<(String, String)> = headers
        .into_iter()
        .filter(|(k, _)| k != "host")
        .map(|(k, v)| {
            let name = match k.as_str() {
                "content-type" => "Content-Type",
                "x-language" => "X-Language",
                "agent-type" => "Agent-Type",
                "x-security-token" => "X-Security-Token",
                "x-sdk-date" => "X-Sdk-Date",
                other => other,
            };
            (name.to_string(), v)
        })
        .collect();
    out.push(("Authorization".into(), authorization));
    Ok(out)
}

fn canonical_uri(path: &str) -> String {
    let encoded = path
        .split('/')
        .map(oauth::url_encode)
        .collect::<Vec<_>>()
        .join("/");
    if encoded.ends_with('/') {
        encoded
    } else {
        format!("{encoded}/")
    }
}

fn canonical_query(raw: &str) -> String {
    let mut items: Vec<String> = raw
        .split('&')
        .filter(|s| !s.is_empty())
        .map(|pair| {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            format!(
                "{}={}",
                oauth::url_encode(&decode_plus(k)),
                oauth::url_encode(&decode_plus(v))
            )
        })
        .collect();
    items.sort();
    items.join("&")
}

fn decode_plus(s: &str) -> String {
    s.replace('+', " ")
}

fn sha256(data: &[u8]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    Sha256::digest(data).into()
}

/// HMAC-SHA256（不额外引入依赖，块长 64 字节）。
fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut k = [0u8; BLOCK];
    if key.len() > BLOCK {
        k[..32].copy_from_slice(&sha256(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; BLOCK];
    let mut opad = [0x5cu8; BLOCK];
    for i in 0..BLOCK {
        ipad[i] ^= k[i];
        opad[i] ^= k[i];
    }
    use sha2::{Digest, Sha256};
    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(data);
    let inner = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner);
    outer.finalize().into()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

// ---------------------------------------------------------------- DPoP

/// 生成 DPoP 用的 ES256 密钥对，返回（私钥 JWK, 公钥 JWK）。
fn generate_dpop_key() -> Result<(String, String)> {
    use p256::elliptic_curve::sec1::ToEncodedPoint;
    let secret = p256::SecretKey::random(&mut rand::rngs::OsRng);
    let point = secret.public_key().to_encoded_point(false);
    let x = oauth::b64url(
        point
            .x()
            .ok_or_else(|| Error::Format("DPoP 公钥缺少 x".into()))?
            .as_slice(),
    );
    let y = oauth::b64url(
        point
            .y()
            .ok_or_else(|| Error::Format("DPoP 公钥缺少 y".into()))?
            .as_slice(),
    );
    let d = oauth::b64url(secret.to_bytes().as_slice());
    let public = json!({ "kty": "EC", "crv": "P-256", "x": x, "y": y }).to_string();
    let private = json!({ "kty": "EC", "crv": "P-256", "x": x, "y": y, "d": d }).to_string();
    Ok((private, public))
}

/// 从 loginContext 里取（code_verifier, 私钥 JWK, 公钥 JWK）。
fn login_parts(context: &str) -> (String, String, String) {
    login_parts_full(context).unwrap_or_default()
}

fn login_parts_full(context: &str) -> Result<(String, String, String)> {
    let v: Value = serde_json::from_str(context)
        .map_err(|_| Error::Auth("华为云码道登录上下文无法解析，请重新导入".into()))?;
    let verifier = v
        .pointer("/pkcePair/codeVerifier")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let private = v
        .pointer("/dpopKeyPair/privateKey")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let public = v
        .pointer("/dpopKeyPair/publicKey")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if verifier.is_empty() || private.is_empty() || public.is_empty() {
        return Err(Error::Auth(
            "华为云码道登录上下文缺少续期信息，请重新导入".into(),
        ));
    }
    Ok((verifier, private, public))
}

/// 生成 DPoP 头：ES256 JWT（`typ=dpop+jwt`，头部内嵌公钥 JWK）。
fn dpop_jwt(private_jwk: &str, public_jwk: &str, method: &str, url: &str) -> Result<String> {
    use p256::ecdsa::signature::Signer;
    use p256::ecdsa::SigningKey;

    let private: Value = serde_json::from_str(private_jwk)
        .map_err(|_| Error::Auth("华为云码道 DPoP 私钥损坏，请重新导入".into()))?;
    let public: Value = serde_json::from_str(public_jwk)
        .map_err(|_| Error::Auth("华为云码道 DPoP 公钥损坏，请重新导入".into()))?;
    let d = private
        .get("d")
        .and_then(Value::as_str)
        .ok_or_else(|| Error::Auth("华为云码道 DPoP 私钥缺少 d".into()))?;
    let raw = base64_decode_url(d)?;
    let key = SigningKey::from_slice(&raw)
        .map_err(|_| Error::Auth("华为云码道 DPoP 私钥无法使用，请重新导入".into()))?;

    let header = json!({ "alg": "ES256", "typ": "dpop+jwt", "jwk": public }).to_string();
    let now = chrono::Utc::now().timestamp();
    let payload = json!({
        "htm": method,
        "htu": url,
        "iat": now,
        "jti": oauth::random_hex(16)?,
    })
    .to_string();
    let signing_input = format!(
        "{}.{}",
        oauth::b64url(header.as_bytes()),
        oauth::b64url(payload.as_bytes())
    );
    let signature: p256::ecdsa::Signature = key.sign(signing_input.as_bytes());
    Ok(format!(
        "{signing_input}.{}",
        oauth::b64url(signature.to_bytes().as_slice())
    ))
}

fn base64_decode_url(s: &str) -> Result<Vec<u8>> {
    use base64::Engine as _;
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(s.trim_end_matches('='))
        .map_err(|_| Error::Auth("华为云码道登录上下文不是有效 Base64".into()))
}

// ---------------------------------------------------------------- 网页登录 / 明细探测

const PORTAL_USAGE_URL: &str =
    "https://codearts.huaweicloud.com/portal/settings/personal-usage?locale=zh-cn";
const BROWSER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
(KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";

/// 网页登录账号的身份（门户口径）。
pub struct WebUser {
    pub name: Option<String>,
    pub uid: Option<String>,
}

/// 读取门户 `/rest/me`，返回网页账号昵称与唯一 id。
///
/// 门户的 `userId` 与本机导入时保存的 `platform_uid` 是同一套 id，
/// 可用于判断网页登录的是不是当前导入的账号。
pub async fn web_user_info(cookie: &str) -> Result<Option<WebUser>> {
    let cookie = cookie.trim();
    if cookie.is_empty() {
        return Ok(None);
    }
    let client = http::build_client(Some(BROWSER_UA))?;
    let resp = client
        .get(format!("{PORTAL_BASE}/rest/me"))
        .header("Cookie", cookie)
        .header("User-Agent", BROWSER_UA)
        .header("x-requested-with", "XMLHttpRequest")
        .header("language", "zh-cn")
        .header("x-language", "zh-cn")
        .send()
        .await
        .map_err(map_reqwest)?;
    if !resp.status().is_success() {
        return Ok(None);
    }
    let value: Value = resp
        .json()
        .await
        .map_err(|e| Error::Upstream(format!("解析华为云码道网页身份失败：{e}")))?;
    Ok(parse_web_user(&value))
}

fn parse_web_user(value: &Value) -> Option<WebUser> {
    let uid = http::pick_str(value, &["userId", "id"])?;
    let name = http::pick_str(value, &["name", "userName"]);
    Some(WebUser {
        name,
        uid: Some(uid),
    })
}

/// 网页会话是否有效：门户页面未登录会返回 804 字节的跳转脚本，登录后才是 SPA。
pub async fn web_session_ok(cookie: &str) -> bool {
    let Ok(client) = http::build_client(Some(BROWSER_UA)) else {
        return false;
    };
    match client
        .get(PORTAL_USAGE_URL)
        .header("Cookie", cookie)
        .header("User-Agent", BROWSER_UA)
        .send()
        .await
    {
        Ok(resp) if resp.status().is_success() => {
            let html = resp.text().await.unwrap_or_default();
            html.len() > 2000 && !html.contains("authui/login")
        }
        _ => false,
    }
}

// ---------------------------------------------------------------- 小工具

fn map_reqwest(e: reqwest::Error) -> Error {
    if e.is_timeout() {
        Error::Network("请求华为云超时，请检查网络后重试".into())
    } else {
        Error::Network(format!("请求华为云失败：{e}"))
    }
}

/// 本机登录态读取结果 → 是否直接接管当前凭据。
///
/// **读出「客户端登录的是另一个账号」不是致命错误**：浏览器授权导入的账号自己有
/// `refresh_token` + `login_context`，必须继续走 OAuth 续期。旧实现在这里直接返回
/// 错误，导致多账号时「不是客户端当前登录的那个账号」每次续期都失败，IAM 凭据过期
/// 后余额和签到长期拿不到，界面上还只显示「未采样」（2026-12-02 实测）。
fn reload_verdict(
    found: Result<crate::local_import::LocalCredential>,
    now: i64,
) -> Option<Credential> {
    let found = found.ok()?;
    let expired = found.credential.expires_at.map_or(false, |e| e <= now);
    if expired {
        None
    } else {
        Some(found.credential)
    }
}

/// 从两次查询的结果拼一份快照。
///
/// 规则（都是踩过的坑）：
/// - **签到状态查不到就算采样失败**：旧实现把它降级成 `note`，快照仍返回 `Ok`，
///   于是 `last_error` 是空的，界面显示「未采样」，用户以为只是还没刷新
///   （2026-12-02 实测：账号实际已签到，界面既无积分也无状态）。
/// - **余额查不到只是缺值**：留 `None` + 说明，不影响「今天签没签」这个事实。
fn build_snapshot(
    account: &Account,
    now: i64,
    delivery: Result<Value>,
    balance: Result<Option<f64>>,
) -> Result<VendorSnapshot> {
    let mut snap = VendorSnapshot::empty(account, now);
    let mut notes = Vec::new();

    match delivery {
        Ok(delivery) => {
            if let Some(campaign) = HuaweiCodeArtsProvider::daily_campaign(&delivery) {
                let active = HuaweiCodeArtsProvider::campaign_active(campaign, now);
                let claimed = HuaweiCodeArtsProvider::claimed_today(campaign);
                snap.checkin_available = Some(active);
                snap.checked_in_today = Some(claimed);
                snap.daily_credit = HuaweiCodeArtsProvider::campaign_credit(campaign);
                if !active {
                    notes.push("每日签到活动已结束".to_string());
                } else if !claimed && !HuaweiCodeArtsProvider::campaign_claimable(campaign) {
                    notes.push("当前不可领取（活动未开始或账号无资格）".to_string());
                }
            } else {
                snap.checkin_available = Some(false);
                snap.checked_in_today = Some(false);
                notes.push("该账号没有每日签到活动".to_string());
            }
        }
        Err(e) => return Err(e),
    }

    match balance {
        Ok(Some(b)) => snap.balance = Some(b),
        Ok(None) => notes.push("余额接口没有返回可识别的积分字段".into()),
        Err(Error::Auth(m)) => return Err(Error::Auth(m)),
        Err(e) => notes.push(format!("余额查询失败：{}", e.user_message())),
    }

    if !notes.is_empty() {
        snap.note = Some(notes.join("；"));
    }
    Ok(snap)
}

async fn parse_response(resp: reqwest::Response, who: &str) -> Result<Value> {
    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap_or_default();
    let parsed: Option<Value> = serde_json::from_str(&text).ok();
    // 网关在凭据失效时返回的是 XML 或空体（不是业务 JSON）。这种情况按 Auth 处理，
    // 才能触发「续期后重试一次」；归到 Upstream 会让过期账号一直显示 HTTP 400，
    // 状态栏却只说「平台接口返回异常」，用户看不出该重新导入。
    if matches!(status, 400 | 401 | 403) && parsed.is_none() {
        return Err(Error::Auth(format!(
            "{who} 凭据已失效（HTTP {status}），请重新导入"
        )));
    }
    let value = parsed.unwrap_or_else(|| json!({}));
    if status == 401 || status == 403 {
        return Err(Error::Auth(format!(
            "{who} 凭据已失效（HTTP {status}），请重新导入"
        )));
    }
    if status >= 400 {
        return Err(Error::Upstream(format!(
            "{who} 接口返回 HTTP {status}：{}",
            http::msg_of(&value)
        )));
    }
    Ok(value)
}

/// 门户 BFF 的响应必须是业务 JSON；登录态失效时门户返回的是 HTML 登录页（HTTP 200）。
///
/// 旧实现用 `resp.json().unwrap_or({})`，于是登录页被解析成空对象、明细被当成
/// 「这个时间范围内没有记录」缓存下来，界面上既没有记录也没有登录入口
/// （2026-12-02 实测：两个账号同时静默变空）。这里把「不是 JSON」一律判成
/// 登录态失效，让界面亮出「重新登录」。
fn parse_portal_body(status: u16, text: &str) -> Result<Value> {
    if status == 401 || status == 403 {
        return Err(portal_login_expired());
    }
    let parsed: Option<Value> = serde_json::from_str(text.trim()).ok();
    let Some(value) = parsed else {
        // 会话被网关丢掉时门户有两种表现：吐 HTML 登录页，或者直接回 200 + 空体。
        // 后者 2026-12-04 实测过一次（两个账号里一个正常、一个空响应），
        // 归到 Upstream 只会让界面停留在「无法识别的内容」，用户不知道该重登。
        let looks_like_page = text.trim_start().starts_with('<')
            || text.contains("authui/login")
            || text.contains("<html");
        if status < 400 && (looks_like_page || text.trim().is_empty()) {
            return Err(portal_login_expired());
        }
        return Err(Error::Upstream(format!(
            "华为云码道网页接口返回了无法识别的内容（HTTP {status}）：{}",
            body_snippet(text)
        )));
    };
    if status >= 400 {
        return Err(Error::Upstream(format!(
            "华为云码道网页接口返回 HTTP {status}：{}",
            http::msg_of(&value)
        )));
    }
    Ok(value)
}

fn portal_login_expired() -> Error {
    Error::Auth("华为云码道网页登录态已失效，请重新点「网页登录」读取官方明细".into())
}

/// 把无法识别的响应体截一小段进错误信息。
///
/// 没有它，用户和日志只能看到「HTTP 200 + 无法识别」，既分不清是登录页跳转、
/// 网关拦截还是平台改版，也没法判断该不该让用户重登。只取前 80 字并压缩空白，
/// 足够看出是哪一类页面，又不会把整页 HTML 灌进日志。
fn body_snippet(text: &str) -> String {
    let flat: String = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut out: String = flat.chars().take(80).collect();
    if flat.chars().count() > 80 {
        out.push('…');
    }
    if out.is_empty() {
        "(空响应)".into()
    } else {
        out
    }
}

/// 使用明细的响应必须带分页结构；空对象不能当成「这个范围没有记录」。
///
/// 少了这层校验，任何一次结构异常（未登录、网关改版）都会被缓存成
/// 「官方 0 条」，用户看到的是「没有记录」而不是「登录态失效」。
fn portal_usage_root(body: &Value) -> Result<&Value> {
    let data = unwrap_data(body);
    let has_content = data.get("content").is_some_and(Value::is_array);
    let has_total = data.get("totalElements").is_some_and(Value::is_u64);
    if !has_content && !has_total {
        return Err(Error::Upstream(
            "华为云码道使用明细返回的结构不认识（可能是登录态失效或平台改版）".into(),
        ));
    }
    Ok(data)
}

/// 响应里的业务数据：有 `data` 包装就取 `data`，否则用顶层。
fn unwrap_data(body: &Value) -> &Value {
    body.get("data").filter(|d| d.is_object()).unwrap_or(body)
}

fn parse_rfc3339(s: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(s.trim())
        .ok()
        .map(|d| d.timestamp())
}

/// 解析门户返回的两种时间：带时区的 RFC3339，以及不带时区的本地时间。
fn parse_portal_time(s: &str) -> Option<i64> {
    let s = s.trim();
    if let Some(ts) = parse_rfc3339(s) {
        return Some(ts);
    }
    for fmt in [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M:%S",
    ] {
        if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(s, fmt) {
            return chrono::Local
                .from_local_datetime(&naive)
                .single()
                .map(|d| d.timestamp());
        }
    }
    None
}

fn format_portal_time(ts: i64) -> String {
    chrono::Local
        .timestamp_opt(ts, 0)
        .single()
        .map(|d| d.format("%Y-%m-%d %H:%M:%S").to_string())
        .unwrap_or_default()
}

/// 一行「使用明细」：门户字段是 `lastTime` / `creditCost` / `modelName` /
/// `clientType` / `querys` / `id`。
fn parse_portal_usage_row(row: &Value, page: u32, index: usize) -> UsageItem {
    let raw_time = http::pick_str(row, &["lastTime", "last_time"]).unwrap_or_default();
    let at = parse_portal_time(&raw_time);
    let time_text = at
        .map(format_portal_time)
        .filter(|s| !s.is_empty())
        .or_else(|| Some(raw_time.clone()).filter(|s| !s.is_empty()));
    let credit = http::pick_f64(row, &["creditCost", "credit_cost"]).unwrap_or(0.0);
    let model =
        http::pick_str(row, &["modelName", "model_name"]).unwrap_or_else(|| "模型调用".to_string());
    let detail = row
        .get("querys")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .collect::<Vec<_>>()
                .join(" / ")
        })
        .filter(|s| !s.is_empty());
    let id = http::pick_str(row, &["id"]).unwrap_or_else(|| format!("codearts-{page}-{index}"));
    UsageItem {
        id,
        at,
        time_text,
        delta: -credit.abs(),
        kind: "usage".into(),
        title: model,
        detail,
        source: "official".into(),
    }
}

/// 一条「获取明细」发放记录。
fn parse_portal_grant(
    benefit: &Value,
    campaign: &str,
    from: chrono::NaiveDate,
    to: chrono::NaiveDate,
) -> Option<UsageItem> {
    let amount = http::pick_f64(benefit, &["claimedAmount", "claimed_amount"])?;
    if amount <= 0.0 {
        return None;
    }
    let raw_time = http::pick_str(benefit, &["claimedAt", "claimed_at"]).unwrap_or_default();
    let at = parse_portal_time(&raw_time);
    if let Some(ts) = at {
        let day = chrono::Local
            .timestamp_opt(ts, 0)
            .single()
            .map(|d| d.date_naive());
        if day.is_some_and(|d| d < from || d > to) {
            return None;
        }
    }
    let benefit_text = http::pick_str(benefit, &["benefitText", "benefit_text"])
        .unwrap_or_else(|| campaign.into());
    let benefit_id = benefit
        .get("benefitId")
        .or_else(|| benefit.get("benefit_id"))
        .and_then(|v| v.as_i64())
        .map(|v| v.to_string())
        .unwrap_or_default();
    Some(UsageItem {
        id: format!("benefit-{campaign}-{benefit_id}"),
        at,
        time_text: at
            .map(format_portal_time)
            .filter(|s| !s.is_empty())
            .or_else(|| Some(raw_time).filter(|s| !s.is_empty())),
        delta: amount.abs(),
        detail: Some(campaign.to_string()).filter(|s| !s.is_empty() && s.as_str() != benefit_text),
        kind: "grant".into(),
        title: benefit_text,
        source: "official".into(),
    })
}

fn outcome(
    account: &Account,
    status: CheckinStatus,
    credit: Option<i64>,
    message: impl Into<String>,
    at: i64,
) -> CheckinOutcome {
    CheckinOutcome {
        account_id: account.id.clone(),
        vendor: Vendor::HuaweiCodeArts,
        status,
        credit,
        streak_days: None,
        message: message.into(),
        at,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cred() -> Credential {
        Credential {
            access_key: Some("AKIDEXAMPLE".into()),
            secret_key: Some("secret".into()),
            security_token: Some("token".into()),
            ..Default::default()
        }
    }

    #[test]
    fn canonical_uri_and_query_follow_sdk_rules() {
        assert_eq!(canonical_uri("/v1/ops/delivery"), "/v1/ops/delivery/");
        assert_eq!(
            canonical_query("channel=DESKTOP&a=1"),
            "a=1&channel=DESKTOP"
        );
    }

    #[test]
    fn hmac_matches_known_vector() {
        // RFC 4231 Test Case 2
        let mac = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
        assert_eq!(
            hex(&mac),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn sign_produces_authorization_with_signed_headers() {
        let headers = sign(
            "GET",
            "https://snap-access.cn-north-4.myhuaweicloud.com/v1/ops/delivery?channel=DESKTOP",
            "",
            &cred(),
        )
        .unwrap();
        let auth = headers
            .iter()
            .find(|(k, _)| k == "Authorization")
            .map(|(_, v)| v.clone())
            .unwrap();
        assert!(auth.starts_with("SDK-HMAC-SHA256 Access=AKIDEXAMPLE, SignedHeaders="));
        assert!(auth.contains("x-security-token"));
        // host 只参与签名，不作为普通头重复发送。
        assert!(!headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("host")));
    }

    #[test]
    fn post_request_keeps_single_content_type() {
        // 签名把 `Content-Type` 写进 SignedHeaders，请求上只能出现一次；
        // 重复 append 会让网关按拼接后的值验签，直接 401。
        let provider = HuaweiCodeArtsProvider::new();
        let req = provider
            .signed("POST", "https://example.com/v1/ops/claim", "{}", &cred())
            .unwrap()
            .build()
            .unwrap();
        assert_eq!(
            req.headers().get_all("content-type").iter().count(),
            1,
            "Content-Type 只能有一个值"
        );
    }

    #[test]
    fn daily_campaign_is_found_by_type_or_title() {
        let body = json!({
            "code": 0,
            "data": { "items": [
                { "type": "USER_REGISTER", "title": "新用户注册" },
                { "type": "USER_LOGIN", "title": "每日签到领50积分", "claimable": true }
            ]}
        });
        let c = HuaweiCodeArtsProvider::daily_campaign(&body).unwrap();
        assert_eq!(c.get("type").and_then(Value::as_str), Some("USER_LOGIN"));
        assert!(HuaweiCodeArtsProvider::campaign_claimable(c));
    }

    #[test]
    fn dpop_key_pair_signs_a_verifiable_jwt() {
        use p256::ecdsa::signature::Verifier;
        use p256::ecdsa::{Signature, VerifyingKey};

        let (private, public) = generate_dpop_key().unwrap();
        let jwt = dpop_jwt(&private, &public, "POST", "https://example.com/token").unwrap();
        let parts: Vec<&str> = jwt.split('.').collect();
        assert_eq!(parts.len(), 3);

        let pub_jwk: Value = serde_json::from_str(&public).unwrap();
        let x = base64_decode_url(pub_jwk["x"].as_str().unwrap()).unwrap();
        let y = base64_decode_url(pub_jwk["y"].as_str().unwrap()).unwrap();
        let mut sec1 = vec![0x04u8];
        sec1.extend_from_slice(&x);
        sec1.extend_from_slice(&y);
        let pk = p256::PublicKey::from_sec1_bytes(&sec1).unwrap();
        let vk = VerifyingKey::from(pk);

        let signing_input = format!("{}.{}", parts[0], parts[1]);
        let sig = Signature::from_slice(&base64_decode_url(parts[2]).unwrap()).unwrap();
        assert!(vk.verify(signing_input.as_bytes(), &sig).is_ok());

        let header = String::from_utf8(base64_decode_url(parts[0]).unwrap()).unwrap();
        assert!(header.contains("\"typ\":\"dpop+jwt\""));
    }

    #[test]
    fn portal_usage_row_maps_model_credit_and_query() {
        let row = json!({
            "id": "msg_23404a38d0022oD0F54yDFHNCf",
            "lastTime": "2026-12-02T07:51:08.365",
            "creditCost": 0.35,
            "modelName": "glm-5.3-flash",
            "clientType": "desktop",
            "querys": ["今天天气怎么样"]
        });
        let item = parse_portal_usage_row(&row, 1, 0);
        assert_eq!(item.id, "msg_23404a38d0022oD0F54yDFHNCf");
        assert_eq!(item.delta, -0.35);
        assert_eq!(item.kind, "usage");
        assert_eq!(item.title, "glm-5.3-flash");
        assert_eq!(item.detail.as_deref(), Some("今天天气怎么样"));
        assert_eq!(item.source, "official");
        // 门户给的是不带时区的本地时间，原样展示，不能偏移。
        assert_eq!(item.time_text.as_deref(), Some("2026-12-02 07:51:08"));
    }

    #[test]
    fn portal_grant_keeps_claim_time_and_filters_by_range() {
        let benefit = json!({
            "benefitId": 3020817,
            "claimedAmount": 50.0,
            "claimedAt": "2026-12-01T21:05:44.511Z",
            "benefitText": "每日签到领50积分"
        });
        let from = chrono::NaiveDate::from_ymd_opt(2026, 11, 1).unwrap();
        let to = chrono::NaiveDate::from_ymd_opt(2026, 12, 31).unwrap();
        let item = parse_portal_grant(&benefit, "每日签到领50积分", from, to).unwrap();
        assert_eq!(item.id, "benefit-每日签到领50积分-3020817");
        assert_eq!(item.delta, 50.0);
        assert_eq!(item.kind, "grant");
        assert!(item.at.is_some());
        assert_eq!(item.title, "每日签到领50积分");

        // 区间外没有这条发放记录。
        let old = chrono::NaiveDate::from_ymd_opt(2020, 1, 1).unwrap();
        let old_end = chrono::NaiveDate::from_ymd_opt(2020, 1, 31).unwrap();
        assert!(parse_portal_grant(&benefit, "每日签到领50积分", old, old_end).is_none());
    }

    #[test]
    fn portal_time_accepts_rfc3339_and_local_text() {
        let z = parse_portal_time("2026-12-01T21:05:44.511Z").unwrap();
        assert_eq!(z, 1796159144);
        // 不带时区的文本按本机时区解释，回显应保持原来的墙上时间。
        let local = parse_portal_time("2026-12-02T07:51:08.365").unwrap();
        assert_eq!(format_portal_time(local), "2026-12-02 07:51:08");
    }

    #[test]
    fn parse_web_user_reads_portal_identity() {
        let value = json!({
            "id": "0123456789abcdef0123456789abcdef",
            "userId": "0123456789abcdef0123456789abcdef",
            "name": "示例用户",
            "userName": "示例用户"
        });
        let user = parse_web_user(&value).unwrap();
        assert_eq!(
            user.uid.as_deref(),
            Some("0123456789abcdef0123456789abcdef")
        );
        assert_eq!(user.name.as_deref(), Some("示例用户"));
        assert!(parse_web_user(&json!({ "roles": [] })).is_none());
    }

    // ------------------------------------------------- 续期：本机登录态只是「优先」

    fn local_cred(uid: &str, expires_at: Option<i64>) -> crate::local_import::LocalCredential {
        crate::local_import::LocalCredential {
            credential: Credential {
                access_key: Some("AK".into()),
                secret_key: Some("SK".into()),
                security_token: Some("ST".into()),
                platform_uid: Some(uid.into()),
                expires_at,
                ..Default::default()
            },
            detail: "测试".into(),
            nickname: None,
        }
    }

    #[test]
    fn reload_verdict_adopts_same_account_only_when_fresh() {
        let now = 1_800_000_000;
        let fresh = reload_verdict(Ok(local_cred("u1", Some(now + 600))), now);
        assert!(fresh.is_some(), "同一账号且未过期，直接接管");
        let expired = reload_verdict(Ok(local_cred("u1", Some(now - 1))), now);
        assert!(expired.is_none(), "已过期要走 OAuth 续期");
    }

    #[test]
    fn reload_verdict_falls_through_when_client_holds_another_account() {
        // 0.22.0 的坑：读到「另一个账号」直接返回 Err，浏览器授权导入的账号
        // 于是永远续不上期（余额/签到长期为空）。必须继续走自己的 OAuth 续期。
        let err = Error::Auth("华为云码道客户端当前登录的是另一个账号，请重新导入本账号".into());
        assert!(
            reload_verdict(Err(err), 1_800_000_000).is_none(),
            "读到别的账号不能当成致命错误"
        );
    }

    // ------------------------------------------------- 门户响应：登录页≠没有记录

    #[test]
    fn portal_body_rejects_login_page_instead_of_faking_empty() {
        let html = "<!DOCTYPE html><html><head><title>login</title></head>\
                    <body><script src=\"/authui/login.js\"></script></body></html>";
        let err = parse_portal_body(200, html).unwrap_err();
        assert!(
            matches!(err, Error::Auth(_)),
            "HTML 登录页必须判成登录态失效，而不是 0 条记录：{err:?}"
        );
    }

    #[test]
    fn empty_200_body_counts_as_login_expired() {
        // 2026-12-04 实测：会话被网关丢掉时，门户对「使用明细」直接回 200 + 空体
        // （同机另一个账号正常）。旧逻辑把它归到 Upstream，界面只显示
        // 「无法识别的内容」，用户不知道该重新登录。
        for empty in ["", "   ", "\n\n"] {
            let err = parse_portal_body(200, empty).unwrap_err();
            assert!(
                matches!(err, Error::Auth(_)),
                "200 + 空响应必须判成登录态失效：{err:?}"
            );
        }
        // 有内容但认不出来仍是 Upstream，并且带上片段，方便区分「改版」与「掉登录」
        let err = parse_portal_body(200, "upstream says no").unwrap_err();
        assert!(matches!(err, Error::Upstream(_)), "{err:?}");
        assert!(
            err.user_message().contains("upstream says no"),
            "错误信息要带响应片段：{}",
            err.user_message()
        );
    }

    #[test]
    fn body_snippet_is_short_and_flattened() {
        let long = format!("{}\n\t  {}", "a".repeat(200), "b".repeat(50));
        let s = body_snippet(&long);
        assert!(s.chars().count() <= 81, "{s}");
        assert!(!s.contains('\n'), "换行必须压平");
        assert!(s.ends_with('…'), "截断要有省略号");
        assert_eq!(body_snippet("  \n "), "(空响应)");
    }

    #[test]
    fn portal_body_keeps_business_json() {
        let ok = parse_portal_body(200, r#"{"data":{"content":[],"totalElements":0}}"#).unwrap();
        assert_eq!(ok["data"]["totalElements"], 0);
        // 401 无论是 JSON 还是空体都算登录态失效
        assert!(matches!(
            parse_portal_body(401, "{}").unwrap_err(),
            Error::Auth(_)
        ));
        // 500 仍是接口异常，不能误导用户去重新登录
        assert!(matches!(
            parse_portal_body(500, "{}").unwrap_err(),
            Error::Upstream(_)
        ));
    }

    #[test]
    fn usage_root_refuses_unknown_shape() {
        assert!(portal_usage_root(&json!({})).is_err(), "空对象不能当 0 条");
        assert!(portal_usage_root(&json!({ "data": {} })).is_err());
        let ok = json!({ "data": { "content": [], "totalElements": 0 } });
        assert!(portal_usage_root(&ok).is_ok());
    }

    // ------------------------------------------------- 快照：签到状态查不到就是失败

    fn daily_delivery() -> Value {
        json!({ "data": { "items": [{
            "type": "USER_LOGIN",
            "status": "UNCLAIMED",
            "claimable": true,
            "benefitAmount": 50,
            "extra": {
                "startTime": "2026-01-01T00:00:00+08:00",
                "endTime": "2027-01-01T00:00:00+08:00"
            }
        }] } })
    }

    #[test]
    fn snapshot_keeps_balance_when_only_balance_fails() {
        let account = Account::new(Vendor::HuaweiCodeArts, "t", "hint");
        let snap = build_snapshot(
            &account,
            1_790_000_000,
            Ok(daily_delivery()),
            Err(Error::Upstream("HTTP 500".into())),
        )
        .unwrap();
        assert_eq!(snap.checked_in_today, Some(false));
        assert_eq!(snap.balance, None, "拿不到就是 None，不能填 0");
        assert!(snap.note.unwrap_or_default().contains("余额查询失败"));
    }

    #[test]
    fn snapshot_fails_when_checkin_state_is_unknown() {
        // 关键回归：签到状态查不到时不能返回 Ok(snapshot)，否则总览只显示
        // 「未采样」，用户看不到「签到失败」与原因。
        let account = Account::new(Vendor::HuaweiCodeArts, "t", "hint");
        let err = build_snapshot(
            &account,
            1_790_000_000,
            Err(Error::Upstream("华为云码道 接口返回 HTTP 400".into())),
            Ok(Some(349.65)),
        )
        .unwrap_err();
        assert!(matches!(err, Error::Upstream(_)), "{err:?}");
    }

    #[test]
    fn snapshot_records_balance_and_claim_state_together() {
        let account = Account::new(Vendor::HuaweiCodeArts, "t", "hint");
        let now = 1_790_000_000;
        let snap = build_snapshot(&account, now, Ok(daily_delivery()), Ok(Some(349.65))).unwrap();
        assert_eq!(snap.balance, Some(349.65));
        assert_eq!(snap.checked_in_today, Some(false));
        assert_eq!(snap.checkin_available, Some(true));
        assert_eq!(snap.daily_credit, Some(50));
        assert!(snap.note.is_none());
    }
}
