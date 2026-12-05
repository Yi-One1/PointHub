//! 豆包工作（doubao.com 账号体系）适配器。
//!
//! 客户端是 `DoubaoWork.exe`，数据目录 `%LOCALAPPDATA%\DoubaoWork\User Data`。
//! 账号体系与豆包个人版同一套（`www.doubao.com`），落盘标识单独用 `doubao-work`。
//!
//! **能力边界（2026-12-05 真机实测）**：
//! - **只读**：额度汇总、每日签到状态、连续天数、今日奖励都能用网页会话直接读到；
//! - **不代签**：领取接口 `/alice/ug/campaign/landing/checkin` 强校验官方页面 JS 生成的
//!   `a_bogus` / `msToken` 签名。纯 HTTP 提交与「在真实网页里用页面 fetch 提交」都实测
//!   返回 `710010702`（系统错误），账号状态不变；只有官方客户端里点「立即签到」能成功。
//!   所以这里 `capabilities().checkin = false`，`checkin()` 永远返回「需在客户端操作」。
//!
//! 已实测的接口（`?` 后面是固定桌面参数，见 [`DESKTOP_QUERY`]）：
//! - `POST /alice/commerce/sale/subscription/quota/summary/` `{"product_line":"membership"}`
//!   → `data.quota_remaining_amount`（字符串或数字）、`data.quota_blance_usage[]`
//! - `POST /alice/user/launch` → `data.ug_campaign_info.campaign_group_code`
//! - `POST /alice/ug/campaign/v3/detail/` `{"campaign_group_code": group}`
//!   → `data.tasks[]`，`task_kind == "daily_signin"` 的那条带 `daily_checkin`
//! - `POST /passport/account/info/v2/` → `data.user_id_str` + `data.screen_name`
//!
//! 注意：这些接口只认网页会话 Cookie；`710012001` 一律按登录态失效处理。

use crate::http;
use async_trait::async_trait;
use ph_core::{
    Account, CheckinOutcome, CheckinStatus, Credential, Error, Result, UsageItem, UsagePage,
    Vendor, VendorSnapshot,
};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

const BASE: &str = "https://www.doubao.com";
const REFERER: &str = "https://www.doubao.com/pc/agent-explore";

/// 桌面网页端的固定查询参数。与服务端校验的 UA / 版本号配套，不能只带 Cookie。
pub const DESKTOP_QUERY: &str = "version_code=20800&language=zh&device_platform=web&aid=497858&real_aid=497858&pc_version=2.39.17&samantha_web=1&web_platform=desktop&use-olympus-account=1&region=CN&sys_region=CN";

/// 客户端网页内容的 UA。网关会拿它和会话做一致性判断。
pub const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/147.0.0.0 Safari/537.36 SamanthaDoubao/2.39.17";

/// 软件内网页登录地址：直接打开豆包账号登录页。
///
/// 直接开 `www.doubao.com/chat/` 时未登录用户停在对话页，还要自己点右上角「登录」；
/// 账号登录页在登录成功后回到对话页，Cookie 仍然落在 `doubao.com`，与读取接口同域。
pub const LOGIN_URL: &str = "https://accounts.doubao.com/?next=%2Fchat%2F";

/// 登录态失效业务码。
const CODE_AUTH_EXPIRED: i64 = 710012001;
/// 官方页面 SDK 签名校验失败（签到专用）。
const CODE_SDK_REQUIRED: i64 = 710010702;

/// 活动组缺失时的兜底场景（与 2026-12-05 实测返回一致）。
const DEFAULT_SCENE: &str = "pc_incentive_task_mvp_v3";

/// 额度明细页的 Referer。明细接口按页面来源校验。
const USAGE_REFERER: &str = "https://www.doubao.com/member/quota-usage-detail";

/// 额度来源分类：3 = 免费额度，7 = 活动赠送额度。
///
/// 只有 7 会在 `quota_source.display_text` 里给出这一笔扣了多少；
/// 3 的 display_text 是「免费」，没有数量。
const CATEGORY_ACTIVITY: i64 = 7;

/// 每笔活动赠送额度的有效期（官方规则：发放日起 30 天）。
///
/// 接口只给到期时间、不给发放时间，用这个常量反推：
/// 与 2026-12-05 的实测签到记录逐日对得上（11-29 / 12-01 / 12-03 / 12-04 / 12-05）。
const GRANT_TTL_MS: i64 = 30 * 24 * 3600 * 1000;

/// 明细缓存：同一账号同一区间 60 秒内只拉一次。
///
/// 引擎翻页时会对同一个区间并发请求好几页，没有缓存就会把上游打三遍。
fn usage_cache() -> &'static Mutex<HashMap<String, (i64, Vec<UsageItem>)>> {
    static CACHE: OnceLock<Mutex<HashMap<String, (i64, Vec<UsageItem>)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 解析接口里的金额：可能是数字，也可能是 `"200"` / `"1,000"` 这类字符串。
fn amount(v: Option<&Value>) -> Option<f64> {
    let v = v?;
    if let Some(f) = v.as_f64() {
        return Some(f);
    }
    let s = v.as_str()?.trim().replace(',', "");
    s.parse::<f64>().ok()
}

/// 明细时间是否落在查询区间内。没有时间的行保留（宁可多显示，不要静默丢）。
fn in_usage_range(
    at: Option<i64>,
    from: chrono::NaiveDate,
    to: chrono::NaiveDate,
) -> bool {
    let Some(at) = at else {
        return true;
    };
    match ph_core::schedule::local_from_epoch(at) {
        Some(dt) => {
            let d = dt.date();
            d >= from && d <= to
        }
        None => true,
    }
}

/// 把 `usage/timeline` 的 `data` 解析成消耗行。
///
/// 只有 `quota_source.display_text` 是数字时才算一笔消耗：免费额度那一类
/// 这一列写的是「免费」，把它当成 0 会让明细里塞满假行。
fn parse_timeline(data: &Value) -> Vec<UsageItem> {
    let mut out = Vec::new();
    for entry in data
        .get("entries")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
    {
        let usage = entry.get("usage").cloned().unwrap_or(Value::Null);
        let Some(amt) = amount(usage.pointer("/quota_source/display_text")) else {
            continue;
        };
        if amt <= 0.0 {
            continue;
        }
        let at = usage
            .get("occurred_at_ms")
            .and_then(Value::as_i64)
            .map(|ms| ms / 1000);
        let item_id = usage
            .get("item_id")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let title = usage
            .get("display_name")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("豆包对话")
            .to_string();
        let model = usage
            .get("model_display_name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        out.push(UsageItem {
            id: format!("db-{item_id}"),
            at,
            time_text: None,
            delta: -amt,
            kind: "usage".into(),
            title,
            detail: (!model.is_empty()).then_some(model),
            source: "official".into(),
        });
    }
    out
}

/// 把 `quota_balance/detail` 的 `data` 解析成发放行。
///
/// 接口只给到期时间，发放时间 = 到期时间 − 30 天（官方规则）。
/// 推算结果会在 `detail` 里写明，不让用户以为这是官方给的精确时刻。
fn parse_packs(data: &Value) -> Vec<UsageItem> {
    let mut out = Vec::new();
    for group in data
        .get("groups")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
    {
        for item in group
            .get("items")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
        {
            let Some(total) = amount(item.get("total_amount")) else {
                continue;
            };
            if total <= 0.0 {
                continue;
            }
            let end_ms = item.get("end_time").and_then(Value::as_i64);
            let at = end_ms.map(|ms| (ms - GRANT_TTL_MS) / 1000);
            let name = item
                .get("display_name")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("活动赠送额度")
                .to_string();
            let expire = end_ms
                .map(|ms| ms / 1000)
                .and_then(ph_core::schedule::local_from_epoch)
                .map(|d| d.format("%Y-%m-%d").to_string());
            out.push(UsageItem {
                id: format!("dbp-{}", end_ms.unwrap_or_default()),
                at,
                time_text: None,
                delta: total,
                kind: "grant".into(),
                title: name,
                detail: expire.map(|d| format!("有效期至 {d}（发放日按 30 天有效期推算）")),
                source: "official".into(),
            });
        }
    }
    out
}

#[derive(Debug, Clone, Default)]
pub struct WebUser {
    pub name: Option<String>,
    pub uid: Option<String>,
}

pub struct DoubaoWorkProvider;

impl Default for DoubaoWorkProvider {
    fn default() -> Self {
        Self
    }
}

impl DoubaoWorkProvider {
    pub fn new() -> Self {
        Self
    }

    fn client(cred: &Credential) -> Result<reqwest::Client> {
        let ua = cred
            .user_agent
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(UA);
        http::build_client(Some(ua))
    }

    async fn send(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
        cred: &Credential,
    ) -> Result<Value> {
        self.send_with_referer(method, path, body, cred, REFERER)
            .await
    }

    /// 同上，但可以换 Referer。
    ///
    /// 额度明细的几个接口挂在 `/member/` 页面下，网关照 Referer 判来源；
    /// 用默认的 `/pc/agent-explore` 会被当成跨页调用。
    async fn send_with_referer(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
        cred: &Credential,
        referer: &str,
    ) -> Result<Value> {
        let cookie = cred
            .cookie
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                Error::Auth("豆包工作还没有网页登录态：请在软件内点「登录网页」后重试".into())
            })?;
        let url = format!("{BASE}{path}?{DESKTOP_QUERY}");
        let mut req = Self::client(cred)?
            .request(method, &url)
            .header(reqwest::header::REFERER, referer)
            .header(reqwest::header::COOKIE, cookie)
            .header("agw-js-conv", "str")
            .header(reqwest::header::ACCEPT, "application/json");
        if let Some(body) = body {
            req = req.json(&body);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| Error::Network(format!("请求豆包工作失败：{e}")))?;
        let status = resp.status().as_u16();
        let text = resp
            .text()
            .await
            .map_err(|e| Error::Network(format!("读取豆包工作响应失败：{e}")))?;
        let value: Value = serde_json::from_str(&text).map_err(|_| {
            if text.trim().is_empty() {
                // 门户丢掉会话时可能是 200 + 空体，不能当成「没有数据」。
                Error::Auth("豆包工作返回了空响应，网页登录态可能已失效".into())
            } else {
                Error::Upstream(format!("豆包工作返回了无法识别的内容：{}", clip(&text, 80)))
            }
        })?;
        check_business(status, &value)?;
        Ok(value)
    }

    /// 当前账号投放的活动组代码。
    pub async fn launch_group(&self, cred: &Credential) -> Result<Option<String>> {
        let v = self
            .send(
                reqwest::Method::POST,
                "/alice/user/launch",
                Some(json!({})),
                cred,
            )
            .await?;
        Ok(v.pointer("/data/ug_campaign_info/campaign_group_code")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string))
    }

    /// 每日签到活动详情。活动组为空时退回默认场景再确认一次。
    pub async fn campaign_detail(&self, cred: &Credential) -> Result<Value> {
        let group = self
            .launch_group(cred)
            .await?
            .unwrap_or_else(|| DEFAULT_SCENE.to_string());
        self.campaign_detail_in(cred, &group).await
    }

    async fn campaign_detail_in(&self, cred: &Credential, group: &str) -> Result<Value> {
        self.send(
            reqwest::Method::POST,
            "/alice/ug/campaign/v3/detail/",
            Some(json!({ "campaign_group_code": group })),
            cred,
        )
        .await
    }

    /// 额度汇总。
    pub async fn quota_summary(&self, cred: &Credential) -> Result<Value> {
        self.send(
            reqwest::Method::POST,
            "/alice/commerce/sale/subscription/quota/summary/",
            Some(json!({ "product_line": "membership" })),
            cred,
        )
        .await
    }

    /// 逐笔消耗（活动赠送额度）。
    ///
    /// 官方页面「额度消耗明细」的数据源。只有 `category=7` 时
    /// `quota_source.display_text` 才是这一笔扣了多少；`category=3`（免费额度）
    /// 那一列显示「免费」，没有数值。
    ///
    /// 这个接口**不校验 a_bogus 签名**（2026-12-05 实测：去掉签名参数照样 `code=0`），
    /// 所以可以纯 HTTP 调用，不需要在软件里跑官方 JS。
    async fn usage_spends(&self, cred: &Credential) -> Result<Vec<UsageItem>> {
        let mut out = Vec::new();
        let mut cursor: Option<String> = None;
        // 20 页 × 20 条 = 400 条，足够覆盖官方 30 天窗口里的全部记录。
        for _ in 0..20 {
            let mut body = json!({ "page_size": 20, "category": CATEGORY_ACTIVITY });
            if let Some(c) = cursor.as_deref() {
                body["cursor"] = json!(c);
            }
            let v = self
                .send_with_referer(
                    reqwest::Method::POST,
                    "/alice/commerce/usage/timeline/",
                    Some(body),
                    cred,
                    USAGE_REFERER,
                )
                .await?;
            let data = v.get("data").cloned().unwrap_or(Value::Null);
            out.extend(parse_timeline(&data));
            let has_more = data
                .get("has_more")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            cursor = data
                .get("next_cursor")
                .and_then(Value::as_str)
                .map(str::to_string);
            if !has_more || cursor.is_none() {
                break;
            }
        }
        Ok(out)
    }

    /// 官方发放的额度包（每个包 = 一次活动发放）。
    ///
    /// 接口只给「总量 / 已用 / 到期时间」，没有发放时间。按官方规则
    /// （发放日起 30 天有效）用到期时间反推，界面会在说明里标注这是推算值。
    async fn usage_grants_packs(&self, cred: &Credential) -> Result<Vec<UsageItem>> {
        let v = self
            .send_with_referer(
                reqwest::Method::POST,
                "/alice/commerce/sale/subscription/quota_balance/detail/",
                Some(json!({})),
                cred,
                USAGE_REFERER,
            )
            .await?;
        let data = v.get("data").cloned().unwrap_or(Value::Null);
        Ok(parse_packs(&data))
    }

    /// 同一账号同一区间 60 秒内只拉一次：引擎翻页会对同一区间并发请求好几页。
    async fn usage_rows_cached(
        &self,
        account: &Account,
        cred: &Credential,
        from: chrono::NaiveDate,
        to: chrono::NaiveDate,
    ) -> Result<Vec<UsageItem>> {
        let key = format!("{}|{}|{}", account.id, from, to);
        let now = chrono::Local::now().timestamp();
        if let Ok(cache) = usage_cache().lock() {
            if let Some((at, rows)) = cache.get(&key) {
                if now - at < 60 {
                    return Ok(rows.clone());
                }
            }
        }
        let mut rows = self.usage_spends(cred).await?;
        rows.retain(|r| in_usage_range(r.at, from, to));
        rows.sort_by(|a, b| b.at.unwrap_or(0).cmp(&a.at.unwrap_or(0)));
        if let Ok(mut cache) = usage_cache().lock() {
            cache.insert(key, (now, rows.clone()));
        }
        Ok(rows)
    }
}

#[async_trait]
impl crate::Provider for DoubaoWorkProvider {
    fn vendor(&self) -> Vendor {
        Vendor::DoubaoWork
    }

    fn capabilities(&self) -> crate::Capabilities {
        crate::Capabilities {
            // 签到必须在官方客户端里点，接口签名伪造不了（710010702）。
            checkin: false,
            travel: false,
            balance: true,
            token_refresh: false,
            // 官方「额度消耗明细」页的数据源：按对话的逐笔消耗 + 额度包发放。
            usage: true,
            verified: true,
        }
    }

    async fn refresh(&self, _cred: &mut Credential) -> Result<()> {
        // 网页会话不能续期，过期只能重新登录。
        Ok(())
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
        Ok(account_info(cred).await?.uid)
    }

    async fn nickname(&self, cred: &Credential) -> Result<Option<String>> {
        if let Some(name) = cred
            .nickname
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Ok(Some(name.to_string()));
        }
        Ok(account_info(cred).await?.name)
    }

    async fn snapshot(&self, account: &Account, cred: &Credential) -> Result<VendorSnapshot> {
        let now = chrono::Local::now().timestamp();
        let mut snap = VendorSnapshot::empty(account, now);

        let quota = self.quota_summary(cred).await?;
        snap.balance = balance_from(&quota);

        match self.campaign_detail(cred).await {
            Ok(detail) => {
                let state = checkin_state(&detail);
                snap.checked_in_today = state.checked_in_today;
                snap.checkin_available = Some(state.present);
                snap.streak_days = state.streak_days;
                snap.daily_credit = state.daily_credit;
                if state.checked_in_today == Some(false) {
                    snap.note = Some(
                        "签到需在「豆包工作」客户端里点「立即签到」；接口提交会被风控拒绝".into(),
                    );
                }
            }
            Err(Error::Auth(msg)) => return Err(Error::Auth(msg)),
            Err(e) => {
                // 额度已经读到了，签到活动读失败不该把整次采样判死。
                snap.note = Some(format!("签到活动读取失败：{}", e.user_message()));
            }
        }
        Ok(snap)
    }

    /// 官方明细：逐笔消耗（本函数）+ 额度包发放（`usage_grants`）。
    ///
    /// 两边分开返回是引擎的约定：`usage_page` 只有消耗，发放由 `usage_grants`
    /// 补进来，避免同一条记录被加两遍。
    async fn usage_page(
        &self,
        account: &Account,
        cred: &Credential,
        from: chrono::NaiveDate,
        to: chrono::NaiveDate,
        page: u32,
        page_size: u32,
    ) -> Result<UsagePage> {
        let rows = self.usage_rows_cached(account, cred, from, to).await?;
        let total = rows.len();
        let size = page_size.max(1) as usize;
        let start = ((page.max(1) as usize - 1) * size).min(total);
        let end = (start + size).min(total);
        Ok(UsagePage {
            items: rows[start..end].to_vec(),
            total,
            has_more: end < total,
            official: true,
            daily_aggregate: false,
            spent: rows
                .iter()
                .filter(|i| i.delta < 0.0)
                .map(|i| -i.delta)
                .sum(),
            gained: rows.iter().filter(|i| i.delta > 0.0).map(|i| i.delta).sum(),
            note: Some(
                "豆包官方只保留最近 30 天的额度记录；发放时间按额度包到期日（30 天有效期）推算"
                    .into(),
            ),
            ..Default::default()
        })
    }

    async fn usage_grants(
        &self,
        _account: &Account,
        cred: &Credential,
        from: chrono::NaiveDate,
        to: chrono::NaiveDate,
    ) -> Result<Vec<UsageItem>> {
        let mut rows = self.usage_grants_packs(cred).await?;
        rows.retain(|r| in_usage_range(r.at, from, to));
        Ok(rows)
    }

    async fn checkin(&self, account: &Account, _cred: &Credential) -> Result<CheckinOutcome> {
        // 不假装配送：状态由 snapshot 读，动作交给官方客户端。
        Ok(CheckinOutcome {
            account_id: account.id.clone(),
            vendor: Vendor::DoubaoWork,
            status: CheckinStatus::NotEligible,
            credit: None,
            streak_days: None,
            message: "豆包工作的签到要在官方客户端点「立即签到」，本程序不代签".into(),
            at: chrono::Local::now().timestamp(),
        })
    }
}

/// 网页登录保存 Cookie 后，用它确认身份（昵称 + 唯一 uid）。
pub async fn web_user_info(cookie: &str) -> Result<Option<WebUser>> {
    let cred = Credential {
        cookie: Some(cookie.to_string()),
        user_agent: Some(UA.to_string()),
        ..Default::default()
    };
    let info = account_info(&cred).await?;
    if info.uid.is_none() && info.name.is_none() {
        return Ok(None);
    }
    Ok(Some(info))
}

async fn account_info(cred: &Credential) -> Result<WebUser> {
    let cookie = cred
        .cookie
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| Error::Auth("豆包工作还没有网页登录态".into()))?;
    let ua = cred.user_agent.as_deref().unwrap_or(UA);
    let url = format!("{BASE}/passport/account/info/v2/?{DESKTOP_QUERY}");
    let resp = http::build_client(Some(ua))?
        .get(&url)
        .header(reqwest::header::REFERER, REFERER)
        .header(reqwest::header::COOKIE, cookie)
        .header("agw-js-conv", "str")
        .send()
        .await
        .map_err(|e| Error::Network(format!("请求豆包工作账号信息失败：{e}")))?;
    let status = resp.status().as_u16();
    let text = resp
        .text()
        .await
        .map_err(|e| Error::Network(format!("读取豆包工作账号信息失败：{e}")))?;
    let value: Value = serde_json::from_str(&text)
        .map_err(|_| Error::Upstream(format!("豆包工作账号信息无法识别：{}", clip(&text, 80))))?;
    check_business(status, &value)?;
    let data = value.get("data").cloned().unwrap_or(Value::Null);
    let uid = http::pick_str(&data, &["user_id_str", "user_id", "sec_user_id"])
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let name = http::pick_str(&data, &["screen_name", "name"])
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    Ok(WebUser { uid, name })
}

/// 额度余额：优先 `quota_remaining_amount`，兼容字符串与数字。
fn balance_from(summary: &Value) -> Option<f64> {
    summary
        .pointer("/data/quota_remaining_amount")
        .and_then(|v| match v {
            Value::Number(n) => n.as_f64(),
            Value::String(s) => s.trim().replace(',', "").parse::<f64>().ok(),
            _ => None,
        })
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct CheckinState {
    present: bool,
    checked_in_today: Option<bool>,
    streak_days: Option<i64>,
    daily_credit: Option<i64>,
}

/// 从活动详情里取「每日签到」那条任务。
///
/// 找不到任务 = 平台没给这个账号投放签到活动（`present=false`），
/// 不是失败，也不该猜成「今天没签」。
fn checkin_state(detail: &Value) -> CheckinState {
    let Some(tasks) = detail.pointer("/data/tasks").and_then(Value::as_array) else {
        return CheckinState::default();
    };
    let Some(task) = tasks.iter().find(|t| {
        t.get("task_kind").and_then(Value::as_str) == Some("daily_signin")
            || t.get("campaign_code").and_then(Value::as_str) == Some("daily_signin")
    }) else {
        return CheckinState::default();
    };
    let dc = task.get("daily_checkin").cloned().unwrap_or(Value::Null);
    CheckinState {
        present: true,
        checked_in_today: dc.get("checked_in_today").and_then(Value::as_bool),
        streak_days: dc
            .get("continuous_days")
            .and_then(Value::as_i64)
            .or_else(|| {
                dc.get("continuous_days")
                    .and_then(Value::as_str)
                    .and_then(|s| s.parse().ok())
            }),
        daily_credit: dc.pointer("/reward/reward_amount").and_then(|v| match v {
            Value::Number(n) => n.as_i64(),
            Value::String(s) => s.trim().parse::<i64>().ok(),
            _ => None,
        }),
    }
}

fn clip(text: &str, max: usize) -> String {
    let s = text.trim();
    if s.chars().count() <= max {
        return s.to_string();
    }
    s.chars().take(max).collect::<String>() + "…"
}

/// 业务码判定。HTTP 200 里的 `code` 才是真实结果。
fn check_business(status: u16, value: &Value) -> Result<()> {
    if let Some(e) = http::map_status(status, value) {
        return Err(e);
    }
    match http::code_of(value) {
        None | Some(0) => Ok(()),
        Some(CODE_AUTH_EXPIRED) => Err(Error::Auth(
            "豆包工作的网页登录态已失效，请在明细页点「登录网页」重新登录".into(),
        )),
        Some(CODE_SDK_REQUIRED) => Err(Error::Upstream(
            "豆包工作拒绝了本次请求（710010702）：签到/领取需要官方客户端页面签名".into(),
        )),
        Some(code) => {
            let msg = http::msg_of(value);
            Err(Error::Upstream(if msg.is_empty() {
                format!("豆包工作返回业务码 {code}")
            } else {
                format!("豆包工作返回业务码 {code}：{msg}")
            }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_url_opens_the_account_login_page_directly() {
        // 直接开对话页时未登录用户还要点右上角「登录」，入口必须是账号登录页。
        assert!(
            LOGIN_URL.starts_with("https://accounts.doubao.com/"),
            "豆包网页登录应直接进入账号登录页，实际是 {LOGIN_URL}"
        );
    }

    fn quota(remaining: Value) -> Value {
        json!({ "code": 0, "data": { "quota_remaining_amount": remaining } })
    }

    #[test]
    fn balance_accepts_number_and_dashed_string() {
        assert_eq!(balance_from(&quota(json!(793))), Some(793.0));
        assert_eq!(balance_from(&quota(json!("793"))), Some(793.0));
        assert_eq!(balance_from(&quota(json!("1,000"))), Some(1000.0));
        assert_eq!(balance_from(&json!({ "code": 0, "data": {} })), None);
    }

    #[test]
    fn checkin_state_reads_daily_signin_task() {
        let detail = json!({
            "code": 0,
            "data": { "tasks": [
                { "campaign_code": "c2b_guide", "task_kind": "c2b_guide" },
                { "campaign_code": "daily_signin", "task_kind": "daily_signin",
                  "daily_checkin": {
                    "checked_in_today": true, "continuous_days": 3,
                    "last_checkin_date": "2026-12-05",
                    "reward": { "reward_amount": 200, "reward_type": "quota_grant" }
                  }
                }
            ]}
        });
        let st = checkin_state(&detail);
        assert!(st.present);
        assert_eq!(st.checked_in_today, Some(true));
        assert_eq!(st.streak_days, Some(3));
        assert_eq!(st.daily_credit, Some(200));
    }

    #[test]
    fn checkin_state_missing_task_is_not_a_failure() {
        let detail = json!({ "code": 0, "data": { "tasks": [] } });
        let st = checkin_state(&detail);
        assert!(!st.present);
        assert_eq!(st.checked_in_today, None);
    }

    #[test]
    fn expired_session_is_auth_error() {
        let v = json!({ "code": 710012001, "msg": "登录已过期，请重新登录" });
        match check_business(200, &v) {
            Err(Error::Auth(msg)) => assert!(msg.contains("重新登录")),
            other => panic!("应判为登录失效：{other:?}"),
        }
    }

    #[test]
    fn sdk_required_is_upstream_not_auth() {
        let v = json!({ "code": 710010702, "msg": "系统错误" });
        match check_business(200, &v) {
            Err(Error::Upstream(msg)) => assert!(msg.contains("710010702")),
            other => panic!("应判为上游拒绝：{other:?}"),
        }
    }

    #[test]
    fn timeline_counts_only_numeric_consumption() {
        // 活动赠送额度的 display_text 是这一笔扣了多少；
        // 免费额度的同一列写的是「免费」，不能当成 0 元消耗塞进明细。
        let data = json!({
            "entries": [
                { "entry_type": 1, "usage": {
                    "display_name": "什么是 env？",
                    "item_id": "D1#{1}#{Q:2}",
                    "model_display_name": "豆包大模型",
                    "occurred_at_ms": 1_796_404_925_165_i64,
                    "quota_source": { "display_name": "活动赠送额度", "display_text": "0.79" }
                }},
                { "entry_type": 1, "usage": {
                    "display_name": "免费对话",
                    "item_id": "D1#{1}#{Q:3}",
                    "occurred_at_ms": 1_796_402_000_000_i64,
                    "quota_source": { "display_name": "-", "display_text": "免费" }
                }}
            ]
        });
        let rows = parse_timeline(&data);
        assert_eq!(rows.len(), 1, "「免费」那一行不是可计量的消耗");
        assert_eq!(rows[0].delta, -0.79);
        assert_eq!(rows[0].at, Some(1_796_404_925));
        assert_eq!(rows[0].kind, "usage");
        assert_eq!(rows[0].source, "official");
        assert_eq!(rows[0].detail.as_deref(), Some("豆包大模型"));
    }

    #[test]
    fn packs_turn_expiry_back_into_grant_time() {
        // 接口只给到期时间：发放时间必须是「到期 − 30 天」，并在说明里讲清楚。
        let end_ms: i64 = 1_798_720_349_877;
        let data = json!({
            "groups": [{ "items": [
                { "display_name": "活动赠送额度", "total_amount": "200", "used_amount": "7", "end_time": end_ms },
                { "display_name": "活动赠送额度", "total_amount": "1,000", "used_amount": "0", "end_time": end_ms }
            ]}]
        });
        let rows = parse_packs(&data);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].delta, 200.0);
        assert_eq!(rows[1].delta, 1000.0, "1,000 这种带逗号的字符串要能解析");
        assert_eq!(rows[0].at, Some((end_ms - GRANT_TTL_MS) / 1000));
        assert!(rows[0].detail.as_deref().unwrap().contains("推算"));
        assert_eq!(rows[0].kind, "grant");
    }

    #[test]
    fn range_filter_keeps_rows_without_time() {
        let from = chrono::NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        let to = chrono::NaiveDate::from_ymd_opt(2026, 12, 5).unwrap();
        assert!(in_usage_range(None, from, to), "没有时间的行不能静默丢掉");
        assert!(in_usage_range(Some(1_796_404_925), from, to));
        assert!(!in_usage_range(Some(1_700_000_000), from, to));
    }
}
