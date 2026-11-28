//! WorkBuddy（腾讯 CodeBuddy）适配器。
//!
//! 三个容易踩死的点，都在这里显式处理：
//! 1. **签到域名不是写死的**：以凭据里的 `domain` 为准（登录态里带），
//!    写死 `copilot.tencent.com` 会 404。
//! 2. **派猫猫旅行是另一个域名，且路径不带 `/v2`**。
//! 3. **余额字段是复数 `total_credits`**，只认单数会永远拿到空。
//!
//! 「已签到」是幂等结果，不是错误——必须映射成 `AlreadyDone`，
//! 否则每天第二次点击都会弹一个吓人的红字。

use crate::http;
use crate::{Capabilities, Provider, TravelAction};
use async_trait::async_trait;
use ph_core::{
    Account, CheckinOutcome, CheckinStatus, Credential, Error, Result, TravelSnapshot, TravelState,
    UsageItem, UsagePage, Vendor, VendorSnapshot,
};
use rand::Rng;
use serde_json::{json, Value};

/// 长效令牌刷新网关（与签到域名无关，固定地址）。
const REFRESH_URL: &str = "https://copilot.tencent.com/v2/plugin/auth/token/refresh";
/// 插件授权网关：客户端插件登录走的就是这套，换出来的是**长效**令牌。
const AUTH_BASE: &str = "https://copilot.tencent.com";
/// 网关会校验 UA，非浏览器 UA 直接 401。
const BROWSER_UA: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) \
     Chrome/126.0.0.0 Safari/537.36";
/// 签到默认域名，仅当凭据里没有 domain 时兜底。
const DEFAULT_SIGNIN_DOMAIN: &str = "www.codebuddy.cn";
/// 派猫猫旅行域名（与签到不同，无 /v2 前缀）。
const TRAVEL_BASE: &str = "https://www.workbuddy.cn";
/// 积分汇总：**账户可用积分**的正主（注意这个路径没有 /v2）。
const SUMMARY_PATH: &str = "/billing/meter/get-user-resource-summary";
/// 官方消耗明细（与官网「积分明细」同口径，需 X-Client-Platform 头）。
const USAGE_PATH: &str = "/billing/meter/get-user-request-usage";
/// 免费积分包：活动 / 礼包 / 额外赠送等发放记录（平台没有逐笔发放接口）。
const FREE_PACKAGES_PATH: &str = "/billing/meter/get-user-resource-free-packages";
/// 每日免费额度：每天刷新，不是一笔发放，列出来会天天重复。
const DAILY_FREE_CODE: &str = "TCACA_code_001_PqouKr6QWV";
/// 免费积分包代码（从客户端 `app.asar` 还原）。
///
/// 平台把 `PackageCodes` 当过滤条件：少传一个代码，那一类发放就查不到。
/// 每日额度也在列表里，靠 `parse_package_grants` 单独剔除。
const FREE_PACKAGE_CODES: &[&str] = &[
    DAILY_FREE_CODE,
    "TCACA_code_008_cfWoLwvjU4",
    "TCACA_code_006_DbXS0lrypC",
    "TCACA_code_007_nzdH5h4Nl0",
    "TCACA_code_028_NtpWi0jzXs",
    "TCACA_code_029_6wCGEWquYy",
];

pub struct WorkBuddyProvider {
    client: reqwest::Client,
}

// ---------------------------------------------------------------- 授权登录

/// 发起授权的返回：`auth_url` 给用户点，`state` 用来轮询结果。
#[derive(Debug, Clone)]
pub struct AuthStart {
    pub state: String,
    pub auth_url: String,
}

/// 授权换回来的凭据。`refresh_token` 才是长期能用的那把钥匙。
#[derive(Debug, Clone)]
pub struct AuthCredential {
    pub access_token: String,
    pub refresh_token: Option<String>,
    /// access_token 过期时间（epoch 秒）。
    pub expires_at: Option<i64>,
    pub domain: Option<String>,
}

/// 一次轮询的结果。
#[derive(Debug, Clone)]
pub enum AuthPoll {
    /// 用户还没在浏览器里点授权。
    Pending,
    /// 拿到了凭据。
    Ready(AuthCredential),
    /// 会话已作废（超时或被用过），只能重新发起。
    Expired,
}

/// 积分展示：整数不带小数点，有小数就保留两位（如 `204.62`）。
pub fn fmt_credits(v: f64) -> String {
    if (v - v.round()).abs() < 0.005 {
        format!("{}", v.round() as i64)
    } else {
        format!("{v:.2}")
    }
}

/// 账户积分总量（汇总口径）。
#[derive(Debug, Clone, Copy)]
pub struct CreditTotals {
    pub granted: f64,
    pub used: f64,
    pub remaining: f64,
}

/// `expiresAt` 常见是毫秒，`expiresIn` 是秒；统一折算成 epoch 秒。
fn expiry_secs(payloads: &[&Value]) -> Option<i64> {
    for p in payloads {
        if let Some(n) = http::pick_i64(p, &["expiresAt", "expires_at"]) {
            if n > 0 {
                return Some(if n > 1_000_000_000_000 { n / 1000 } else { n });
            }
        }
        if let Some(secs) = http::pick_i64(p, &["expiresIn", "expires_in"]) {
            if secs > 0 {
                return Some(chrono::Local::now().timestamp() + secs);
            }
        }
    }
    None
}

/// 浏览器授权拿到的令牌与 UA 绑定：抓取时用的 UA 必须原样回放，
/// 否则网关会把请求当成「换了个客户端」而拒绝。
fn with_ua(rb: reqwest::RequestBuilder, cred: &Credential) -> reqwest::RequestBuilder {
    match cred.user_agent.as_deref() {
        Some(ua) if !ua.trim().is_empty() => rb.header(reqwest::header::USER_AGENT, ua.trim()),
        _ => rb,
    }
}

/// 解析 `get-user-request-usage` 的响应。
///
/// 平台把时间给成 `YYYY-MM-DD HH:mm:ss` 文本；解析失败时保留文本、`at` 留空，
/// 明细页仍能展示，只是不参与按日统计。
pub(crate) fn parse_usage_page(body: &Value, page: u32, page_size: u32) -> Result<UsagePage> {
    let code = http::code_of(body);
    if !matches!(code, Some(0) | Some(200)) {
        let msg = http::msg_of(body);
        return Err(Error::Upstream(format!(
            "消耗明细接口返回错误（code {}）：{}",
            code.map(|c| c.to_string()).unwrap_or_else(|| "-".into()),
            if msg.is_empty() { "平台未给出原因" } else { &msg }
        )));
    }
    let data = body.get("data").cloned().unwrap_or(Value::Null);
    let rows = data
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| Error::Upstream("消耗明细响应里没找到记录列表，平台可能已改版".into()))?;
    let total = data
        .get("total")
        .and_then(Value::as_i64)
        .unwrap_or(rows.len() as i64)
        .max(0) as usize;
    let page = page.max(1);
    let page_size = page_size.max(1);
    let items = rows
        .iter()
        .enumerate()
        .map(|(i, r)| parse_usage_row(r, page, page_size, i))
        .collect();
    Ok(UsagePage {
        items,
        total,
        has_more: (page as u64) * (page_size as u64) < total as u64,
        official: true,
        identity_mismatch: false,
        daily_aggregate: false,
        spent: 0.0,
        gained: 0.0,
        note: None,
        stale: false,
    })
}

/// 免费积分包查询体。
///
/// 有效包必须与客户端完全一致地带上 `Status` / `PackageCodes` / `SlicePeriod*`：
/// 少任何一个字段，平台都会返回空列表——这正是「明细里没有发放行」的根因。
///
/// `history` 为 `true` 时改查区间内已失效/已用完的包：状态与时间范围字段
/// 是按接口命名推断的，查询失败由调用方静默跳过。
fn package_query_body(history: bool, from: chrono::NaiveDate, to: chrono::NaiveDate) -> Value {
    let today = chrono::Local::now().date_naive();
    let mut body = json!({
        "PageNumber": 1,
        "PageSize": 200,
        "PackageCodes": FREE_PACKAGE_CODES,
        "IsDisplayTotalInfo": true,
    });
    if history {
        body["Status"] = json!([1, 2]);
        body["OrderBy"] = json!("endTime");
        body["SortBy"] = json!("desc");
        body["PackageEndTimeRangeBegin"] = json!(format!("{} 00:00:00", from.format("%Y-%m-%d")));
        body["PackageEndTimeRangeEnd"] = json!(format!("{} 23:59:59", to.format("%Y-%m-%d")));
    } else {
        body["Status"] = json!([0, 3]);
        body["SlicePeriodStartTime"] = json!(format!("{} 00:00:00", today.format("%Y-%m-%d")));
        body["SlicePeriodEndTime"] = json!(format!("{} 23:59:59", today.format("%Y-%m-%d")));
    }
    body
}

/// 两路查询的去重键：优先 `ResourceId`，缺失时用「包代码 + 起始时间」兜底。
fn package_key(row: &Value) -> Option<String> {
    if let Some(id) = row
        .get("ResourceId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(id.to_string());
    }
    let code = row.get("PackageCode").and_then(Value::as_str)?.trim();
    let start = row.get("DeductionStartTime")?;
    Some(format!("{code}-{}", parse_billing_ms(Some(start))?))
}

/// 合并「有效包 + 历史包」：同一个包只保留第一条（有效包优先）。
fn merge_grant_rows(active: Vec<Value>, history: Vec<Value>) -> Vec<Value> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for row in active.into_iter().chain(history) {
        match package_key(&row) {
            // 没有可用键的行无法判断是否重复，宁可多保留也不丢发放。
            None => out.push(row),
            Some(key) => {
                if seen.insert(key) {
                    out.push(row);
                }
            }
        }
    }
    out
}

/// 免费积分包 → 官方发放行。
///
/// 字段来自客户端同款接口：`PackageName` / `PackageCode` / `CapacitySizePrecise`
/// （没有时用 `CycleCapacitySizePrecise`）/ `DeductionStartTime` / `CycleStartTime`。
fn parse_package_grants(
    rows: &[Value],
    from: chrono::NaiveDate,
    to: chrono::NaiveDate,
) -> Vec<UsageItem> {
    rows.iter()
        .filter_map(|row| {
            let code = row
                .get("PackageCode")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim();
            if code == DAILY_FREE_CODE {
                return None;
            }
            let start_ms = row
                .get("DeductionStartTime")
                .and_then(|v| parse_billing_ms(Some(v)))
                .or_else(|| {
                    row.get("CycleStartTime")
                        .and_then(|v| parse_billing_ms(Some(v)))
                })?;
            let at = start_ms / 1000;
            let date = chrono::DateTime::from_timestamp(at, 0)
                .map(|d| d.with_timezone(&chrono::Local).date_naive())
                .unwrap_or(from);
            if date < from || date > to {
                return None;
            }
            let total = package_total(row);
            if total <= 0.0 {
                return None;
            }
            let title = row
                .get("PackageName")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| package_title(code).to_string());
            let id = row
                .get("ResourceId")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(|s| s.trim().to_string())
                .unwrap_or_else(|| format!("{start_ms}-{}", code));
            Some(UsageItem {
                id: format!("wb-grant-{id}"),
                at: Some(at),
                time_text: Some(
                    chrono::DateTime::from_timestamp(at, 0)
                        .map(|d| {
                            d.with_timezone(&chrono::Local)
                                .format("%Y-%m-%d %H:%M:%S")
                                .to_string()
                        })
                        .unwrap_or_default(),
                ),
                delta: total,
                kind: "grant".into(),
                title,
                detail: None,
                source: "official".into(),
            })
        })
        .collect()
}

fn package_total(row: &Value) -> f64 {
    let precise = f64_of(row.get("CapacitySizePrecise"));
    if precise > 0.0 {
        precise
    } else {
        f64_of(row.get("CycleCapacitySizePrecise"))
    }
}

fn f64_of(v: Option<&Value>) -> f64 {
    v.and_then(|x| {
        x.as_f64()
            .or_else(|| x.as_str().and_then(|s| s.trim().parse::<f64>().ok()))
    })
    .unwrap_or(0.0)
}

/// 毫秒/秒数字或 ISO 时间字符串 → epoch 毫秒。
fn parse_billing_ms(v: Option<&Value>) -> Option<i64> {
    let v = v?;
    if let Some(n) = v.as_i64() {
        return Some(if n > 1_000_000_000_000 { n } else { n * 1000 });
    }
    let s = v.as_str()?.trim();
    if s.is_empty() {
        return None;
    }
    if s.chars().all(|c| c.is_ascii_digit()) {
        let n: i64 = s.parse().ok()?;
        return Some(if n > 1_000_000_000_000 { n } else { n * 1000 });
    }
    use chrono::TimeZone as _;
    for fmt in ["%Y-%m-%d %H:%M:%S", "%Y-%m-%dT%H:%M:%S", "%Y-%m-%d"] {
        if let Ok(dt) = chrono::NaiveDateTime::parse_from_str(s, fmt) {
            return chrono::Local
                .from_local_datetime(&dt)
                .single()
                .map(|d| d.timestamp_millis());
        }
        if let Ok(d) = chrono::NaiveDate::parse_from_str(s, fmt) {
            return d
                .and_hms_opt(0, 0, 0)
                .and_then(|t| chrono::Local.from_local_datetime(&t).single())
                .map(|dt| dt.timestamp_millis());
        }
    }
    None
}

/// 包代码 → 中文名；优先用接口返回的 `PackageName`。
fn package_title(code: &str) -> &'static str {
    match code {
        "TCACA_code_006_DbXS0lrypC" => "礼包奖励",
        "TCACA_code_007_nzdH5h4Nl0" => "活动积分",
        "TCACA_code_009_0XmEQc2xOf" => "额外赠送",
        "TCACA_code_028_NtpWi0jzXs" => "限时奖励",
        "TCACA_code_029_6wCGEWquYy" => "限时奖励",
        c if c.starts_with("TCACA_code_030") => "限时奖励",
        _ => "WorkBuddy 发放",
    }
}

fn parse_usage_row(row: &Value, page: u32, page_size: u32, index: usize) -> UsageItem {
    let time_text = http::pick_str(row, &["requestTime", "request_time"]);
    let at = time_text
        .as_deref()
        .and_then(|s| chrono::NaiveDateTime::parse_from_str(s.trim(), "%Y-%m-%d %H:%M:%S").ok())
        .and_then(|dt| {
            use chrono::TimeZone;
            chrono::Local
                .from_local_datetime(&dt)
                .single()
                .map(|d| d.timestamp())
        });
    let id = http::pick_str(row, &["requestId", "request_id"]).unwrap_or_else(|| {
        format!(
            "wb-{}-{}-{}",
            time_text.as_deref().unwrap_or("unknown"),
            (page as usize - 1) * page_size as usize + index,
            http::pick_str(row, &["model"]).unwrap_or_default()
        )
    });
    let credit = http::pick_f64(row, &["credit", "credits"]).unwrap_or(0.0);
    let model = http::pick_str(row, &["model"]).unwrap_or_else(|| "WorkBuddy".into());
    let detail = http::pick_str(row, &["inputTrunc", "input_trunc", "input"]);
    UsageItem {
        id,
        at,
        time_text,
        // 消耗记为负数：和「获得」共用同一套符号，前后端都不用再判方向。
        delta: -credit.abs(),
        kind: "usage".into(),
        title: model,
        detail,
        source: "official".into(),
    }
}

impl WorkBuddyProvider {
    pub fn new() -> Self {
        Self {
            client: http::build_client(None).expect("默认客户端一定可构建"),
        }
    }

    /// 发起插件授权：拿到要打开的授权页地址，以及用于轮询的 state。
    ///
    /// 这是客户端插件登录用的同一套流程。相比「读网页登录态」，好处是换回来的是
    /// **长效令牌**（能自续期），而不是随请求轮换的网页会话。
    pub async fn begin_auth(&self) -> Result<AuthStart> {
        let resp = self
            .client
            .post(format!("{AUTH_BASE}/v2/plugin/auth/state?platform=workbuddy"))
            .header("accept", "application/json")
            .header("X-Domain", "copilot.tencent.com")
            .header(reqwest::header::USER_AGENT, BROWSER_UA)
            .json(&json!({}))
            .send()
            .await?;
        let status = resp.status().as_u16();
        let body: Value = resp.json().await.unwrap_or_else(|_| json!({}));
        if let Some(e) = http::map_status(status, &body) {
            return Err(e);
        }
        let data = body.get("data").cloned().unwrap_or(Value::Null);
        let state = http::pick_str(&data, &["state"])
            .or_else(|| http::pick_str(&body, &["state"]))
            .ok_or_else(|| Error::Upstream("授权接口没有返回 state，平台可能改版".into()))?;
        let auth_url = http::pick_str(&data, &["authUrl", "auth_url", "url"])
            .or_else(|| http::pick_str(&body, &["authUrl"]))
            .ok_or_else(|| Error::Upstream("授权接口没有返回授权地址，平台可能改版".into()))?;
        Ok(AuthStart { state, auth_url })
    }

    /// 轮询一次授权结果。用户还没点授权时返回 `Pending`，不是错误。
    pub async fn poll_auth(&self, state: &str) -> Result<AuthPoll> {
        let resp = self
            .client
            .get(format!("{AUTH_BASE}/v2/plugin/auth/token"))
            .query(&[("state", state)])
            .header("accept", "application/json")
            .header(reqwest::header::USER_AGENT, BROWSER_UA)
            // 轮询时还没有身份，显式告诉网关「别按已登录校验」
            .header("X-No-Authorization", "true")
            .header("X-No-User-Id", "true")
            .header("X-No-Enterprise-Id", "true")
            .header("X-No-Department-Info", "true")
            .send()
            .await?;
        let status = resp.status().as_u16();
        if status == 404 {
            return Ok(AuthPoll::Expired);
        }
        let body: Value = resp.json().await.unwrap_or_else(|_| json!({}));

        // 202 与 code=11217（"login ing..."）都表示还在等用户点授权。
        if status == 202 || http::code_of(&body) == Some(11217) {
            return Ok(AuthPoll::Pending);
        }
        if status >= 400 {
            if let Some(e) = http::map_status(status, &body) {
                return Err(e);
            }
        }

        let payloads = [&body["data"]["data"], &body["data"], &body];
        let pick = |keys: &[&str]| -> Option<String> {
            payloads.iter().find_map(|d| http::pick_str(d, keys))
        };
        let Some(access_token) = pick(&["accessToken", "access_token", "token"]) else {
            return Ok(AuthPoll::Pending);
        };
        Ok(AuthPoll::Ready(AuthCredential {
            access_token,
            refresh_token: pick(&["refreshToken", "refresh_token"]),
            expires_at: expiry_secs(&payloads),
            domain: pick(&["domain"]),
        }))
    }

    /// 账户可用积分。
    ///
    /// 必须走汇总接口：签到活动返回的 `total_credits` 是**本季活动累计得分**
    /// （实测连签 36 天 = 3600，而账户实际可用是另一个数），拿它当余额会显示成
    /// 一个越来越大的假数字。
    async fn credit_totals(&self, cred: &mut Credential) -> Result<CreditTotals> {
        self.ensure_token(cred).await?;
        let base = Self::signin_base(cred);
        let token = cred.access_token.clone().unwrap_or_default();
        let resp = with_ua(
            self.client.post(format!("{base}{SUMMARY_PATH}")).bearer_auth(token),
            cred,
        )
        .json(&json!({}))
        .send()
        .await?;
        let status = resp.status().as_u16();
        let body: Value = resp.json().await.unwrap_or_else(|_| json!({}));
        if let Some(e) = http::map_status(status, &body) {
            return Err(e);
        }
        let data = body.get("data").cloned().unwrap_or(Value::Null);
        // TotalCredits 就是「剩余可用」，与官网口径一致。
        let remaining = http::pick_f64(&data, &["TotalCredits", "total_credits"])
            .ok_or_else(|| Error::Upstream("积分汇总接口没有返回 TotalCredits".into()))?;
        let mut granted = 0f64;
        let mut used = 0f64;
        if let Some(groups) = data.get("CreditGroups").and_then(Value::as_array) {
            for g in groups {
                granted += http::pick_f64(g, &["CycleTotalCapacity"]).unwrap_or(0.0);
                used += http::pick_f64(g, &["CycleUsedCapacity"]).unwrap_or(0.0);
            }
        }
        Ok(CreditTotals {
            granted,
            used,
            remaining,
        })
    }

    fn signin_base(cred: &Credential) -> String {
        let host = cred
            .domain
            .as_deref()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_SIGNIN_DOMAIN);
        let host = host.trim_end_matches('/');
        if host.starts_with("http") {
            host.to_string()
        } else {
            format!("https://{host}")
        }
    }

    /// 保证 `cred.access_token` 可用：没有或快过期就用长效令牌换一个。
    async fn ensure_token(&self, cred: &mut Credential) -> Result<()> {
        let now = chrono::Local::now().timestamp();
        let need = match (&cred.access_token, cred.expires_at) {
            (None, _) => true,
            (Some(_), Some(exp)) => exp - 60 <= now,
            (Some(_), None) => false,
        };
        if need {
            self.refresh(cred).await?;
        }
        if cred.access_token.is_none() {
            return Err(Error::Auth(
                "该账号没有可用的接口令牌，也没有长效令牌。请重新导入。".into(),
            ));
        }
        Ok(())
    }

    async fn get_status(&self, cred: &mut Credential) -> Result<Value> {
        self.ensure_token(cred).await?;
        let base = Self::signin_base(cred);
        let url = format!("{base}/v2/billing/meter/checkin-activity-status");
        let token = cred.access_token.clone().unwrap_or_default();
        let resp = with_ua(self.client.post(&url).bearer_auth(token), cred)
            .json(&json!({}))
            .send()
            .await?;
        let status = resp.status().as_u16();
        let body: Value = resp.json().await.unwrap_or_else(|_| json!({}));
        if let Some(e) = http::map_status(status, &body) {
            return Err(e);
        }
        Ok(body)
    }
}

impl Default for WorkBuddyProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Provider for WorkBuddyProvider {
    fn vendor(&self) -> Vendor {
        Vendor::WorkBuddy
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            checkin: true,
            travel: true,
            balance: true,
            token_refresh: true,
            usage: true,
            verified: true,
        }
    }

    async fn refresh(&self, cred: &mut Credential) -> Result<()> {
        let Some(rt) = cred.refresh_token.clone().filter(|s| !s.trim().is_empty()) else {
            return Ok(());
        };
        let resp = self
            .client
            .post(REFRESH_URL)
            .header("Content-Type", "application/json")
            .header("X-Refresh-Token", rt)
            .header("X-Auth-Refresh-Source", "plugin")
            .header("X-Domain", "copilot.tencent.com")
            .json(&json!({}))
            .send()
            .await?;
        let status = resp.status().as_u16();
        let body: Value = resp.json().await.unwrap_or_else(|_| json!({}));
        if let Some(e) = http::map_status(status, &body) {
            return Err(match e {
                Error::Upstream(m) => Error::Auth(format!("长效令牌刷新失败：{m}")),
                other => other,
            });
        }
        let code = http::code_of(&body).unwrap_or(0);
        if code != 0 {
            return Err(Error::Auth(format!(
                "长效令牌已失效（code {code} {}），请重新导入该账号",
                http::msg_of(&body)
            )));
        }
        let data = body.get("data").cloned().unwrap_or(Value::Null);
        let at = http::pick_str(&data, &["accessToken", "access_token", "token"]);
        let rt_new = http::pick_str(&data, &["refreshToken", "refresh_token"]);
        if at.is_none() {
            return Err(Error::Upstream(
                "刷新成功但响应里没有 accessToken，平台可能改版".into(),
            ));
        }
        cred.access_token = at;
        if let Some(n) = rt_new {
            // 每次刷新都轮换，必须回写，否则下次就用不了。
            cred.refresh_token = Some(n);
        }
        // 接口令牌通常 30 分钟量级；拿不到过期时间就按 20 分钟保守估计。
        let ttl = http::pick_i64(&data, &["expiresIn", "expires_in"]).unwrap_or(1200);
        cred.expires_at = Some(chrono::Local::now().timestamp() + ttl);
        Ok(())
    }

    /// 昵称在登录态 JWT 里（`nickname`），本机导入与手动令牌都能取到。
    async fn nickname(&self, cred: &Credential) -> Result<Option<String>> {
        Ok(crate::identity::jwt_nickname(cred))
    }

    async fn snapshot(&self, account: &Account, cred: &Credential) -> Result<VendorSnapshot> {
        let mut cred = cred.clone();
        let body = self.get_status(&mut cred).await?;
        let data = body.get("data").cloned().unwrap_or_else(|| body.clone());

        let mut snap = VendorSnapshot::empty(account, chrono::Local::now().timestamp());
        snap.checked_in_today = http::pick_bool(&data, &["today_checked_in", "checked_in_today", "todayCheckedIn"]);
        snap.streak_days = http::pick_i64(&data, &["streak_days", "streakDays", "continuous_days"]);
        snap.daily_credit = http::pick_i64(&data, &["daily_credit", "dailyCredit", "today_credit"]);

        // 余额单独取一次：签到活动的 total_credits 是活动累计得分，不能当余额。
        match self.credit_totals(&mut cred).await {
            Ok(t) => snap.balance = Some(t.remaining),
            Err(e) => {
                snap.note = Some(format!("读取积分余额失败：{}", e.user_message()));
            }
        }
        Ok(snap)
    }

    async fn checkin(&self, account: &Account, cred: &Credential) -> Result<CheckinOutcome> {
        let mut cred = cred.clone();
        self.ensure_token(&mut cred).await?;
        let base = Self::signin_base(&cred);
        let url = format!("{base}/v2/billing/meter/daily-checkin");
        let token = cred.access_token.clone().unwrap_or_default();
        let resp = with_ua(self.client.post(&url).bearer_auth(token), &cred)
            .json(&json!({}))
            .send()
            .await?;
        let status = resp.status().as_u16();
        let body: Value = resp.json().await.unwrap_or_else(|_| json!({}));

        let now = chrono::Local::now().timestamp();
        let code = http::code_of(&body);
        let msg = http::msg_of(&body);
        let data = body.get("data").cloned().unwrap_or(Value::Null);
        let credit = http::pick_i64(&data, &["credit", "daily_credit"])
            .or_else(|| http::pick_i64(&body, &["credit", "daily_credit"]));
        let streak = http::pick_i64(&data, &["streak_days"]).or_else(|| http::pick_i64(&body, &["streak_days"]));

        // 401/403 一定是凭据问题，先判。
        if status == 401 || status == 403 {
            return Ok(CheckinOutcome {
                account_id: account.id.clone(),
                vendor: Vendor::WorkBuddy,
                status: CheckinStatus::AuthFailed,
                credit: None,
                streak_days: None,
                message: if msg.is_empty() { "令牌被拒绝".into() } else { msg },
                at: now,
            });
        }

        // 10001 = 今天已签到（幂等），不是错误。
        if code == Some(10001) || msg.contains("已签到") {
            return Ok(CheckinOutcome {
                account_id: account.id.clone(),
                vendor: Vendor::WorkBuddy,
                status: CheckinStatus::AlreadyDone,
                credit: None,
                streak_days: streak,
                message: if msg.is_empty() { "今天已签到".into() } else { msg },
                at: now,
            });
        }

        if code == Some(0) && status < 400 {
            return Ok(CheckinOutcome {
                account_id: account.id.clone(),
                vendor: Vendor::WorkBuddy,
                status: CheckinStatus::Claimed,
                credit,
                streak_days: streak,
                message: match credit {
                    Some(c) => format!("领取成功，+{c} 积分"),
                    None => "领取成功".into(),
                },
                at: now,
            });
        }

        // 其余情况：把平台原话带出去，不猜。
        Ok(CheckinOutcome {
            account_id: account.id.clone(),
            vendor: Vendor::WorkBuddy,
            status: CheckinStatus::Failed,
            credit: None,
            streak_days: streak,
            message: format!(
                "未成功（HTTP {status}, code {}）：{}",
                code.map(|c| c.to_string()).unwrap_or_else(|| "-".into()),
                if msg.is_empty() { "平台未给出原因" } else { &msg }
            ),
            at: now,
        })
    }

    /// 官方消耗明细（与官网「积分明细」同一接口）。
    async fn usage_page(
        &self,
        _account: &Account,
        cred: &Credential,
        from: chrono::NaiveDate,
        to: chrono::NaiveDate,
        page: u32,
        page_size: u32,
    ) -> Result<UsagePage> {
        let mut cred = cred.clone();
        self.ensure_token(&mut cred).await?;
        let base = Self::signin_base(&cred);
        let token = cred.access_token.clone().unwrap_or_default();
        // 计费网关会按用户身份做校验：有 uid / domain 就带上，和官网请求一致。
        let mut rb = self
            .client
            .post(format!("{base}{USAGE_PATH}"))
            .bearer_auth(token)
            .header("accept", "application/json")
            .header("X-Client-Platform", "workbuddy");
        if let Some(uid) = crate::identity::platform_uid(&cred) {
            rb = rb.header("X-User-Id", uid);
        }
        if let Some(domain) = cred.domain.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            rb = rb.header("X-Domain", domain);
        }
        let resp = with_ua(rb, &cred)
            .json(&json!({
                "startTime": format!("{} 00:00:00", from.format("%Y-%m-%d")),
                "endTime": format!("{} 23:59:59", to.format("%Y-%m-%d")),
                "pageNum": page.max(1),
                "pageSize": page_size.clamp(1, 200),
            }))
            .send()
            .await?;
        let status = resp.status().as_u16();
        let body: Value = resp.json().await.unwrap_or_else(|_| json!({}));
        if let Some(e) = http::map_status(status, &body) {
            return Err(e);
        }
        parse_usage_page(&body, page, page_size)
    }

    /// 官方发放记录：读免费积分包（活动 / 礼包 / 额外赠送）。
    ///
    /// 平台没有逐笔发放接口，这里用积分包近似：每个包按起始时间出一行，
    /// 金额取包的总额度。先查当前有效包，再补一次区间内已过期的包，
    /// 两路按 `ResourceId` 去重。每日免费额度会每天刷新，单独排除，
    /// 避免同一份额度每天重复出现。
    async fn usage_grants(
        &self,
        _account: &Account,
        cred: &Credential,
        from: chrono::NaiveDate,
        to: chrono::NaiveDate,
    ) -> Result<Vec<UsageItem>> {
        let mut cred = cred.clone();
        self.ensure_token(&mut cred).await?;
        let base = Self::signin_base(&cred);
        // 有效包：与客户端同款请求体，失败要如实报错，否则用户只会看到「少了发放行」。
        let active = self
            .query_packages(&base, &cred, &package_query_body(false, from, to))
            .await?;
        // 历史包：状态与结束时间范围只能靠推断，查询失败就静默跳过，
        // 不能连累有效包的展示。
        let history = self
            .query_packages(&base, &cred, &package_query_body(true, from, to))
            .await
            .unwrap_or_default();
        Ok(parse_package_grants(
            &merge_grant_rows(active, history),
            from,
            to,
        ))
    }

    async fn travel(
        &self,
        _account: &Account,
        cred: &Credential,
        action: TravelAction,
        location_id: Option<u32>,
    ) -> Result<TravelSnapshot> {
        let mut cred = cred.clone();
        self.ensure_token(&mut cred).await?;

        let mut snap = self.travel_status(&cred).await?;

        if action == TravelAction::Status {
            return Ok(snap);
        }

        // 已到达 -> 先领，不管动作是什么（不领会过期吗？不会，但领了才可能再派）。
        if snap.state == TravelState::Arrived {
            match self.travel_claim(&cred).await {
                Ok(gain) => {
                    snap.note = Some(match gain {
                        Some(g) => format!("已补领旅行奖励 +{g} 分"),
                        None => "已领取旅行奖励".into(),
                    });
                    snap.state = TravelState::Idle;
                }
                Err(e) => {
                    snap.note = Some(format!("领取失败：{}", e.user_message()));
                    return Ok(snap);
                }
            }
        }

        if action == TravelAction::ClaimOnly {
            return Ok(snap);
        }

        // 空闲且未达上限 -> 派出。
        if snap.state == TravelState::Idle && !snap.daily_limit_reached {
            let loc = location_id.unwrap_or_else(|| rand::thread_rng().gen_range(1..=4));
            match self.travel_depart(&cred, loc).await {
                Ok(Some(state)) => {
                    snap.state = state;
                    let extra = snap.note.clone().unwrap_or_default();
                    snap.note = Some(if extra.is_empty() {
                        format!("已派出（地点 {loc}）")
                    } else {
                        format!("{extra}；已派出（地点 {loc}）")
                    });
                }
                Ok(None) => {
                    let extra = snap.note.clone().unwrap_or_default();
                    snap.note = Some(if extra.is_empty() {
                        "已派出".into()
                    } else {
                        format!("{extra}；已派出")
                    });
                }
                Err(e) => {
                    let extra = snap.note.clone().unwrap_or_default();
                    snap.note = Some(format!("{extra}；派出失败：{}", e.user_message()));
                }
            }
        } else if snap.state == TravelState::Idle && snap.daily_limit_reached {
            snap.note = Some(format!(
                "{}；今日派遣已达上限",
                snap.note.clone().unwrap_or_default()
            ));
        }

        Ok(snap)
    }
}

impl WorkBuddyProvider {
    /// 调免费积分包接口，返回 `data.Accounts` 原始行。
    async fn query_packages(
        &self,
        base: &str,
        cred: &Credential,
        payload: &Value,
    ) -> Result<Vec<Value>> {
        let token = cred.access_token.clone().unwrap_or_default();
        let mut rb = self
            .client
            .post(format!("{base}{FREE_PACKAGES_PATH}"))
            .bearer_auth(token)
            .header("accept", "application/json")
            .header("accept-language", "zh-CN")
            .header("X-Client-Platform", "workbuddy");
        if let Some(uid) = crate::identity::platform_uid(cred) {
            rb = rb.header("X-User-Id", uid);
        }
        if let Some(domain) = cred.domain.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            rb = rb.header("X-Domain", domain);
        }
        let resp = with_ua(rb, cred).json(payload).send().await?;
        let status = resp.status().as_u16();
        let body: Value = resp.json().await.unwrap_or_else(|_| json!({}));
        if let Some(e) = http::map_status(status, &body) {
            return Err(e);
        }
        Ok(body
            .pointer("/data/Accounts")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default())
    }

    async fn travel_status(&self, cred: &Credential) -> Result<TravelSnapshot> {
        let token = cred.access_token.clone().unwrap_or_default();
        let url = format!("{TRAVEL_BASE}/activity/growth/buddy/travel/status");
        let resp = with_ua(self.client.get(&url).bearer_auth(token), cred).send().await?;
        let status = resp.status().as_u16();
        let body: Value = resp.json().await.unwrap_or_else(|_| json!({}));
        if let Some(e) = http::map_status(status, &body) {
            return Err(e);
        }
        let data = body.get("data").cloned().unwrap_or(Value::Null);
        let raw_state = http::pick_str(&data, &["state"]).unwrap_or_else(|| "unknown".into());
        let location = match data.get("location") {
            Some(Value::String(s)) => Some(s.clone()),
            Some(Value::Object(o)) => http::pick_str(&Value::Object(o.clone()), &["name", "title"]),
            _ => http::pick_str(&data, &["location_name"]),
        };
        Ok(TravelSnapshot {
            state: TravelState::parse(&raw_state),
            location,
            arrive_at: http::pick_i64(&data, &["arrive_at", "arriveAt"]),
            reward_credit: http::pick_i64(&data, &["reward_credit", "rewardCredit"]),
            daily_limit_reached: http::pick_bool(&data, &["daily_limit_reached"]).unwrap_or(false),
            note: if raw_state == "unknown" {
                Some(format!("未识别的旅行状态：{raw_state}"))
            } else {
                None
            },
        })
    }

    async fn travel_claim(&self, cred: &Credential) -> Result<Option<i64>> {
        let token = cred.access_token.clone().unwrap_or_default();
        let url = format!("{TRAVEL_BASE}/activity/growth/buddy/travel/claim");
        let resp = with_ua(self.client.post(&url).bearer_auth(token), cred)
            .json(&json!({}))
            .send()
            .await?;
        let status = resp.status().as_u16();
        let body: Value = resp.json().await.unwrap_or_else(|_| json!({}));
        if let Some(e) = http::map_status(status, &body) {
            return Err(e);
        }
        let code = http::code_of(&body).unwrap_or(0);
        if code != 0 {
            return Err(Error::Upstream(format!(
                "领取被拒（code {code}）：{}",
                http::msg_of(&body)
            )));
        }
        let data = body.get("data").cloned().unwrap_or(Value::Null);
        Ok(http::pick_i64(&data, &["credit", "reward_credit"])
            .or_else(|| http::pick_i64(&body, &["credit", "reward_credit"])))
    }

    /// 返回派出后的状态（若平台没给就返回 None）。
    async fn travel_depart(
        &self,
        cred: &Credential,
        location_id: u32,
    ) -> Result<Option<TravelState>> {
        let token = cred.access_token.clone().unwrap_or_default();
        let url = format!("{TRAVEL_BASE}/activity/growth/buddy/travel/depart");
        let resp = with_ua(self.client.post(&url).bearer_auth(token), cred)
            .json(&json!({ "location_id": location_id }))
            .send()
            .await?;
        let status = resp.status().as_u16();
        let body: Value = resp.json().await.unwrap_or_else(|_| json!({}));
        if let Some(e) = http::map_status(status, &body) {
            return Err(e);
        }
        let code = http::code_of(&body).unwrap_or(0);
        if code != 0 {
            let msg = http::msg_of(&body);
            if msg.contains("no active buddy") || msg.contains("未激活") {
                return Err(Error::NotEligible(
                    "该账号尚未在客户端激活派猫猫旅行".into(),
                ));
            }
            return Err(Error::Upstream(format!("派出被拒（code {code}）：{msg}")));
        }
        let data = body.get("data").cloned().unwrap_or(Value::Null);
        Ok(http::pick_str(&data, &["state"]).map(|s| TravelState::parse(&s)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signin_base_prefers_credential_domain() {
        let mut c = Credential::default();
        assert_eq!(
            WorkBuddyProvider::signin_base(&c),
            "https://www.codebuddy.cn"
        );
        c.domain = Some("www.codebuddy.cn".into());
        assert_eq!(
            WorkBuddyProvider::signin_base(&c),
            "https://www.codebuddy.cn"
        );
        c.domain = Some("http://127.0.0.1:8080".into());
        assert_eq!(WorkBuddyProvider::signin_base(&c), "http://127.0.0.1:8080");
    }

    #[test]
    fn capabilities_match_reality() {
        let p = WorkBuddyProvider::new();
        let c = p.capabilities();
        assert!(c.checkin && c.travel && c.balance && c.token_refresh && c.usage && c.verified);
    }

    #[test]
    fn parses_official_usage_page() {
        let body = json!({
            "code": 0,
            "data": {
                "total": 3,
                "data": [
                    {
                        "requestId": "req-1",
                        "requestTime": "2026-11-29 23:50:00",
                        "input": "很长的输入",
                        "inputTrunc": "你是客服",
                        "credit": "3.97",
                        "model": "glm-5.3-flash"
                    },
                    {
                        "requestTime": "2026-11-29 10:00:00",
                        "credit": 0,
                        "model": "wb-lite"
                    }
                ]
            }
        });
        let page = parse_usage_page(&body, 1, 2).unwrap();
        assert_eq!(page.total, 3);
        assert!(page.official);
        assert!(page.has_more, "1*2 < 3，应还有下一页");
        assert_eq!(page.items.len(), 2);
        assert_eq!(page.items[0].id, "req-1");
        assert_eq!(page.items[0].title, "glm-5.3-flash");
        assert_eq!(page.items[0].detail.as_deref(), Some("你是客服"));
        assert!((page.items[0].delta + 3.97).abs() < 1e-9);
        assert!(page.items[0].at.is_some(), "时间文本应能解析成 epoch");
        assert_eq!(page.items[1].delta, 0.0);
        assert!(!page.items[1].id.is_empty(), "缺 requestId 时也要有兜底 id");
    }

    #[test]
    fn package_grants_skip_daily_free_and_out_of_range() {
        let rows = vec![
            json!({
                "ResourceId": "r1",
                "PackageCode": "TCACA_code_007_nzdH5h4Nl0",
                "PackageName": "",
                "CapacitySizePrecise": 500,
                "DeductionStartTime": "2026-11-25 10:00:00"
            }),
            // 每日免费额度：每天刷新，不能当发放
            json!({
                "ResourceId": "r2",
                "PackageCode": DAILY_FREE_CODE,
                "CapacitySizePrecise": 100,
                "DeductionStartTime": "2026-11-25 00:00:00"
            }),
            // 范围外
            json!({
                "ResourceId": "r3",
                "PackageCode": "TCACA_code_007_nzdH5h4Nl0",
                "CapacitySizePrecise": 300,
                "DeductionStartTime": "2026-10-01 10:00:00"
            }),
            // 没有 CapacitySizePrecise 时用 CycleCapacitySizePrecise；优先用包名
            json!({
                "ResourceId": "r4",
                "PackageCode": "TCACA_code_006_DbXS0lrypC",
                "PackageName": "新人礼包",
                "CapacitySizePrecise": 0,
                "CycleCapacitySizePrecise": 200,
                "DeductionStartTime": "2026-11-26 09:00:00"
            }),
        ];
        let from = chrono::NaiveDate::from_ymd_opt(2026, 11, 20).unwrap();
        let to = chrono::NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();
        let grants = parse_package_grants(&rows, from, to);
        assert_eq!(grants.len(), 2);
        assert_eq!(grants[0].title, "活动积分");
        assert!((grants[0].delta - 500.0).abs() < 1e-9);
        assert_eq!(grants[0].kind, "grant");
        assert_eq!(grants[0].source, "official");
        assert_eq!(grants[1].title, "新人礼包");
        assert!((grants[1].delta - 200.0).abs() < 1e-9);
    }

    #[test]
    fn package_query_body_matches_client() {
        let from = chrono::NaiveDate::from_ymd_opt(2026, 11, 20).unwrap();
        let to = chrono::NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();
        let body = package_query_body(false, from, to);
        assert_eq!(body["PageSize"], 200);
        assert_eq!(body["Status"], json!([0, 3]));
        assert_eq!(body["IsDisplayTotalInfo"], true);
        // 少传 PackageCodes 平台就只认可代码列表里的包，活动/礼包必须在内
        let codes = body["PackageCodes"].as_array().unwrap();
        assert!(codes.iter().any(|c| c == "TCACA_code_007_nzdH5h4Nl0"));
        assert!(codes.iter().any(|c| c == "TCACA_code_006_DbXS0lrypC"));
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();
        assert_eq!(body["SlicePeriodStartTime"], format!("{today} 00:00:00"));
        assert_eq!(body["SlicePeriodEndTime"], format!("{today} 23:59:59"));

        let history = package_query_body(true, from, to);
        assert_eq!(history["Status"], json!([1, 2]));
        assert_eq!(history["PackageEndTimeRangeBegin"], "2026-11-20 00:00:00");
        assert_eq!(history["PackageEndTimeRangeEnd"], "2026-11-30 23:59:59");
        assert!(history.get("SlicePeriodStartTime").is_none());
    }

    #[test]
    fn merge_grant_rows_dedupes_by_resource_id() {
        let active = vec![
            json!({"ResourceId": "r1", "PackageCode": "TCACA_code_007_nzdH5h4Nl0"}),
            json!({"ResourceId": "r2", "PackageCode": "TCACA_code_006_DbXS0lrypC"}),
        ];
        let history = vec![
            // 与有效包重复：不能再算一次
            json!({"ResourceId": "r1", "PackageCode": "TCACA_code_007_nzdH5h4Nl0"}),
            // 只有历史包才有
            json!({"ResourceId": "r3", "PackageCode": "TCACA_code_029_6wCGEWquYy"}),
            // 缺 ResourceId：按包代码 + 起始时间去重
            json!({"PackageCode": "TCACA_code_007_nzdH5h4Nl0", "DeductionStartTime": "2026-11-21 10:00:00"}),
            json!({"PackageCode": "TCACA_code_007_nzdH5h4Nl0", "DeductionStartTime": "2026-11-21 10:00:00"}),
        ];
        let merged = merge_grant_rows(active, history);
        assert_eq!(merged.len(), 4);
        assert_eq!(merged[0]["ResourceId"], "r1", "有效包排在前面，保留第一条");
        assert_eq!(merged[2]["ResourceId"], "r3");
    }

    #[test]
    fn usage_page_surfaces_upstream_error() {
        let err = parse_usage_page(&json!({"code": 500, "msg": "内部错误"}), 1, 20).unwrap_err();
        assert!(err.user_message().contains("内部错误"));
        let err = parse_usage_page(&json!({"code": 0, "data": {}}), 1, 20).unwrap_err();
        assert!(err.user_message().contains("记录列表"));
    }
}
