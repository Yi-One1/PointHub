use crate::model::Vendor;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// 运行模式。
///
/// 桌面端固定按 `Local` 处理；安卓端可选「本机独立账号」或「连接电脑」。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AppMode {
    /// 账号与凭据都在本机，签到由本机执行。
    Local,
    /// 只做电脑的遥控器：账号、凭据、签到都在电脑上。
    Remote,
}

impl Default for AppMode {
    fn default() -> Self {
        AppMode::Local
    }
}

/// 界面主题。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    Light,
    Dark,
    /// 跟随系统。
    System,
}

impl Default for ThemeMode {
    fn default() -> Self {
        ThemeMode::System
    }
}

/// 悬浮球设置。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BallSettings {
    pub enabled: bool,
    /// 屏幕坐标；None 时由程序放到右上角。
    #[serde(default)]
    pub x: Option<i32>,
    #[serde(default)]
    pub y: Option<i32>,
    /// 直径（逻辑像素）。
    #[serde(default = "default_ball_size")]
    pub size: u32,
    /// 不透明度 0.3~1.0。
    #[serde(default = "default_opacity")]
    pub opacity: f32,
    /// 球面显示的内容：总积分 / 今日待签数。
    #[serde(default)]
    pub show: BallContent,
    /// 球面绑定哪个账号；None 表示「全部合计」。
    ///
    /// 用账号 id 而不是别名：别名可改，id 不会漂。
    #[serde(default)]
    pub selected: Option<String>,
    /// 悬浮造型。当前只有能量胶囊；嫩芽灵宠 / 积分小管家 / 能量星环留待后续接入。
    #[serde(default)]
    pub skin: BallSkin,
    /// 左键单击悬浮胶囊的动作：无操作 / 展开收起卡片（默认） / 打开软件界面。
    #[serde(default = "default_ball_single_click")]
    pub single_click: BallAction,
    /// 左键双击悬浮胶囊的动作：无操作 / 展开收起卡片 / 打开软件界面（默认打开）。
    #[serde(default = "default_ball_double_click")]
    pub double_click: BallAction,
}

/// 悬浮胶囊左键单击 / 双击的动作。
///
/// 与托盘的 `TrayAction` 分开：悬浮胶囊多了「展开/收起卡片」这一项。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BallAction {
    /// 不做任何事。
    #[default]
    None,
    /// 展开账户卡片；卡片已展开时再次触发则收起。
    Toggle,
    /// 打开软件界面（恢复上次隐藏到托盘时所在的页面）。
    Open,
}

fn default_ball_single_click() -> BallAction {
    BallAction::Toggle
}

fn default_ball_double_click() -> BallAction {
    BallAction::Open
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BallSkin {
    Capsule,
}

impl Default for BallSkin {
    fn default() -> Self {
        BallSkin::Capsule
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BallContent {
    TotalCredits,
    PendingCount,
}

impl Default for BallContent {
    fn default() -> Self {
        BallContent::TotalCredits
    }
}

fn default_ball_size() -> u32 {
    72
}
fn default_opacity() -> f32 {
    0.92
}

impl Default for BallSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            x: None,
            y: None,
            size: default_ball_size(),
            opacity: default_opacity(),
            show: BallContent::TotalCredits,
            selected: None,
            skin: BallSkin::Capsule,
            single_click: default_ball_single_click(),
            double_click: default_ball_double_click(),
        }
    }
}

/// 局域网互通设置。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncSettings {
    pub enabled: bool,
    /// 监听端口，0 表示由系统分配。
    #[serde(default = "default_port")]
    pub port: u16,
    /// 是否允许手机端触发签到（关闭后手机只能看）。
    #[serde(default = "default_true")]
    pub allow_remote_checkin: bool,
}

fn default_port() -> u16 {
    47821
}
fn default_true() -> bool {
    true
}

fn default_auto_balance_refresh_secs() -> u32 {
    60
}

fn default_auto_usage_refresh_secs() -> u32 {
    30 * 60
}

impl Default for SyncSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            port: default_port(),
            allow_remote_checkin: true,
        }
    }
}

/// 更新来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateSource {
    /// 直连 GitHub Releases。
    Github,
    /// 走镜像前缀（拼在 GitHub 地址前面）。
    Mirror,
}

impl Default for UpdateSource {
    fn default() -> Self {
        UpdateSource::Github
    }
}

/// 自动更新设置。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateSettings {
    /// 启动时自动检查（只提示，不自动装）。
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub source: UpdateSource,
    /// 镜像前缀，例如 `https://ghfast.top/`；会拼在完整 GitHub 地址前面。
    #[serde(default = "default_mirror")]
    pub mirror: String,
}

/// 默认镜像前缀。用户切到「镜像」时直接可用，不必先填地址。
pub fn default_mirror() -> String {
    "https://ghfast.top/".to_string()
}

/// 托盘左键在某种点击次数下执行的动作。
///
/// 单击与双击各自独立配置：无操作 / 打开软件界面。
/// 默认「单击无操作、双击打开软件界面」，与 Windows 托盘惯例一致，单击误触不会弹窗。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrayAction {
    /// 不做任何事（默认）。
    #[default]
    None,
    /// 打开软件界面（恢复上次隐藏到托盘时所在的页面）。
    Open,
}

/// 旧版 `tray_click` 字段（single / double），只用于升级时迁移，不再写出。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LegacyTrayClick {
    Single,
    Double,
}

fn default_tray_double_click() -> TrayAction {
    TrayAction::Open
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            source: UpdateSource::Github,
            mirror: default_mirror(),
        }
    }
}

/// 错峰窗口的上限（分钟）。
///
/// 窗口只是「同平台多账号互相避开」用的，超过半小时就没有意义了；
/// 老设置里写进更大的值也按这个上限收敛，避免某个账号被推到下一个整点。
pub const MAX_SPREAD_MINUTES: u8 = 30;

/// 一个平台的自动签到时间设置。
///
/// 账号自身不再保存可编辑的时间：时间 = 平台基准 + 同平台序号错峰。
/// 用户改这里，该平台所有账号一起重算（见 `ph-engine::Engine::reconcile_schedules`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlatformSchedule {
    pub vendor: Vendor,
    pub hour: u8,
    pub minute: u8,
    /// 同平台多账号错开的总窗口（分钟）。0 = 不错开、不浮动。
    #[serde(default = "default_spread")]
    pub spread_minutes: u8,
}

fn default_spread() -> u8 {
    5
}

impl PlatformSchedule {
    /// 平台默认值：时刻取平台的额度刷新时间，窗口给 5 分钟。
    pub fn default_for(v: Vendor) -> Self {
        let (hour, minute) = v.default_checkin_time();
        Self {
            vendor: v,
            hour,
            minute,
            spread_minutes: default_spread(),
        }
    }

    pub fn hhmm(&self) -> String {
        format!("{:02}:{:02}", self.hour, self.minute)
    }
}

/// 全局设置。整体落盘为 `settings.json`。
///
/// 注意：数据目录本身不在这里——它由 `ph-store` 的定位逻辑决定，
/// 否则会出现「改目录后设置文件找不到」的循环依赖。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    /// 本机模式 / 远程模式（安卓端用；桌面端忽略）。
    #[serde(default)]
    pub mode: AppMode,
    #[serde(default)]
    pub theme: ThemeMode,
    /// 开机自启（默认开：这个程序的用处就是「开机后自动签到」，
    /// 装完不生效才是意外）。
    #[serde(default = "default_true")]
    pub autostart: bool,
    /// 开机自启启动时不显示主窗口，只留托盘图标（默认开）。
    ///
    /// **只对开机自启那一次生效**：手动双击图标必须显示窗口，否则用户点了却什么
    /// 都没发生，只会以为程序没启动。判定见 `launch_without_window`。
    #[serde(default = "default_true")]
    pub startup_minimized: bool,
    /// 左键单击托盘图标的动作：无操作 / 打开软件界面（默认无操作）。
    #[serde(default)]
    pub tray_single_click: TrayAction,
    /// 左键双击托盘图标的动作：无操作 / 打开软件界面（默认打开软件界面）。
    #[serde(default = "default_tray_double_click")]
    pub tray_double_click: TrayAction,
    /// 旧版「托盘左键动作」字段，仅用于升级迁移，不再序列化。
    #[serde(default, skip_serializing, rename = "tray_click")]
    pub legacy_tray_click: Option<LegacyTrayClick>,
    /// 关闭窗口时隐藏到托盘（false = 退出程序）。
    #[serde(default = "default_true")]
    pub minimize_to_tray: bool,
    /// 签到完成后发系统通知。
    #[serde(default = "default_true")]
    pub notify_on_checkin: bool,
    /// 失败时也发通知。
    #[serde(default = "default_true")]
    pub notify_on_failure: bool,
    #[serde(default)]
    pub ball: BallSettings,
    #[serde(default)]
    pub sync: SyncSettings,
    /// 全局调度开关。
    #[serde(default = "default_true")]
    pub scheduler_enabled: bool,
    /// 错过当天窗口后，启动时是否补签。
    #[serde(default = "default_true")]
    pub catch_up_missed: bool,
    /// 积分余额自动刷新开关（默认开；与明细刷新分开控制，D63）。
    #[serde(default = "default_true")]
    pub auto_balance_refresh_enabled: bool,
    /// 积分余额自动刷新间隔（秒）：界面提供 30 / 60 / 300 / 600（默认 60）。
    #[serde(default = "default_auto_balance_refresh_secs")]
    pub auto_balance_refresh_secs: u32,
    /// 积分明细自动刷新开关（默认开；与余额刷新分开控制，D63）。
    #[serde(default = "default_true")]
    pub auto_usage_refresh_enabled: bool,
    /// 积分明细自动刷新间隔（秒）：界面提供 600 / 1800 / 3600 / 7200（默认 1800）。
    #[serde(default = "default_auto_usage_refresh_secs")]
    pub auto_usage_refresh_secs: u32,
    /// 旧版耦合的「积分与明细自动刷新间隔（分钟）」，仅用于升级迁移，不再序列化。
    #[serde(default, skip_serializing, rename = "auto_refresh_minutes")]
    pub legacy_auto_refresh_minutes: Option<u32>,
    /// 自动更新。
    #[serde(default)]
    pub update: UpdateSettings,
    /// 各平台的自动签到时间。老 `settings.json` 没有这一段，
    /// 读取后由 `ensure_platform_schedules()` 补齐。
    #[serde(default)]
    pub platform_schedules: Vec<PlatformSchedule>,
    /// 平台的显示顺序（vendor id）。缺项 / 非法项由 `ordered_vendors()` 收敛。
    #[serde(default)]
    pub platform_order: Vec<String>,
    /// 每个平台内的账号显示顺序：vendor id -> 账号 id 列表。
    /// 不在列表里的账号（新导入）自动追加到该平台末尾。
    #[serde(default)]
    pub account_order: BTreeMap<String, Vec<String>>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            mode: AppMode::default(),
            theme: ThemeMode::default(),
            autostart: true,
            startup_minimized: true,
            tray_single_click: TrayAction::None,
            tray_double_click: TrayAction::Open,
            legacy_tray_click: None,
            minimize_to_tray: true,
            notify_on_checkin: true,
            notify_on_failure: true,
            ball: BallSettings::default(),
            sync: SyncSettings::default(),
            scheduler_enabled: true,
            catch_up_missed: true,
            auto_balance_refresh_enabled: true,
            auto_balance_refresh_secs: default_auto_balance_refresh_secs(),
            auto_usage_refresh_enabled: true,
            auto_usage_refresh_secs: default_auto_usage_refresh_secs(),
            legacy_auto_refresh_minutes: None,
            update: UpdateSettings::default(),
            platform_schedules: Vendor::ALL
                .iter()
                .map(|v| PlatformSchedule::default_for(*v))
                .collect(),
            platform_order: Vec::new(),
            account_order: BTreeMap::new(),
        }
    }
}

impl Settings {
    /// 这次启动要不要「不显示主窗口」。
    ///
    /// 只有**开机自启**那一次才可能静默：手动双击图标时无论设置如何都要出窗口，
    /// 否则用户点完什么都没发生，只会以为程序坏了。
    pub fn launch_without_window(&self, autostart_launch: bool) -> bool {
        autostart_launch && self.startup_minimized
    }

    /// 把旧版单一的 `tray_click` 迁移成单击 / 双击两项；返回是否有改动。
    ///
    /// 老的 `single` → 单击打开、双击无操作；老的 `double` → 单击无操作、双击打开。
    pub fn migrate_legacy_tray_click(&mut self) -> bool {
        match self.legacy_tray_click.take() {
            Some(LegacyTrayClick::Single) => {
                self.tray_single_click = TrayAction::Open;
                self.tray_double_click = TrayAction::None;
                true
            }
            Some(LegacyTrayClick::Double) => {
                self.tray_single_click = TrayAction::None;
                self.tray_double_click = TrayAction::Open;
                true
            }
            None => false,
        }
    }

    /// 把旧版耦合的 `auto_refresh_minutes` 迁移到余额 / 明细两项；返回是否有改动。
    ///
    /// 旧值 0 表示用户主动关闭，迁移为两项都关闭；其它旧值无法一一对应到新档位，
    /// 直接采用新的默认间隔（余额 1 分钟 / 明细 30 分钟），只把旧字段清掉。
    pub fn migrate_legacy_auto_refresh(&mut self) -> bool {
        match self.legacy_auto_refresh_minutes.take() {
            Some(0) => {
                self.auto_balance_refresh_enabled = false;
                self.auto_usage_refresh_enabled = false;
                true
            }
            Some(_) => true,
            None => false,
        }
    }

    /// 为 `Vendor::ALL` 中缺失的平台补默认值，并去掉重复项。
    ///
    /// 归一化成「按 `Vendor::ALL` 顺序、每平台一条」：界面照这个顺序渲染，
    /// 用户不用面对一个乱序或带重复行的列表。返回是否有改动（调用方据此回写）。
    pub fn ensure_platform_schedules(&mut self) -> bool {
        let mut next: Vec<PlatformSchedule> = Vec::with_capacity(Vendor::ALL.len());
        for v in Vendor::ALL {
            // 同平台只留第一条：后来的重复行是历史数据，不该在界面上叠出来。
            let mut found = self
                .platform_schedules
                .iter()
                .find(|p| p.vendor == v)
                .cloned()
                .unwrap_or_else(|| PlatformSchedule::default_for(v));
            // 超限值在归一化时就收敛掉：否则界面拿到 99 显示在 max=30 的框里，
            // 用户既改不动也想不通，而账号实际时间又是按 30 算的。
            if found.spread_minutes > MAX_SPREAD_MINUTES {
                found.spread_minutes = MAX_SPREAD_MINUTES;
            }
            next.push(found);
        }
        if next == self.platform_schedules {
            return false;
        }
        self.platform_schedules = next;
        true
    }

    /// 取某平台的签到时间设置；缺失时回落到平台默认值。
    ///
    /// 窗口在这里也收敛到 30 分钟：即使调用方没先跑 `ensure_platform_schedules()`
    /// 也不会拿到超限的值；`ensure` 会把超限的值就地改掉并落盘。
    pub fn platform_schedule(&self, v: Vendor) -> PlatformSchedule {
        let mut p = self
            .platform_schedules
            .iter()
            .find(|p| p.vendor == v)
            .cloned()
            .unwrap_or_else(|| PlatformSchedule::default_for(v));
        if p.spread_minutes > MAX_SPREAD_MINUTES {
            p.spread_minutes = MAX_SPREAD_MINUTES;
        }
        p
    }

    /// 平台显示顺序：用户排过的在前，没排过的按 `Vendor::ALL` 顺序补在后面。
    ///
    /// 非法 id 与重复项在这里就丢掉，调用方（界面 / 状态构建）不需要再防御。
    pub fn ordered_vendors(&self) -> Vec<Vendor> {
        let mut out: Vec<Vendor> = Vec::with_capacity(Vendor::ALL.len());
        for raw in &self.platform_order {
            let Some(v) = Vendor::parse(raw) else { continue };
            if !out.contains(&v) {
                out.push(v);
            }
        }
        for v in Vendor::ALL {
            if !out.contains(&v) {
                out.push(v);
            }
        }
        out
    }

    /// 某平台内的账号排序位置；不在用户顺序里的返回 `usize::MAX`（排最后）。
    pub fn account_rank(&self, vendor: Vendor, account_id: &str) -> usize {
        self.account_order
            .get(vendor.id())
            .and_then(|ids| ids.iter().position(|id| id == account_id))
            .unwrap_or(usize::MAX)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_tolerate_partial_json() {
        // 老版本 settings.json 缺字段时不能直接崩，必须能补默认值。
        let s: Settings = serde_json::from_str(r#"{"theme":"dark"}"#).unwrap();
        assert_eq!(s.theme, ThemeMode::Dark);
        assert!(s.ball.enabled);
        assert_eq!(s.ball.skin, BallSkin::Capsule, "老配置缺 skin 时默认能量胶囊");
        assert_eq!(
            s.ball.single_click,
            BallAction::Toggle,
            "老配置缺单击动作时默认展开/收起卡片"
        );
        assert_eq!(
            s.ball.double_click,
            BallAction::Open,
            "老配置缺双击动作时默认打开软件界面"
        );
        assert_eq!(s.sync.port, 47821);
        // 老设置里没有 update 段，也要能补出默认值
        assert!(s.update.enabled);
        assert_eq!(s.update.source, UpdateSource::Github);
        assert_eq!(s.update.mirror, "https://ghfast.top/");
    }

    #[test]
    fn startup_settings_default_to_autostart_minimized_and_double_click() {
        // 默认值：开机自启开、开机那次静默进托盘、左键单击无操作、双击打开软件界面。
        let s = Settings::default();
        assert!(s.autostart, "开机自启默认应为开");
        assert!(s.startup_minimized, "启动时最小化默认应为开");
        assert_eq!(s.tray_single_click, TrayAction::None, "默认下单击不该开窗");
        assert_eq!(s.tray_double_click, TrayAction::Open, "默认下双击应打开软件界面");
    }

    #[test]
    fn missing_fields_fall_back_to_the_new_defaults() {
        // 老 settings.json 没有这几个字段时也必须读到新默认，而不是旧行为：
        // 否则「新装」和「升级」两套默认值，界面和实际行为会对不上。
        let s: Settings = serde_json::from_str(r#"{"theme":"dark"}"#).unwrap();
        assert!(s.autostart);
        assert!(s.startup_minimized);
        assert_eq!(s.tray_single_click, TrayAction::None);
        assert_eq!(s.tray_double_click, TrayAction::Open);
    }

    #[test]
    fn explicit_old_values_still_win() {
        // 默认值只补「没写过」的字段；用户显式关掉的不能被默认值改回来。
        let mut s: Settings = serde_json::from_str(
            r#"{"autostart":false,"startup_minimized":false,"tray_click":"single"}"#,
        )
        .unwrap();
        assert!(!s.autostart);
        assert!(!s.startup_minimized);
        assert!(s.migrate_legacy_tray_click(), "旧 tray_click 应被迁移");
        assert_eq!(s.tray_single_click, TrayAction::Open, "老的 single 迁移为单击打开");
        assert_eq!(s.tray_double_click, TrayAction::None, "老的 single 下双击不再重复触发");
    }

    #[test]
    fn legacy_tray_click_migrates_to_two_independent_actions() {
        let mut old_double: Settings =
            serde_json::from_str(r#"{"tray_click":"double"}"#).unwrap();
        assert!(old_double.migrate_legacy_tray_click());
        assert_eq!(old_double.tray_single_click, TrayAction::None);
        assert_eq!(old_double.tray_double_click, TrayAction::Open);
        assert!(!old_double.migrate_legacy_tray_click(), "迁移后不应再次报告改动");

        // 新字段已经存在的配置不会被迁移覆盖（legacy 已空）。
        let modern: Settings = serde_json::from_str(
            r#"{"tray_single_click":"open","tray_double_click":"none"}"#,
        )
        .unwrap();
        assert_eq!(modern.tray_single_click, TrayAction::Open);
        assert_eq!(modern.tray_double_click, TrayAction::None);
        assert!(modern.legacy_tray_click.is_none());
    }

    #[test]
    fn startup_hidden_only_applies_to_autostart_launch() {
        let mut s = Settings::default();
        assert!(
            s.launch_without_window(true),
            "默认全开：开机自启那次应静默进托盘"
        );
        assert!(
            !s.launch_without_window(false),
            "手动打开必须显示窗口，否则用户会以为程序没启动"
        );

        s.startup_minimized = false;
        assert!(!s.launch_without_window(true), "关掉开关后自启也要出窗口");
    }

    #[test]
    fn tray_actions_round_trip_as_lowercase() {
        // 界面按 "none" / "open" 传值；字段缺失时回落 单击无操作 / 双击打开。
        let s: Settings = serde_json::from_str(
            r#"{"tray_single_click":"open","tray_double_click":"none"}"#,
        )
        .unwrap();
        assert_eq!(s.tray_single_click, TrayAction::Open);
        assert_eq!(s.tray_double_click, TrayAction::None);

        let back = serde_json::to_string(&Settings {
            tray_single_click: TrayAction::Open,
            tray_double_click: TrayAction::None,
            ..Settings::default()
        })
        .unwrap();
        assert!(back.contains(r#""tray_single_click":"open""#), "{back}");
        assert!(back.contains(r#""tray_double_click":"none""#), "{back}");
        assert!(!back.contains(r#""tray_click""#), "旧字段不应再写出");

        // 默认值写出去是 none / open，前端拿到就能直接选中对应项。
        let default_json = serde_json::to_string(&Settings::default()).unwrap();
        assert!(
            default_json.contains(r#""tray_single_click":"none""#),
            "{default_json}"
        );
        assert!(
            default_json.contains(r#""tray_double_click":"open""#),
            "{default_json}"
        );
    }

    #[test]
    fn ball_click_actions_round_trip_as_lowercase() {
        let d = BallSettings::default();
        assert_eq!(d.single_click, BallAction::Toggle, "单击默认展开/收起卡片");
        assert_eq!(d.double_click, BallAction::Open, "双击默认打开软件界面");

        let old: BallSettings = serde_json::from_str(r#"{"enabled":true}"#).unwrap();
        assert_eq!(old.single_click, BallAction::Toggle);
        assert_eq!(old.double_click, BallAction::Open);

        let custom: BallSettings = serde_json::from_str(
            r#"{"enabled":true,"single_click":"none","double_click":"toggle"}"#,
        )
        .unwrap();
        assert_eq!(custom.single_click, BallAction::None);
        assert_eq!(custom.double_click, BallAction::Toggle);

        let back = serde_json::to_string(&custom).unwrap();
        assert!(back.contains(r#""single_click":"none""#), "{back}");
        assert!(back.contains(r#""double_click":"toggle""#), "{back}");
        let default_json = serde_json::to_string(&d).unwrap();
        assert!(
            default_json.contains(r#""single_click":"toggle""#),
            "{default_json}"
        );
        assert!(
            default_json.contains(r#""double_click":"open""#),
            "{default_json}"
        );
    }

    #[test]
    fn auto_refresh_defaults_split_balance_and_usage() {
        let s = Settings::default();
        assert!(s.auto_balance_refresh_enabled, "余额自动刷新默认开启");
        assert_eq!(s.auto_balance_refresh_secs, 60, "余额默认 1 分钟");
        assert!(s.auto_usage_refresh_enabled, "明细自动刷新默认开启");
        assert_eq!(s.auto_usage_refresh_secs, 1800, "明细默认 30 分钟");

        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains(r#""auto_balance_refresh_secs":60"#), "{json}");
        assert!(json.contains(r#""auto_usage_refresh_secs":1800"#), "{json}");
        assert!(!json.contains("auto_refresh_minutes"), "旧字段不应再写出：{json}");
    }

    #[test]
    fn legacy_auto_refresh_off_migrates_to_both_disabled() {
        let mut s: Settings =
            serde_json::from_str(r#"{"auto_refresh_minutes":0}"#).unwrap();
        assert!(s.migrate_legacy_auto_refresh());
        assert!(!s.auto_balance_refresh_enabled);
        assert!(!s.auto_usage_refresh_enabled);
        assert_eq!(s.auto_balance_refresh_secs, 60);
        assert_eq!(s.auto_usage_refresh_secs, 1800);
        assert!(!s.migrate_legacy_auto_refresh(), "迁移后不应再次报告改动");
    }

    #[test]
    fn legacy_auto_refresh_nonzero_uses_new_defaults() {
        let mut s: Settings =
            serde_json::from_str(r#"{"auto_refresh_minutes":30}"#).unwrap();
        assert!(s.migrate_legacy_auto_refresh());
        assert!(s.auto_balance_refresh_enabled);
        assert_eq!(s.auto_balance_refresh_secs, 60);
        assert!(s.auto_usage_refresh_enabled);
        assert_eq!(s.auto_usage_refresh_secs, 1800);
        let json = serde_json::to_string(&s).unwrap();
        assert!(!json.contains("auto_refresh_minutes"), "{json}");
    }

    #[test]
    fn default_update_mirror_is_ready_to_use() {
        assert_eq!(UpdateSettings::default().mirror, "https://ghfast.top/");
        assert_eq!(Settings::default().update.mirror, "https://ghfast.top/");
    }

    #[test]
    fn old_settings_json_gets_platform_schedules_backfilled() {
        // 老版本 settings.json 完全没有 platform_schedules 段。
        let mut s: Settings = serde_json::from_str(r#"{"theme":"dark"}"#).unwrap();
        assert!(s.platform_schedules.is_empty(), "缺字段时应先按空表读入");
        assert!(s.ensure_platform_schedules(), "补齐全部平台应报告有改动");
        assert_eq!(s.platform_schedules.len(), Vendor::ALL.len());
        assert_eq!(
            s.platform_schedules.iter().map(|p| p.vendor).collect::<Vec<_>>(),
            Vendor::ALL.to_vec(),
            "顺序固定为 Vendor::ALL，界面不用自己排"
        );
        // Qoder 是 10:10 刷新，窗口默认 5 分钟。
        let q = s.platform_schedule(Vendor::QoderCn);
        assert_eq!((q.hour, q.minute), (10, 10));
        assert_eq!(q.spread_minutes, 5);
        assert_eq!(q.hhmm(), "10:10");
        // 已经补齐后再调一次不应再报改动。
        assert!(!s.ensure_platform_schedules());
    }

    #[test]
    fn ensure_platform_schedules_drops_duplicates() {
        let mut s = Settings::default();
        // 模拟历史数据：重复的 WorkBuddy + 只保留用户改过的 Qoder。
        s.platform_schedules = vec![
            PlatformSchedule {
                vendor: Vendor::QoderCn,
                hour: 9,
                minute: 45,
                spread_minutes: 8,
            },
            PlatformSchedule::default_for(Vendor::WorkBuddy),
            PlatformSchedule {
                vendor: Vendor::WorkBuddy,
                hour: 3,
                minute: 3,
                spread_minutes: 3,
            },
        ];
        assert!(s.ensure_platform_schedules());
        assert_eq!(s.platform_schedules.len(), Vendor::ALL.len(), "每平台只留一条");
        // 用户改过的值要保住。
        let q = s.platform_schedule(Vendor::QoderCn);
        assert_eq!((q.hour, q.minute, q.spread_minutes), (9, 45, 8));
        // 重复的 WorkBuddy 保留第一条。
        let wb = s.platform_schedule(Vendor::WorkBuddy);
        assert_eq!((wb.hour, wb.minute), (0, 10));
    }

    #[test]
    fn spread_is_capped_at_thirty_minutes() {
        let mut s = Settings::default();
        s.platform_schedules = vec![PlatformSchedule {
            vendor: Vendor::TraeCn,
            hour: 0,
            minute: 10,
            spread_minutes: 99,
        }];
        // 只读一次（不归一化）时也要收敛，避免调用方拿到 99。
        assert_eq!(s.platform_schedule(Vendor::TraeCn).spread_minutes, 30);
        // 归一化会把超限值就地收敛：界面显示的与账号实际用的才会一致。
        assert!(s.ensure_platform_schedules());
        assert_eq!(s.platform_schedule(Vendor::TraeCn).spread_minutes, 30);
        assert_eq!(s.platform_schedules[1].spread_minutes, 30);
    }

    #[test]
    fn missing_platform_falls_back_to_default() {
        let mut s = Settings::default();
        s.platform_schedules.clear();
        let wb = s.platform_schedule(Vendor::WorkBuddy);
        assert_eq!((wb.hour, wb.minute, wb.spread_minutes), (0, 10, 5));
    }

    #[test]
    fn platform_order_keeps_user_order_and_backfills_missing() {
        let mut s = Settings::default();
        assert_eq!(s.ordered_vendors(), Vendor::ALL.to_vec(), "默认按 Vendor::ALL");

        s.platform_order = vec!["qoder-cn".into(), "trae-cn".into()];
        assert_eq!(
            s.ordered_vendors(),
            vec![
                Vendor::QoderCn,
                Vendor::TraeCn,
                Vendor::WorkBuddy,
                Vendor::HuaweiCodeArts,
                Vendor::DoubaoWork
            ],
            "用户排过的在前，未列出的补在末尾"
        );

        // 非法 id 与重复项会被丢掉，不会让某个平台消失。
        s.platform_order = vec!["bogus".into(), "trae-cn".into(), "trae-cn".into()];
        assert_eq!(
            s.ordered_vendors(),
            vec![
                Vendor::TraeCn,
                Vendor::WorkBuddy,
                Vendor::QoderCn,
                Vendor::HuaweiCodeArts,
                Vendor::DoubaoWork
            ]
        );
    }

    #[test]
    fn account_rank_follows_saved_order_and_unknown_goes_last() {
        let mut s = Settings::default();
        s.account_order.insert(
            "workbuddy".into(),
            vec!["acc-b".into(), "acc-a".into()],
        );
        assert_eq!(s.account_rank(Vendor::WorkBuddy, "acc-b"), 0);
        assert_eq!(s.account_rank(Vendor::WorkBuddy, "acc-a"), 1);
        assert_eq!(s.account_rank(Vendor::WorkBuddy, "acc-new"), usize::MAX);
        // 其他平台没有顺序表，全部排最后。
        assert_eq!(s.account_rank(Vendor::TraeCn, "acc-b"), usize::MAX);
    }

    #[test]
    fn old_settings_without_order_fields_still_load() {
        // 0.18 及更早的 settings.json 没有 platform_order / account_order。
        let s: Settings = serde_json::from_str(r#"{"theme":"dark"}"#).unwrap();
        assert!(s.platform_order.is_empty());
        assert!(s.account_order.is_empty());
        assert_eq!(s.ordered_vendors(), Vendor::ALL.to_vec());
    }
}
