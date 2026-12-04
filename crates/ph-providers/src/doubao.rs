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
    Account, CheckinOutcome, CheckinStatus, Credential, Error, Result, Vendor, VendorSnapshot,
};
use serde_json::{json, Value};

const BASE: &str = "https://www.doubao.com";
const REFERER: &str = "https://www.doubao.com/pc/agent-explore";

/// 桌面网页端的固定查询参数。与服务端校验的 UA / 版本号配套，不能只带 Cookie。
pub const DESKTOP_QUERY: &str = "version_code=20800&language=zh&device_platform=web&aid=497858&real_aid=497858&pc_version=2.39.17&samantha_web=1&web_platform=desktop&use-olympus-account=1&region=CN&sys_region=CN";

/// 客户端网页内容的 UA。网关会拿它和会话做一致性判断。
pub const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/147.0.0.0 Safari/537.36 SamanthaDoubao/2.39.17";

/// 软件内网页登录地址（登录后即为已登录状态）。
pub const LOGIN_URL: &str = "https://www.doubao.com/chat/";

/// 登录态失效业务码。
const CODE_AUTH_EXPIRED: i64 = 710012001;
/// 官方页面 SDK 签名校验失败（签到专用）。
const CODE_SDK_REQUIRED: i64 = 710010702;

/// 活动组缺失时的兜底场景（与 2026-12-05 实测返回一致）。
const DEFAULT_SCENE: &str = "pc_incentive_task_mvp_v3";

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
            .header(reqwest::header::REFERER, REFERER)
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
            // 官方只给额度汇总，没有按条的消耗明细。
            usage: false,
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
}
