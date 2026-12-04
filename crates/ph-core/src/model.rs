use crate::schedule::AccountSchedule;
use serde::{Deserialize, Serialize};
use std::fmt;

/// 支持的 AI Agent 平台。
///
/// 序列化用稳定的短 id（`workbuddy` / `trae-cn` / `qoder-cn` / `huawei-codedao` /
/// `doubao-work`），落盘后不要改名，否则历史数据无法反序列化。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Vendor {
    #[serde(rename = "workbuddy")]
    WorkBuddy,
    #[serde(rename = "trae-cn")]
    TraeCn,
    #[serde(rename = "qoder-cn")]
    QoderCn,
    #[serde(rename = "huawei-codedao")]
    HuaweiCodeArts,
    /// 豆包工作桌面端（doubao.com 账号体系，与个人版「豆包」同一套账号）。
    #[serde(rename = "doubao-work")]
    DoubaoWork,
}

impl Vendor {
    pub const ALL: [Vendor; 5] = [
        Vendor::WorkBuddy,
        Vendor::TraeCn,
        Vendor::QoderCn,
        Vendor::HuaweiCodeArts,
        Vendor::DoubaoWork,
    ];

    /// 落盘 id，稳定不可变。
    pub fn id(self) -> &'static str {
        match self {
            Vendor::WorkBuddy => "workbuddy",
            Vendor::TraeCn => "trae-cn",
            Vendor::QoderCn => "qoder-cn",
            Vendor::HuaweiCodeArts => "huawei-codedao",
            Vendor::DoubaoWork => "doubao-work",
        }
    }

    /// 界面显示名。
    pub fn display(self) -> &'static str {
        match self {
            Vendor::WorkBuddy => "WorkBuddy",
            Vendor::TraeCn => "Trae CN",
            Vendor::QoderCn => "Qoder CN",
            Vendor::HuaweiCodeArts => "华为云码道",
            Vendor::DoubaoWork => "豆包工作",
        }
    }

    /// 该平台的签到刷新时刻（本地时间，时, 分）。
    ///
    /// 依据：WorkBuddy 与 Trae 的每日额度在 00:00 重置；
    /// Qoder 的每日 100 Credits 于每天 10:00 刷新；
    /// 华为云码道的「每日签到领 50 积分」按自然日 00:00 重置；
    /// 豆包工作的「每日签到」同样按自然日重置（2026-12-05 实测 last_checkin_date）。
    /// 默认值故意留 10 分钟余量，避免踩在刷新瞬间。
    pub fn default_checkin_time(self) -> (u8, u8) {
        match self {
            Vendor::WorkBuddy => (0, 10),
            Vendor::TraeCn => (0, 10),
            Vendor::QoderCn => (10, 10),
            Vendor::HuaweiCodeArts => (0, 10),
            Vendor::DoubaoWork => (0, 10),
        }
    }

    /// 该平台是否具备「派猫猫旅行」这类附加活动。
    pub fn has_travel(self) -> bool {
        matches!(self, Vendor::WorkBuddy)
    }

    pub fn parse(s: &str) -> Option<Vendor> {
        let key = s.trim().to_ascii_lowercase().replace('_', "-");
        match key.as_str() {
            "workbuddy" | "work-buddy" | "wb" | "codebuddy" => Some(Vendor::WorkBuddy),
            "trae-cn" | "trae" | "traecn" => Some(Vendor::TraeCn),
            "qoder-cn" | "qoder" | "qodercn" => Some(Vendor::QoderCn),
            "huawei-codedao" | "huawei-codearts" | "codearts" | "codedao" => {
                Some(Vendor::HuaweiCodeArts)
            }
            "doubao-work" | "doubaowork" | "doubao" | "dbwork" => Some(Vendor::DoubaoWork),
            _ => None,
        }
    }
}

impl fmt::Display for Vendor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.display())
    }
}

/// 一个被纳管的账号。
///
/// 注意：这里**不含任何令牌**。令牌只在 `ph-vault` 的加密仓里，
/// 且永远不随 `Account` 一起序列化到明文文件，也不进日志。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Account {
    pub id: String,
    pub vendor: Vendor,
    /// 用户自己起的名字，例如「主号」「小号A」。
    pub label: String,
    /// 脱敏后的账号标识，仅用于人眼区分，例如 `eyJhbG...9f2c` 或邮箱。
    pub hint: String,
    /// 总开关：false 时既不签到也不查询。
    pub enabled: bool,
    pub checkin_enabled: bool,
    /// 仅 WorkBuddy 有效（派猫猫旅行）。
    pub travel_enabled: bool,
    pub schedule: AccountSchedule,
    pub created_at: i64,
    pub updated_at: i64,
    pub last_checkin_at: Option<i64>,
    pub last_error: Option<String>,
    /// 平台侧稳定用户 id（能拿到就填），用于双端认出「同一个账号」。
    #[serde(default)]
    pub platform_uid: Option<String>,
    /// 唯一执行端设备 id。凭据只存在于执行端，签到也只由它执行。
    /// 老数据没有这个字段，读取后会由引擎补成本机 id。
    #[serde(default)]
    pub executor: Option<String>,
    /// 首次导入该账号的设备 id，仅用于展示来源。
    #[serde(default)]
    pub origin_device: Option<String>,
    /// 失败后允许自动重试的最早时间（epoch 秒）。None 表示不限制。
    ///
    /// 签到失败时写入（普通失败 30 分钟、凭据失效到次日 0 点），成功或
    /// 明确「无资格」时清除。手动签到不读这个字段。
    #[serde(default)]
    pub retry_after: Option<i64>,
    /// 最近一次失败通知所属的本地日期（当天 0 点的 epoch 秒）。
    ///
    /// 同一账号同一天只发一条失败系统通知，避免持续失败把通知栏刷屏。
    #[serde(default)]
    pub last_failure_notice_at: Option<i64>,
    /// 平台侧昵称（例如 WorkBuddy 的「毅One」）。拿不到就是空。
    ///
    /// 只作为默认账号名的来源，改名时不会被覆盖。
    #[serde(default)]
    pub nickname: Option<String>,
    /// `label` 是否是用户手动改过的。
    ///
    /// true 时重复导入不会用平台昵称覆盖它——用户起的名优先。
    #[serde(default)]
    pub label_custom: bool,
    /// 导入来源：`local` / `browser` / `token`。老数据为空，界面就不显示来源。
    #[serde(default)]
    pub source: Option<String>,
}

impl Account {
    pub fn new(vendor: Vendor, label: impl Into<String>, hint: impl Into<String>) -> Self {
        let (hour, minute) = vendor.default_checkin_time();
        let now = chrono::Local::now().timestamp();
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            vendor,
            label: label.into(),
            hint: hint.into(),
            enabled: true,
            checkin_enabled: true,
            travel_enabled: vendor.has_travel(),
            schedule: AccountSchedule::new(hour, minute),
            created_at: now,
            updated_at: now,
            last_checkin_at: None,
            last_error: None,
            platform_uid: None,
            executor: None,
            origin_device: None,
            retry_after: None,
            last_failure_notice_at: None,
            nickname: None,
            label_custom: false,
            source: None,
        }
    }
}

/// 一个账号在某平台的凭据。
///
/// 全部字段都是敏感信息，只能存在于 `ph-vault` 的加密容器里。
/// `Debug` 故意手写成脱敏版本，防止 `{:?}` 把令牌打进日志。
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Credential {
    /// 短期接口令牌（Bearer）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_token: Option<String>,
    /// 长效令牌（refresh token），等于账号钥匙，优先使用它自续期。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    /// 设备标识（Trae 的 x-device-id 等）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_id: Option<String>,
    /// Cookie 形态的凭据（部分平台走网页会话）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cookie: Option<String>,
    /// 鉴权域名（WorkBuddy 以登录态里的 domain 为准，不可硬编码）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    /// 会话绑定的 User-Agent，部分网关会校验，必须原样回放。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_agent: Option<String>,
    /// access_token 过期时间（epoch 秒）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
    /// 平台侧用户 id：令牌不是 JWT 时（Qoder / Trae 浏览器授权）用它去重。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform_uid: Option<String>,
    /// 设备机器码（Qoder 风控头、Trae 刷新签名体里要用）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_id: Option<String>,
    /// 设备私钥（PEM）：Trae 浏览器授权的令牌绑定这把钥匙，刷新时要签名字。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_key: Option<String>,
    /// Qoder 设备续期的 refresh_token_id（部分响应会下发）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token_id: Option<String>,
    /// Trae 网页登录账号的昵称，仅用于和导入账号比对，不参与鉴权。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_name: Option<String>,
    /// Trae 网页登录账号的用户 id，昵称拿不到时用它兜底比对。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_uid: Option<String>,
    /// Qoder 网页会话的 CSRF 令牌（页面里的 `window.csrfToken`）。
    ///
    /// Qoder 网页接口要求 Cookie 与 CSRF 同时带上；只存 Cookie 会被网关拒绝。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_csrf: Option<String>,
    /// 平台下发的账号昵称（目前来自 Trae 浏览器授权回调的 `ScreenName`）。
    ///
    /// 只用于给账号起默认名，不参与鉴权；用户手动改过名后不会再覆盖。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nickname: Option<String>,
    /// 华为云码道的 IAM 临时凭据：Access Key。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_key: Option<String>,
    /// 华为云码道的 IAM 临时凭据：Secret Key。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_key: Option<String>,
    /// 华为云码道的 IAM 临时凭据：Security Token（随 X-Security-Token 头发送）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub security_token: Option<String>,
    /// 华为云码道续期所需的登录上下文（JSON：PKCE 校验码 + DPoP 密钥对）。
    ///
    /// 只在做 `grant_type=refresh_token` 时使用，不参与其它请求。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login_context: Option<String>,
    /// 网页登录完成的时间（epoch 秒）。网页会话没有续期能力，只能重新登录，
    /// 所以要记下它是什么时候拿到的（D49）。
    ///
    /// 不记「Cookie 的过期时间」：门户域名下的 Cookie 有会话 Cookie 也有埋点
    /// Cookie，取最早会说早、取最晚会说晚，两种都是在编一个假期限。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_login_at: Option<i64>,
}

impl fmt::Debug for Credential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fn mask(v: &Option<String>) -> String {
            match v {
                None => "None".into(),
                Some(s) if s.chars().count() <= 10 => "Some(***)".into(),
                Some(s) => {
                    let head: String = s.chars().take(6).collect();
                    let tail: String = s.chars().rev().take(4).collect::<String>().chars().rev().collect();
                    format!("Some({head}...{tail})")
                }
            }
        }
        f.debug_struct("Credential")
            .field("access_token", &mask(&self.access_token))
            .field("refresh_token", &mask(&self.refresh_token))
            .field("device_id", &mask(&self.device_id))
            .field("cookie", &mask(&self.cookie))
            .field("domain", &self.domain)
            .field("user_agent", &self.user_agent)
            .field("expires_at", &self.expires_at)
            .field("platform_uid", &self.platform_uid)
            .field("machine_id", &mask(&self.machine_id))
            .field("device_key", &mask(&self.device_key))
            .field("refresh_token_id", &mask(&self.refresh_token_id))
            .field("access_key", &mask(&self.access_key))
            .field("secret_key", &mask(&self.secret_key))
            .field("security_token", &mask(&self.security_token))
            .field("login_context", &mask(&self.login_context))
            .finish()
    }
}

impl Credential {
    pub fn from_refresh_token(token: impl Into<String>) -> Self {
        Self {
            refresh_token: Some(token.into().trim().to_string()),
            ..Default::default()
        }
    }

    pub fn from_access_token(token: impl Into<String>) -> Self {
        Self {
            access_token: Some(token.into().trim().to_string()),
            ..Default::default()
        }
    }

    /// 生成给人看的脱敏标识。
    pub fn hint(&self) -> String {
        let raw = self
            .refresh_token
            .as_deref()
            .or(self.access_token.as_deref())
            .unwrap_or("");
        if raw.is_empty() {
            return "未知".into();
        }
        let chars: Vec<char> = raw.chars().collect();
        if chars.len() <= 12 {
            return "***".into();
        }
        let head: String = chars.iter().take(6).collect();
        let tail: String = chars.iter().skip(chars.len() - 4).collect();
        format!("{head}...{tail}")
    }

    /// 是否还有可用于请求的鉴权材料。
    ///
    /// 大多数平台用 Bearer 令牌；华为云码道用 IAM 临时凭据（AK/SK + 安全令牌）。
    /// 引擎在续期失败后据此判断「还能不能沿用旧凭据」。
    pub fn has_auth(&self) -> bool {
        self.access_token.is_some() || self.access_key.is_some()
    }
}

/// 派猫猫旅行的状态机。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TravelState {
    /// 空闲，可以派遣。
    Idle,
    /// 旅行中，等待到达。
    Traveling,
    /// 已到达，等待领取奖励。
    Arrived,
    /// 服务端给了不认识的值，或账号未开通该活动。
    Unknown,
}

impl TravelState {
    pub fn parse(s: &str) -> TravelState {
        match s.trim().to_ascii_lowercase().as_str() {
            "idle" => TravelState::Idle,
            "traveling" => TravelState::Traveling,
            "arrived" => TravelState::Arrived,
            _ => TravelState::Unknown,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            TravelState::Idle => "空闲",
            TravelState::Traveling => "旅行中",
            TravelState::Arrived => "已到达（可领取）",
            TravelState::Unknown => "未开通/未知",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TravelSnapshot {
    pub state: TravelState,
    #[serde(default)]
    pub location: Option<String>,
    /// 到达时间（epoch 秒）。
    #[serde(default)]
    pub arrive_at: Option<i64>,
    #[serde(default)]
    pub reward_credit: Option<i64>,
    #[serde(default)]
    pub daily_limit_reached: bool,
    /// 本次动作的说明，例如「已派出」「已补领 7 分」。
    #[serde(default)]
    pub note: Option<String>,
}

impl Default for TravelState {
    fn default() -> Self {
        TravelState::Unknown
    }
}

/// 某账号某时刻的积分快照。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VendorSnapshot {
    pub account_id: String,
    pub vendor: Vendor,
    /// 采样时间（epoch 秒）。
    pub captured_at: i64,
    /// 积分余额；拿不到就是 None，**不要填 0**，0 和「未知」是两件事。
    #[serde(default)]
    pub balance: Option<f64>,
    #[serde(default)]
    pub checked_in_today: Option<bool>,
    /// 该账号当前是否存在可执行的签到活动。
    ///
    /// `Some(false)` 表示平台明确没有给这个账号任何签到任务（例如 Qoder 客户端里
    /// 根本没有签到入口），调度应暂停自动签到，界面显示「无签到活动」；
    /// `None` 表示平台没提供这类信息（其它平台保持原行为）。
    #[serde(default)]
    pub checkin_available: Option<bool>,
    #[serde(default)]
    pub streak_days: Option<i64>,
    #[serde(default)]
    pub daily_credit: Option<i64>,
    /// 今日新得积分，由引擎按前后两次余额差推算。
    #[serde(default)]
    pub today_gain: Option<f64>,
    #[serde(default)]
    pub travel: Option<TravelSnapshot>,
    /// 平台返回的原话或异常说明，便于排查。
    #[serde(default)]
    pub note: Option<String>,
}

impl VendorSnapshot {
    pub fn empty(account: &Account, at: i64) -> Self {
        Self {
            account_id: account.id.clone(),
            vendor: account.vendor,
            captured_at: at,
            balance: None,
            checked_in_today: None,
            checkin_available: None,
            streak_days: None,
            daily_credit: None,
            today_gain: None,
            travel: None,
            note: None,
        }
    }
}

/// 一条积分明细。
///
/// 统一表示「获得」和「消耗」：`delta > 0` 是获得，`delta < 0` 是消耗。
/// 官方明细优先；平台未接入或某一项官方查不到时，用本机记录兜底，
/// 此时 `source == "local"`，界面必须如实标注来源。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageItem {
    /// 稳定 id：官方用平台请求 id，本机记录用 `ev-<时刻>`。
    pub id: String,
    /// 发生时间（epoch 秒）；平台只给文本且解析失败时为 None。
    #[serde(default)]
    pub at: Option<i64>,
    /// 平台原始时间文本（如 `2026-11-01 23:50:00`），有就优先展示它。
    #[serde(default)]
    pub time_text: Option<String>,
    /// 正数=获得，负数=消耗。
    pub delta: f64,
    /// `usage`（模型调用消耗）| `grant`（签到/奖励获得）。
    pub kind: String,
    /// 模型名或奖励来源，例如 `glm-5.3-flash` / `每日签到`。
    pub title: String,
    /// 请求摘要等补充说明。
    #[serde(default)]
    pub detail: Option<String>,
    /// `official` | `local`。
    pub source: String,
}

impl UsageItem {
    pub fn is_spend(&self) -> bool {
        self.delta < 0.0
    }
}

/// 一页积分明细。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UsagePage {
    pub items: Vec<UsageItem>,
    /// 所选时间范围内的总条数（官方消耗 + 本机签到）。
    pub total: usize,
    pub has_more: bool,
    /// 本页是否来自官方明细；false 表示纯本机记录兜底。
    pub official: bool,
    /// 网页登录账号与导入账号不一致。
    ///
    /// 有官方记录时界面原本会隐藏登录入口；置为 true 后仍保留「重新登录」，
    /// 否则用户只能删号重导才能换回正确账号。
    #[serde(default)]
    pub identity_mismatch: bool,
    /// 明细只有官方「每日合计」，没有按对话的记录。
    ///
    /// Qoder 用导入令牌只能拿到按天汇总；界面据此提示「登录网页查看对话明细」。
    #[serde(default)]
    pub daily_aggregate: bool,
    /// 所选时间范围内的消耗合计（正数）。
    #[serde(default)]
    pub spent: f64,
    /// 所选时间范围内的获得合计（正数，通常来自本机签到）。
    #[serde(default)]
    pub gained: f64,
    /// 读取失败或降级说明，界面直接展示。
    #[serde(default)]
    pub note: Option<String>,
    /// 本次结果是本地缓存且已超过新鲜期。
    ///
    /// 界面先展示缓存（秒开），再据此在后台静默刷新，避免每次打开都阻塞等官方接口。
    #[serde(default)]
    pub stale: bool,
    /// 这个账号是否存了网页登录态（Cookie）。
    ///
    /// 单独一个字段是因为 `web_login_at` 只有 0.22.1 之后才写：旧版本登录过的账号
    /// 有 Cookie、没有时间。界面据此区分「没登录过」和「登录过但时间没记下来」，
    /// 而不是在后者装作什么都没发生（D49）。
    #[serde(default)]
    pub has_web_cookie: bool,
    /// 网页登录态是什么时候拿到的（epoch 秒）；没登录过就是 `None`。
    ///
    /// 网页会话不能续期，界面据此显示「登录于 …」并在久未成功时提示重新登录（D49）。
    #[serde(default)]
    pub web_login_at: Option<i64>,
    /// 这个账号最近一次**成功**读到官方明细的时间（epoch 秒）。
    ///
    /// 来源是每日汇总缓存，不需要额外写盘。它和 `web_login_at` 一起说明
    /// 「登录之后到底有没有成功过」。
    #[serde(default)]
    pub web_last_ok_at: Option<i64>,
    /// 本次读取因为**登录态失效**而失败（而不是网络抖动、接口报错）。
    ///
    /// 界面据此把入口文案从「网页登录」改成「重新登录」：只有这一种情况重登有用，
    /// 其它失败重登一遍还是错，只会让人白折腾一次（2026-12-04）。
    #[serde(default)]
    pub web_auth_failed: bool,
}

/// 某个账号某一天的官方明细汇总。
///
/// 只存汇总不存明细行：明细页每次按需向平台取，统计只需要能离线复算。
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct UsageDay {
    /// 当天消耗（正数）。
    #[serde(default)]
    pub spent: f64,
    /// 当天获得（正数）。
    #[serde(default)]
    pub gained: f64,
}

/// 每日汇总缓存的格式版本。
///
/// v1 只汇总消耗流水，`gained` 恒为 0；v2 起并入官方发放行（活动/礼包）；
/// v3 补齐付费/套餐包与「已用完」的发放（注册积分奖励等）；v4 修正历史包
/// 的结束时间上界（跨月发放不再漏记）；v5 补上套餐额度按月续发的各期发放；
/// v6 修正网页登录后官方发放没有回写统计的问题——旧缓存里的「获得 0」
/// 可能只是登录前抓的，不可信，升级后重建一次。
/// 版本不一致时读取会把逐日数据清空，让下一次刷新按新口径重建，
/// 否则统计会一直沿用旧值，看起来像没生效。
pub const USAGE_CACHE_VERSION: u32 = 6;

/// 官方明细的每日汇总缓存。
///
/// 存在明文数据目录里：只有金额与日期，没有令牌、模型输入或请求 id。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageCache {
    /// 写入时的格式版本；老文件没有这个字段，按 0 处理并触发重建。
    #[serde(default)]
    pub version: u32,
    /// 账号 id -> 本地日期（`YYYY-MM-DD`）-> 当天汇总。
    #[serde(default)]
    pub days: std::collections::BTreeMap<String, std::collections::BTreeMap<String, UsageDay>>,
    /// 账号 id -> 最近一次成功抓取时间（epoch 秒）。
    #[serde(default)]
    pub fetched_at: std::collections::BTreeMap<String, i64>,
}

impl Default for UsageCache {
    fn default() -> Self {
        Self {
            version: USAGE_CACHE_VERSION,
            days: Default::default(),
            fetched_at: Default::default(),
        }
    }
}

impl UsageCache {
    /// 某账号某天的官方汇总；`None` 表示这一天没有官方数据，统计留空。
    pub fn day(&self, account_id: &str, date: &str) -> Option<UsageDay> {
        self.days.get(account_id)?.get(date).copied()
    }

    /// 某账号某天的官方消耗。
    pub fn spent_on(&self, account_id: &str, date: &str) -> Option<f64> {
        self.day(account_id, date).map(|d| d.spent)
    }

    /// 某账号某天的官方获得。
    pub fn gained_on(&self, account_id: &str, date: &str) -> Option<f64> {
        self.day(account_id, date).map(|d| d.gained)
    }
}

/// 明细页逐行缓存的持久化形态。
///
/// 键是 `账号 id|起|止`：分页只切内存里的同一份行，不重复请求官方接口。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UsageRowsCache {
    #[serde(default)]
    pub entries: std::collections::BTreeMap<String, UsageRowsEntry>,
}

/// 一个日期区间抓取到的官方明细行。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UsageRowsEntry {
    /// 抓取时间（epoch 秒）。
    #[serde(default)]
    pub fetched_at: i64,
    #[serde(default)]
    pub rows: Vec<UsageItem>,
    /// 官方只给了每日合计（Qoder 未登录网页时）。
    #[serde(default)]
    pub daily_aggregate: bool,
}

/// 签到结果的状态分类。
///
/// 单独区分 `NotEligible`（账号没有活动资格）与 `Failed`（请求失败），
/// 因为二者的处理方式完全不同：前者不该重试，后者要重试。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckinStatus {
    /// 本次领到了。
    Claimed,
    /// 今天已经领过（幂等，不是错误）。
    AlreadyDone,
    /// 账号不参与该活动（例如 Qoder 免费号）。
    NotEligible,
    /// 凭据失效，需要重新导入。
    AuthFailed,
    /// 网络或服务端异常。
    Failed,
}

impl CheckinStatus {
    pub fn is_ok(self) -> bool {
        matches!(
            self,
            CheckinStatus::Claimed | CheckinStatus::AlreadyDone | CheckinStatus::NotEligible
        )
    }

    pub fn label(self) -> &'static str {
        match self {
            CheckinStatus::Claimed => "已领取",
            CheckinStatus::AlreadyDone => "今天已签",
            CheckinStatus::NotEligible => "无活动资格",
            CheckinStatus::AuthFailed => "凭据失效",
            CheckinStatus::Failed => "失败",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckinOutcome {
    pub account_id: String,
    pub vendor: Vendor,
    pub status: CheckinStatus,
    #[serde(default)]
    pub credit: Option<i64>,
    #[serde(default)]
    pub streak_days: Option<i64>,
    pub message: String,
    pub at: i64,
}

/// 一条用户可见的活动记录。
///
/// 只记「发生了什么事」，不存令牌、也不存上游原始响应体——
/// 这个文件是明文，任何敏感内容都不该进来。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActivityEvent {
    /// 发生时间（epoch 秒）。
    pub at: i64,
    pub account_id: String,
    /// 记录当时的账号别名，便于账号被删后仍能读懂历史。
    pub label: String,
    pub vendor: Vendor,
    /// `checkin` | `travel`
    pub kind: String,
    /// 本次影响的积分（领取为正，失败为空）。
    #[serde(default)]
    pub delta: Option<i64>,
    /// 人话描述，例如「已领取」「派猫猫 已到达」。
    pub text: String,
}

impl ActivityEvent {
    pub fn checkin(
        account: &Account,
        at: i64,
        text: impl Into<String>,
        delta: Option<i64>,
    ) -> Self {
        Self {
            at,
            account_id: account.id.clone(),
            label: account.label.clone(),
            vendor: account.vendor,
            kind: "checkin".into(),
            delta,
            text: text.into(),
        }
    }

    pub fn travel(account: &Account, at: i64, text: impl Into<String>, delta: Option<i64>) -> Self {
        Self {
            at,
            account_id: account.id.clone(),
            label: account.label.clone(),
            vendor: account.vendor,
            kind: "travel".into(),
            delta,
            text: text.into(),
        }
    }
}

/// 双端同步协议的版本号。
///
/// 载荷结构一旦不兼容就加一，对端看到不认识的版本必须整体拒绝，
/// 而不是「尽量解析」——半解析的同步结果比不同步更糟。
pub const SYNC_PROTOCOL: u32 = 1;

/// 一台参与同步的设备。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceInfo {
    /// 设备本地生成的稳定 id（uuid）。
    pub id: String,
    /// 显示名，例如「书房电脑」「Pixel 8」。
    pub name: String,
    /// `pc` | `android`。
    pub kind: String,
    /// 配对令牌的 SHA-256（hex）。本机自己的记录不带令牌。
    #[serde(default)]
    pub token_hash: Option<String>,
    pub paired_at: i64,
    #[serde(default)]
    pub last_seen_at: Option<i64>,
}

impl DeviceInfo {
    pub fn new(name: impl Into<String>, kind: impl Into<String>) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: name.into(),
            kind: kind.into(),
            token_hash: None,
            paired_at: chrono::Local::now().timestamp(),
            last_seen_at: None,
        }
    }

    /// 令牌哈希：落盘只存它，令牌原文只在配对时返回一次。
    pub fn hash_token(token: &str) -> String {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        h.update(token.as_bytes());
        h.finalize().iter().map(|b| format!("{b:02x}")).collect()
    }
}

/// 删除标记：防止已删除的账号被对端同步回生。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tombstone {
    pub account_id: String,
    pub deleted_at: i64,
    /// 执行删除的设备 id。
    pub device_id: String,
}

/// 双端同步载荷。
///
/// **硬约束：这里没有、也不允许出现凭据字段。**
/// 凭据（令牌 / cookie / 设备标识）只留在执行端的加密仓里，
/// 同步只搬「账号是什么、积分多少、发生过什么」。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncPayload {
    pub protocol: u32,
    pub from_device: String,
    pub from_name: String,
    #[serde(default = "default_kind")]
    pub from_kind: String,
    pub sent_at: i64,
    /// 增量起点：只带此时间之后的快照/活动；0 表示全量。
    #[serde(default)]
    pub since: i64,
    #[serde(default)]
    pub accounts: Vec<Account>,
    #[serde(default)]
    pub snapshots: Vec<VendorSnapshot>,
    #[serde(default)]
    pub events: Vec<ActivityEvent>,
    #[serde(default)]
    pub tombstones: Vec<Tombstone>,
    /// 执行端本机持有凭据的账号 id。只用于对端展示「能不能签」，不含凭据本身。
    #[serde(default)]
    pub credential_ids: Vec<String>,
    /// 对端的下一次自动签到时刻（epoch 秒）。
    #[serde(default)]
    pub next_run_at: Option<i64>,
    /// 对端本月获得的积分合计（官方明细聚合；官方缺失的账号已回退签到）。
    ///
    /// 手机端算不出来（本地只有增量事件），所以由执行端直接给结果；
    /// 旧版对端不带这个字段时保持 `None`，界面显示「—」而不是假的 0。
    #[serde(default)]
    pub claimed_this_month: Option<f64>,
    /// 对端今日获得（官方明细聚合；官方缺失的账号已回退签到）。
    #[serde(default)]
    pub today_gained: Option<f64>,
    /// 对端今日消耗（只认官方明细）。
    #[serde(default)]
    pub today_spent: Option<f64>,
    /// 对端 KPI 口径来源：`usage` / `checkin` / `none`。
    #[serde(default)]
    pub flow_source: Option<String>,
}

fn default_kind() -> String {
    "pc".into()
}

impl SyncPayload {
    pub fn new(device: &DeviceInfo, since: i64) -> Self {
        Self {
            protocol: SYNC_PROTOCOL,
            from_device: device.id.clone(),
            from_name: device.name.clone(),
            from_kind: device.kind.clone(),
            sent_at: chrono::Local::now().timestamp(),
            since,
            accounts: Vec::new(),
            snapshots: Vec::new(),
            events: Vec::new(),
            tombstones: Vec::new(),
            credential_ids: Vec::new(),
            next_run_at: None,
            claimed_this_month: None,
            today_gained: None,
            today_spent: None,
            flow_source: None,
        }
    }
}

/// 一次合并的结果，直接展示给用户。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MergeReport {
    pub accounts_added: usize,
    pub accounts_updated: usize,
    pub accounts_removed: usize,
    pub snapshots_added: usize,
    pub events_added: usize,
    /// 无法自动合并、需要用户手动处理的说明。
    #[serde(default)]
    pub conflicts: Vec<String>,
}

impl MergeReport {
    pub fn is_noop(&self) -> bool {
        self.accounts_added == 0
            && self.accounts_updated == 0
            && self.accounts_removed == 0
            && self.snapshots_added == 0
            && self.events_added == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vendor_roundtrip() {
        for v in Vendor::ALL {
            let json = serde_json::to_string(&v).unwrap();
            // 落盘值必须与 id() 完全一致，否则「文档写的 id」和「文件里的值」会分叉。
            assert_eq!(json, format!("\"{}\"", v.id()));
            let back: Vendor = serde_json::from_str(&json).unwrap();
            assert_eq!(v, back);
            assert_eq!(Vendor::parse(v.id()), Some(v));
        }
    }

    /// 老 `accounts.json` 没有昵称/来源/自定义名三个字段，必须能按默认值读回，
    /// 否则升级后用户的账号列表会直接读不出来。
    #[test]
    fn account_json_without_new_fields_uses_defaults() {
        let a = Account::new(Vendor::WorkBuddy, "旧记录", "hint");
        let mut v = serde_json::to_value(&a).unwrap();
        let obj = v.as_object_mut().unwrap();
        obj.remove("nickname");
        obj.remove("label_custom");
        obj.remove("source");
        let back: Account = serde_json::from_value(v).unwrap();
        assert_eq!(back.label, "旧记录");
        assert_eq!(back.nickname, None);
        assert!(!back.label_custom);
        assert_eq!(back.source, None);
    }

    #[test]
    fn credential_debug_masks_secrets() {
        let c = Credential::from_refresh_token("abcdefghijklmnopqrstuvwxyz");
        let s = format!("{c:?}");
        assert!(!s.contains("abcdefghijklmnopqrstuvwxyz"));
        assert!(s.contains("abcdef"));
    }

    #[test]
    fn default_time_follows_refresh_window() {
        assert_eq!(Vendor::QoderCn.default_checkin_time(), (10, 10));
        assert_eq!(Vendor::WorkBuddy.default_checkin_time(), (0, 10));
        assert_eq!(Vendor::HuaweiCodeArts.default_checkin_time(), (0, 10));
        assert_eq!(Vendor::HuaweiCodeArts.id(), "huawei-codedao");
        assert_eq!(Vendor::HuaweiCodeArts.display(), "华为云码道");
        assert_eq!(Vendor::parse("CodeArts"), Some(Vendor::HuaweiCodeArts));
        assert_eq!(Vendor::DoubaoWork.id(), "doubao-work");
        assert_eq!(Vendor::DoubaoWork.display(), "豆包工作");
        assert_eq!(Vendor::DoubaoWork.default_checkin_time(), (0, 10));
        assert_eq!(Vendor::parse("DoubaoWork"), Some(Vendor::DoubaoWork));
        assert!(!Vendor::DoubaoWork.has_travel());
    }

    /// 新平台的凭据字段不能把老数据读坏：没有 AK/SK 的旧凭据照常可用。
    #[test]
    fn credential_auth_material_detects_iam_credentials() {
        let old = Credential::from_access_token("token");
        assert!(old.has_auth());
        let iam = Credential {
            access_key: Some("ak".into()),
            secret_key: Some("sk".into()),
            security_token: Some("st".into()),
            ..Default::default()
        };
        assert!(iam.has_auth());
        assert!(!Credential::default().has_auth());
    }
}
