//! 平台适配层。
//!
//! 每个平台一个实现，对外只暴露 [`Provider`] 这一组动作：
//! 刷新令牌 → 查状态 → 领签到 → 查/推进附加活动。
//!
//! 协作约定：
//! - 适配器**不改**账号元数据，只读 `Account`、按需修改 `Credential`（令牌轮换）；
//! - 适配器**不落盘**，持久化交给引擎；
//! - 所有错误向上抛 [`ph_core::Error`]，由引擎决定是否重试。

pub mod client_crypto;
pub mod http;
pub mod identity;
pub mod local_import;
pub mod oauth;
pub mod qoder;
pub mod trae;
pub mod wb_auth;
pub mod workbuddy;

use async_trait::async_trait;
use ph_core::{
    Account, BlindBoxOutcome, BuddyQuota, CheckinOutcome, Credential, Result, TravelSnapshot,
    UsageItem, UsagePage, Vendor, VendorSnapshot,
};

/// 派猫猫旅行的动作选择。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TravelAction {
    /// 只查状态，不动。
    Status,
    /// 完整闭环：能领就领，空闲就派。
    Auto,
    /// 只领取（已到达时）。
    ClaimOnly,
    /// 只派出（空闲时）。
    DepartOnly,
}

/// 平台能力声明。界面要据此决定显不显示按钮，
/// 不能靠 `if vendor == WorkBuddy` 到处散落判断。
#[derive(Debug, Clone, Copy)]
pub struct Capabilities {
    pub checkin: bool,
    pub travel: bool,
    pub balance: bool,
    pub token_refresh: bool,
    /// 是否能读取官方积分明细（消耗流水）。不能时界面退回本机签到记录。
    pub usage: bool,
    /// 该适配是否经过实机验证。
    pub verified: bool,
}

#[async_trait]
pub trait Provider: Send + Sync {
    fn vendor(&self) -> Vendor;

    fn capabilities(&self) -> Capabilities;

    /// 用长效令牌换新的接口令牌；若无长效令牌则什么都不做。
    /// 实现方负责把轮换后的新令牌写回 `cred`。
    async fn refresh(&self, cred: &mut Credential) -> Result<()>;

    /// 查积分余额与今日签到状态。
    async fn snapshot(&self, account: &Account, cred: &Credential) -> Result<VendorSnapshot>;

    /// 解析平台侧用户 id，用于导入去重。
    ///
    /// 浏览器授权会直接下发 `user_id`；本机导入 / 手动令牌拿到的凭据没有这个字段时，
    /// 由适配器自己想办法问平台（Qoder 走 userinfo）。默认「不认识」返回 `None`。
    async fn identity(&self, _cred: &Credential) -> Result<Option<String>> {
        Ok(None)
    }

    /// 平台昵称，用于给账号起个默认名字（例如 WorkBuddy 的「毅One」）。
    ///
    /// 拿不到不是错误：界面会退回「平台名 + 账号」。默认实现返回 `None`。
    async fn nickname(&self, _cred: &Credential) -> Result<Option<String>> {
        Ok(None)
    }

    /// 执行签到。
    async fn checkin(&self, account: &Account, cred: &Credential) -> Result<CheckinOutcome>;

    /// 当前凭据是否具备读取官方明细的条件。
    ///
    /// 默认看 `capabilities().usage`。Trae 的明细走网页接口，必须先在软件内登录
    /// 网页拿到会话 Cookie；此时返回 false，引擎会直接走本机兜底，不白跑失败请求。
    fn usage_ready(&self, _cred: &Credential) -> bool {
        self.capabilities().usage
    }

    /// 官方「获得」流水是否可信地覆盖当前区间。
    ///
    /// Qoder 的消耗接口只需令牌，但官方发放要网页登录态；未登录时
    /// `usage_grants` 只能返回空，这个空结果不能拿去覆盖已有的官方获得。
    /// 默认 true：WorkBuddy 的积分包、Trae 的网页发放都随明细能力一起可用。
    fn usage_grants_ready(&self, _cred: &Credential) -> bool {
        true
    }

    /// 平台单页最多返回多少条官方明细。
    ///
    /// 引擎按这个值请求首页并估算总页数，避免给 Trae 传 200（会被平台改成 50，
    /// 页面估算就跟着失准）。默认 200。
    fn usage_page_size(&self) -> u32 {
        200
    }

    /// 读取官方积分明细（按平台分页）。
    ///
    /// 默认「该平台还没有接入明细」：引擎会用本机签到记录兜底，
    /// 而不是把接口缺失包装成一个网络错误。
    async fn usage_page(
        &self,
        _account: &Account,
        _cred: &Credential,
        _from: chrono::NaiveDate,
        _to: chrono::NaiveDate,
        _page: u32,
        _page_size: u32,
    ) -> Result<UsagePage> {
        Err(ph_core::Error::Unsupported(
            "该平台还没有接入官方积分明细".to_string(),
        ))
    }

    /// 读取官方「获得」流水（积分发放 / 奖励）。
    ///
    /// 默认没有：大多数平台的明细接口只返回消耗，获得行由本机签到补齐。
    /// 平台有官方发放记录时（目前是 Trae 的积分包）实现这个方法。
    async fn usage_grants(
        &self,
        _account: &Account,
        _cred: &Credential,
        _from: chrono::NaiveDate,
        _to: chrono::NaiveDate,
    ) -> Result<Vec<UsageItem>> {
        Ok(Vec::new())
    }

    /// 附加活动（目前只有 WorkBuddy 的派猫猫旅行）。
    async fn travel(
        &self,
        _account: &Account,
        _cred: &Credential,
        _action: TravelAction,
        _location_id: Option<u32>,
    ) -> Result<TravelSnapshot> {
        Err(ph_core::Error::Unsupported(
            "该平台没有附加活动".to_string(),
        ))
    }

    /// 成长中心能量盲盒的额度（当前能量、单次成本、可开次数）。
    ///
    /// 默认没有这个能力；WorkBuddy 走成长中心接口。
    async fn buddy_quota(&self, _account: &Account, _cred: &Credential) -> Result<BuddyQuota> {
        Err(ph_core::Error::Unsupported(
            "该平台没有能量盲盒".to_string(),
        ))
    }

    /// 开启一次能量盲盒。
    async fn open_blindbox(
        &self,
        _account: &Account,
        _cred: &Credential,
        _count: u32,
    ) -> Result<BlindBoxOutcome> {
        Err(ph_core::Error::Unsupported(
            "该平台没有能量盲盒".to_string(),
        ))
    }
}

/// 按平台取适配器。返回 `Box<dyn Provider>`，调用方无需知道具体类型。
pub fn provider_for(vendor: Vendor) -> Box<dyn Provider> {
    match vendor {
        Vendor::WorkBuddy => Box::new(workbuddy::WorkBuddyProvider::new()),
        Vendor::TraeCn => Box::new(trae::TraeCnProvider::new()),
        Vendor::QoderCn => Box::new(qoder::QoderCnProvider::new()),
    }
}

/// 全部平台的适配器清单（用于「能力矩阵」展示与自检）。
pub fn all_capabilities() -> Vec<(Vendor, Capabilities)> {
    Vendor::ALL
        .iter()
        .map(|v| (*v, provider_for(*v).capabilities()))
        .collect()
}
