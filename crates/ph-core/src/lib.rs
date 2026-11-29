//! PointHub 核心领域模型。
//!
//! 这一层只放「是什么」，不放「怎么做」：
//! 平台枚举、账号、凭据、快照、签到结果、调度规则、错误类型。
//! 任何网络请求、文件读写、加密都不得出现在这里。

pub mod error;
pub mod model;
pub mod schedule;
pub mod settings;

pub use error::{Error, Result};
pub use model::{
    Account, ActivityEvent, BlindBoxOutcome, BuddyQuota, CheckinOutcome, CheckinStatus, Credential,
    DeviceInfo, MergeReport, SyncPayload, Tombstone, TravelSnapshot, TravelState, UsageCache,
    UsageDay, UsageItem, UsagePage, UsageRowsCache, UsageRowsEntry, Vendor, VendorSnapshot,
    SYNC_PROTOCOL, USAGE_CACHE_VERSION,
};
pub use schedule::AccountSchedule;
pub use settings::{
    AppMode, PlatformSchedule, Settings, UpdateSettings, UpdateSource, MAX_SPREAD_MINUTES,
};

/// 当前程序版本，取自 Cargo.toml，避免手写漂移。
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// 数据目录下的固定文件名，集中声明，避免各处硬编码漂移。
pub mod files {
    pub const ACCOUNTS: &str = "accounts.json";
    pub const SETTINGS: &str = "settings.json";
    pub const VAULT: &str = "vault.bin";
    pub const HISTORY: &str = "history.jsonl";
    pub const EVENTS: &str = "events.jsonl";
    /// 官方积分明细的每日汇总缓存（只有金额与日期，不含令牌）。
    pub const USAGE_CACHE: &str = "usage-cache.json";
    /// 明细页的逐行缓存（按账号 + 日期区间），用于秒开与后台刷新。
    pub const USAGE_ROWS: &str = "usage-rows.json";
    pub const LOGS_DIR: &str = "logs";
    /// 本机身份（设备 id / 显示名）。
    pub const DEVICE: &str = "device.json";
    /// 已配对设备（含令牌哈希）。
    pub const DEVICES: &str = "devices.json";
    /// 账号删除标记。
    pub const TOMBSTONES: &str = "tombstones.json";
    /// 客户端（手机）保存的配对信息。
    pub const CLIENT: &str = "client.json";
    /// 下载的更新安装包。
    pub const UPDATES_DIR: &str = "updates";
}
