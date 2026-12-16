//! 引擎：把「账号元数据 + 加密凭据 + 平台适配 + 历史」串起来。
//!
//! 这一层是唯一知道「一个动作要走哪几步」的地方：
//!
//! ```text
//! 取凭据 -> 刷新令牌 -> 调平台 -> 回写轮换后的令牌 -> 复核状态 -> 落快照 -> 记账
//! ```
//!
//! UI 只调这里的方法，不直接碰 vault / providers / store。

use ph_core::{
    Account, AccountSchedule, ActivityEvent, CheckinOutcome, CheckinStatus, Credential, DeviceInfo,
    Error, MergeReport, Result, Settings, SyncPayload, Tombstone, TravelSnapshot, UsageDay,
    UsageItem, UsagePage, Vendor, VendorSnapshot, SYNC_PROTOCOL,
};
use ph_providers::{provider_for, Provider, TravelAction};
use ph_store::Store;
use ph_vault::Vault;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// 汇总视图，给悬浮球与总览页用。
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct Aggregate {
    pub total_balance: f64,
    pub account_count: usize,
    /// 今天还没签到的账号数。
    pub pending_count: usize,
    /// 有余额数据的账号数（用于说明「总数覆盖了几个账号」）。
    pub balance_known: usize,
    /// 最近一次采样时间。
    pub last_sampled_at: Option<i64>,
    /// 本月获得的积分之和（G4）。
    ///
    /// 官方明细优先：累加本月官方每日汇总里的 `gained`（签到、活动、礼包等全部发放）；
    /// 某个账号整月都没有官方数据时，才回退它的本机签到流水。
    /// `None` 表示既没有官方数据也没有签到流水（例如旧版电脑端）。
    pub claimed_this_month: Option<f64>,
    /// 今日获得（G4，口径同 `claimed_this_month`，只取今天）。
    pub today_gained: Option<f64>,
    /// 今日消耗（G4）。只认官方明细；没有官方数据时为 `None`，不拿余额差伪造。
    pub today_spent: Option<f64>,
    /// 上面三项的来源：`usage` 官方明细（至少一个账号命中）/ `checkin` 全部回退本机签到 /
    /// `none` 没有任何数据。
    pub flow_source: String,
}

/// 今日 / 本月积分流量的统一口径（G4）。
///
/// 官方明细优先；官方缺失的账号回退本机签到流水，避免 KPI 因为网页未登录直接空白。
#[derive(Debug, Clone, Copy, Default)]
pub struct FlowTotals {
    pub today_gained: Option<f64>,
    pub today_spent: Option<f64>,
    pub month_gained: Option<f64>,
    /// `usage` | `checkin` | `none`
    pub source: &'static str,
}

/// 今日签到异常，供总览页提示「还有账号没签成功」。
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct CheckinAlert {
    pub account_id: String,
    pub label: String,
    pub message: String,
}

/// 近 N 天里某一天的余额合计。
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct DayPoint {
    /// 本地日期，形如 `11-25`。
    pub date: String,
    /// 当天最后一次采样时各账号余额之和。
    ///
    /// 没有采样的日子会用官方明细的净变化从相邻采样反推，保证曲线连续；
    /// 完全找不到锚点时为 0（`known == 0`，界面不画）。
    pub total: f64,
    /// 当天有余额数据的账号数（采样或反推）。
    pub known: usize,
    /// 相对前一天的新增（余额差）。前一天没有数据时为 None，**不要填 0**。
    pub gain: Option<f64>,
    /// 当天获得的总积分（口径与明细页一致）。
    ///
    /// 只采信官方每日汇总里的 `gained`（活动积分、礼包奖励、每日签到等）。
    /// 没有官方数据时为 None，界面留空；不再用本机签到流水兜底，
    /// 避免本机记录与官方记录混在一起导致统计和明细对不上。
    ///
    /// 这是「今日新增」的唯一来源——不看余额差，不然签到 +100 但当天有消耗时，
    /// 新增会被抵小。
    pub up: Option<f64>,
    /// 当天消耗的总积分（正数）。
    ///
    /// 只采信官方每日汇总里的 `spent`。没有官方数据时为 None，界面留空；
    /// 不再按余额差反推，否则「缺数据」会被画成一条假的零消耗线。
    pub down: Option<f64>,
}

/// 某个月的积分汇总（年度视图里的一格）。
///
/// 月度里的 `up`/`down` 是当月逐日之和：日口径改了，月口径跟着改，不用另写一套。
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct MonthPoint {
    /// 形如 `2026-11`。
    pub month: String,
    /// 该月最后一个有数据日的余额合计。
    pub total: f64,
    /// 该月有余额数据的天数（采样或按明细反推；0 表示整月没有锚点）。
    pub days: usize,
    /// 该月获得之和（日口径逐日累加）。
    pub up: f64,
    /// 该月消耗之和（正数）。
    pub down: f64,
    /// 该月是否有获得/消耗数据（含官方明细）。
    ///
    /// 只有明细、没有余额采样的月份 `days == 0` 但这里为 true：
    /// 界面据此只画「新增/消耗」两条线，总额线断开。
    #[serde(default)]
    pub has_flow: bool,
}

/// 明细行缓存的新鲜期：超过这个时间只标记「过期」，由界面在后台静默刷新。
const USAGE_ROWS_TTL: i64 = 300;
/// 最多保留多少个「账号 + 区间」的明细行缓存，避免无限增长。
const USAGE_ROWS_MAX: usize = 24;
/// 统计页按需补拉的失败重试间隔：同账号同区间在这个时间内只试一次。
const USAGE_BACKFILL_TTL: i64 = 300;

// ------------------------------------------------- 统计页作用域序列（v2 §4–§6）
//
// 与旧的 `DayPoint` / `MonthPoint` 并存但互不相干：旧那套被总览卡片、
// `TrendModal` 与手机端依赖，口径一律不动；新这套专供统计页重做。

/// 统计图 `total` 能回看的最长天数（约两年，够「去年 1 月 → 今天」）。
///
/// 只限制余额（`total`）；`up`/`down` 不受它限制，只受明细缓存覆盖范围限制，
/// 所以更早的年份允许「只有新增/消耗、没有积分线」。
const MAX_LOOKBACK_DAYS: i64 = 731;

/// 统计图的作用域：全部平台 / 单个平台 / 单个账号。
///
/// `account_id` 是全球唯一的 `Account.id`，只传它、不传 vendor+account 组合；
/// 两者矛盾（账号不属于该平台）由命令层报错，这一层只按作用域过滤。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrendScope {
    pub vendor: Option<Vendor>,
    pub account_id: Option<String>,
}

/// 统计图的一个点：月度图 = 一天，年度图 = 一月。
///
/// 不能复用 `DayPoint`：那个的 `total` 是 `f64`（`0` 与「未知」分不开）、
/// `date` 只有 `MM-DD`（年度图跨年歧义）、也没有「含几个账号」的表达。
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct CreditPoint {
    /// 本地日期 `YYYY-MM-DD`；年度图取该月的取值日（月末 / 本月取今天）。
    pub date: String,
    /// 余额合计。`None` = 无锚点、超出回看窗口或该点没有采样——
    /// 界面留空不连线，**不填 0**（`0` 是「真的没积分」）。
    pub total: Option<f64>,
    /// 参与 `total` 的账号数；`total` 为 `None` 时是 0。
    pub accounts: usize,
    /// 官方获得之和；`None` = 该点没有任何官方明细（倒推时按 0 算）。
    pub up: Option<f64>,
    /// 官方消耗之和（正数）；`None` 同上。
    pub down: Option<f64>,
    /// true = 参与合计的账号当天都有真实快照（且展示值就取自该快照）；
    /// 任一账号是倒推值即 false（读数加 ≈）。
    pub sampled: bool,
}

/// 统计图的整体信封。
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct CreditSeries {
    /// 作用域内账号总数，是「含 N/M 个账号」的分母。
    pub accounts_total: usize,
    /// 该作用域最早一笔官方明细；`None` = 整图空状态。
    pub first_flow: Option<String>,
    /// 升序、定长（月度 28–31，年度固定 12）、不跳点。
    pub points: Vec<CreditPoint>,
}

/// 一次扫描同时产出两个投影（契约 §5「一次倒推，两个投影」）。
///
/// 月度与年度年份相同时只走一遍 `walk_scope`：月度窗口天然落在年度窗口里，
/// 两张图因此不可能在「账号数 / 首笔明细 / 采样判定」上各算各的。年份不同时
/// 两个窗口互不包含，只能各走一遍（退化路径，仍只有一次 IPC）。
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct CreditScopeBoth {
    /// 月度投影：该月逐日。
    pub days: CreditSeries,
    /// 年度投影：固定 12 点。
    pub months: CreditSeries,
}

/// `walk_scope` 的一次扫描结果。
///
/// 比契约里写的 `Vec<(NaiveDate, CreditPoint)>` 多带 `accounts_total` 与
/// `first_flow`：这两个值必须读同一份明细缓存才算得出来，一起带出来才能守住
/// 「一次请求只读两次文件」的上限（否则算 `first_flow` 要多读一次缓存）。
struct ScopeWalk {
    accounts_total: usize,
    first_flow: Option<chrono::NaiveDate>,
    days: Vec<(chrono::NaiveDate, CreditPoint)>,
}

/// 一个待保活的网页登录态（账号 + 平台 + Cookie 副本）。
///
/// `Debug` 手写成只打账号与平台：Cookie 是凭据，不能进日志或断言输出。
///
/// 会话保活只需要「拿 Cookie 发一次请求」，不需要凭据仓的写权限，
/// 所以用独立的小结构，而不是把整个 Credential 递出去。
pub struct WebCookieRef {
    pub account_id: String,
    pub label: String,
    pub vendor: Vendor,
    pub cookie: String,
}

impl std::fmt::Debug for WebCookieRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebCookieRef")
            .field("account_id", &self.account_id)
            .field("vendor", &self.vendor)
            .finish_non_exhaustive()
    }
}

/// 明细读取的持锁准备结果。
///
/// 只读账号、凭据与缓存，不发网络请求；命令层拿到后立刻释放引擎锁，
/// 让 `fetch_usage_detail` 在锁外完成网络部分。
pub struct UsageDetailPlan {
    account: Account,
    stored: Credential,
    from: chrono::NaiveDate,
    to: chrono::NaiveDate,
    key: String,
    page: u32,
    page_size: u32,
    /// 凭据具备官方明细能力。
    official: bool,
    /// 非强制刷新时的缓存命中。
    cached: Option<(i64, Vec<UsageItem>, bool)>,
    /// 强制刷新失败时的兜底。
    previous: Option<(i64, Vec<UsageItem>, bool)>,
    /// Trae/Qoder 缺网页身份，需要补一次（只在缓存未命中时做）。
    need_web_identity: bool,
    now: i64,
}

/// 明细读取的无锁网络结果。
pub struct UsageDetailFetched {
    cred: Credential,
    identity: Option<(Option<String>, Option<String>)>,
    /// `None` 表示命中缓存或没走官方接口。
    rows: Option<(Vec<UsageItem>, bool)>,
    error: Option<Error>,
    note: Option<String>,
    auth_failed: bool,
    /// 当前凭据是否具备读取官方「获得」的条件。
    ///
    /// Qoder 的消耗接口只需令牌，但官方发放要网页登录态；未登录时
    /// `usage_grants` 只能返回空，这个空结果不能拿去覆盖已有的官方获得。
    grants_ready: bool,
    /// 本次官方「获得」是否真的取成功；失败时同样不能覆盖旧缓存。
    grants_ok: bool,
}

pub struct BackfillAccountPlan {
    account: Account,
    cred: Credential,
    /// 待补拉的日期区间（自然月切段）。
    chunks: Vec<(chrono::NaiveDate, chrono::NaiveDate)>,
}

impl BackfillAccountPlan {
    /// 这份任务属于哪个账号（统计页按账号作用域补拉后要按它筛）。
    pub fn account_id(&self) -> &str {
        &self.account.id
    }
}

pub struct BackfillAccountResult {
    account: Account,
    cred: Credential,
    /// 每段：区间 + 官方行（失败为 None）。
    chunks: Vec<(
        chrono::NaiveDate,
        chrono::NaiveDate,
        Option<Vec<UsageItem>>,
    )>,
}

pub struct Engine {
    store: Store,
    vault: Vault,
    settings: Settings,
    accounts: Vec<Account>,
    /// 本机身份。双端同步与执行端判定都以它为准。
    device: DeviceInfo,
    /// 明细页的会话内行缓存：`账号|起|止 -> (抓取时刻, 官方明细行, 是否每日合计)`。
    ///
    /// 分页 10/50/100 条只切内存里的同一份数据，避免每翻一页都重新拉全量；
    /// 只放内存，不落盘，退出即清。
    usage_rows: HashMap<String, (i64, Vec<UsageItem>, bool)>,
    /// 统计页按需补拉的节流：`账号|起|止 -> 上次尝试时刻`。
    ///
    /// 拉取失败时缓存不会留下痕迹，没有这个表会导致每次切页都重试同一个失败区间。
    usage_backfill_at: HashMap<String, i64>,
}

/// 设备类型：安卓壳编译出来就是 `android`，其余按 `pc` 处理。
/// 老数据不记导入来源：从默认命名（`平台 本机` / `平台 网页`）推断一次。
///
/// 只认「平台名开头 + 两种后缀」，用户改过的名字认不出来就保持 `None`，
/// 界面只是不显示来源，不会乱猜。
fn infer_source(a: &Account) -> Option<String> {
    let label = a.label.trim();
    let display = a.vendor.display();
    let rest = label.strip_prefix(display)?.trim();
    match rest.split_whitespace().next().unwrap_or("") {
        "本机" => Some("local".to_string()),
        "网页" => Some("browser".to_string()),
        _ => None,
    }
}

/// 只露尾号，避免把完整账号 id 显示在界面上。
fn uid_tail(uid: &str) -> String {
    let chars: Vec<char> = uid.chars().collect();
    let n = chars.len().min(4);
    chars[chars.len() - n..].iter().collect()
}

fn web_identity_note(cred: &Credential, nickname: Option<&str>) -> Option<String> {
    // 唯一依据：网页身份接口的 UserID 与导入账号的 platform_uid
    // （Trae / Qoder 用 GetUserInfo，华为云码道用门户 `/rest/me`）。
    // 昵称只用于让人看懂提示，不参与判断。
    let web = cred.web_uid.as_deref().map(str::trim).filter(|s| !s.is_empty())?;
    let imported = cred
        .platform_uid
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    if web == imported {
        return None;
    }
    let web_name = cred.web_name.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let imported_name = nickname.map(str::trim).filter(|s| !s.is_empty());
    let web_label = web_name
        .map(|n| format!("「{n}」"))
        .unwrap_or_else(|| format!("（尾号 {}）", uid_tail(web)));
    let imported_label = imported_name
        .map(|n| format!("「{n}」"))
        .unwrap_or_else(|| format!("（尾号 {}）", uid_tail(imported)));
    Some(format!(
        "网页登录账号{web_label}与导入账号{imported_label}不一致，可能登错了号，请重新登录网页账号"
    ))
}

fn device_kind() -> &'static str {
    if cfg!(target_os = "android") {
        "android"
    } else {
        "pc"
    }
}

/// 本地时间转 epoch 秒；时区解析失败时退回当前时间。
fn local_epoch(now: chrono::NaiveDateTime) -> i64 {
    use chrono::TimeZone;
    chrono::Local
        .from_local_datetime(&now)
        .single()
        .map(|d| d.timestamp())
        .unwrap_or_else(|| chrono::Local::now().timestamp())
}

/// 官方明细行 → 按天汇总（消耗记正数，获得累加）。
///
/// 区间内每一天都先占位为 0：官方一旦覆盖某天，统计就该相信它，
/// 而不是继续按余额反推。发放行（活动 / 礼包）与消耗行走同一套汇总。
fn daily_usage_from_rows(
    rows: &[UsageItem],
    from: chrono::NaiveDate,
    to: chrono::NaiveDate,
) -> std::collections::BTreeMap<String, UsageDay> {
    let mut daily: std::collections::BTreeMap<String, UsageDay> =
        std::collections::BTreeMap::new();
    let mut d = from;
    while d <= to {
        daily.insert(d.format("%Y-%m-%d").to_string(), UsageDay::default());
        d += chrono::Duration::days(1);
    }
    for item in rows {
        let Some(at) = item.at else { continue };
        let Some(dt) = ph_core::schedule::local_from_epoch(at) else {
            continue;
        };
        let date = dt.date();
        if date < from || date > to {
            continue;
        }
        if let Some(slot) = daily.get_mut(&date.format("%Y-%m-%d").to_string()) {
            if item.delta < 0.0 {
                slot.spent += -item.delta;
            } else {
                slot.gained += item.delta;
            }
        }
    }
    daily
}

/// 缓存是否已经覆盖 `[from, to]` 的每一天（缺任何一天都算没覆盖）。
fn usage_range_covered(
    cache: &ph_core::UsageCache,
    account_id: &str,
    from: chrono::NaiveDate,
    to: chrono::NaiveDate,
) -> bool {
    let Some(days) = cache.days.get(account_id) else {
        return false;
    };
    let mut d = from;
    while d <= to {
        if !days.contains_key(&d.format("%Y-%m-%d").to_string()) {
            return false;
        }
        d += chrono::Duration::days(1);
    }
    true
}

/// 今天 0 点的 epoch 秒（用于「每天只通知一次失败」的标记）。
fn today_start_epoch() -> Option<i64> {
    use chrono::TimeZone;
    let today = chrono::Local::now().date_naive();
    let start = today.and_hms_opt(0, 0, 0)?;
    chrono::Local
        .from_local_datetime(&start)
        .single()
        .map(|d| d.timestamp())
}

/// 本月 1 日 0 点的 epoch 秒（测试里用来构造「上个月」的流水）。
#[cfg(test)]
fn month_start_epoch() -> i64 {
    use chrono::Datelike;
    let now = chrono::Local::now();
    chrono::NaiveDate::from_ymd_opt(now.year(), now.month(), 1)
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .map(local_epoch)
        .unwrap_or(0)
}

/// 领取成功但平台未回金额时，用快照里的每日额度兜底。
///
/// Trae CN 的领取响应只有「领取成功」，没有 credits 字段；若直接记 None，
/// 当日「新增」会少算一次。WorkBuddy / Qoder 自带金额，不受影响。
fn fill_claimed_credit(outcome: &mut CheckinOutcome, snap: &VendorSnapshot) {
    if outcome.status == CheckinStatus::Claimed && outcome.credit.is_none() {
        if let Some(credit) = snap.daily_credit.filter(|c| *c > 0) {
            outcome.credit = Some(credit);
        }
    }
}

/// 「今天已签」是重复轮询产生的噪音：不写入流水，也不在最近活动里展示。
fn is_repeated_checkin(e: &ActivityEvent) -> bool {
    e.kind == "checkin" && e.delta.is_none() && e.text == "今天已签"
}

/// 已签到的幂等结果只写日志，不写活动流水。
fn should_record_event(status: CheckinStatus) -> bool {
    status != CheckinStatus::AlreadyDone
}

/// 签到成功后是否顺带派猫猫。
///
/// 只对「本机执行、已启用、已开启旅行」的 WorkBuddy 账号生效；
/// 签到失败或凭据失效时不动旅行，避免一次失败触发第二串网络请求。
fn auto_travel_eligible(account: &Account, status: CheckinStatus) -> bool {
    account.enabled
        && account.travel_enabled
        && account.vendor.has_travel()
        && matches!(status, CheckinStatus::Claimed | CheckinStatus::AlreadyDone)
}

/// 把旅行结果并进签到文案；没有可说的结果（如账号未开通旅行）就保持原文。
fn append_travel_note(message: String, note: Option<String>) -> String {
    match note {
        Some(note) => format!("{message}；{note}"),
        None => message,
    }
}

/// 旅行状态的一句话：平台给了动作说明就用它，否则用当前状态（如「旅行中」）。
/// 让用户点完签到能确认「旅行这一步确实跑了」。
fn travel_note(snap: &TravelSnapshot) -> String {
    match snap.note.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(note) => format!("派猫猫：{note}"),
        None => format!("派猫猫：{}", snap.state.label()),
    }
}

/// 只有真正发生了动作（派出 / 领取 / 达上限 / 失败说明）才写活动流水。
/// 只查状态或仍在旅行中时不写，避免每轮签到都往最近活动里塞一条。
fn should_record_travel(action: TravelAction, snap: &TravelSnapshot) -> bool {
    action != TravelAction::Status
        && snap
            .note
            .as_deref()
            .map(|n| !n.trim().is_empty())
            .unwrap_or(false)
}

/// 自动旅行的错误是否值得拼进签到文案。
/// 账号没开通旅行 / 本机不执行不是故障，不必每轮签到都弹一句失败。
fn travel_error_note(e: &Error) -> Option<String> {
    match e {
        Error::NotEligible(_) | Error::Unsupported(_) => None,
        _ => Some(format!("派猫猫失败：{}", e.user_message())),
    }
}

/// 本次旅行是否领到了积分：需要重新采一次余额，否则总览会停在领取前。
fn travel_claimed(snap: &TravelSnapshot) -> bool {
    snap.note
        .as_deref()
        .map(|n| n.contains("已领取") || n.contains("已补领"))
        .unwrap_or(false)
}

/// 失败后的自动重试间隔。
///
/// 凭据失效重试也没用，直接等到次日 0 点；普通失败 30 分钟后再试。
/// 手动签到不读这个间隔，用户点按钮就会立刻执行。
fn retry_delay_secs(status: CheckinStatus, at: i64) -> i64 {
    match status {
        CheckinStatus::AuthFailed => {
            use chrono::TimeZone;
            let next_day = chrono::Local
                .timestamp_opt(at, 0)
                .single()
                .map(|n| n.date_naive() + chrono::Duration::days(1))
                .and_then(|d| d.and_hms_opt(0, 0, 0))
                .and_then(|t| chrono::Local.from_local_datetime(&t).single())
                .map(|d| d.timestamp());
            next_day.map(|t| (t - at).max(60)).unwrap_or(24 * 3600)
        }
        _ => 30 * 60,
    }
}

/// 默认设备名：优先用主机名，读不到就给一个人能看懂的兜底。
fn default_device_name() -> String {
    if cfg!(target_os = "android") {
        return "安卓手机".into();
    }
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "我的电脑".into())
}

impl Engine {
    /// 打开引擎。`data_dir` 为 None 时按「指针文件 -> 系统默认」定位。
    pub fn open(data_dir: Option<PathBuf>) -> Result<Self> {
        let root = ph_store::locate::resolve(data_dir);
        let store = Store::open(&root)?;
        let vault = Vault::open(store.path_of(ph_core::files::VAULT))?;
        // 系统密钥丢失时凭据仓会被按空仓打开，这里把原因落到日志里，
        // 界面上的账号会显示「缺凭据」，用户重新导入即可。
        if let Some(notice) = vault.notice() {
            store.log(notice);
        }
        let mut settings = store.load_settings().unwrap_or_else(|e| {
            store.log(&format!("设置读取失败，使用默认值：{e}"));
            Settings::default()
        });
        // 老 `settings.json` 可能缺「各平台签到时间」段，或仍用单一 `tray_click`：
        // 补齐 / 迁移并回写，否则界面和实际行为会对不上。
        // 回写失败不算致命（内存里已经补齐，本轮照常跑），不能因此让程序起不来。
        let mut settings_dirty = settings.ensure_platform_schedules();
        settings_dirty |= settings.migrate_legacy_tray_click();
        settings_dirty |= settings.migrate_legacy_auto_refresh();
        if settings_dirty {
            let _ = store.save_settings(&settings);
        }
        let mut accounts = store.load_accounts().unwrap_or_else(|e| {
            store.log(&format!("账号读取失败：{e}"));
            Vec::new()
        });
        let device = match store.load_device()? {
            Some(d) => d,
            None => {
                let d = DeviceInfo::new(default_device_name(), device_kind());
                store.save_device(&d)?;
                d
            }
        };
        // 老数据没有 executor / origin_device：补成本机，避免同步时被当成「无主账号」。
        //
        // 另外把「执行端指向一台已经不存在的设备」的账号收回本机：本机换过
        // device.json（例如数据目录搬迁后重新生成）时，账号仍记着旧设备 id，
        // 结果是任何设备都无法执行——调度器每 45 秒失败一次并弹通知。
        // 配对清单读取失败时不做这个判断，避免把所有手机账号误收回。
        let paired_ids: Option<Vec<String>> = store
            .load_devices()
            .ok()
            .map(|v| v.into_iter().map(|d| d.id).collect());
        let mut dirty = false;
        let mut reclaimed = Vec::new();
        for a in &mut accounts {
            if a.source.is_none() {
                a.source = infer_source(a);
                if a.source.is_some() {
                    dirty = true;
                }
            }
            if a.executor.is_none() {
                a.executor = Some(device.id.clone());
                dirty = true;
            }
            if a.origin_device.is_none() {
                a.origin_device = Some(device.id.clone());
                dirty = true;
            }
            let orphan = match (a.executor.as_deref(), &paired_ids) {
                (Some(ex), Some(ids)) => ex != device.id && !ids.iter().any(|id| id == ex),
                _ => false,
            };
            if orphan {
                a.executor = Some(device.id.clone());
                reclaimed.push(a.label.clone());
                dirty = true;
            }
        }
        if dirty {
            store.save_accounts(&accounts)?;
        }
        for label in reclaimed {
            store.log(&format!("账号「{label}」的执行端设备已不存在，已收回本机"));
        }
        let mut engine = Self {
            store,
            vault,
            settings,
            accounts,
            device,
            usage_rows: HashMap::new(),
            usage_backfill_at: HashMap::new(),
        };
        // 明细行缓存落盘：下次打开明细页/弹窗先用上次结果秒开，再按新鲜度后台刷新。
        // 旧版本曾把本机签到行混进这份缓存；官方唯一之后读入时统一剔掉。
        engine.usage_rows = engine
            .store
            .load_usage_rows()
            .unwrap_or_default()
            .entries
            .into_iter()
            .map(|(k, e)| {
                let rows = e
                    .rows
                    .into_iter()
                    .filter(|r| r.source == "official")
                    .collect();
                (k, (e.fetched_at, rows, e.daily_aggregate))
            })
            .collect();
        // 老数据迁移：账号上带的是「按账号 id + 日期」的旧抖动，
        // 统一收敛到「平台基准 + 同平台序号错峰」，同一平台多账号才真正错开。
        engine.reconcile_schedules()?;
        Ok(engine)
    }

    // ------------------------------------------------------------ 只读视图

    pub fn data_dir(&self) -> &Path {
        self.store.root()
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn accounts(&self) -> &[Account] {
        &self.accounts
    }

    pub fn vault_kind(&self) -> &'static str {
        self.vault.kind().name()
    }

    /// 历史快照条数（用于自检与体积提示）。
    pub fn history_count(&self) -> usize {
        self.store.history_line_count()
    }

    /// 本机身份（设备 id / 显示名 / 类型）。
    pub fn local_device(&self) -> &DeviceInfo {
        &self.device
    }

    pub fn local_device_id(&self) -> &str {
        &self.device.id
    }

    /// 已配对设备清单。令牌只以哈希形式保存。
    pub fn devices(&self) -> Result<Vec<DeviceInfo>> {
        self.store.load_devices()
    }

    /// 配对一台新设备。`token_hash` 由调用方对令牌做摘要后传入。
    pub fn pair_device(&mut self, name: &str, kind: &str, token_hash: String) -> Result<DeviceInfo> {
        let mut d = DeviceInfo::new(
            if name.trim().is_empty() {
                "已配对设备"
            } else {
                name.trim()
            },
            if kind.trim().is_empty() { "android" } else { kind.trim() },
        );
        d.token_hash = Some(token_hash);
        self.store.upsert_device(&d)?;
        self.store
            .log(&format!("设备配对成功：{}（{}）", d.name, d.kind));
        Ok(d)
    }

    /// 撤销一台设备的配对。被撤销设备持有的令牌立即失效（服务层重启校验用）。
    pub fn revoke_device(&mut self, id: &str) -> Result<()> {
        if self.store.remove_device(id)? {
            self.store.log(&format!("撤销设备配对：{id}"));
        }
        Ok(())
    }

    pub fn touch_device(&mut self, id: &str) {
        let _ = self
            .store
            .touch_device(id, chrono::Local::now().timestamp());
    }

    /// 已配对设备的令牌摘要清单，供局域网服务做鉴权。
    pub fn paired_token_hashes(&self) -> Vec<String> {
        self.store
            .load_devices()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|d| d.token_hash)
            .collect()
    }

    /// 某账号的执行端 id（老数据为空时视为本机）。
    pub fn account_executor<'a>(&'a self, a: &'a Account) -> &'a str {
        a.executor.as_deref().unwrap_or(self.device.id.as_str())
    }

    /// 这个账号是否由本机执行（只有执行端能签到、采样、派猫猫）。
    pub fn is_local_executor(&self, a: &Account) -> bool {
        self.account_executor(a) == self.device.id
    }

    /// 把账号的执行端指派给本机。
    ///
    /// 只允许「认领到自己」：凭据不跨设备搬家，所以不能隔空把执行端塞给别的设备。
    pub fn assign_executor(&mut self, account_id: &str, device_id: Option<&str>) -> Result<()> {
        let target = device_id.unwrap_or(self.device.id.as_str());
        if target != self.device.id {
            return Err(Error::Unsupported(
                "暂不支持把执行端指派给其它设备，请在目标设备上认领".into(),
            ));
        }
        let label = {
            let acc = self
                .accounts
                .iter_mut()
                .find(|a| a.id == account_id)
                .ok_or_else(|| Error::NotFound(format!("账号 {account_id}")))?;
            acc.executor = Some(self.device.id.clone());
            acc.updated_at = chrono::Local::now().timestamp();
            acc.label.clone()
        };
        self.store.save_accounts(&self.accounts)?;
        self.store
            .log(&format!("账号 {label} 的执行端设为本机"));
        Ok(())
    }

    pub fn find(&self, id_or_label: &str) -> Option<&Account> {
        self.accounts
            .iter()
            .find(|a| a.id == id_or_label || a.label == id_or_label)
    }

    /// 某账号是否已导入凭据（有凭据才谈得上签到）。
    pub fn has_credential(&self, account_id: &str) -> bool {
        self.vault.get(account_id).is_some()
    }

    // ------------------------------------------------------------ 设置

    pub fn update_settings(&mut self, mut s: Settings) -> Result<()> {
        // 前端可能提交一份缺平台行的表（例如老客户端的默认值），先补齐再落盘。
        s.ensure_platform_schedules();
        s.migrate_legacy_tray_click();
        s.migrate_legacy_auto_refresh();
        self.store.save_settings(&s)?;
        self.settings = s;
        // 签到时间设置变了，该平台所有账号都要按新规则重排；
        // 没有任何改动时 reconcile 不落盘，改别的设置不会白白写一次 accounts.json。
        self.reconcile_schedules()?;
        Ok(())
    }

    /// 按每个平台的签到时间设置重算全部账号的 schedule；有变化才落盘。
    ///
    /// 返回被改动的账号数。组内顺序固定按 `(created_at, accounts.json 下标)` 升序：
    /// 用户看到的就是「先导入的账号排在前面、时间也更靠前」，不会今天一个序明天另一个序。
    /// `created_at` 只有秒级精度，同秒导入时用落盘下标兜底；不能用 uuid，
    /// 否则随机 id 会让「谁排第一」每天看起来都像随机的。
    pub fn reconcile_schedules(&mut self) -> Result<usize> {
        // 先按平台分桶（vendor -> 下标），桶内排序后再逐组重写。
        let mut groups: HashMap<Vendor, Vec<usize>> = HashMap::new();
        for (i, a) in self.accounts.iter().enumerate() {
            groups.entry(a.vendor).or_default().push(i);
        }
        let mut changed = 0usize;
        for (vendor, mut idxs) in groups {
            // 排序键用「创建时间 + accounts.json 里的下标」：`created_at` 只精确到秒，
            // 同一秒批量导入时若再拿 uuid 兜底，谁排第一就是随机的，
            // 界面上会出现「后导入的账号时间反而更早」。下标是落盘顺序，跨重启稳定。
            idxs.sort_by_key(|&i| (self.accounts[i].created_at, i));
            let total = idxs.len();
            let plan = self.settings.platform_schedule(vendor);
            for (pos, &i) in idxs.iter().enumerate() {
                let want = AccountSchedule::from_platform(
                    plan.hour,
                    plan.minute,
                    pos,
                    total,
                    plan.spread_minutes,
                );
                let cur = &self.accounts[i].schedule;
                // 三个字段全等才算没变：只比时分会让旧的 jitter_minutes 残留下来。
                if cur.hour == want.hour
                    && cur.minute == want.minute
                    && cur.jitter_minutes == want.jitter_minutes
                {
                    continue;
                }
                self.accounts[i].schedule = want;
                changed += 1;
            }
        }
        if changed > 0 {
            self.store.save_accounts(&self.accounts)?;
        }
        Ok(changed)
    }

    // ------------------------------------------------------------ 账号

    pub fn add_account(
        &mut self,
        vendor: Vendor,
        label: impl Into<String>,
        cred: Credential,
    ) -> Result<Account> {
        let label = label.into();
        let label = if label.trim().is_empty() {
            format!("{} 账号", vendor.display())
        } else {
            label.trim().to_string()
        };
        // 同平台同标签视为重复，避免用户误点两次建出两个一样的卡片。
        if self
            .accounts
            .iter()
            .any(|a| a.vendor == vendor && a.label == label)
        {
            return Err(Error::Invalid(format!(
                "{} 下已经有名为「{}」的账号",
                vendor.display(),
                label
            )));
        }
        let mut account = Account::new(vendor, label, cred.hint());
        account.travel_enabled = vendor.has_travel();
        // 导入它的设备就是执行端：凭据落在本机，签到也只能在本机跑。
        account.executor = Some(self.device.id.clone());
        account.origin_device = Some(self.device.id.clone());
        self.vault.put(&account.id, cred);
        self.vault.flush()?;
        self.accounts.push(account.clone());
        self.store.save_accounts(&self.accounts)?;
        // 新账号改变了该平台的账号总数，同平台其它账号的错峰位置跟着变，
        // 必须立刻重算，否则三号变四号时前三个的时间还停留在旧的平均分布上。
        self.reconcile_schedules()?;
        if let Some(updated) = self.accounts.iter().find(|a| a.id == account.id) {
            account = updated.clone();
        }
        // 重新导入同一账号时，旧的删除标记要清掉。
        self.store.clear_tombstone(&account.id)?;
        self.store
            .log(&format!("新增账号 {} / {}", vendor.display(), account.label));
        Ok(account)
    }

    /// 按平台账号身份 upsert：同一平台、同一用户只保留一条记录。
    ///
    /// 身份来自凭据 JWT 的 `sub`（见 `ph_providers::identity`），不按令牌片段猜。
    /// 已有账号时**更新凭据**而不是新建；老账号没有身份的，会先用本机凭据补齐再比对。
    /// 返回 `(账号, 是否更新了已有账号, 合并掉的重复条数)`。
    pub fn upsert_account(
        &mut self,
        vendor: Vendor,
        label: impl Into<String>,
        cred: Credential,
    ) -> Result<(Account, bool, usize)> {
        let uid = ph_providers::identity::platform_uid(&cred);
        if let Some(uid) = uid.as_deref() {
            self.backfill_platform_uid(vendor)?;
            let mut matches: Vec<Account> = self
                .accounts
                .iter()
                .filter(|a| a.vendor == vendor && a.platform_uid.as_deref() == Some(uid))
                .cloned()
                .collect();
            // 旧版本用「本机导入」建的记录没有 platform_uid，但令牌和新凭据是同一串；
            // 顺手合并掉，避免同一账号留两条。
            for account in &self.accounts {
                if account.vendor != vendor || matches.iter().any(|m| m.id == account.id) {
                    continue;
                }
                if self
                    .vault
                    .get(&account.id)
                    .map_or(false, |c| same_secret(&c, &cred))
                {
                    matches.push(account.clone());
                }
            }
            if !matches.is_empty() {
                let Some(keeper) = matches
                    .iter()
                    .find(|a| self.is_local_executor(a))
                    .cloned()
                else {
                    return Err(Error::Unsupported(format!(
                        "账号「{}」由另一台设备执行，本机不能同时持有一份凭据。请先在手机上处理该账号后再导入。",
                        matches[0].label
                    )));
                };
                self.update_credential(&keeper.id, cred)?;
                // 此前重复导入留下的其它记录：同一平台同一用户，合并成一条。
                let mut merged = 0;
                for dup in matches.iter().filter(|a| a.id != keeper.id) {
                    self.remove_account(&dup.id)?;
                    merged += 1;
                }
                let acc = self
                    .accounts
                    .iter()
                    .find(|a| a.id == keeper.id)
                    .cloned()
                    .unwrap_or(keeper);
                return Ok((acc, true, merged));
            }
        } else {
            // 没有 JWT 身份（例如 Trae / Qoder 的普通令牌）时，退一步用**整串令牌完全相同**
            // 判断：同一串令牌不可能属于两个账号。仍然禁止按令牌片段猜（D15）。
            let dup_ids: Vec<String> = self
                .accounts
                .iter()
                .filter(|a| {
                    a.vendor == vendor
                        && self
                            .vault
                            .get(&a.id)
                            .map_or(false, |c| same_secret(c, &cred))
                })
                .map(|a| a.id.clone())
                .collect();
            if !dup_ids.is_empty() {
                let keeper_id = dup_ids.iter().find_map(|id| {
                    let a = self.accounts.iter().find(|a| &a.id == id)?;
                    self.is_local_executor(a).then(|| id.clone())
                });
                let Some(keeper_id) = keeper_id else {
                    return Err(Error::Unsupported(
                        "该账号由另一台设备执行，本机不能同时持有一份凭据。请先在手机上处理该账号后再导入。"
                            .into(),
                    ));
                };
                self.update_credential(&keeper_id, cred)?;
                let mut merged = 0;
                for id in dup_ids.iter().filter(|id| **id != keeper_id) {
                    self.remove_account(id)?;
                    merged += 1;
                }
                let acc = self
                    .accounts
                    .iter()
                    .find(|a| a.id == keeper_id)
                    .cloned()
                    .expect("刚更新过的账号一定还在");
                return Ok((acc, true, merged));
            }
        }

        let mut account = self.add_account(vendor, label, cred)?;
        if let Some(uid) = uid {
            account.platform_uid = Some(uid);
            if let Some(a) = self.accounts.iter_mut().find(|a| a.id == account.id) {
                a.platform_uid = account.platform_uid.clone();
            }
            self.store.save_accounts(&self.accounts)?;
        }
        // `add_account` 已经重算过一次；这里再跑一遍是幂等的（无改动不落盘），
        // 保证「upsert 之后该平台的时间一定是最新规则」这个契约不依赖调用顺序。
        self.reconcile_schedules()?;
        Ok((account, false, 0))
    }

    /// 老数据补齐身份：早期导入的账号没有 `platform_uid`，但凭据里其实带 JWT。
    /// 补不齐就保持 `None`，不猜。
    fn backfill_platform_uid(&mut self, vendor: Vendor) -> Result<()> {
        let pending: Vec<String> = self
            .accounts
            .iter()
            .filter(|a| a.vendor == vendor && a.platform_uid.is_none())
            .map(|a| a.id.clone())
            .collect();
        let mut found: Vec<(String, String)> = Vec::new();
        for id in pending {
            if let Some(uid) = self
                .vault
                .get(&id)
                .and_then(ph_providers::identity::platform_uid)
            {
                found.push((id, uid));
            }
        }
        if found.is_empty() {
            return Ok(());
        }
        for (id, uid) in found {
            if let Some(a) = self.accounts.iter_mut().find(|a| a.id == id) {
                a.platform_uid = Some(uid);
            }
        }
        self.store.save_accounts(&self.accounts)
    }

    /// 记录平台昵称与导入来源，并在用户没改过名时用昵称刷新账号名。
    ///
    /// 规则：
    /// - `label_custom == false` 且拿到昵称 → `label` 换成昵称；
    /// - 用户改过名（`label_custom == true`）→ 名字不动，只更新 nickname 字段；
    /// - 昵称为空（例如本机导入的短期令牌、平台没返回）→ 名字保持导入时的「平台 账号」。
    pub fn apply_identity_meta(
        &mut self,
        id: &str,
        nickname: Option<String>,
        source: &str,
    ) -> Result<()> {
        let Some(idx) = self.accounts.iter().position(|a| a.id == id) else {
            return Ok(());
        };
        let nickname = nickname
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty());
        let mut changed = false;
        {
            let acc = &mut self.accounts[idx];
            if acc.source.as_deref() != Some(source) {
                acc.source = Some(source.to_string());
                changed = true;
            }
            if acc.nickname != nickname {
                acc.nickname = nickname.clone();
                changed = true;
            }
            if !acc.label_custom {
                if let Some(name) = nickname {
                    if acc.label != name {
                        acc.label = name;
                        changed = true;
                    }
                }
            }
            if changed {
                acc.updated_at = chrono::Local::now().timestamp();
            }
        }
        if changed {
            self.store.save_accounts(&self.accounts)?;
        }
        Ok(())
    }

    /// 用户手动改名：写入 `label` 并标记为自定义，之后重复导入不会覆盖。
    pub fn rename_account(&mut self, id: &str, label: &str) -> Result<Account> {
        let label = label.trim();
        if label.is_empty() {
            return Err(Error::Invalid("账号名不能为空。".into()));
        }
        if label.chars().count() > 24 {
            return Err(Error::Invalid("账号名最多 24 个字。".into()));
        }
        let Some(idx) = self.accounts.iter().position(|a| a.id == id) else {
            return Err(Error::NotFound("找不到该账号，可能已被删除。".into()));
        };
        {
            let acc = &mut self.accounts[idx];
            acc.label = label.to_string();
            acc.label_custom = true;
            acc.updated_at = chrono::Local::now().timestamp();
        }
        self.store.save_accounts(&self.accounts)?;
        Ok(self.accounts[idx].clone())
    }
    ///
    /// 本机导入专用。凭据来自客户端存储，先验一次能避免「导入成功但根本用不了」，
    /// 也符合 ADR-0003「验证通过才落库」。同一账号已存在时更新凭据，不新建。
    pub async fn upsert_account_verified(
        &mut self,
        vendor: Vendor,
        label: impl Into<String>,
        mut cred: Credential,
    ) -> Result<(Account, VendorSnapshot, bool, usize)> {
        let label = label.into();
        let label = if label.trim().is_empty() {
            format!("{} 账号", vendor.display())
        } else {
            label.trim().to_string()
        };
        // 只用于验证，不落库；id 与真实账号无关。
        let probe = Account::new(vendor, label.clone(), cred.hint());
        let provider = provider_for(vendor);
        if provider.capabilities().token_refresh && refresh_due(&cred) {
            provider.refresh(&mut cred).await?;
        }
        // 本机导入的凭据里通常没有用户 id；验证前让适配器问一次平台，
        // 这样和浏览器授权导入的同一账号能命中同一条记录，不会各存一份。
        if cred.platform_uid.is_none() {
            if let Ok(Some(uid)) = provider.identity(&cred).await {
                cred.platform_uid = Some(uid);
            }
        }
        // 以前用本机导入建的记录没有 platform_uid（令牌轮换过就对不上整串）。
        // 借这次导入顺手问一次平台：能解析出同一个 uid 就先补上，随后 upsert 会合并。
        if let Some(uid) = cred.platform_uid.clone() {
            self.adopt_identities(vendor, &uid).await?;
        }
        let snap = provider.snapshot(&probe, &cred).await?;
        let (account, updated, merged) = self.upsert_account(vendor, label, cred)?;
        Ok((account, snap, updated, merged))
    }

    /// 把「同平台、还没有身份」的旧账号按 `uid` 补齐身份，供随后的 upsert 合并。
    ///
    /// 旧版本的本机导入拿不到平台用户 id，令牌轮换后又对不上整串令牌，
    /// 于是同一账号会留下两条。这里用旧凭据问一次平台（Trae 直接读 JWT 的 `data.id`，
    /// Qoder 走 userinfo），能对上同一个 uid 就先写上。
    pub async fn adopt_identities(&mut self, vendor: Vendor, uid: &str) -> Result<()> {
        let uid = uid.trim();
        if uid.is_empty() {
            return Ok(());
        }
        let pending: Vec<(String, Credential)> = self
            .accounts
            .iter()
            .filter(|a| a.vendor == vendor && a.platform_uid.is_none())
            .filter_map(|a| self.vault.get(&a.id).map(|c| (a.id.clone(), c.clone())))
            .collect();
        if pending.is_empty() {
            return Ok(());
        }

        let provider = provider_for(vendor);
        let mut matched = Vec::new();
        for (id, old) in pending {
            if let Ok(Some(other)) = provider.identity(&old).await {
                if other == uid {
                    matched.push(id);
                }
            }
        }
        if matched.is_empty() {
            return Ok(());
        }
        for id in &matched {
            if let Some(a) = self.accounts.iter_mut().find(|a| &a.id == id) {
                a.platform_uid = Some(uid.to_string());
            }
        }
        self.store.save_accounts(&self.accounts)
    }

    /// 替换某账号的凭据（重新导入 / 换 token）。
    pub fn update_credential(&mut self, account_id: &str, mut cred: Credential) -> Result<()> {
        // 重新本机导入会带来一份没有网页登录态的新凭据；保留已有的 Cookie，
        // 否则用户为了改个昵称重新导入一次，网页明细就断了。
        if cred
            .cookie
            .as_deref()
            .map_or(true, |s| s.trim().is_empty())
        {
            if let Some(old) = self.vault.get(account_id) {
                if old.cookie.as_deref().is_some_and(|s| !s.trim().is_empty()) {
                    cred.cookie = old.cookie.clone();
                    cred.web_name = old.web_name.clone();
                    cred.web_uid = old.web_uid.clone();
                    cred.web_csrf = old.web_csrf.clone();
                }
            }
        }
        let hint = cred.hint();
        let acc = self
            .accounts
            .iter_mut()
            .find(|a| a.id == account_id)
            .ok_or_else(|| Error::NotFound(format!("账号 {account_id}")))?;
        acc.hint = hint;
        acc.updated_at = chrono::Local::now().timestamp();
        acc.last_error = None;
        self.vault.put(account_id, cred);
        self.vault.flush()?;
        self.store.save_accounts(&self.accounts)?;
        Ok(())
    }

    pub fn remove_account(&mut self, account_id: &str) -> Result<()> {
        let before = self.accounts.len();
        self.accounts.retain(|a| a.id != account_id);
        if self.accounts.len() == before {
            return Err(Error::NotFound(format!("账号 {account_id}")));
        }
        // 删除会传播到对端：没有墓碑的话，对端下一次同步就把它带回来了。
        self.store.add_tombstone(&Tombstone {
            account_id: account_id.to_string(),
            deleted_at: chrono::Local::now().timestamp(),
            device_id: self.device.id.clone(),
        })?;
        self.vault.remove(account_id);
        self.vault.flush()?;
        self.store.save_accounts(&self.accounts)?;
        // 账号删了，它的明细行缓存也不该继续占地方。
        let prefix = format!("{account_id}|");
        self.usage_rows.retain(|k, _| !k.starts_with(&prefix));
        self.persist_usage_rows();
        // 少了一个账号，该平台的错峰分布也变了：3 个号删到 2 个时，
        // 剩下两个要重新铺满窗口，否则界面上会出现「2 个账号 · 00:10 / 00:13」
        // 这种与「窗口内均匀错开」自相矛盾的预览。
        self.reconcile_schedules()?;
        self.store.log(&format!("删除账号 {account_id}"));
        Ok(())
    }

    pub fn set_account_enabled(&mut self, account_id: &str, enabled: bool) -> Result<()> {
        let acc = self
            .accounts
            .iter_mut()
            .find(|a| a.id == account_id)
            .ok_or_else(|| Error::NotFound(format!("账号 {account_id}")))?;
        acc.enabled = enabled;
        acc.updated_at = chrono::Local::now().timestamp();
        self.store.save_accounts(&self.accounts)?;
        Ok(())
    }

    // ------------------------------------------------------------ 采样

    /// 单个账号采样。凭据缺失时返回 NotFound，而不是编一个 0。
    pub async fn snapshot_one(&mut self, account_id: &str) -> Result<VendorSnapshot> {
        let account = self
            .accounts
            .iter()
            .find(|a| a.id == account_id)
            .cloned()
            .ok_or_else(|| Error::NotFound(format!("账号 {account_id}")))?;
        if !self.is_local_executor(&account) {
            return Err(Error::Unsupported(format!(
                "账号「{}」由另一台设备执行，本机不重复签到",
                account.label
            )));
        }
        let cred = self
            .vault
            .get(account_id)
            .cloned()
            .ok_or_else(|| Error::Auth("该账号还没有导入凭据".into()))?;

        let provider = provider_for(account.vendor);
        let mut cred2 = cred.clone();
        // 只在令牌临近过期时续期：Qoder/Trae 续期要换令牌甚至做设备签名，
        // 每个采样周期都刷既没必要也更容易触发风控。
        if provider.capabilities().token_refresh && refresh_due(&cred2) {
            if let Err(e) = provider.refresh(&mut cred2).await {
                if !cred2.has_auth() {
                    self.note_error(account_id, &e.user_message());
                    return Err(e);
                }
                self.store.log(&format!(
                    "{} 刷新令牌失败但沿用旧令牌：{}",
                    account.label,
                    e.user_message()
                ));
            }
        }
        let mut result = provider.snapshot(&account, &cred2).await;
        // 401/403 可能只是接口令牌被提前作废（本机导入随客户端换号即会如此），
        // 长效令牌还能用：强制续期后重试一次，不直接把账号判成「需重新导入」。
        if matches!(&result, Err(Error::Auth(_)))
            && force_refresh_after_auth_reject(provider.as_ref(), &mut cred2).await
        {
            result = provider.snapshot(&account, &cred2).await;
        }

        // 令牌可能被轮换，必须回写。
        if cred2.refresh_token != cred.refresh_token || cred2.access_token != cred.access_token {
            self.vault.put(account_id, cred2);
            self.vault.flush()?;
        }

        match result {
            Ok(mut snap) => {
                snap.today_gain = self.estimate_gain(account_id, snap.balance);
                self.store.append_snapshot(&snap)?;
                self.clear_error(account_id);
                Ok(snap)
            }
            Err(e) => {
                self.note_error(account_id, &e.user_message());
                Err(e)
            }
        }
    }

    /// 全量采样。一个失败不影响其它，返回 (成功列表, 失败列表)。
    pub async fn snapshot_all(&mut self) -> (Vec<VendorSnapshot>, Vec<(String, String)>) {
        let ids: Vec<String> = self
            .accounts
            .iter()
            .filter(|a| a.enabled && self.is_local_executor(a))
            .map(|a| a.id.clone())
            .collect();
        let mut ok = Vec::new();
        let mut errs = Vec::new();
        for id in ids {
            match self.snapshot_one(&id).await {
                Ok(s) => ok.push(s),
                Err(e) => {
                    let label = self
                        .find(&id)
                        .map(|a| a.label.clone())
                        .unwrap_or_else(|| id.clone());
                    errs.push((label, e.user_message()));
                }
            }
        }
        (ok, errs)
    }

    /// 用「上一次余额」推算今日新增。拿不到就是 None，不硬算。
    fn estimate_gain(&self, account_id: &str, now_balance: Option<f64>) -> Option<f64> {
        let now = now_balance?;
        // 4000 行按「每账号每天 4 条」约覆盖最近百余天，找「今天之前最后一条」足够；
        // `load_snapshots` 现在只从文件尾部读这么多，不再整份历史读入。
        let history = self.store.load_snapshots(4000).ok()?;
        // 找该账号今天之前的最后一条
        let today = chrono::Local::now().date_naive();
        let prev = history
            .iter()
            .rev()
            .find(|s| {
                s.account_id == account_id
                    && ph_core::schedule::local_from_epoch(s.captured_at)
                        .map(|d| d.date() < today)
                        .unwrap_or(false)
                    && s.balance.is_some()
            })
            .and_then(|s| s.balance)?;
        let diff = now - prev;
        if diff >= 0.0 {
            Some(diff)
        } else {
            None
        }
    }

    // ------------------------------------------------------------ 积分明细

    /// 持锁阶段：解析账号、凭据与缓存，不发网络请求。
    pub fn plan_usage_detail(
        &self,
        account_id: &str,
        from: chrono::NaiveDate,
        to: chrono::NaiveDate,
        page: u32,
        page_size: u32,
        force: bool,
    ) -> Result<UsageDetailPlan> {
        let account = self
            .accounts
            .iter()
            .find(|a| a.id == account_id)
            .cloned()
            .ok_or_else(|| Error::NotFound(format!("账号 {account_id}")))?;
        if !self.is_local_executor(&account) {
            return Err(Error::Unsupported(format!(
                "账号「{}」由另一台设备执行，本机读不到明细",
                account.label
            )));
        }
        let stored = self
            .vault
            .get(account_id)
            .cloned()
            .ok_or_else(|| Error::Auth("该账号还没有导入凭据".into()))?;
        let provider = provider_for(account.vendor);
        let cap = provider.capabilities();
        let now = chrono::Local::now().timestamp();
        let key = format!("{account_id}|{from}|{to}");
        let official = cap.usage && provider.usage_ready(&stored);
        let cached = if force {
            None
        } else {
            self.usage_rows.get(&key).cloned()
        };
        let previous = self.usage_rows.get(&key).cloned();
        let need_web_identity = matches!(
            account.vendor,
            Vendor::TraeCn | Vendor::QoderCn | Vendor::HuaweiCodeArts
        ) && (stored.web_name.is_none() || stored.web_uid.is_none())
            && stored
                .cookie
                .as_deref()
                .map(str::trim)
                .is_some_and(|s| !s.is_empty());
        Ok(UsageDetailPlan {
            account,
            stored,
            from,
            to,
            key,
            page: page.max(1),
            page_size: page_size.clamp(1, 200),
            official,
            cached,
            previous,
            need_web_identity,
            now,
        })
    }

    /// 无锁阶段：补网页身份、刷新令牌、翻页取官方明细与发放行。
    ///
    /// 缓存命中时不做任何请求：切账号/翻页应当是零网络。
    pub async fn fetch_usage_detail(plan: &UsageDetailPlan) -> UsageDetailFetched {
        let mut cred = plan.stored.clone();
        let mut identity = None;
        let mut note = None;
        let mut rows = None;
        let mut error = None;
        let mut auth_failed = false;
        let mut grants_ready = false;
        let mut grants_ok = false;
        if plan.official && plan.cached.is_none() {
            let provider = provider_for(plan.account.vendor);
            let cap = provider.capabilities();
            grants_ready = provider.usage_grants_ready(&cred);
            if plan.need_web_identity {
                if let Some(cookie) = cred
                    .cookie
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let user: Option<(Option<String>, Option<String>)> = match plan.account.vendor {
                        Vendor::TraeCn => ph_providers::trae::web_user_info(cookie)
                            .await
                            .ok()
                            .flatten()
                            .map(|u| (u.name, u.uid)),
                        Vendor::QoderCn => {
                            ph_providers::qoder::web_user_info(cookie, cred.web_csrf.as_deref())
                                .await
                                .ok()
                                .flatten()
                                .map(|u| (u.name, u.uid))
                        }
                        Vendor::HuaweiCodeArts => ph_providers::codearts::web_user_info(cookie)
                            .await
                            .ok()
                            .flatten()
                            .map(|u| (u.name, u.uid)),
                        _ => None,
                    };
                    if let Some((name, uid)) = user {
                        cred.web_name = name.clone();
                        cred.web_uid = uid.clone();
                        identity = Some((name, uid));
                    }
                }
            }
            if cap.token_refresh && refresh_due(&cred) {
                if let Err(e) = provider.refresh(&mut cred).await {
                    if !cred.has_auth() {
                        auth_failed = true;
                        note = Some(format!("官方明细读取失败：{}", e.user_message()));
                    }
                }
            }
            if !auth_failed {
                match Self::fetch_usage_rows(&plan.account, &cred, plan.from, plan.to).await {
                    Ok((mut r, daily)) => {
                        if grants_ready {
                            match provider
                                .usage_grants(&plan.account, &cred, plan.from, plan.to)
                                .await
                            {
                                Ok(grants) => {
                                    r.extend(grants);
                                    grants_ok = true;
                                }
                                Err(e) => {
                                    // 发放接口失败不能连累已经拿到的消耗数据；
                                    // 回写缓存时保留旧的获得，不能把官方发放抹成 0。
                                    if note.is_none() {
                                        note =
                                            Some(format!("官方获得读取失败：{}", e.user_message()));
                                    }
                                }
                            }
                        }
                        rows = Some((r, daily));
                    }
                    Err(e) => error = Some(e),
                }
            }
        }
        UsageDetailFetched {
            cred,
            identity,
            rows,
            error,
            note,
            auth_failed,
            grants_ready,
            grants_ok,
        }
    }

    /// 把明细页这次拿到的官方行同步进统计用的每日汇总缓存。
    ///
    /// 统计页只认 `UsageCache`；明细页如果只更新自己的行缓存，两边就是两套数据。
    /// 消耗一定以官方为准；获得只在「网页发放接口可用且本次成功」时才覆盖，
    /// 否则保留旧值——一次发放接口失败不能把历史官方获得抹成 0。
    fn sync_usage_cache_from_official(
        &mut self,
        account_id: &str,
        from: chrono::NaiveDate,
        to: chrono::NaiveDate,
        rows: &[UsageItem],
        gains_authoritative: bool,
    ) {
        let daily = daily_usage_from_rows(rows, from, to);
        let mut cache = self.store.load_usage_cache().unwrap_or_default();
        let slot = cache.days.entry(account_id.to_string()).or_default();
        for (day, incoming) in daily {
            let entry = slot.entry(day).or_default();
            entry.spent = incoming.spent;
            if gains_authoritative {
                entry.gained = incoming.gained;
            }
        }
        cache
            .fetched_at
            .insert(account_id.to_string(), chrono::Local::now().timestamp());
        if let Err(e) = self.store.save_usage_cache(&cache) {
            self.store
                .log(&format!("官方明细缓存写入失败：{}", e.user_message()));
        }
    }

    /// 持锁阶段：写回令牌/身份、更新行缓存并分页。
    pub fn apply_usage_detail(
        &mut self,
        plan: UsageDetailPlan,
        fetched: UsageDetailFetched,
    ) -> Result<UsagePage> {
        let account_id = plan.account.id.clone();
        if !self.accounts.iter().any(|a| a.id == account_id) {
            return Err(Error::NotFound(format!("账号 {account_id}")));
        }
        let cap_usage = provider_for(plan.account.vendor).capabilities().usage;
        let mut note = None;
        let mut official_ok = false;
        let mut official_rows: Vec<UsageItem> = Vec::new();
        let mut daily_aggregate = false;
        let mut stale = false;
        let mut web_auth_failed = false;

        if plan.official {
            if let Some((fetched_at, rows, daily)) = plan.cached.clone() {
                official_ok = true;
                official_rows = rows;
                daily_aggregate = daily;
                stale = plan.now - fetched_at >= USAGE_ROWS_TTL;
            } else if fetched.auth_failed {
                web_auth_failed = true;
                note = fetched.note.clone();
                if let Some(msg) = note.clone() {
                    self.note_error(&account_id, &msg);
                }
            } else if let Some(e) = fetched.error.as_ref() {
                // 明细失败以前只进 note：出问题时翻日志什么也看不到，只能靠猜。
                // 记一行到当日日志，带上账号与区间，下次「没有数据」能直接对账。
                self.store.log(&format!(
                    "明细读取失败 {} {}~{}：{}",
                    plan.account.label,
                    plan.from,
                    plan.to,
                    e.user_message()
                ));
                if let Some((fetched_at, rows, daily)) = plan.previous.clone() {
                    // 刷新失败不该把已有内容变成空白，退回上次结果并说明。
                    official_ok = true;
                    official_rows = rows;
                    daily_aggregate = daily;
                    stale = plan.now - fetched_at >= USAGE_ROWS_TTL;
                    note = Some(format!("刷新失败，显示上次读取的结果：{}", e.user_message()));
                } else {
                    if matches!(e, Error::Auth(_)) {
                        web_auth_failed = true;
                        self.note_error(&account_id, &e.user_message());
                    }
                    note = Some(format!("官方明细读取失败：{}", e.user_message()));
                }
            } else if let Some((rows, daily)) = fetched.rows.clone() {
                official_ok = true;
                official_rows = rows.clone();
                daily_aggregate = daily;
                self.remember_usage_rows(plan.key.clone(), plan.now, rows, daily);
                self.sync_usage_cache_from_official(
                    &account_id,
                    plan.from,
                    plan.to,
                    &official_rows,
                    fetched.grants_ready && fetched.grants_ok,
                );
            }

            // 令牌可能被轮换、网页身份可能刚补全，必须回写；期间重新登录过就不覆盖新 Cookie。
            let mut current = self
                .vault
                .get(&account_id)
                .cloned()
                .unwrap_or_else(|| plan.stored.clone());
            if current.cookie == plan.stored.cookie {
                current.access_token = fetched.cred.access_token.clone();
                current.refresh_token = fetched.cred.refresh_token.clone();
                current.expires_at = fetched.cred.expires_at;
                if let Some((name, uid)) = fetched.identity.clone() {
                    current.web_name = name;
                    current.web_uid = uid;
                }
                if current.access_token != plan.stored.access_token
                    || current.refresh_token != plan.stored.refresh_token
                    || current.web_name != plan.stored.web_name
                    || current.web_uid != plan.stored.web_uid
                {
                    self.vault.put(&account_id, current.clone());
                    let _ = self.vault.flush();
                }
            }
            let mut identity_mismatch = false;
            if matches!(
                plan.account.vendor,
                Vendor::TraeCn | Vendor::QoderCn | Vendor::HuaweiCodeArts
            ) {
                if web_identity_note(&current, plan.account.nickname.as_deref()).is_some() {
                    // 只留标记给接口用；界面已不再据此提示「换号/重新登录」。
                    identity_mismatch = true;
                }
            }
            return self.usage_page_from_rows(
                plan,
                official_rows,
                daily_aggregate,
                official_ok,
                stale,
                note,
                identity_mismatch,
                web_auth_failed,
            );
        }

        // 登录入口已统一到「账号导入」，明细区不再提示「先登录网页」。
        if !cap_usage {
            note = Some("该平台官方明细尚未接入".into());
        }
        let identity_mismatch = matches!(
            plan.account.vendor,
            Vendor::TraeCn | Vendor::QoderCn | Vendor::HuaweiCodeArts
        ) && web_identity_note(&plan.stored, plan.account.nickname.as_deref()).is_some();
        self.usage_page_from_rows(
            plan,
            official_rows,
            daily_aggregate,
            official_ok,
            stale,
            note,
            identity_mismatch,
            web_auth_failed,
        )
    }

    /// 排序并切出当前页。
    fn usage_page_from_rows(
        &self,
        plan: UsageDetailPlan,
        mut official_rows: Vec<UsageItem>,
        daily_aggregate: bool,
        official_ok: bool,
        stale: bool,
        note: Option<String>,
        identity_mismatch: bool,
        web_auth_failed: bool,
    ) -> Result<UsagePage> {
        // 旧版本缓存里可能混过本机签到行；官方唯一之后统一剔掉。
        official_rows.retain(|i| i.source == "official");
        let mut filled_gains = false;
        if official_ok {
            let before = official_rows.len();
            official_rows.extend(self.cached_gain_rows(
                &plan.account.id,
                plan.from,
                plan.to,
                &official_rows,
            ));
            filled_gains = official_rows.len() > before;
        }
        official_rows.sort_by(|a, b| b.at.unwrap_or(0).cmp(&a.at.unwrap_or(0)));
        let total = official_rows.len();
        let spent = official_rows
            .iter()
            .filter(|i| i.delta < 0.0)
            .map(|i| -i.delta)
            .sum();
        let gained = official_rows
            .iter()
            .filter(|i| i.delta > 0.0)
            .map(|i| i.delta)
            .sum();
        let start = ((plan.page as usize - 1) * plan.page_size as usize).min(total);
        let end = (start + plan.page_size as usize).min(total);
        // 网页会话的两个时间点：什么时候登录的、最近一次成功读到官方明细是什么时候。
        // 前者在凭据里，后者在每日汇总缓存里（不额外写盘）。
        // `has_web_cookie` 与 `web_login_at` 分开：旧版本只存了 Cookie 没存时间，
        // 这种情况要如实告诉用户「时间没记下来」，不能当成没登录过。
        let has_web_cookie = plan.stored.cookie.is_some();
        let web_login_at = plan.stored.web_login_at;
        let web_last_ok_at = self
            .store
            .load_usage_cache()
            .ok()
            .and_then(|c| c.fetched_at.get(&plan.account.id).copied());
        Ok(UsagePage {
            items: official_rows[start..end].to_vec(),
            total,
            has_more: end < total,
            official: official_ok,
            identity_mismatch,
            daily_aggregate,
            spent,
            gained,
            note,
            // 本次用每日汇总补过获得：说明行缓存不完整，让界面后台再拉一次。
            stale: stale || filled_gains,
            has_web_cookie,
            web_login_at,
            web_last_ok_at,
            web_auth_failed,
        })
    }

    /// 读取某账号的积分明细。
    ///
    /// 只返回官方数据；没有网页登录态或接口失败时返回空列表并在 `note`
    /// 里说清原因，界面据此提示用户登录网页或稍后重试。
    /// 不再混合本机签到记录，保证「统计」与「明细」看到的是同一份官方口径。
    pub async fn usage_detail(
        &mut self,
        account_id: &str,
        from: chrono::NaiveDate,
        to: chrono::NaiveDate,
        page: u32,
        page_size: u32,
        force: bool,
    ) -> Result<UsagePage> {
        let account = self
            .accounts
            .iter()
            .find(|a| a.id == account_id)
            .cloned()
            .ok_or_else(|| Error::NotFound(format!("账号 {account_id}")))?;
        if !self.is_local_executor(&account) {
            return Err(Error::Unsupported(format!(
                "账号「{}」由另一台设备执行，本机读不到明细",
                account.label
            )));
        }
        let mut stored = self
            .vault
            .get(account_id)
            .cloned()
            .ok_or_else(|| Error::Auth("该账号还没有导入凭据".into()))?;
        // 旧版本保存的网页登录态没有 web_name；这里补一次，用户不必为了
        // 触发身份识别而重新登录。成功后写回凭据仓，避免每次明细都查。
        if matches!(
            account.vendor,
            Vendor::TraeCn | Vendor::QoderCn | Vendor::HuaweiCodeArts
        ) && (stored.web_name.is_none() || stored.web_uid.is_none())
        {
            if let Some(cookie) = stored
                .cookie
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let user: Option<(Option<String>, Option<String>)> = match account.vendor {
                    Vendor::TraeCn => ph_providers::trae::web_user_info(cookie)
                        .await
                        .ok()
                        .flatten()
                        .map(|u| (u.name, u.uid)),
                    Vendor::QoderCn => {
                        ph_providers::qoder::web_user_info(cookie, stored.web_csrf.as_deref())
                            .await
                            .ok()
                            .flatten()
                            .map(|u| (u.name, u.uid))
                    }
                    Vendor::HuaweiCodeArts => ph_providers::codearts::web_user_info(cookie)
                        .await
                        .ok()
                        .flatten()
                        .map(|u| (u.name, u.uid)),
                    _ => None,
                };
                if let Some((name, uid)) = user {
                    stored.web_name = name;
                    stored.web_uid = uid;
                    self.vault.put(account_id, stored.clone());
                    let _ = self.vault.flush();
                }
            }
        }
        let provider = provider_for(account.vendor);
        let cap = provider.capabilities();
        let page = page.max(1);
        let page_size = page_size.clamp(1, 200);

        let mut note = None;
        let mut official_rows: Vec<UsageItem> = Vec::new();
        let mut official_ok = false;
        let mut daily_aggregate = false;
        // 结果来自旧缓存（超过新鲜期）时为 true，界面据此后台静默刷新。
        let mut stale = false;

        if cap.usage && provider.usage_ready(&stored) {
            let mut cred = stored.clone();
            let mut auth_failed = false;
            if cap.token_refresh && refresh_due(&cred) {
                if let Err(e) = provider.refresh(&mut cred).await {
                    if !cred.has_auth() {
                        auth_failed = true;
                        self.note_error(account_id, &e.user_message());
                        note = Some(format!("官方明细读取失败：{}", e.user_message()));
                    }
                }
            }
            if !auth_failed {
                // 一次把区间内的官方行取全，再统一分页；
                // 否则「每页 10 条」会被额外的行撑破。
                let key = format!("{account_id}|{from}|{to}");
                let now = chrono::Local::now().timestamp();
                // 缓存优先：有就直接返回，翻页不再打官方接口；只在过期时打 stale 标记。
                let cached = if force {
                    None
                } else {
                    self.usage_rows.get(&key).cloned()
                };
                match cached {
                    Some((fetched_at, rows, daily)) => {
                        official_ok = true;
                        official_rows = rows;
                        daily_aggregate = daily;
                        stale = now - fetched_at >= USAGE_ROWS_TTL;
                    }
                    None => {
                        // 强制刷新失败时还有这份旧结果可以兜底。
                        let previous = self.usage_rows.get(&key).cloned();
                        match Self::fetch_usage_rows(&account, &cred, from, to).await {
                            Ok((mut rows, daily)) => {
                                // 发放行并入同一份缓存：否则每翻一页都要再请求一次发放接口。
                                match provider.usage_grants(&account, &cred, from, to).await {
                                    Ok(grants) => rows.extend(grants),
                                    Err(e) => {
                                        if note.is_none() {
                                            note = Some(format!(
                                                "官方获得读取失败：{}",
                                                e.user_message()
                                            ));
                                        }
                                    }
                                }
                                official_ok = true;
                                official_rows = rows.clone();
                                daily_aggregate = daily;
                                self.remember_usage_rows(key, now, rows, daily);
                            }
                            Err(e) => {
                                if let Some((fetched_at, rows, daily)) = previous {
                                    // 刷新失败不该把已有内容变成空白，退回上次结果并说明。
                                    official_ok = true;
                                    official_rows = rows;
                                    daily_aggregate = daily;
                                    stale = now - fetched_at >= USAGE_ROWS_TTL;
                                    note = Some(format!(
                                        "刷新失败，显示上次读取的结果：{}",
                                        e.user_message()
                                    ));
                                } else {
                                    if matches!(e, Error::Auth(_)) {
                                        self.note_error(account_id, &e.user_message());
                                    }
                                    note = Some(format!("官方明细读取失败：{}", e.user_message()));
                                }
                            }
                        }
                    }
                }
            }
            // 令牌可能被轮换，必须回写。
            if cred.refresh_token != stored.refresh_token
                || cred.access_token != stored.access_token
            {
                self.vault.put(account_id, cred);
                self.vault.flush()?;
            }
        } else if !cap.usage {
            // 登录入口统一到「账号导入」；支持官方明细、只是缺网页登录态时，
            // 明细区只留空状态，不再提示「先登录网页」。
            note = Some("该平台官方明细尚未接入".into());
        }

        // 网页登录态可能属于另一个账号：登错号时接口返回的是别人的数据。
        // 只留标记给接口用；界面已不再据此提示「换号/重新登录」。
        let mut identity_mismatch = false;
        if matches!(
            account.vendor,
            Vendor::TraeCn | Vendor::QoderCn | Vendor::HuaweiCodeArts
        ) && web_identity_note(&stored, account.nickname.as_deref()).is_some()
        {
            identity_mismatch = true;
        }

        // 只保留官方行；旧版本缓存里混过的本机签到行在这里统一剔掉。
        let mut all = official_rows;
        all.retain(|i| i.source == "official");
        let mut filled_gains = false;
        if official_ok {
            let before = all.len();
            all.extend(self.cached_gain_rows(account_id, from, to, &all));
            filled_gains = all.len() > before;
        }
        all.sort_by(|a, b| b.at.unwrap_or(0).cmp(&a.at.unwrap_or(0)));
        let total = all.len();
        let spent = all
            .iter()
            .filter(|i| i.delta < 0.0)
            .map(|i| -i.delta)
            .sum();
        let gained = all
            .iter()
            .filter(|i| i.delta > 0.0)
            .map(|i| i.delta)
            .sum();
        let start = ((page as usize - 1) * page_size as usize).min(total);
        let end = (start + page_size as usize).min(total);
        let web_last_ok_at = self
            .store
            .load_usage_cache()
            .ok()
            .and_then(|c| c.fetched_at.get(account_id).copied());
        Ok(UsagePage {
            // 这条旧的一次性路径不做「登录态失效」分类，交给 apply_usage_detail。
            web_auth_failed: false,
            items: all[start..end].to_vec(),
            total,
            has_more: end < total,
            official: official_ok,
            identity_mismatch,
            daily_aggregate,
            spent,
            gained,
            note,
            stale: stale || filled_gains,
            has_web_cookie: stored.cookie.is_some(),
            web_login_at: stored.web_login_at,
            web_last_ok_at,
        })
    }

    /// 记住某区间的官方行：更新内存、淘汰最旧条目并落盘。
    fn remember_usage_rows(
        &mut self,
        key: String,
        at: i64,
        rows: Vec<UsageItem>,
        daily_aggregate: bool,
    ) {
        self.usage_rows.insert(key, (at, rows, daily_aggregate));
        while self.usage_rows.len() > USAGE_ROWS_MAX {
            let oldest = self
                .usage_rows
                .iter()
                .min_by_key(|(_, (t, _, _))| *t)
                .map(|(k, _)| k.clone());
            match oldest {
                Some(k) => {
                    self.usage_rows.remove(&k);
                }
                None => break,
            }
        }
        self.persist_usage_rows();
    }

    /// 把内存里的明细行缓存写回磁盘；写失败只记日志，不影响明细本身展示。
    fn persist_usage_rows(&self) {
        let cache = ph_core::UsageRowsCache {
            entries: self
                .usage_rows
                .iter()
                .map(|(k, (t, rows, daily))| {
                    (
                        k.clone(),
                        ph_core::UsageRowsEntry {
                            fetched_at: *t,
                            rows: rows.clone(),
                            daily_aggregate: *daily,
                        },
                    )
                })
                .collect(),
        };
        if let Err(e) = self.store.save_usage_rows(&cache) {
            self.store
                .log(&format!("明细行缓存写入失败：{}", e.user_message()));
        }
    }

    /// 取一份「带网页登录态」的账号清单，供外部做会话保活探测。
    ///
    /// 只读内存、不碰网络（D32）：调用方拿到 Cookie 后在锁外自行发请求。
    /// 返回的是副本，调用方过期了也不影响仓库里的凭据。
    pub fn web_session_cookies(&self) -> Vec<WebCookieRef> {
        self.accounts
            .iter()
            .filter_map(|a| {
                let cred = self.vault.get(&a.id)?;
                let cookie = cred
                    .cookie
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())?;
                Some(WebCookieRef {
                    account_id: a.id.clone(),
                    label: a.label.clone(),
                    vendor: a.vendor,
                    cookie: cookie.to_string(),
                })
            })
            .collect()
    }

    /// 保存网页登录态（Trae / Qoder / 华为云码道的官方明细用得到）。
    ///
    /// Cookie 只写进加密凭据仓，不落日志；同时清掉该账号的明细行缓存，
    /// 让下一次打开明细立刻改用官方数据，而不是继续显示降级结果。
    pub fn set_web_cookie(
        &mut self,
        account_id: &str,
        cookie: String,
        web_name: Option<String>,
        web_uid: Option<String>,
        web_csrf: Option<String>,
    ) -> Result<Option<bool>> {
        if !self.accounts.iter().any(|a| a.id == account_id) {
            return Err(Error::NotFound(format!("账号 {account_id}")));
        }
        let mut cred = self
            .vault
            .get(account_id)
            .cloned()
            .ok_or_else(|| Error::Auth("该账号还没有导入凭据".into()))?;
        // 只用平台唯一的 UserID 判断，昵称只用于提示文案。
        // 昵称可能重复或可修改，不能作为身份依据。
        let matches = match (
            web_uid.as_deref().map(str::trim).filter(|s| !s.is_empty()),
            cred.platform_uid
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty()),
        ) {
            (Some(w), Some(p)) => Some(w == p),
            _ => None,
        };
        cred.cookie = Some(cookie);
        cred.web_name = web_name;
        cred.web_uid = web_uid;
        cred.web_csrf = web_csrf;
        // 记下这次登录的时间：网页会话不会续期，界面据此提示「登录多久了、
        // 最近一次成功读取是什么时候」，而不是编一个到期时刻（D49）。
        cred.web_login_at = Some(chrono::Local::now().timestamp());
        self.vault.put(account_id, cred);
        self.vault.flush()?;
        let prefix = format!("{account_id}|");
        self.usage_rows.retain(|k, _| !k.starts_with(&prefix));
        self.persist_usage_rows();
        // 网页登录补上了官方「获得」能力：登录前统计缓存可能把整个区间
        // 记成「获得 0」，只清明细行缓存不够，每日汇总也必须作废，
        // 下一次统计加载才会重新拉取官方发放（例如 Qoder 11/20 的 100+300）。
        if let Ok(mut cache) = self.store.load_usage_cache() {
            let had_days = cache.days.remove(account_id).is_some();
            let had_at = cache.fetched_at.remove(account_id).is_some();
            if had_days || had_at {
                if let Err(e) = self.store.save_usage_cache(&cache) {
                    self.store
                        .log(&format!("官方明细缓存清理失败：{}", e.user_message()));
                }
            }
        }
        self.usage_backfill_at
            .retain(|k, _| !k.starts_with(&prefix));
        Ok(matches)
    }

    /// 用一次网页登录直接建账号（平台没有 OAuth 授权页时用）。
    ///
    /// 豆包工作这类平台只能在应用内打开网页登录：登录成功拿到的是一份网页会话，
    /// 不是可以换令牌的授权码。这里把会话连同平台 uid 一起落库，并交给
    /// `upsert_account` 按 uid 去重——重复登录同一个号只会更新凭据，不会多一条。
    pub fn create_web_account(
        &mut self,
        vendor: Vendor,
        label: Option<String>,
        cookie: String,
        web_name: Option<String>,
        web_uid: Option<String>,
        web_csrf: Option<String>,
    ) -> Result<(Account, bool)> {
        let cred = Credential {
            cookie: Some(cookie),
            web_name: web_name.clone(),
            web_uid: web_uid.clone(),
            platform_uid: web_uid,
            web_csrf,
            web_login_at: Some(chrono::Local::now().timestamp()),
            ..Default::default()
        };
        // 有昵称就用昵称当默认名字，和本机导入保持一致。
        let nickname = web_name.clone();
        let label = label
            .filter(|s| !s.trim().is_empty())
            .or_else(|| web_name.filter(|s| !s.trim().is_empty()))
            .unwrap_or_else(|| format!("{} 账号", vendor.display()));
        let (account, existed, _merged) = self.upsert_account(vendor, label, cred)?;
        // 来源写「网页登录」，账号列表才会像其它平台一样显示这次登录方式。
        self.apply_identity_meta(&account.id, nickname, "browser")?;
        let account = self
            .accounts()
            .iter()
            .find(|a| a.id == account.id)
            .cloned()
            .unwrap_or(account);
        Ok((account, existed))
    }

    /// 取回区间内全部官方明细行（自动翻页）；同时告诉调用方是否只是每日合计。
    ///
    /// 首页按平台允许的最大页大小请求，拿到 `total` 后把剩余页按每批 4 个并发：
    /// Trae 单页只有 50 条，串行翻 20 页会让首次打开明细等上好几秒。
    async fn fetch_usage_rows(
        account: &Account,
        cred: &Credential,
        from: chrono::NaiveDate,
        to: chrono::NaiveDate,
    ) -> Result<(Vec<UsageItem>, bool)> {
        let provider = provider_for(account.vendor);
        let page_size = provider.usage_page_size().max(1);
        let first = provider
            .usage_page(account, cred, from, to, 1, page_size)
            .await?;
        let total = first.total;
        let mut rows = first.items;
        let mut daily_aggregate = first.daily_aggregate;
        let mut has_more = first.has_more;
        // 平台报了总条数就按它换算页数；没报就一路翻到 `has_more == false`。
        let pages = if total > rows.len() {
            ((total + page_size as usize - 1) / page_size as usize).min(20)
        } else {
            20
        };
        let mut page = 2u32;
        while has_more && page as usize <= pages {
            let end = (page + 4).min(pages as u32 + 1);
            let batch: Vec<u32> = (page..end).collect();
            let results = futures::future::join_all(
                batch
                    .iter()
                    .map(|p| provider.usage_page(account, cred, from, to, *p, page_size)),
            )
            .await;
            has_more = false;
            for result in results {
                let p = result?;
                daily_aggregate |= p.daily_aggregate;
                has_more |= p.has_more;
                rows.extend(p.items);
            }
            page = end;
        }
        Ok((rows, daily_aggregate))
    }

    /// 官方每日汇总里已有获得、但明细行没带回来的那些天，补一条汇总行。
    ///
    /// 发放接口失败或行缓存还是旧版本时，明细页不能只剩消耗；用同一份官方
    /// 每日缓存补差额，保证「明细获得合计」与「统计新增」始终一致。
    fn cached_gain_rows(
        &self,
        account_id: &str,
        from: chrono::NaiveDate,
        to: chrono::NaiveDate,
        rows: &[UsageItem],
    ) -> Vec<UsageItem> {
        use std::collections::BTreeMap;
        let cache = self.store.load_usage_cache().unwrap_or_default();
        let Some(days) = cache.days.get(account_id) else {
            return Vec::new();
        };
        // 明细行里已有的官方获得，按天累加；缺的差额才补汇总行。
        let mut present: BTreeMap<chrono::NaiveDate, f64> = BTreeMap::new();
        for row in rows.iter().filter(|r| r.delta > 0.0) {
            let Some(at) = row.at else { continue };
            let Some(dt) = ph_core::schedule::local_from_epoch(at) else {
                continue;
            };
            *present.entry(dt.date()).or_default() += row.delta;
        }
        let mut out = Vec::new();
        for (day, usage) in days {
            if usage.gained <= 0.0 {
                continue;
            }
            let Ok(date) = chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d") else {
                continue;
            };
            if date < from || date > to {
                continue;
            }
            let missing = usage.gained - present.get(&date).copied().unwrap_or(0.0);
            if missing <= 0.01 {
                continue;
            }
            let Some(noon) = date.and_hms_opt(12, 0, 0) else {
                continue;
            };
            let at = local_epoch(noon);
            out.push(UsageItem {
                id: format!("cache-grant-{account_id}-{day}"),
                at: Some(at),
                time_text: None,
                delta: missing,
                kind: "grant".into(),
                title: "官方发放".into(),
                detail: Some("官方每日汇总".into()),
                source: "official".into(),
            });
        }
        out
    }

    /// 批量刷新官方明细的每日汇总缓存。
    ///
    /// `ttl_secs` 内刚抓过的账号直接跳过：自动刷新没必要每隔几分钟就把
    /// 近 30 天的消耗流水重新拉一遍。
    pub async fn refresh_usage_all(&mut self, days: i64, ttl_secs: i64) {
        let ids: Vec<String> = self
            .accounts
            .iter()
            .filter(|a| a.enabled && self.is_local_executor(a))
            .filter(|a| provider_for(a.vendor).capabilities().usage)
            .map(|a| a.id.clone())
            .collect();
        if ids.is_empty() {
            return;
        }
        let cache = self.store.load_usage_cache().unwrap_or_default();
        let now = chrono::Local::now().timestamp();
        for id in ids {
            if ttl_secs > 0 {
                if let Some(t) = cache.fetched_at.get(&id) {
                    if now - *t < ttl_secs {
                        continue;
                    }
                }
            }
            if let Err(e) = self.refresh_usage(&id, days).await {
                let label = self
                    .find(&id)
                    .map(|a| a.label.clone())
                    .unwrap_or_else(|| id.clone());
                self.store
                    .log(&format!("{label} 官方明细刷新失败：{}", e.user_message()));
            }
        }
    }

    /// 刷新单个账号最近 `days` 天的官方明细。
    ///
    /// 首次（或隔了几天没打开）回填 `days` 天；缓存已经覆盖到昨天时只补最近两天，
    /// 因为历史流水不会变，每次刷新都翻完整 30 天纯属浪费上游配额。
    async fn refresh_usage(&mut self, account_id: &str, days: i64) -> Result<()> {
        let today = chrono::Local::now().date_naive();
        let yesterday_key = (today - chrono::Duration::days(1))
            .format("%Y-%m-%d")
            .to_string();
        let covered = self
            .store
            .load_usage_cache()
            .unwrap_or_default()
            .days
            .get(account_id)
            .map(|m| m.contains_key(&yesterday_key))
            .unwrap_or(false);
        let span = if covered { 2 } else { days.clamp(1, 60) };
        let from = today - chrono::Duration::days(span - 1);
        self.refresh_usage_range(account_id, from, today).await
    }

    /// 拉取某账号 `[from, to]` 的官方明细，写成按天汇总缓存。
    ///
    /// 消耗流水与发放行（活动 / 礼包）一起并入：明细页看到的「获得」与统计页的
    /// 「新增」必须同源，都只认官方数据。
    /// 区间内**每一天都会写入**（没有消耗就是 0）：官方数据一旦覆盖某天，
    /// 统计就应相信它，而不是继续用余额反推。
    async fn refresh_usage_range(
        &mut self,
        account_id: &str,
        from: chrono::NaiveDate,
        to: chrono::NaiveDate,
    ) -> Result<()> {
        if to < from {
            return Ok(());
        }
        let account = self
            .accounts
            .iter()
            .find(|a| a.id == account_id)
            .cloned()
            .ok_or_else(|| Error::NotFound(format!("账号 {account_id}")))?;
        if !self.is_local_executor(&account) {
            return Ok(());
        }
        let stored = self
            .vault
            .get(account_id)
            .cloned()
            .ok_or_else(|| Error::Auth("该账号还没有导入凭据".into()))?;
        let provider = provider_for(account.vendor);
        let cap = provider.capabilities();
        if !cap.usage || !provider.usage_ready(&stored) {
            return Ok(());
        }

        let mut cred = stored.clone();
        if cap.token_refresh && refresh_due(&cred) {
            if let Err(e) = provider.refresh(&mut cred).await {
                if !cred.has_auth() {
                    return Err(e);
                }
            }
        }

        let mut rows = Self::fetch_usage_rows(&account, &cred, from, to)
            .await?
            .0;
        // 发放行与消耗走不同接口：发放失败不能连累已经拿到的消耗数据；
        // 但发放拿不到时也不能把之前缓存的官方获得抹成 0。
        let grants_ready = provider.usage_grants_ready(&cred);
        let grants = if grants_ready {
            provider.usage_grants(&account, &cred, from, to).await.ok()
        } else {
            None
        };
        let gains_authoritative = grants.is_some();
        if let Some(grants) = grants {
            rows.extend(grants);
        }

        if cred.refresh_token != stored.refresh_token || cred.access_token != stored.access_token {
            self.vault.put(account_id, cred);
            self.vault.flush()?;
        }

        let daily = daily_usage_from_rows(&rows, from, to);
        let mut cache = self.store.load_usage_cache().unwrap_or_default();
        let from_key = from.format("%Y-%m-%d").to_string();
        let to_key = to.format("%Y-%m-%d").to_string();
        let slot = cache.days.entry(account_id.to_string()).or_default();
        slot.retain(|k, _| k.as_str() < from_key.as_str() || k.as_str() > to_key.as_str());
        for (day, incoming) in daily {
            let had = slot.contains_key(&day);
            let entry = slot.entry(day).or_default();
            entry.spent = incoming.spent;
            // 发放接口没跑成（缺网页登录态或上游失败）时保留旧值；
            // 新的一天没有旧值，只能先记 0。
            if gains_authoritative || !had {
                entry.gained = incoming.gained;
            }
        }
        cache
            .fetched_at
            .insert(account_id.to_string(), chrono::Local::now().timestamp());
        self.store.save_usage_cache(&cache)?;
        Ok(())
    }

    /// 按需补齐统计页所需区间的官方日汇总。
    ///
    /// 只补缓存里缺的日期；已有的历史日不会再变，不必重复拉。
    /// 按自然月切段：一次翻一整年的流水容易被分页上限截断，也会让单次请求过慢。
    /// 返回 true 表示至少成功补了一段，界面据此重绘。
    ///
    /// 失败只记日志、不向上抛：统计页照旧用已有的官方缓存绘图。
    pub async fn backfill_usage_range(
        &mut self,
        vendor: Option<Vendor>,
        from: chrono::NaiveDate,
        to: chrono::NaiveDate,
    ) -> bool {
        use chrono::Datelike;

        let today = chrono::Local::now().date_naive();
        let to = to.min(today);
        if to < from {
            return false;
        }
        // 候选账号：启用、本机执行、凭据具备官方明细能力（Trae 未登录网页时跳过）。
        let ids: Vec<String> = self
            .accounts
            .iter()
            .filter(|a| vendor.is_none_or(|v| a.vendor == v))
            .filter(|a| a.enabled && self.is_local_executor(a))
            .filter(|a| {
                let p = provider_for(a.vendor);
                p.capabilities().usage
                    && self
                        .vault
                        .get(&a.id)
                        .map(|c| p.usage_ready(c))
                        .unwrap_or(false)
            })
            .map(|a| a.id.clone())
            .collect();
        if ids.is_empty() {
            return false;
        }

        // 按自然月切段。
        let mut chunks: Vec<(chrono::NaiveDate, chrono::NaiveDate)> = Vec::new();
        let mut cursor = from;
        while cursor <= to {
            let (ny, nm) = if cursor.month() == 12 {
                (cursor.year() + 1, 1)
            } else {
                (cursor.year(), cursor.month() + 1)
            };
            let month_end = chrono::NaiveDate::from_ymd_opt(ny, nm, 1)
                .map(|d| d - chrono::Duration::days(1))
                .unwrap_or(to);
            let end = month_end.min(to);
            chunks.push((cursor, end));
            cursor = end + chrono::Duration::days(1);
        }

        let cache = self.store.load_usage_cache().unwrap_or_default();
        let now = chrono::Local::now().timestamp();
        let mut did = false;
        for id in &ids {
            for (start, end) in &chunks {
                if usage_range_covered(&cache, id, *start, *end) {
                    continue;
                }
                // 失败重试节流：同账号同区间 5 分钟内只试一次。
                let key = format!("{id}|{start}|{end}");
                if now - self.usage_backfill_at.get(&key).copied().unwrap_or(0)
                    < USAGE_BACKFILL_TTL
                {
                    continue;
                }
                self.usage_backfill_at.insert(key, now);
                if let Err(e) = self.refresh_usage_range(id, *start, *end).await {
                    let label = self
                        .find(id)
                        .map(|a| a.label.clone())
                        .unwrap_or_else(|| id.clone());
                    self.store.log(&format!(
                        "{label} 官方明细补拉失败（{} ~ {}）：{}",
                        start.format("%Y-%m-%d"),
                        end.format("%Y-%m-%d"),
                        e.user_message()
                    ));
                    continue;
                }
                did = true;
            }
        }
        did
    }

    /// 持锁阶段：生成统计补拉任务，不联网。
    ///
    /// 只保留「该月有余额采样 / 签到 / 已有非零明细」的月份：用户整月没操作时，
    /// 平台也没有流水可拉，跳过可以少打很多空请求。
    ///
    /// `focus` 是用户此刻正在看的那一天：它所在的月份**不看证据**也要补拉。
    /// 证据只能证明「本地见过数据」，证明不了「平台没有数据」——10 月本地只有
    /// 一条明细、没有快照/签到时，旧逻辑会跳过整个 10 月，统计页永远显示
    /// 「该时段还没有官方明细」，而明细页手动一查就有数据。
    pub fn plan_usage_backfill(
        &mut self,
        vendor: Option<Vendor>,
        from: chrono::NaiveDate,
        to: chrono::NaiveDate,
        focus: Option<chrono::NaiveDate>,
    ) -> Vec<BackfillAccountPlan> {
        use chrono::Datelike;

        let today = chrono::Local::now().date_naive();
        let to = to.min(today);
        if to < from {
            return Vec::new();
        }
        let mut ids: Vec<(String, Credential)> = Vec::new();
        for a in self.accounts.iter() {
            if vendor.is_some_and(|v| a.vendor != v)
                || !a.enabled
                || !self.is_local_executor(a)
            {
                continue;
            }
            let p = provider_for(a.vendor);
            if !p.capabilities().usage {
                continue;
            }
            let Some(cred) = self.vault.get(&a.id).cloned() else {
                continue;
            };
            if !p.usage_ready(&cred) {
                continue;
            }
            ids.push((a.id.clone(), cred));
        }
        if ids.is_empty() {
            return Vec::new();
        }

        // 证据集合：该月有余额采样、签到或已有非零明细，才值得补拉。
        let mut evidence: std::collections::HashSet<String> = std::collections::HashSet::new();
        for s in self.store.load_all_snapshots().unwrap_or_default() {
            if let Some(dt) = ph_core::schedule::local_from_epoch(s.captured_at) {
                evidence.insert(format!("{}|{}", s.account_id, dt.format("%Y-%m")));
            }
        }
        for e in self.store.load_all_events().unwrap_or_default() {
            if let Some(dt) = ph_core::schedule::local_from_epoch(e.at) {
                evidence.insert(format!("{}|{}", e.account_id, dt.format("%Y-%m")));
            }
        }
        let cache = self.store.load_usage_cache().unwrap_or_default();
        for (id, days) in &cache.days {
            for (key, day) in days {
                if day.spent > 0.0 || day.gained > 0.0 {
                    if let Ok(d) = chrono::NaiveDate::parse_from_str(key, "%Y-%m-%d") {
                        evidence.insert(format!("{id}|{}", d.format("%Y-%m")));
                    }
                }
            }
        }

        // 按自然月切段。
        let mut chunks: Vec<(chrono::NaiveDate, chrono::NaiveDate)> = Vec::new();
        let mut cursor = from;
        while cursor <= to {
            let (ny, nm) = if cursor.month() == 12 {
                (cursor.year() + 1, 1)
            } else {
                (cursor.year(), cursor.month() + 1)
            };
            let month_end = chrono::NaiveDate::from_ymd_opt(ny, nm, 1)
                .map(|d| d - chrono::Duration::days(1))
                .unwrap_or(to);
            let end = month_end.min(to);
            chunks.push((cursor, end));
            cursor = end + chrono::Duration::days(1);
        }

        let now = chrono::Local::now().timestamp();
        let mut out = Vec::new();
        for (id, cred) in ids {
            let Some(account) = self.accounts.iter().find(|a| a.id == id).cloned() else {
                continue;
            };
            let mut wanted = Vec::new();
            for (start, end) in &chunks {
                if usage_range_covered(&cache, &id, *start, *end) {
                    continue;
                }
                // 失败重试节流：同账号同区间 5 分钟内只试一次。
                let key = format!("{id}|{start}|{end}");
                if now - self.usage_backfill_at.get(&key).copied().unwrap_or(0)
                    < USAGE_BACKFILL_TTL
                {
                    continue;
                }
                // 只补有数据的月份；当前自然月与用户正在看的月份始终保留
                // （本月流水还在增长；用户正在看的月份要能自证有没有数据）。
                let current = start.year() == today.year() && start.month() == today.month();
                let focused = focus.is_some_and(|f| {
                    f.year() == start.year() && f.month() == start.month()
                });
                if !current && !focused && !evidence.contains(&format!("{id}|{}", start.format("%Y-%m"))) {
                    continue;
                }
                self.usage_backfill_at.insert(key, now);
                wanted.push((*start, *end));
            }
            if !wanted.is_empty() {
                out.push(BackfillAccountPlan {
                    account,
                    cred,
                    chunks: wanted,
                });
            }
        }
        out
    }

    /// 按作用域规划补拉：先复用 `plan_usage_backfill`，再按账号 `retain`。
    ///
    /// 账号作用域时先把 vendor 收敛到该账号的平台：否则会按「全部平台」规划，
    /// 给不相干的账号也打上 5 分钟节流标记，另外几处补拉会被无辜挡掉。
    pub fn plan_usage_backfill_for(
        &mut self,
        scope: &TrendScope,
        from: chrono::NaiveDate,
        to: chrono::NaiveDate,
        focus: Option<chrono::NaiveDate>,
    ) -> Vec<BackfillAccountPlan> {
        let vendor = match &scope.account_id {
            // 账号作用域：没给平台就用该账号的平台，别按「全部平台」去规划。
            Some(id) => scope.vendor.or_else(|| self.find(id).map(|a| a.vendor)),
            None => scope.vendor,
        };
        let mut plans = self.plan_usage_backfill(vendor, from, to, focus);
        if let Some(id) = scope.account_id.as_deref() {
            plans.retain(|p| p.account_id() == id);
        }
        plans
    }

    /// 聚焦月份是否**真的会补拉**（只查明细缓存覆盖与节流，不扫快照证据）。
    ///
    /// 统计页拿到空信封时必须区分「正在加载」与「确实没有明细」：聚焦月份不受
    /// 证据门槛限制，只要明细缓存还没覆盖、且不在失败重试节流窗口内，后台
    /// 就会真的发一次请求。账号过滤与分块口径与 `plan_usage_backfill` 保持一致，
    /// 避免两边各写一套后悄悄分叉。
    pub fn usage_backfill_pending(
        &self,
        scope: &TrendScope,
        focus: chrono::NaiveDate,
        today: chrono::NaiveDate,
    ) -> bool {
        use chrono::Datelike;

        let Some(start) = chrono::NaiveDate::from_ymd_opt(focus.year(), focus.month(), 1) else {
            return false;
        };
        let Some(month_last) = month_last_day(focus.year(), focus.month()) else {
            return false;
        };
        // 与规划层一致：月度分块右端截到今天；未来月份没有可补的区间。
        let to = month_last.min(today);
        if to < start {
            return false;
        }
        let cache = self.store.load_usage_cache().unwrap_or_default();
        let now = chrono::Local::now().timestamp();
        for a in self.accounts.iter() {
            if scope.vendor.is_some_and(|v| a.vendor != v) {
                continue;
            }
            if scope.account_id.as_ref().is_some_and(|id| &a.id != id) {
                continue;
            }
            if !a.enabled || !self.is_local_executor(a) {
                continue;
            }
            let p = provider_for(a.vendor);
            if !p.capabilities().usage {
                continue;
            }
            let Some(cred) = self.vault.get(&a.id) else {
                continue;
            };
            if !p.usage_ready(cred) {
                continue;
            }
            if usage_range_covered(&cache, &a.id, start, to) {
                continue;
            }
            let key = format!("{}|{}|{}", a.id, start, to);
            if now - self.usage_backfill_at.get(&key).copied().unwrap_or(0)
                < USAGE_BACKFILL_TTL
            {
                continue;
            }
            return true;
        }
        false
    }

    /// 无锁阶段：账号间并发，账号内按段串行（令牌轮换是有状态的）。
    pub async fn fetch_backfill_batch(
        plans: &[BackfillAccountPlan],
    ) -> Vec<BackfillAccountResult> {
        let tasks = plans.iter().map(|plan| async {
            let provider = provider_for(plan.account.vendor);
            let mut cred = plan.cred.clone();
            let mut chunks = Vec::new();
            for (from, to) in &plan.chunks {
                let rows = match Self::fetch_backfill_chunk(
                    &plan.account,
                    provider.as_ref(),
                    &mut cred,
                    *from,
                    *to,
                )
                .await
                {
                    Ok(rows) => Some(rows),
                    Err(e) => {
                        tracing::warn!(
                            account = %plan.account.id,
                            "官方明细补拉失败（{} ~ {}）：{}",
                            from.format("%Y-%m-%d"),
                            to.format("%Y-%m-%d"),
                            e.user_message()
                        );
                        None
                    }
                };
                chunks.push((*from, *to, rows));
            }
            BackfillAccountResult {
                account: plan.account.clone(),
                cred,
                chunks,
            }
        });
        futures::future::join_all(tasks).await
    }

    async fn fetch_backfill_chunk(
        account: &Account,
        provider: &dyn Provider,
        cred: &mut Credential,
        from: chrono::NaiveDate,
        to: chrono::NaiveDate,
    ) -> Result<Vec<UsageItem>> {
        let cap = provider.capabilities();
        if cap.token_refresh && refresh_due(cred) {
            if let Err(e) = provider.refresh(cred).await {
                if !cred.has_auth() {
                    return Err(e);
                }
            }
        }
        let (mut rows, _daily) = Self::fetch_usage_rows(account, cred, from, to).await?;
        // 发放行与消耗走不同接口：发放失败不能连累已经拿到的消耗数据。
        if let Ok(grants) = provider.usage_grants(account, cred, from, to).await {
            rows.extend(grants);
        }
        Ok(rows)
    }

    /// 持锁阶段：把补拉结果写回每日汇总缓存。
    pub fn apply_backfill_account(&mut self, result: BackfillAccountResult) -> bool {
        let account_id = result.account.id;
        if let Some(stored) = self.vault.get(&account_id).cloned() {
            if stored.refresh_token != result.cred.refresh_token
                || stored.access_token != result.cred.access_token
            {
                self.vault.put(&account_id, result.cred.clone());
                let _ = self.vault.flush();
            }
        }
        let mut cache = self.store.load_usage_cache().unwrap_or_default();
        let mut applied = false;
        for (from, to, rows) in result.chunks {
            let Some(rows) = rows else {
                continue;
            };
            let daily = daily_usage_from_rows(&rows, from, to);
            let from_key = from.format("%Y-%m-%d").to_string();
            let to_key = to.format("%Y-%m-%d").to_string();
            let slot = cache.days.entry(account_id.clone()).or_default();
            slot.retain(|k, _| k.as_str() < from_key.as_str() || k.as_str() > to_key.as_str());
            slot.extend(daily);
            cache
                .fetched_at
                .insert(account_id.clone(), chrono::Local::now().timestamp());
            applied = true;
        }
        if applied {
            if let Err(e) = self.store.save_usage_cache(&cache) {
                self.store
                    .log(&format!("官方明细缓存写入失败：{}", e.user_message()));
                return false;
            }
        }
        applied
    }

    /// 持锁阶段：生成「刷新近 N 天明细」的任务（自动/手动刷新共用）。
    pub fn plan_refresh_usage_all(
        &self,
        days: i64,
        ttl_secs: i64,
    ) -> Vec<BackfillAccountPlan> {
        let today = chrono::Local::now().date_naive();
        let yesterday_key = (today - chrono::Duration::days(1))
            .format("%Y-%m-%d")
            .to_string();
        let cache = self.store.load_usage_cache().unwrap_or_default();
        let now = chrono::Local::now().timestamp();
        let mut out = Vec::new();
        let accounts: Vec<Account> = self
            .accounts
            .iter()
            .filter(|a| a.enabled && self.is_local_executor(a))
            .filter(|a| provider_for(a.vendor).capabilities().usage)
            .cloned()
            .collect();
        for account in accounts {
            if ttl_secs > 0 {
                if let Some(t) = cache.fetched_at.get(&account.id) {
                    if now - *t < ttl_secs {
                        continue;
                    }
                }
            }
            let Some(cred) = self.vault.get(&account.id).cloned() else {
                continue;
            };
            let provider = provider_for(account.vendor);
            if !provider.usage_ready(&cred) {
                continue;
            }
            // 已覆盖到昨天时只补两天，首次才回填整天数。
            let covered = cache
                .days
                .get(&account.id)
                .map(|m| m.contains_key(&yesterday_key))
                .unwrap_or(false);
            let span = if covered { 2 } else { days.clamp(1, 60) };
            let from = today - chrono::Duration::days(span - 1);
            out.push(BackfillAccountPlan {
                account,
                cred,
                chunks: vec![(from, today)],
            });
        }
        out
    }

    /// 清空明细行缓存：余额/明细刚刷新过，旧行已不可信。
    pub fn clear_usage_rows(&mut self) {
        self.usage_rows.clear();
        self.persist_usage_rows();
    }

    // ------------------------------------------------------------ 签到

    /// 今天已经由官方状态确认签到成功的快照。
    ///
    /// 只认「快照日期就是今天且 `checked_in_today == true`」：旧快照里的 true
    /// 不能拿来跳过今天的签到。
    fn checked_in_today_snapshot(&self, account_id: &str) -> Option<VendorSnapshot> {
        let today = chrono::Local::now().date_naive();
        self.store
            .latest_by_account()
            .ok()?
            .remove(account_id)
            .filter(|s| {
                s.checked_in_today == Some(true)
                    && ph_core::schedule::local_from_epoch(s.captured_at)
                        .map(|d| d.date() == today)
                        .unwrap_or(false)
            })
    }

    pub async fn checkin_one(&mut self, account_id: &str) -> Result<CheckinOutcome> {
        let account = self
            .accounts
            .iter()
            .find(|a| a.id == account_id)
            .cloned()
            .ok_or_else(|| Error::NotFound(format!("账号 {account_id}")))?;
        if !self.is_local_executor(&account) {
            return Err(Error::Unsupported(format!(
                "账号「{}」由另一台设备执行，本机不签到",
                account.label
            )));
        }
        // 平台明确不支持代签（例如豆包工作必须由官方客户端点「立即签到」）：
        // 直接给出中性结论，不写 last_checkin_at，也不留失败记录。
        if !provider_for(account.vendor).capabilities().checkin {
            return Ok(CheckinOutcome {
                account_id: account.id.clone(),
                vendor: account.vendor,
                status: CheckinStatus::NotEligible,
                credit: None,
                streak_days: None,
                message: format!(
                    "{} 的签到需在官方客户端完成，本程序不代签",
                    account.vendor.display()
                ),
                at: chrono::Local::now().timestamp(),
            });
        }
        // 官方快照已经确认今天签过：不要再发一次请求。Trae 等平台的旧令牌
        // 会让重复请求返回 1001，白把「今日已签」覆盖成「上次失败」。
        if let Some(snap) = self.checked_in_today_snapshot(account_id) {
            let now = chrono::Local::now().timestamp();
            if let Some(acc) = self.accounts.iter_mut().find(|a| a.id == account_id) {
                acc.last_checkin_at = Some(snap.captured_at);
                acc.last_error = None;
                acc.retry_after = None;
                acc.last_failure_notice_at = None;
                acc.updated_at = now;
            }
            self.store.save_accounts(&self.accounts)?;
            self.store
                .log(&format!("{} 今天已签到，跳过重复请求", account.label));
            let mut outcome = CheckinOutcome {
                account_id: account.id.clone(),
                vendor: account.vendor,
                status: CheckinStatus::AlreadyDone,
                credit: None,
                streak_days: snap.streak_days,
                message: "今天已签到".into(),
                at: now,
            };
            // 今天已签也要顺带看一次旅行：昨天派出的猫可能已经到达，
            // 用户启动软件或点一键签到时应当补领并继续派出。
            if auto_travel_eligible(&account, outcome.status) {
                let note = self.auto_travel_after_checkin(account_id).await;
                outcome.message = append_travel_note(outcome.message, note);
            }
            return Ok(outcome);
        }
        let mut cred = self
            .vault
            .get(account_id)
            .cloned()
            .ok_or_else(|| Error::Auth("该账号还没有导入凭据".into()))?;

        let provider = provider_for(account.vendor);
        if provider.capabilities().token_refresh && refresh_due(&cred) {
            if let Err(e) = provider.refresh(&mut cred).await {
                if !cred.has_auth() {
                    let outcome = CheckinOutcome {
                        account_id: account.id.clone(),
                        vendor: account.vendor,
                        status: CheckinStatus::AuthFailed,
                        credit: None,
                        streak_days: None,
                        message: e.user_message(),
                        at: chrono::Local::now().timestamp(),
                    };
                    self.note_error(account_id, &outcome.message);
                    self.set_retry_after(account_id, outcome.status, outcome.at);
                    return Ok(outcome);
                }
            }
        }

        let mut attempt = provider.checkin(&account, &cred).await;
        // 401/403：接口令牌可能被客户端换号提前作废，长效令牌还可用。
        // 强制续期后重试一次，避免把可自愈的情况误判成「必须重新导入」。
        let rejected = match &attempt {
            Ok(o) => o.status == CheckinStatus::AuthFailed,
            Err(e) => matches!(e, Error::Auth(_)),
        };
        if rejected && force_refresh_after_auth_reject(provider.as_ref(), &mut cred).await {
            attempt = provider.checkin(&account, &cred).await;
        }

        // 无论成败，轮换后的令牌都要落盘。
        self.vault.put(account_id, cred);
        self.vault.flush()?;

        let mut outcome = match attempt {
            Ok(o) => o,
            Err(e) => CheckinOutcome {
                account_id: account.id.clone(),
                vendor: account.vendor,
                status: if matches!(e, Error::Auth(_)) {
                    CheckinStatus::AuthFailed
                } else if matches!(e, Error::NotEligible(_)) {
                    CheckinStatus::NotEligible
                } else {
                    CheckinStatus::Failed
                },
                credit: None,
                streak_days: None,
                message: e.user_message(),
                at: chrono::Local::now().timestamp(),
            },
        };

        // 复核一次状态，把余额刷新（顺便验证「领到了」是否真的到账）。
        let mut cred_after = self.vault.get(account_id).cloned().unwrap_or_default();
        let stored_after = cred_after.clone();
        let mut snap_result = provider.snapshot(&account, &cred_after).await;
        if matches!(&snap_result, Err(Error::Auth(_)))
            && force_refresh_after_auth_reject(provider.as_ref(), &mut cred_after).await
        {
            snap_result = provider.snapshot(&account, &cred_after).await;
        }
        if cred_after.refresh_token != stored_after.refresh_token
            || cred_after.access_token != stored_after.access_token
        {
            self.vault.put(account_id, cred_after);
            self.vault.flush()?;
        }
        match snap_result {
            Ok(mut snap) => {
                // 部分平台（如 Trae CN）领取成功但响应不含积分数字，
                // 用快照里的每日额度兜底，避免「已领取」却没有 +N。
                fill_claimed_credit(&mut outcome, &snap);
                snap.today_gain = self.estimate_gain(account_id, snap.balance);
                let _ = self.store.append_snapshot(&snap);
            }
            Err(e) => {
                self.store
                    .log(&format!("{} 签到后复核状态失败：{}", account.label, e.user_message()));
            }
        }

        // 记账
        if let Some(acc) = self.accounts.iter_mut().find(|a| a.id == account_id) {
            if outcome.status.is_ok() {
                acc.last_checkin_at = Some(outcome.at);
                acc.last_error = None;
                acc.retry_after = None;
                acc.last_failure_notice_at = None;
            } else {
                acc.last_error = Some(outcome.message.clone());
                acc.retry_after = Some(outcome.at + retry_delay_secs(outcome.status, outcome.at));
            }
            acc.updated_at = chrono::Local::now().timestamp();
        }
        self.store.save_accounts(&self.accounts)?;
        self.store.log(&format!(
            "签到 {} / {} -> {} {}",
            account.vendor.display(),
            account.label,
            outcome.status.label(),
            outcome.message
        ));
        // 记流水：界面「最近活动」直接读它，不再从日志里正则捞。
        // 「今天已签」是幂等结果，只留日志，不占活动列表。
        if should_record_event(outcome.status) {
            let _ = self.store.append_event(&ActivityEvent::checkin(
                &account,
                outcome.at,
                outcome.status.label(),
                outcome.credit,
            ));
        }
        // 签到成功（含平台回「今天已签」）后顺带派猫猫：领取已到达的奖励，
        // 空闲则继续派出。旅行失败只记日志并附在文案里，不回滚签到结果。
        if auto_travel_eligible(&account, outcome.status) {
            let note = self.auto_travel_after_checkin(account_id).await;
            outcome.message = append_travel_note(outcome.message, note);
        }
        Ok(outcome)
    }

    /// 一键全部签到。逐个串行 + 随机间隔，避免同秒打上游触发风控。
    pub async fn checkin_all(&mut self) -> Vec<CheckinOutcome> {
        let ids: Vec<String> = self
            .accounts
            .iter()
            .filter(|a| a.enabled && a.checkin_enabled && self.is_local_executor(a))
            .filter(|a| ph_providers::provider_for(a.vendor).capabilities().checkin)
            .map(|a| a.id.clone())
            .collect();
        let mut out = Vec::new();
        for (i, id) in ids.iter().enumerate() {
            if i > 0 {
                // 300~900ms 抖动：既不像脚本轰炸，也不会让用户等太久。
                let ms = 300 + (rand::random::<u64>() % 600);
                tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
            }
            match self.checkin_one(id).await {
                Ok(o) => out.push(o),
                Err(e) => {
                    let acc = self.find(id).cloned();
                    out.push(CheckinOutcome {
                        account_id: id.clone(),
                        vendor: acc.as_ref().map(|a| a.vendor).unwrap_or(Vendor::WorkBuddy),
                        status: CheckinStatus::Failed,
                        credit: None,
                        streak_days: None,
                        message: e.user_message(),
                        at: chrono::Local::now().timestamp(),
                    });
                }
            }
        }
        out
    }

    // ------------------------------------------------------------ 派猫猫旅行

    /// 签到后的自动旅行：到达就领、空闲就派；失败不改变签到结果。
    async fn auto_travel_after_checkin(&mut self, account_id: &str) -> Option<String> {
        let label = self
            .accounts
            .iter()
            .find(|a| a.id == account_id)
            .map(|a| a.label.clone())
            .unwrap_or_else(|| account_id.to_string());
        match self.travel_one(account_id, TravelAction::Auto, None).await {
            Ok(snap) => {
                // 领到旅行奖励后补采一次余额：签到时的快照在旅行之前，
                // 不补的话总览要等下一轮自动刷新才看得到这笔分。
                if travel_claimed(&snap) {
                    self.resample_after_travel(account_id).await;
                }
                Some(travel_note(&snap))
            }
            Err(e) => {
                self.store
                    .log(&format!("{label} 自动派猫猫失败：{}", e.user_message()));
                travel_error_note(&e)
            }
        }
    }

    /// 旅行领奖后重新采样余额；失败只记日志，不影响签到与旅行结果。
    async fn resample_after_travel(&mut self, account_id: &str) {
        let Some(account) = self.find(account_id).cloned() else {
            return;
        };
        let Some(cred) = self.vault.get(account_id).cloned() else {
            return;
        };
        let provider = provider_for(account.vendor);
        match provider.snapshot(&account, &cred).await {
            Ok(mut snap) => {
                snap.today_gain = self.estimate_gain(account_id, snap.balance);
                let _ = self.store.append_snapshot(&snap);
            }
            Err(e) => {
                self.store.log(&format!(
                    "{} 旅行领奖后刷新余额失败：{}",
                    account.label,
                    e.user_message()
                ));
            }
        }
    }

    pub async fn travel_one(
        &mut self,
        account_id: &str,
        action: TravelAction,
        location_id: Option<u32>,
    ) -> Result<TravelSnapshot> {
        let account = self
            .accounts
            .iter()
            .find(|a| a.id == account_id)
            .cloned()
            .ok_or_else(|| Error::NotFound(format!("账号 {account_id}")))?;
        if !self.is_local_executor(&account) {
            return Err(Error::Unsupported(format!(
                "账号「{}」由另一台设备执行，本机不派猫猫",
                account.label
            )));
        }
        if !account.vendor.has_travel() {
            return Err(Error::Unsupported(format!(
                "{} 没有附件活动",
                account.vendor.display()
            )));
        }
        let mut cred = self
            .vault
            .get(account_id)
            .cloned()
            .ok_or_else(|| Error::Auth("该账号还没有导入凭据".into()))?;
        let provider = provider_for(account.vendor);
        let _ = provider.refresh(&mut cred).await;
        let result = provider.travel(&account, &cred, action, location_id).await;
        self.vault.put(account_id, cred);
        self.vault.flush()?;
        if let Ok(snap) = &result {
            // 只记录真正发生动作的旅行（派出 / 领取 / 上限 / 失败说明）。
            // 单纯「旅行中」既没有状态变化，也不该每轮签到都往最近活动里塞一条。
            if should_record_travel(action, snap) {
                let text = match (&snap.location, snap.note.as_deref()) {
                    (Some(loc), Some(note)) => format!("{} {loc}（{note}）", snap.state.label()),
                    (Some(loc), None) => format!("{} {loc}", snap.state.label()),
                    (None, Some(note)) => format!("{}（{note}）", snap.state.label()),
                    (None, None) => snap.state.label().to_string(),
                };
                let _ = self.store.append_event(&ActivityEvent::travel(
                    &account,
                    chrono::Local::now().timestamp(),
                    text,
                    snap.reward_credit,
                ));
            }
        }
        result
    }

    // ------------------------------------------------------------ 汇总

    pub fn aggregate(&self) -> Aggregate {
        let latest = self.store.latest_by_account().unwrap_or_default();
        let mut agg = Aggregate {
            account_count: self.accounts.len(),
            ..Default::default()
        };
        let mut total = 0f64;
        for a in &self.accounts {
            if !a.enabled {
                continue;
            }
            if let Some(s) = latest.get(&a.id) {
                if let Some(b) = s.balance {
                    total += b;
                    agg.balance_known += 1;
                }
                if s.checked_in_today == Some(false) {
                    agg.pending_count += 1;
                }
                if agg.last_sampled_at.map(|t| s.captured_at > t).unwrap_or(true) {
                    agg.last_sampled_at = Some(s.captured_at);
                }
            } else {
                agg.pending_count += 1;
            }
        }
        let flow = self.flow_totals();
        agg.total_balance = total;
        agg.claimed_this_month = flow.month_gained;
        agg.today_gained = flow.today_gained;
        agg.today_spent = flow.today_spent;
        agg.flow_source = flow.source.to_string();
        agg
    }

    /// 本月（本地时区）签到实际到账的积分。
    ///
    /// 保留给同步载荷与旧调用方：内部走 `flow_totals`，有官方明细时以官方为准，
    /// 没有官方数据时才回退签到流水。没有任何数据时返回 0。
    pub fn claimed_this_month(&self) -> f64 {
        self.flow_totals().month_gained.unwrap_or(0.0)
    }

    /// 今日 / 本月的「获得、消耗」汇总（G4）。
    ///
    /// 规则：
    /// - 今日：官方当天的每日汇总优先；该账号今天没有官方数据时，回退它今天的签到到账。
    ///   消耗只认官方，没有就留 `None`，不用余额差伪造。
    /// - 本月：该账号本月有任意一天官方数据就按官方逐日累加（与明细页「获得」一致）；
    ///   整月都没有官方数据时才回退本机签到流水。
    /// - 只统计启用中的账号，与余额合计的口径一致。
    pub fn flow_totals(&self) -> FlowTotals {
        use chrono::Datelike;

        let today = chrono::Local::now().date_naive();
        let month_start = today.with_day(1).unwrap_or(today);
        let today_key = today.format("%Y-%m-%d").to_string();
        let month_start_key = month_start.format("%Y-%m-%d").to_string();
        let usage = self.store.load_usage_cache().unwrap_or_default();
        let events = self.store.load_all_events().unwrap_or_default();

        // 本机签到流水按账号分桶：今日与本月各一份，避免每个账号重复扫全量。
        let mut today_checkin: HashMap<&str, f64> = HashMap::new();
        let mut month_checkin: HashMap<&str, f64> = HashMap::new();
        for e in &events {
            if e.kind != "checkin" {
                continue;
            }
            let Some(delta) = e.delta else { continue };
            if delta <= 0 {
                continue;
            }
            let Some(dt) = ph_core::schedule::local_from_epoch(e.at) else {
                continue;
            };
            let d = dt.date();
            if d == today {
                *today_checkin.entry(e.account_id.as_str()).or_default() += delta as f64;
            }
            if d >= month_start && d <= today {
                *month_checkin.entry(e.account_id.as_str()).or_default() += delta as f64;
            }
        }

        let mut today_gained = 0f64;
        let mut today_gained_known = false;
        let mut today_spent = 0f64;
        let mut today_spent_known = false;
        let mut month_gained = 0f64;
        let mut month_gained_known = false;
        let mut used_official = false;
        let mut used_checkin = false;

        for a in self.accounts.iter().filter(|a| a.enabled) {
            match usage.day(&a.id, &today_key) {
                Some(day) => {
                    today_gained += day.gained.max(0.0);
                    today_gained_known = true;
                    today_spent += day.spent.max(0.0);
                    today_spent_known = true;
                    used_official = true;
                }
                None => {
                    if let Some(gain) = today_checkin.get(a.id.as_str()) {
                        today_gained += *gain;
                        today_gained_known = true;
                        used_checkin = true;
                    }
                }
            }

            let in_month = |key: &str| key >= month_start_key.as_str() && key <= today_key.as_str();
            let account_days = usage.days.get(&a.id);
            let has_official_month = account_days
                .map(|days| days.keys().any(|k| in_month(k)))
                .unwrap_or(false);
            if has_official_month {
                month_gained += account_days
                    .map(|days| {
                        days.iter()
                            .filter(|(k, _)| in_month(k))
                            .map(|(_, d)| d.gained.max(0.0))
                            .sum::<f64>()
                    })
                    .unwrap_or(0.0);
                month_gained_known = true;
                used_official = true;
            } else if let Some(gain) = month_checkin.get(a.id.as_str()) {
                month_gained += *gain;
                month_gained_known = true;
                used_checkin = true;
            }
        }

        FlowTotals {
            today_gained: today_gained_known.then_some(today_gained),
            today_spent: today_spent_known.then_some(today_spent),
            month_gained: month_gained_known.then_some(month_gained),
            source: if used_official {
                "usage"
            } else if used_checkin {
                "checkin"
            } else {
                "none"
            },
        }
    }

    pub fn latest_snapshots(&self) -> std::collections::BTreeMap<String, VendorSnapshot> {
        self.store.latest_by_account().unwrap_or_default()
    }

    /// 每个账号的「严格连续签到天数」。
    ///
    /// 只认本机快照：某天任意一条 `checked_in_today == true` 即算当天已签；
    /// 从今天（今天还没签时从昨天）向前逐日累计，任何一天没有已签记录就中断。
    /// 平台返回的 `streak_days` 是活动累计天数，会把中断过的天数也算进去，不能直接用。
    pub fn streaks(&self) -> std::collections::BTreeMap<String, i64> {
        use std::collections::{BTreeMap, BTreeSet};

        let today = chrono::Local::now().date_naive();
        // 先把当前账号都放进来：没有历史记录的账号也应有明确的 0，而不是缺项。
        let mut signed: BTreeMap<String, BTreeSet<chrono::NaiveDate>> = self
            .accounts
            .iter()
            .map(|a| (a.id.clone(), BTreeSet::new()))
            .collect();
        // 4000 行 ≈ 每账号每天 4 条时最近百余天：连签只认本机证据、逐日累计，
        // 正常连签远短于这个窗口。文件真的超过上限时，store 会记一条截断日志，
        // 不再像过去那样静默少算。
        for snap in self.store.load_snapshots(4000).unwrap_or_default() {
            if snap.checked_in_today != Some(true) {
                continue;
            }
            let Some(at) = ph_core::schedule::local_from_epoch(snap.captured_at) else {
                continue;
            };
            let day = at.date();
            // 时钟回拨留下的未来日期不参与累计。
            if day > today {
                continue;
            }
            if let Some(days) = signed.get_mut(&snap.account_id) {
                days.insert(day);
            }
        }

        signed
            .into_iter()
            .map(|(id, days)| {
                // 今天签了就含今天；还没签则从昨天起算，昨天也没签就是 0 天。
                let mut cursor = today;
                if !days.contains(&cursor) {
                    cursor -= chrono::Duration::days(1);
                }
                let mut count = 0i64;
                while days.contains(&cursor) {
                    count += 1;
                    cursor -= chrono::Duration::days(1);
                }
                (id, count)
            })
            .collect()
    }

    /// 指定平台（`None` 为全部）第一条官方积分变化（获得或消耗）的日期。
    ///
    /// 统计页把它当作曲线起点：起点之前不画，起点之后三条线同时存在。
    /// 只看官方每日汇总，口径与积分明细一致；没有官方数据时返回 None。
    pub fn first_flow_date(&self, vendor: Option<Vendor>) -> Option<chrono::NaiveDate> {
        let ids: Vec<&str> = self
            .accounts
            .iter()
            .filter(|a| vendor.is_none_or(|v| a.vendor == v))
            .map(|a| a.id.as_str())
            .collect();
        if ids.is_empty() {
            return None;
        }
        let cache = self.store.load_usage_cache().unwrap_or_default();
        let mut first: Option<chrono::NaiveDate> = None;
        for (account_id, days) in &cache.days {
            if !ids.iter().any(|id| *id == account_id.as_str()) {
                continue;
            }
            for (day, usage) in days {
                if usage.gained <= 0.0 && usage.spent <= 0.0 {
                    continue;
                }
                let Ok(date) = chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d") else {
                    continue;
                };
                first = Some(match first {
                    Some(current) => current.min(date),
                    None => date,
                });
            }
        }
        first
    }

    /// 近 `days` 天的每日余额合计（含今天，按日期升序）。
    ///
    /// 规则：取每天最后一次采样；只统计**当前仍纳管**的账号——
    /// 删掉的账号不该继续占着历史合计，否则曲线会莫名掉一截。
    pub fn daily_series(&self, days: i64) -> Vec<DayPoint> {
        let today = chrono::Local::now().date_naive();
        let from = today - chrono::Duration::days(days.max(1) - 1);
        self.series(None, from, today)
    }

    /// 指定平台（`None` 为全部）与日期区间的每日序列。
    ///
    /// 会多读一天作为首日基线：没有前一天的总额就算不出「新增 / 消耗」，
    /// 那样月度视图的第一天就会凭空缺一格。
    pub fn series(
        &self,
        vendor: Option<Vendor>,
        from: chrono::NaiveDate,
        to: chrono::NaiveDate,
    ) -> Vec<DayPoint> {
        self.series_dated(vendor, from, to)
            .into_iter()
            .map(|(_, p)| p)
            .collect()
    }

    /// 每日序列的带日期版本（月度汇总要按真实年月分组，`MM-DD` 跨年会有歧义）。
    fn series_dated(
        &self,
        vendor: Option<Vendor>,
        from: chrono::NaiveDate,
        to: chrono::NaiveDate,
    ) -> Vec<(chrono::NaiveDate, DayPoint)> {
        use chrono::Datelike;
        use std::collections::BTreeMap;

        if to < from {
            return Vec::new();
        }
        let scan_from = from - chrono::Duration::days(1);
        // 只看这个平台（或全部）现存账号，与合计口径保持一致。
        let ids: Vec<&str> = self
            .accounts
            .iter()
            .filter(|a| vendor.is_none_or(|v| a.vendor == v))
            .map(|a| a.id.as_str())
            .collect();

        // 历史月份可能没有当天采样。读快照时一直读到今天，后面用最近一次
        // 余额配合官方流水向前反推，才能画出已过去月份的「积分总额」。
        let today = chrono::Local::now().date_naive();
        let mut per_day: BTreeMap<chrono::NaiveDate, BTreeMap<String, f64>> = BTreeMap::new();
        if let Ok(snaps) = self.store.load_snapshots(20000) {
            for s in snaps {
                if !ids.iter().any(|id| *id == s.account_id) {
                    continue;
                }
                let Some(dt) = ph_core::schedule::local_from_epoch(s.captured_at) else {
                    continue;
                };
                let d = dt.date();
                if d < scan_from || d > today {
                    continue;
                }
                if let Some(b) = s.balance {
                    // 顺序遍历，后写覆盖前写，天然得到「当天最后一次」。
                    per_day.entry(d).or_default().insert(s.account_id.clone(), b);
                }
            }
        }

        // 官方明细的每日汇总：统计的「获得 / 消耗」只认它，缺失就留空。
        let usage = self.store.load_usage_cache().unwrap_or_default();

        // 每个账号每天先向官方缓存要「获得 / 消耗」。
        // 官方没有覆盖这一天时返回 None，由前端断线，不再退回本机签到或余额反推。
        let flow_of = |id: &str, d: chrono::NaiveDate| -> (Option<f64>, Option<f64>) {
            let key = d.format("%Y-%m-%d").to_string();
            let up = usage.gained_on(id, &key).map(|g| g.max(0.0));
            let down = usage.spent_on(id, &key).map(|s| s.max(0.0));
            (up, down)
        };

        // 反推可能从今天开始往回走，流水要覆盖到最近一次采样那天。
        let backfill_to = per_day.keys().next_back().copied().unwrap_or(to).max(to);
        let mut flow: BTreeMap<(chrono::NaiveDate, String), (Option<f64>, Option<f64>)> =
            BTreeMap::new();
        let mut day = scan_from;
        while day <= backfill_to {
            for id in &ids {
                flow.insert((day, (*id).to_string()), flow_of(id, day));
            }
            day += chrono::Duration::days(1);
        }

        // 余额序列：真实采样为锚点，缺的日子用「次日余额 − 次日净变化」反推。
        //
        // 历史月份往往只有今天还有快照；从每个账号最近一次采样一直往回走到
        // 所选区间，才能把已过去月份的「积分总额」补齐。反推值可能与当时真实
        // 余额有偏差，这是「只拿明细也要画总额」的代价；没有锚点或流水中断的
        // 日子保持未知。
        let mut balance = per_day.clone();
        for id in &ids {
            let Some(mut d) = balance
                .iter()
                .rev()
                .find(|(_, m)| m.contains_key(*id))
                .map(|(d, _)| *d)
            else {
                continue;
            };
            while d > scan_from {
                let prev_day = d - chrono::Duration::days(1);
                let has_prev = balance
                    .get(&prev_day)
                    .map(|m| m.contains_key(*id))
                    .unwrap_or(false);
                if !has_prev {
                    if let Some(cur) = balance.get(&d).and_then(|m| m.get(*id)).copied() {
                        if let Some((Some(up), Some(down))) = flow.get(&(d, (*id).to_string())) {
                            balance
                                .entry(prev_day)
                                .or_default()
                                .insert((*id).to_string(), cur - (up - down));
                        }
                    }
                }
                d = prev_day;
            }
        }

        let total_of = |d: chrono::NaiveDate| -> (f64, usize) {
            let mut total = 0f64;
            let mut known = 0usize;
            if let Some(m) = balance.get(&d) {
                for id in &ids {
                    if let Some(b) = m.get(*id) {
                        total += *b;
                        known += 1;
                    }
                }
            }
            (total, known)
        };

        // 首日基线：区间前一天的合计（可能是反推出来的）。
        let (prev_total, prev_known) = total_of(scan_from);
        let mut prev: Option<f64> = (prev_known > 0).then_some(prev_total);

        let mut out = Vec::new();
        let mut d = from;
        while d <= to {
            let (total, known) = total_of(d);
            let mut up_sum = 0f64;
            let mut up_known = false;
            let mut down_sum = 0f64;
            let mut down_known = false;
            for id in &ids {
                if let Some((up, down)) = flow.get(&(d, (*id).to_string())) {
                    if let Some(u) = up {
                        up_sum += *u;
                        up_known = true;
                    }
                    if let Some(dn) = down {
                        down_sum += *dn;
                        down_known = true;
                    }
                }
            }
            let gain = match prev {
                Some(pt) if known > 0 => Some(total - pt),
                _ => None,
            };
            // 只画官方有数据的日子；没有官方获得时保持 None，让曲线断开。
            let up = up_known.then_some(up_sum);
            if known > 0 {
                prev = Some(total);
            }
            out.push((
                d,
                DayPoint {
                    date: format!("{:02}-{:02}", d.month(), d.day()),
                    total,
                    known,
                    gain,
                    up,
                    down: down_known.then_some(down_sum),
                },
            ));
            d += chrono::Duration::days(1);
        }
        out
    }

    /// 某一年 1~12 月的汇总，**固定返回 12 条**，按月份升序。
    ///
    /// 年度视图必须能画出完整的 12 格，所以没有采样的月也占位（`days == 0`、
    /// `total`/`up`/`down` 为 0），由前端决定是断线还是提示「还没有数据」。
    /// 未来的月份不扫：区间右端取「该年最后一天」与今天中较小的那个。
    ///
    /// `series_dated` 会从 `from - 1` 取基线，所以 1 月的「消耗」还能看到去年
    /// 12 月 31 日的余额，跨年不串月。
    pub fn monthly_series_of_year(&self, vendor: Option<Vendor>, year: i32) -> Vec<MonthPoint> {
        use chrono::Datelike;

        let today = chrono::Local::now().date_naive();
        let Some(first) = chrono::NaiveDate::from_ymd_opt(year, 1, 1) else {
            return Vec::new();
        };
        let last = chrono::NaiveDate::from_ymd_opt(year, 12, 31).unwrap_or(first);
        // 整年都在未来：12 个空月份照样返回，前端不用为「未来年份」写特例。
        let mut out: Vec<MonthPoint> = (1..=12)
            .map(|m| MonthPoint {
                month: format!("{year:04}-{m:02}"),
                ..Default::default()
            })
            .collect();
        let to = last.min(today);
        if to < first {
            return out;
        }

        for (d, p) in self.series_dated(vendor, first, to) {
            // 整天既没有余额也没有明细：不建条目，该月保持空占位。
            if p.known == 0 && p.up.is_none() && p.down.is_none() {
                continue;
            }
            let slot = &mut out[d.month() as usize - 1];
            // 日期升序覆盖写，最后一次写到的就是「该月最后一个有数据日」。
            if p.known > 0 {
                slot.total = p.total;
                slot.days += 1;
            }
            if let Some(u) = p.up {
                slot.up += u;
                slot.has_flow = true;
            }
            if let Some(dn) = p.down {
                slot.down += dn;
                slot.has_flow = true;
            }
        }
        out
    }

    /// 统计页月度序列：该月逐日（本月到今天为止），`date` 带年份。
    ///
    /// 与旧的 `series` / `daily_series` 完全独立：`total` 是 `Option`
    /// （拿不到就是没有，不填 0），并给出「参与合计的账号数」。
    /// 未来月不报错，返回该月定长全 `None` 点。
    ///
    /// 单图入口只留给旧客户端；新前端走 `credit_scope_both` 一次取两张图。
    /// 这里同年必然合并（年度窗口已含该月），不另写一份单月扫描。
    pub fn credit_points_days(&self, scope: &TrendScope, year: i32, month: u32) -> CreditSeries {
        self.credit_scope_both(scope, year, month, year).days
    }

    /// 统计页年度序列：固定 12 个点（1–12 月），未来月占位不跳点。
    ///
    /// 取值日：已过月取月末、本月取今天、未来月取月末但三线全 `None`。
    /// `up`/`down` 是该自然月**逐日之和**（与月度图同一份逐日值），
    /// 不是「月末值 − 月初值」。
    pub fn credit_points_months(&self, scope: &TrendScope, year: i32) -> CreditSeries {
        self.credit_scope_both(scope, year, 1, year).months
    }

    /// 一次扫描同时给出月度与年度两个投影（统计页两张图只发一个请求）。
    ///
    /// **同一年才合并**：月度窗口是年度窗口的子集，一次 `walk_scope` 就够，
    /// 两张图同源，不可能在「账号数 / 首笔明细 / 采样判定」上各算一套。
    /// 跨年时（月度光标可以翻到别的年份）两个窗口互不包含，退化回两次扫描，
    /// 但口径仍出自同一套 `project_*`，规则没有第二份。
    ///
    /// 未来月/未来年由投影自己产出占位点（`date` 是真实日历日），不是从并集里
    /// 筛——合并后的扫描窗口右端是 `min(12-31, today)`，未来月在那里没有点。
    pub fn credit_scope_both(
        &self,
        scope: &TrendScope,
        month_year: i32,
        month: u32,
        year: i32,
    ) -> CreditScopeBoth {
        let today = chrono::Local::now().date_naive();

        if month_year == year {
            let Some(first) = chrono::NaiveDate::from_ymd_opt(year, 1, 1) else {
                return CreditScopeBoth {
                    days: self.empty_credit_series(scope),
                    months: self.empty_credit_series(scope),
                };
            };
            let last = chrono::NaiveDate::from_ymd_opt(year, 12, 31).unwrap_or(first);
            let walk = self.walk_scope(scope, first, last.min(today));
            return CreditScopeBoth {
                days: project_month_points(&walk, month_year, month, today),
                months: project_year_points(&walk, year, today),
            };
        }

        CreditScopeBoth {
            days: self.credit_points_days_once(scope, month_year, month),
            months: self.credit_points_months_once(scope, year),
        }
    }

    /// 跨年退化用：只扫月度窗口。
    fn credit_points_days_once(&self, scope: &TrendScope, year: i32, month: u32) -> CreditSeries {
        let today = chrono::Local::now().date_naive();
        // 非法年月由命令层拦住，这里只保证不 panic。
        let (Some(first), Some(last)) = (
            chrono::NaiveDate::from_ymd_opt(year, month, 1),
            month_last_day(year, month),
        ) else {
            return self.empty_credit_series(scope);
        };
        let walk = self.walk_scope(scope, first, last.min(today));
        project_month_points(&walk, year, month, today)
    }

    /// 跨年退化用：只扫年度窗口。
    fn credit_points_months_once(&self, scope: &TrendScope, year: i32) -> CreditSeries {
        let today = chrono::Local::now().date_naive();
        let Some(first) = chrono::NaiveDate::from_ymd_opt(year, 1, 1) else {
            return self.empty_credit_series(scope);
        };
        let last = chrono::NaiveDate::from_ymd_opt(year, 12, 31).unwrap_or(first);
        let walk = self.walk_scope(scope, first, last.min(today));
        project_year_points(&walk, year, today)
    }

    /// 作用域内**当前仍纳管**的账号。删掉的账号不占历史合计。
    fn scope_accounts<'a>(&'a self, scope: &TrendScope) -> Vec<&'a Account> {
        self.accounts
            .iter()
            .filter(|a| match &scope.account_id {
                Some(id) => a.id == *id && scope.vendor.is_none_or(|v| a.vendor == v),
                None => scope.vendor.is_none_or(|v| a.vendor == v),
            })
            .collect()
    }

    /// 非法年月用的空信封：只保证 `accounts_total` 是对的。
    fn empty_credit_series(&self, scope: &TrendScope) -> CreditSeries {
        CreditSeries {
            accounts_total: self.scope_accounts(scope).len(),
            first_flow: None,
            points: Vec::new(),
        }
    }

    /// 一次扫描：作用域内每账号的余额曲线（锚点 + 逐日倒推）与每日官方明细。
    ///
    /// 月度/年度两个投影都只调它一次，所以两边口径不可能不一致。
    /// 文件只读两次：`load_snapshots(20000)`（从文件尾部读）与 `load_usage_cache()`，
    /// 日期循环里**不碰 store**。
    fn walk_scope(
        &self,
        scope: &TrendScope,
        from: chrono::NaiveDate,
        to: chrono::NaiveDate,
    ) -> ScopeWalk {
        use std::collections::{BTreeMap, HashMap, HashSet};

        let ids: Vec<&str> = self
            .scope_accounts(scope)
            .iter()
            .map(|a| a.id.as_str())
            .collect();
        // 判成员用 HashSet：快照上限 20000 行，线性 find 会退化成 O(行 × 账号)。
        let id_set: HashSet<&str> = ids.iter().copied().collect();

        // 读一次明细，同时摊平成 (账号, 日期) 索引：
        // 逐日循环里再拼日期串去查 BTreeMap，会变成 731×账号 次字符串分配 + 比较。
        let usage = self.store.load_usage_cache().unwrap_or_default();
        let mut flow: HashMap<(&str, chrono::NaiveDate), (f64, f64)> = HashMap::new();
        let mut first_flow: Option<chrono::NaiveDate> = None;
        for id in &ids {
            let Some(days) = usage.days.get(*id) else {
                continue;
            };
            for (key, day) in days {
                let Ok(date) = chrono::NaiveDate::parse_from_str(key, "%Y-%m-%d") else {
                    continue;
                };
                let gained = day.gained.max(0.0);
                let spent = day.spent.max(0.0);
                flow.insert((*id, date), (gained, spent));
                // 与 `first_flow_date` 同口径：全 0 的条目不算流水。
                if gained <= 0.0 && spent <= 0.0 {
                    continue;
                }
                first_flow = Some(first_flow.map_or(date, |cur: chrono::NaiveDate| cur.min(date)));
            }
        }

        // 读一次快照：每账号**最后一条有余额**的快照当锚点，同时留下每 (账号, 日)
        // 当天最后一条实测余额——倒推要在实测命中的地方自我校正。
        //
        // 不用 `latest_by_account()`——最后一条快照的 `balance` 可能是 `None`，
        // 那样会把有余额的账号误判成「无锚点」。
        //
        // 上限 20000 行：4000 行覆盖不了 731 天的逐日实测，自我校正会静默失效
        // （这比慢更糟）。契约 §8 把 20000 定为硬上限，超出的丢弃。
        let mut anchor: HashMap<&str, (f64, chrono::NaiveDate)> = HashMap::new();
        let mut latest_at: HashMap<&str, i64> = HashMap::new();
        // 哪些 (账号, 日) 真有采样：`sampled` 的依据。
        let mut sampled: HashSet<(&str, chrono::NaiveDate)> = HashSet::new();
        // (账号, 日) -> (时刻, 当天最后一条余额)。
        let mut today_last: HashMap<(&str, chrono::NaiveDate), (i64, f64)> = HashMap::new();
        for s in self.store.load_snapshots(20000).unwrap_or_default() {
            let Some(id) = id_set.get(s.account_id.as_str()).copied() else {
                continue;
            };
            let Some(balance) = s.balance else {
                continue;
            };
            let Some(dt) = ph_core::schedule::local_from_epoch(s.captured_at) else {
                continue;
            };
            let day = dt.date();
            sampled.insert((id, day));
            // 日内刷新多次取最后一条，否则自我校正会在同一天里抖一下。
            let slot = today_last
                .entry((id, day))
                .or_insert((s.captured_at, balance));
            if s.captured_at >= slot.0 {
                *slot = (s.captured_at, balance);
            }
            // 文件顺序即时序；再用 captured_at 兜住乱序追加，等值时后写的赢。
            if latest_at.get(id).is_some_and(|at| *at > s.captured_at) {
                continue;
            }
            latest_at.insert(id, s.captured_at);
            anchor.insert(id, (balance, day));
        }
        let real: HashMap<(&str, chrono::NaiveDate), f64> = today_last
            .into_iter()
            .map(|(key, (_, balance))| (key, balance))
            .collect();

        // 每账号余额曲线：锚点起逐日倒推，最多回看 MAX_LOOKBACK_DAYS 天。
        let mut balances: HashMap<&str, BTreeMap<chrono::NaiveDate, f64>> = HashMap::new();
        for id in &ids {
            let Some((balance, anchor_day)) = anchor.get(*id).copied() else {
                continue;
            };
            let reach = anchor_day - chrono::Duration::days(MAX_LOOKBACK_DAYS);
            let left = match first_flow {
                Some(ff) => reach.max(ff),
                None => reach,
            };
            let mut curve: BTreeMap<chrono::NaiveDate, f64> = BTreeMap::new();
            let mut value = balance;
            let mut day = anchor_day;
            curve.insert(day, value);
            while day > left {
                // 倒推的红线：减掉的是「第 day 天发生的变化」，得到前一天。
                // balance(d-1) = balance(d) - net(d)；写成 net(d-1) 会整体错一天，
                // 锚点当日流水被重复计入，图照样平滑但数字全偏。
                let net = flow.get(&(*id, day)).map_or(0.0, |(g, s)| g - s);
                value -= net;
                day -= chrono::Duration::days(1);
                // 自我校正：这一天有实测就直接取实测值并重设基准，漂移不跨快照累积。
                // 否则「中间日有快照却展示倒推数」还会被标成实测，等于又编一次数。
                if let Some(real_value) = real.get(&(*id, day)) {
                    value = *real_value;
                }
                curve.insert(day, value);
            }
            balances.insert(id, curve);
        }

        let mut days = Vec::new();
        if from <= to {
            let mut day = from;
            while day <= to {
                let key = day.format("%Y-%m-%d").to_string();
                // 左边界：首笔流水之前三线全空（不是「算成 0」）。
                let blank = first_flow.is_some_and(|ff| day < ff);
                let mut point = CreditPoint {
                    date: key.clone(),
                    ..Default::default()
                };
                if !blank {
                    // 余额线：只算「那天有余额」的账号；没有锚点的账号不进来。
                    let mut total = 0f64;
                    let mut accounts = 0usize;
                    let mut all_sampled = true;
                    for id in &ids {
                        let Some(value) = balances.get(*id).and_then(|c| c.get(&day)) else {
                            continue;
                        };
                        total += *value;
                        accounts += 1;
                        if !sampled.contains(&(*id, day)) {
                            all_sampled = false;
                        }
                    }
                    if accounts > 0 {
                        point.total = Some(total);
                        point.accounts = accounts;
                        // 只要有一个账号是倒推的，这个合计就不是实测值。
                        point.sampled = all_sampled;
                    }

                    // 新增/消耗：只认官方每日明细；明细独立于余额，无锚点也照常计。
                    let mut up = 0f64;
                    let mut down = 0f64;
                    let mut has_flow = false;
                    for id in &ids {
                        let Some((gained, spent)) = flow.get(&(*id, day)) else {
                            continue;
                        };
                        up += gained;
                        down += spent;
                        has_flow = true;
                    }
                    if has_flow {
                        point.up = Some(up);
                        point.down = Some(down);
                    }
                }
                days.push((day, point));
                day += chrono::Duration::days(1);
            }
        }

        ScopeWalk {
            accounts_total: ids.len(),
            first_flow,
            days,
        }
    }

    /// 最近的活动流水（新的在前）。重复的「今天已签」不展示。
    pub fn recent_events(&self, limit: usize) -> Vec<ActivityEvent> {
        let limit = limit.max(1);
        // 多取一批候选，过滤噪音后再截断，避免历史噪音把有效记录挤出窗口。
        let candidates = self
            .store
            .load_events(limit.saturating_mul(8).max(48))
            .unwrap_or_default();
        candidates
            .into_iter()
            .filter(|e| !is_repeated_checkin(e))
            .take(limit)
            .collect()
    }

    // ------------------------------------------------------------ 调度支持

    /// 今天还没执行、且已过执行时间点的账号（用于「启动补签」）。
    pub fn due_accounts(&self, now: chrono::NaiveDateTime) -> Vec<Account> {
        let today = now.date();
        let now_ts = local_epoch(now);
        // 平台明确说过「该账号没有签到活动」（例如 Qoder 客户端里没有签到入口）时，
        // 不再自动尝试，避免每天制造一条「无活动资格」；采样仍会继续，
        // 平台恢复活动后 checkin_available 变回 true，调度自动恢复。
        let latest = self.latest_snapshots();
        self.accounts
            .iter()
            // 不是本机执行的账号签不了，选中只会制造「失败」与通知噪音。
            .filter(|a| a.enabled && a.checkin_enabled && self.is_local_executor(a))
            // 平台不支持代签的账号（豆包工作只能在官方客户端点）同样不能进调度：
            // 它永远不会写 last_checkin_at，会一直被判定为「今天还没签」，
            // 每 45 秒空转一次并向用户弹一条「签到完成」。
            .filter(|a| ph_providers::provider_for(a.vendor).capabilities().checkin)
            .filter(|a| latest.get(&a.id).and_then(|s| s.checkin_available) != Some(false))
            .filter(|a| a.schedule.due_today(now, &a.id))
            .filter(|a| {
                // 今天已经签过的就不再补
                a.last_checkin_at
                    .and_then(ph_core::schedule::local_from_epoch)
                    .map(|d| d.date() < today)
                    .unwrap_or(true)
            })
            // 失败后的退避窗口内不自动重试；手动签到不走这里。
            .filter(|a| a.retry_after.map(|t| t <= now_ts).unwrap_or(true))
            .cloned()
            .collect()
    }

    /// 今天到点、仍未签成功、且最近一次有错误信息的账号。
    ///
    /// 给总览页做「今日签到异常」提示用：失败被退避后不会一直弹通知，
    /// 但用户仍需要在界面上看到「今天还有账号没签成功」。
    pub fn checkin_alerts(&self, now: chrono::NaiveDateTime) -> Vec<CheckinAlert> {
        let today = now.date();
        self.accounts
            .iter()
            .filter(|a| a.enabled && a.checkin_enabled && self.is_local_executor(a))
            .filter(|a| a.schedule.due_today(now, &a.id))
            .filter(|a| a.last_error.is_some())
            .filter(|a| {
                !a.last_checkin_at
                    .and_then(ph_core::schedule::local_from_epoch)
                    .map(|d| d.date() == today)
                    .unwrap_or(false)
            })
            .map(|a| CheckinAlert {
                account_id: a.id.clone(),
                label: a.label.clone(),
                message: a.last_error.clone().unwrap_or_default(),
            })
            .collect()
    }

    /// 标记「这个账号今天的失败通知已经发过」。
    ///
    /// 返回 `true` 表示本次是今天第一次失败，调用方应当发系统通知；
    /// 同一天后续失败返回 `false`，只在总览页提示，不重复弹窗。
    pub fn mark_failure_notice(&mut self, account_id: &str) -> bool {
        let Some(today) = today_start_epoch() else {
            return false;
        };
        let Some(acc) = self.accounts.iter_mut().find(|a| a.id == account_id) else {
            return false;
        };
        if acc.last_failure_notice_at == Some(today) {
            return false;
        }
        acc.last_failure_notice_at = Some(today);
        acc.updated_at = chrono::Local::now().timestamp();
        let _ = self.store.save_accounts(&self.accounts);
        true
    }

    /// 下一次需要醒来的时间点（None 表示没有启用任何账号）。
    pub fn next_wakeup(&self, now: chrono::NaiveDateTime) -> Option<chrono::NaiveDateTime> {
        self.accounts
            .iter()
            .filter(|a| a.enabled && a.checkin_enabled)
            .map(|a| a.schedule.next_run_after(now, &a.id))
            .min()
    }

    /// 下一次自动签到的时刻（epoch 秒），给界面直接显示。
    pub fn next_run_at(&self) -> Option<i64> {
        use chrono::TimeZone;
        let now = chrono::Local::now().naive_local();
        let next = self.next_wakeup(now)?;
        chrono::Local
            .from_local_datetime(&next)
            .single()
            .map(|d| d.timestamp())
    }

    // ------------------------------------------------------------ 双端同步

    /// 打包一份同步载荷。`since` 为 0 表示全量。
    ///
    /// 只含账号元数据、快照、活动与墓碑；凭据永远不在这里（类型上就没有字段）。
    pub fn sync_export(&self, since: i64) -> SyncPayload {
        let mut p = SyncPayload::new(&self.device, since);
        p.accounts = self.accounts.clone();
        p.snapshots = self
            .store
            .load_all_snapshots()
            .unwrap_or_default()
            .into_iter()
            .filter(|s| s.captured_at > since)
            .collect();
        p.events = self
            .store
            .load_all_events()
            .unwrap_or_default()
            .into_iter()
            .filter(|e| e.at > since)
            .collect();
        p.tombstones = self.store.load_tombstones().unwrap_or_default();
        p.credential_ids = self
            .accounts
            .iter()
            .filter(|a| self.vault.get(&a.id).is_some())
            .map(|a| a.id.clone())
            .collect();
        p.next_run_at = self.next_run_at();
        // 与总览 KPI 同口径：官方明细优先，取不到再回退本机签到；都没有就是 None。
        let flow = self.flow_totals();
        p.claimed_this_month = flow.month_gained;
        p.today_gained = flow.today_gained;
        p.today_spent = flow.today_spent;
        p.flow_source = Some(flow.source.to_string());
        p
    }

    /// 合并对端载荷。幂等：同一份载荷重复合并不会产生重复数据。
    pub fn sync_merge(&mut self, payload: &SyncPayload) -> Result<MergeReport> {
        if payload.protocol != SYNC_PROTOCOL {
            return Err(Error::Unsupported(format!(
                "同步协议不一致：对端 v{}，本机 v{SYNC_PROTOCOL}",
                payload.protocol
            )));
        }
        let now = chrono::Local::now().timestamp();
        let mut report = MergeReport::default();

        // 记录对端设备；已配对设备保留原有令牌哈希，不被载荷覆盖。
        if payload.from_device != self.device.id {
            let mut peer = self
                .store
                .load_devices()?
                .into_iter()
                .find(|d| d.id == payload.from_device)
                .unwrap_or_else(|| DeviceInfo {
                    id: payload.from_device.clone(),
                    name: payload.from_name.clone(),
                    kind: payload.from_kind.clone(),
                    token_hash: None,
                    paired_at: now,
                    last_seen_at: None,
                });
            if !payload.from_name.trim().is_empty() {
                peer.name = payload.from_name.clone();
            }
            peer.last_seen_at = Some(now);
            self.store.upsert_device(&peer)?;
        }

        // 1. 墓碑：对端删掉的账号，本机也删（除非本机在删除之后还改过）。
        let mut tombstones = self.store.load_tombstones()?;
        let mut cred_dirty = false;
        for t in &payload.tombstones {
            if let Some(local) = self
                .accounts
                .iter()
                .find(|a| a.id == t.account_id)
                .cloned()
            {
                if local.updated_at > t.deleted_at {
                    report.conflicts.push(format!(
                        "账号「{}」在删除后又被修改，已保留",
                        local.label
                    ));
                } else {
                    self.accounts.retain(|a| a.id != t.account_id);
                    self.vault.remove(&t.account_id);
                    cred_dirty = true;
                    report.accounts_removed += 1;
                }
            }
            match tombstones.iter_mut().find(|x| x.account_id == t.account_id) {
                Some(slot) => {
                    if t.deleted_at > slot.deleted_at {
                        *slot = t.clone();
                    }
                }
                None => tombstones.push(t.clone()),
            }
        }
        if cred_dirty {
            self.vault.flush()?;
        }
        self.store.save_tombstones(&tombstones)?;

        let deleted: HashMap<String, i64> = tombstones
            .iter()
            .map(|t| (t.account_id.clone(), t.deleted_at))
            .collect();

        // 2. 账号：id 相同直接用；否则按平台稳定 id 认人（禁止按令牌片段猜）。
        let mut changed = false;
        let mut id_map: HashMap<String, String> = HashMap::new();
        for remote in &payload.accounts {
            if deleted
                .get(&remote.id)
                .map(|d| remote.updated_at <= *d)
                .unwrap_or(false)
            {
                continue;
            }
            let local_idx = self
                .accounts
                .iter()
                .position(|a| a.id == remote.id)
                .or_else(|| {
                    remote.platform_uid.as_ref().and_then(|uid| {
                        self.accounts.iter().position(|a| {
                            a.vendor == remote.vendor
                                && a.platform_uid.as_deref() == Some(uid.as_str())
                        })
                    })
                });

            match local_idx {
                None => {
                    let mut a = remote.clone();
                    a.executor = Some(
                        remote
                            .executor
                            .clone()
                            .unwrap_or_else(|| payload.from_device.clone()),
                    );
                    a.origin_device = Some(
                        remote
                            .origin_device
                            .clone()
                            .unwrap_or_else(|| payload.from_device.clone()),
                    );
                    self.accounts.push(a);
                    report.accounts_added += 1;
                    changed = true;
                }
                Some(i) => {
                    let local = self.accounts[i].clone();
                    if remote.id != local.id {
                        id_map.insert(remote.id.clone(), local.id.clone());
                    }
                    if remote.updated_at > local.updated_at {
                        let mut merged = remote.clone();
                        // 本机 id 不漂：对端快照/活动随后会按 id_map 改写到这个 id 上。
                        merged.id = local.id.clone();
                        // 执行端以本机已指派的为准；两端不一致时只报冲突，不悄悄改。
                        if let (Some(le), Some(re)) = (&local.executor, &remote.executor) {
                            if le != re {
                                report.conflicts.push(format!(
                                    "账号「{}」两端执行端不同（本机 {} / 对端 {}），已保留本机",
                                    local.label, le, re
                                ));
                            }
                        }
                        merged.executor = local.executor.clone().or_else(|| remote.executor.clone());
                        merged.updated_at = remote.updated_at;
                        self.accounts[i] = merged;
                        report.accounts_updated += 1;
                        changed = true;
                    }
                }
            }
        }
        if changed {
            self.store.save_accounts(&self.accounts)?;
            // 对端带来的 `schedule` 可能是它那边的旧规则（甚至还是按日哈希的老数据），
            // 合并后立刻按本机平台设置重算，避免「界面显示的时间」与「实际调度」错位到下次启动。
            self.reconcile_schedules()?;
        }

        // 3. 快照 / 活动：先按 id_map 改写账号 id，再做幂等合并。
        let snapshots: Vec<VendorSnapshot> = payload
            .snapshots
            .iter()
            .map(|s| {
                let mut s = s.clone();
                if let Some(nid) = id_map.get(&s.account_id) {
                    s.account_id = nid.clone();
                }
                s
            })
            .collect();
        let events: Vec<ActivityEvent> = payload
            .events
            .iter()
            .map(|e| {
                let mut e = e.clone();
                if let Some(nid) = id_map.get(&e.account_id) {
                    e.account_id = nid.clone();
                }
                e
            })
            .collect();
        report.snapshots_added = self.store.merge_snapshots(&snapshots)?;
        report.events_added = self.store.merge_events(&events)?;

        self.store.log(&format!(
            "同步合并 {}：账号 +{} ~{} -{}，快照 +{}，活动 +{}，冲突 {}",
            payload.from_name,
            report.accounts_added,
            report.accounts_updated,
            report.accounts_removed,
            report.snapshots_added,
            report.events_added,
            report.conflicts.len()
        ));
        Ok(report)
    }

    fn note_error(&mut self, account_id: &str, msg: &str) {
        if let Some(acc) = self.accounts.iter_mut().find(|a| a.id == account_id) {
            acc.last_error = Some(msg.to_string());
        }
        let _ = self.store.save_accounts(&self.accounts);
    }

    /// 记录失败后的退避截止时间，避免调度器每 45 秒重试同一件事。
    fn set_retry_after(&mut self, account_id: &str, status: CheckinStatus, at: i64) {
        if let Some(acc) = self.accounts.iter_mut().find(|a| a.id == account_id) {
            acc.retry_after = Some(at + retry_delay_secs(status, at));
        }
        let _ = self.store.save_accounts(&self.accounts);
    }

    fn clear_error(&mut self, account_id: &str) {
        if let Some(acc) = self.accounts.iter_mut().find(|a| a.id == account_id) {
            if acc.last_error.is_some() {
                acc.last_error = None;
                let _ = self.store.save_accounts(&self.accounts);
            }
        }
    }
}

// --------------------------------------------------- 统计页作用域序列：辅助

/// 某年某月的最后一天；非法年月返回 None。
fn month_last_day(year: i32, month: u32) -> Option<chrono::NaiveDate> {
    if !(1..=12).contains(&month) {
        return None;
    }
    let (next_year, next_month) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    chrono::NaiveDate::from_ymd_opt(next_year, next_month, 1)
        .map(|d| d - chrono::Duration::days(1))
}

/// 统计图用的日期串：带上年份，年度图跨年不会有歧义。
fn fmt_day(day: chrono::NaiveDate) -> String {
    day.format("%Y-%m-%d").to_string()
}

/// 月度投影：从一次 `walk_scope` 的逐日点里取出该月。
///
/// 未来月（`last.min(today) < first`）由这里**自己产出**定长占位点，`date` 是
/// 真实日历日——前端靠 `date > today` 判未来月。不能「从并集里筛」：合并后的
/// 扫描窗口右端是 `min(12-31, today)`，未来月在那里一个点都没有。
///
/// 本月同样补齐到月末：横轴要能显示 12-01 ~ 12-31，只有今天及以前有值。
/// 否则切到本月时横轴只剩「12-01」，看起来像整月没数据。
fn project_month_points(
    walk: &ScopeWalk,
    year: i32,
    month: u32,
    today: chrono::NaiveDate,
) -> CreditSeries {
    use chrono::Datelike;

    let points = match (
        chrono::NaiveDate::from_ymd_opt(year, month, 1),
        month_last_day(year, month),
    ) {
        (Some(first), Some(last)) if last.min(today) < first => {
            let mut out = Vec::new();
            let mut day = first;
            while day <= last {
                out.push(CreditPoint {
                    date: fmt_day(day),
                    ..Default::default()
                });
                day += chrono::Duration::days(1);
            }
            out
        }
        (Some(first), Some(last)) => {
            let mut out: Vec<CreditPoint> = walk
                .days
                .iter()
                .filter(|(day, _)| day.year() == year && day.month() == month)
                .map(|(_, point)| point.clone())
                .collect();
            // 本月：今天之后的日期补成占位点（全 None），横轴才是一整个月。
            if first <= today && today < last {
                let mut day = today + chrono::Duration::days(1);
                while day <= last {
                    out.push(CreditPoint {
                        date: fmt_day(day),
                        ..Default::default()
                    });
                    day += chrono::Duration::days(1);
                }
            }
            out
        }
        _ => Vec::new(),
    };

    CreditSeries {
        accounts_total: walk.accounts_total,
        first_flow: walk.first_flow.map(fmt_day),
        points,
    }
}

/// 年度投影：固定 12 点，已过月取月末、本月取今天、未来月取月末占位。
///
/// `up`/`down` 按自然月累加**逐日值**（与月度图同一份），不是「月末值 − 月初值」。
fn project_year_points(walk: &ScopeWalk, year: i32, today: chrono::NaiveDate) -> CreditSeries {
    use chrono::Datelike;

    let mut month_up: [Option<f64>; 12] = [None; 12];
    let mut month_down: [Option<f64>; 12] = [None; 12];
    let mut by_day: std::collections::BTreeMap<chrono::NaiveDate, &CreditPoint> =
        std::collections::BTreeMap::new();
    for (day, point) in &walk.days {
        let slot = day.month() as usize - 1;
        if let Some(up) = point.up {
            *month_up[slot].get_or_insert(0.0) += up;
        }
        if let Some(down) = point.down {
            *month_down[slot].get_or_insert(0.0) += down;
        }
        by_day.insert(*day, point);
    }

    let mut points = Vec::with_capacity(12);
    for month in 1..=12u32 {
        let Some(end) = month_last_day(year, month) else {
            continue;
        };
        let future = (year, month) > (today.year(), today.month());
        let current = year == today.year() && month == today.month();
        let value_date = if current { today } else { end };
        let mut point = CreditPoint {
            date: fmt_day(value_date),
            ..Default::default()
        };
        if !future {
            if let Some(found) = by_day.get(&value_date) {
                point.total = found.total;
                point.accounts = found.accounts;
                point.sampled = found.sampled;
            }
            point.up = month_up[month as usize - 1];
            point.down = month_down[month as usize - 1];
        }
        points.push(point);
    }

    CreditSeries {
        accounts_total: walk.accounts_total,
        first_flow: walk.first_flow.map(fmt_day),
        points,
    }
}

/// 两份额度的凭据是否持有**完全相同**的令牌。
/// 只比整串，不做任何片段匹配（D15 明确禁止按令牌片段猜身份）。
fn same_secret(a: &Credential, b: &Credential) -> bool {
    fn eq(x: Option<&str>, y: Option<&str>) -> bool {
        match (x, y) {
            (Some(x), Some(y)) => !x.is_empty() && x == y,
            _ => false,
        }
    }
    eq(a.refresh_token.as_deref(), b.refresh_token.as_deref())
        || eq(a.access_token.as_deref(), b.access_token.as_deref())
}

/// 是否该续期：有 refresh token，且 access token 已过期或 5 分钟内过期。
///
/// 本机导入的凭据没有 refresh token，这里直接返回 false；没有过期时间的
/// （老数据）保守地每次都续期，与之前行为一致。
fn refresh_due(cred: &Credential) -> bool {
    if cred.refresh_token.is_none() {
        return false;
    }
    match cred.expires_at {
        Some(exp) => exp - chrono::Local::now().timestamp() < 300,
        None => true,
    }
}

/// 平台明确拒绝令牌（401/403）后强制续期一次。
///
/// 不能只看 `expires_at`：本机导入的令牌会随客户端换号提前被平台作废，
/// 而本地记录的过期时间还没到。续期成功返回 true，调用方据此重试一次。
async fn force_refresh_after_auth_reject(provider: &dyn Provider, cred: &mut Credential) -> bool {
    let has_refresh_token = cred
        .refresh_token
        .as_deref()
        .map(str::trim)
        .map(|s| !s.is_empty())
        .unwrap_or(false);
    if !provider.capabilities().token_refresh || !has_refresh_token {
        return false;
    }
    if provider.refresh(cred).await.is_err() {
        return false;
    }
    cred.has_auth()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ph_core::Credential;

    fn tmpdir(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("ph-engine-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    /// 造一个带 `sub` 的 JWT（不验签，仅测试身份识别）。
    fn jwt_sub(sub: &str) -> String {
        use base64::Engine as _;
        let enc = |v: &[u8]| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v);
        format!(
            "{}.{}.sig",
            enc(br#"{"alg":"RS256","typ":"JWT"}"#),
            enc(serde_json::json!({ "sub": sub }).to_string().as_bytes())
        )
    }

    /// 启动补明细的「没活干」判据：没有账号、或账号缺网页登录态时，
    /// `plan_refresh_usage_all` 必须返回空。界面据此决定不通知（否则
    /// 补完 → 通知 → 重新 bootstrap → 再补，会变成空转）。
    #[test]
    fn usage_backfill_plans_nothing_when_there_is_no_work() {
        let dir = tmpdir("boot-plan");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        assert!(
            e.plan_refresh_usage_all(30, 300).is_empty(),
            "没有账号时不该规划任何补拉"
        );
        let cred = Credential {
            access_key: Some("ak".into()),
            secret_key: Some("sk".into()),
            security_token: Some("st".into()),
            ..Default::default()
        };
        e.add_account(Vendor::HuaweiCodeArts, "华为", cred).unwrap();
        assert!(
            e.plan_refresh_usage_all(30, 300).is_empty(),
            "没有网页登录态时不该规划补拉（华为官方明细只认 Cookie）"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn payload_never_carries_credentials() {
        let dir = tmpdir("nocred");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let token = "refresh-token-SHOULD-NOT-LEAK-123456";
        e.add_account(
            Vendor::WorkBuddy,
            "主号",
            Credential::from_refresh_token(token),
        )
        .unwrap();

        let json = serde_json::to_string(&e.sync_export(0)).unwrap();
        assert!(!json.contains(token));
        assert!(!json.contains("refresh_token"));
        assert!(!json.contains("access_token"));
        assert!(!json.contains("\"cookie\""));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn claimed_without_reported_credit_uses_daily_credit() {
        let snap = VendorSnapshot {
            account_id: "a".into(),
            vendor: Vendor::TraeCn,
            captured_at: 0,
            balance: Some(900.0),
            checked_in_today: Some(true),
            checkin_available: None,
            streak_days: None,
            daily_credit: Some(100),
            today_gain: None,
            travel: None,
            note: None,
        };
        let mut outcome = CheckinOutcome {
            account_id: "a".into(),
            vendor: Vendor::TraeCn,
            status: CheckinStatus::Claimed,
            credit: None,
            streak_days: None,
            message: "领取成功".into(),
            at: 0,
        };
        fill_claimed_credit(&mut outcome, &snap);
        assert_eq!(outcome.credit, Some(100));

        // 平台已回金额时不覆盖
        outcome.credit = Some(80);
        fill_claimed_credit(&mut outcome, &snap);
        assert_eq!(outcome.credit, Some(80));

        // 非「领取成功」不补
        let mut already = CheckinOutcome {
            status: CheckinStatus::AlreadyDone,
            credit: None,
            ..outcome
        };
        fill_claimed_credit(&mut already, &snap);
        assert_eq!(already.credit, None);
    }

    #[test]
    fn auto_travel_only_after_successful_workbuddy_checkin() {
        let mut acc = Account::new(Vendor::WorkBuddy, "主号", "hint");
        assert!(auto_travel_eligible(&acc, CheckinStatus::Claimed));
        assert!(auto_travel_eligible(&acc, CheckinStatus::AlreadyDone));
        // 失败 / 无资格不触发第二串网络请求。
        assert!(!auto_travel_eligible(&acc, CheckinStatus::Failed));
        assert!(!auto_travel_eligible(&acc, CheckinStatus::AuthFailed));
        assert!(!auto_travel_eligible(&acc, CheckinStatus::NotEligible));

        // 用户关掉旅行、停用账号、或平台本身没有旅行，都不自动派。
        acc.travel_enabled = false;
        assert!(!auto_travel_eligible(&acc, CheckinStatus::Claimed));
        acc.travel_enabled = true;
        acc.enabled = false;
        assert!(!auto_travel_eligible(&acc, CheckinStatus::Claimed));
        acc.enabled = true;
        acc.vendor = Vendor::TraeCn;
        acc.travel_enabled = true;
        assert!(
            !auto_travel_eligible(&acc, CheckinStatus::Claimed),
            "非 WorkBuddy 不应触发派猫猫"
        );
    }

    #[test]
    fn travel_note_reports_action_or_current_state() {
        let departed = TravelSnapshot {
            state: ph_core::TravelState::Traveling,
            location: Some("森林".into()),
            note: Some("已派出（地点 2）".into()),
            ..Default::default()
        };
        assert_eq!(travel_note(&departed), "派猫猫：已派出（地点 2）");
        assert_eq!(
            append_travel_note(
                "领取成功，+100 积分".into(),
                Some(travel_note(&departed))
            ),
            "领取成功，+100 积分；派猫猫：已派出（地点 2）"
        );

        // 仍在旅行中：平台不给动作说明，也要让用户看到「旅行这一步跑了」。
        let traveling = TravelSnapshot {
            state: ph_core::TravelState::Traveling,
            ..Default::default()
        };
        assert_eq!(travel_note(&traveling), "派猫猫：旅行中");
        assert_eq!(
            append_travel_note("今天已签到".into(), Some(travel_note(&traveling))),
            "今天已签到；派猫猫：旅行中"
        );

        // 没有可说的结果时保持原文。
        assert_eq!(
            append_travel_note("今天已签到".into(), None),
            "今天已签到"
        );

        // 空白说明回落到状态文案，不产生「派猫猫：」空尾巴。
        let blank = TravelSnapshot {
            state: ph_core::TravelState::Idle,
            note: Some("   ".into()),
            ..Default::default()
        };
        assert_eq!(travel_note(&blank), "派猫猫：空闲");

        // 只有「领取 / 补领」才需要重新采余额；单纯派出不采。
        let claimed = TravelSnapshot {
            note: Some("已补领旅行奖励 +7 分；已派出（地点 2）".into()),
            ..Default::default()
        };
        assert!(travel_claimed(&claimed));
        assert!(!travel_claimed(&departed));
        // 「领取失败」不算领到，不触发多余余额采样。
        let claim_failed = TravelSnapshot {
            note: Some("领取失败：服务繁忙".into()),
            ..Default::default()
        };
        assert!(!travel_claimed(&claim_failed));
    }

    #[test]
    fn travel_event_only_records_real_actions() {
        let acted = TravelSnapshot {
            state: ph_core::TravelState::Traveling,
            note: Some("已派出".into()),
            ..Default::default()
        };
        let passive = TravelSnapshot {
            state: ph_core::TravelState::Traveling,
            ..Default::default()
        };
        assert!(should_record_travel(TravelAction::Auto, &acted));
        assert!(!should_record_travel(TravelAction::Auto, &passive));
        // 查询状态本身不写活动。
        assert!(!should_record_travel(TravelAction::Status, &acted));

        // 未开通 / 不支持不拼失败文案；真正的网络或平台错误要告诉用户。
        assert_eq!(
            travel_error_note(&Error::NotEligible("未开通".into())),
            None
        );
        assert_eq!(travel_error_note(&Error::Unsupported("不支持".into())), None);
        let network = travel_error_note(&Error::Network("连接超时".into())).unwrap();
        assert!(
            network.starts_with("派猫猫失败：") && network.contains("连接超时"),
            "网络错误要带上「派猫猫失败」与人话原因：{network}"
        );
    }

    #[tokio::test]
    async fn checkin_skips_account_already_checked_in_and_clears_error() {
        // 官方快照已确认今天签过：再次签到应直接返回「今天已签」，
        // 不能再打平台接口，也不能把旧失败提示留着。
        let dir = tmpdir("checkin-already");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let acc = e
            .add_account(
                Vendor::TraeCn,
                "毅One",
                Credential::from_refresh_token("tok-already-checked"),
            )
            .unwrap();
        let now = chrono::Local::now().timestamp();
        let mut snap = ph_core::VendorSnapshot::empty(&acc, now);
        snap.balance = Some(100.0);
        snap.checked_in_today = Some(true);
        e.store.append_snapshot(&snap).unwrap();
        if let Some(a) = e.accounts.iter_mut().find(|a| a.id == acc.id) {
            a.last_error = Some("旧令牌失效".into());
        }
        e.store.save_accounts(&e.accounts).unwrap();

        let outcome = e.checkin_one(&acc.id).await.unwrap();
        assert_eq!(outcome.status, CheckinStatus::AlreadyDone);
        assert_eq!(outcome.message, "今天已签到");
        let saved = e.find(&acc.id).unwrap().clone();
        assert_eq!(saved.last_error, None, "已确认签到后要清掉旧失败");
        assert_eq!(saved.last_checkin_at, Some(now));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn browser_nickname_replaces_default_label_once() {
        // Trae 浏览器授权导入：昵称到了就用它改名；用户手动改过名后不再覆盖。
        let dir = tmpdir("nickname");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let acc = e
            .add_account(
                Vendor::TraeCn,
                "Trae CN 网页",
                Credential::from_refresh_token("tok-nickname"),
            )
            .unwrap();
        e.apply_identity_meta(&acc.id, Some("毅One".into()), "browser")
            .unwrap();
        let saved = e.find(&acc.id).unwrap().clone();
        assert_eq!(saved.label, "毅One");
        assert_eq!(saved.nickname.as_deref(), Some("毅One"));
        assert_eq!(saved.source.as_deref(), Some("browser"));

        // 用户改名后，再导入拿到的昵称只更新字段，不动显示名。
        e.rename_account(&acc.id, "我的 Trae").unwrap();
        e.apply_identity_meta(&acc.id, Some("毅One".into()), "browser")
            .unwrap();
        let saved = e.find(&acc.id).unwrap().clone();
        assert_eq!(saved.label, "我的 Trae");
        assert_eq!(saved.nickname.as_deref(), Some("毅One"));

        // 空白昵称不覆盖默认名。
        let acc2 = e
            .add_account(
                Vendor::TraeCn,
                "Trae CN 网页",
                Credential::from_refresh_token("tok-blank"),
            )
            .unwrap();
        e.apply_identity_meta(&acc2.id, Some("  ".into()), "browser")
            .unwrap();
        assert_eq!(e.find(&acc2.id).unwrap().label, "Trae CN 网页");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn repeated_checkin_is_not_recorded_or_shown() {
        assert!(!should_record_event(CheckinStatus::AlreadyDone));
        assert!(should_record_event(CheckinStatus::Claimed));
        assert!(should_record_event(CheckinStatus::Failed));

        let dir = tmpdir("noise");
        let e = Engine::open(Some(dir.clone())).unwrap();
        let ev = |at: i64, delta: Option<i64>, text: &str| ActivityEvent {
            at,
            account_id: "a".into(),
            label: "毅One".into(),
            vendor: Vendor::TraeCn,
            kind: "checkin".into(),
            delta,
            text: text.into(),
        };
        e.store.append_event(&ev(1, None, "今天已签")).unwrap();
        e.store.append_event(&ev(2, None, "失败")).unwrap();
        e.store.append_event(&ev(3, Some(100), "已领取")).unwrap();

        let got = e.recent_events(10);
        assert_eq!(got.len(), 2, "只隐藏「今天已签」，失败记录保留");
        assert_eq!(got[0].text, "已领取");
        assert_eq!(got[1].text, "失败");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn claimed_this_month_counts_only_positive_checkins_this_month() {
        let dir = tmpdir("month-claimed");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let acc = e
            .add_account(
                Vendor::WorkBuddy,
                "主号",
                Credential::from_refresh_token("tok-dddddddddddd"),
            )
            .unwrap();

        let now = chrono::Local::now().timestamp();
        let before_month = month_start_epoch() - 1;
        let ev = |at: i64, kind: &str, delta: Option<i64>| ph_core::ActivityEvent {
            at,
            account_id: acc.id.clone(),
            label: acc.label.clone(),
            vendor: Vendor::WorkBuddy,
            kind: kind.into(),
            delta,
            text: "测试".into(),
        };

        e.store.append_event(&ev(now, "checkin", Some(10))).unwrap();
        e.store.append_event(&ev(now, "checkin", Some(5))).unwrap();
        // 下面四种都不该算进「本月领取」
        e.store.append_event(&ev(now, "travel", Some(100))).unwrap();
        e.store.append_event(&ev(now, "checkin", None)).unwrap();
        e.store.append_event(&ev(now, "checkin", Some(-3))).unwrap();
        e.store
            .append_event(&ev(before_month, "checkin", Some(50)))
            .unwrap();

        assert_eq!(e.claimed_this_month(), 15.0);
        let agg = e.aggregate();
        assert_eq!(agg.claimed_this_month, Some(15.0));
        assert_eq!(agg.today_gained, Some(15.0), "今天的两笔签到应计入今日新增");
        assert_eq!(agg.today_spent, None, "没有官方明细时不伪造消耗");
        assert_eq!(agg.flow_source, "checkin", "全部来自本机签到");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn flow_totals_prefers_official_detail_and_falls_back_to_checkin() {
        // G4：官方明细优先；官方覆盖今天时不能把同一天的签到流水再加一遍。
        // 没有官方数据的账号（Qoder 未登录网页）才用本机签到兜底。
        let dir = tmpdir("flow-totals");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let wb = e
            .add_account(
                Vendor::WorkBuddy,
                "WB",
                Credential::from_refresh_token("tok-flow-wb"),
            )
            .unwrap();
        let qoder = e
            .add_account(
                Vendor::QoderCn,
                "Qoder",
                Credential::from_refresh_token("tok-flow-q"),
            )
            .unwrap();

        let today = chrono::Local::now().date_naive();
        let today_key = today.format("%Y-%m-%d").to_string();
        let month_key = today.format("%Y-%m-01").to_string();
        let at_today = local_epoch(today.and_hms_opt(9, 0, 0).unwrap());

        let mut cache = ph_core::UsageCache::default();
        let wb_days = cache.days.entry(wb.id.clone()).or_default();
        wb_days.insert(
            today_key.clone(),
            ph_core::UsageDay {
                gained: 7.0,
                spent: 3.0,
            },
        );
        if month_key != today_key {
            wb_days.insert(
                month_key.clone(),
                ph_core::UsageDay {
                    gained: 100.0,
                    spent: 0.0,
                },
            );
        }
        e.store.save_usage_cache(&cache).unwrap();

        let ev = |at: i64, account: &ph_core::Account, delta: i64| ph_core::ActivityEvent {
            at,
            account_id: account.id.clone(),
            label: account.label.clone(),
            vendor: account.vendor,
            kind: "checkin".into(),
            delta: Some(delta),
            text: "测试".into(),
        };
        // 官方明细已覆盖今天：这笔签到不能重复计入今日新增。
        e.store.append_event(&ev(at_today, &wb, 50)).unwrap();
        // Qoder 没有官方数据：今天与本月都用签到流水兜底。
        e.store.append_event(&ev(at_today, &qoder, 20)).unwrap();

        let official_month = if month_key != today_key {
            107.0
        } else {
            7.0
        };
        let flow = e.flow_totals();
        assert_eq!(flow.today_gained, Some(27.0), "7 官方 + 20 签到兜底");
        assert_eq!(flow.today_spent, Some(3.0), "消耗只用官方");
        assert_eq!(
            flow.month_gained,
            Some(official_month + 20.0),
            "WB 走官方月度，Qoder 走签到兜底"
        );
        assert_eq!(flow.source, "usage");

        let agg = e.aggregate();
        assert_eq!(agg.today_gained, Some(27.0));
        assert_eq!(agg.today_spent, Some(3.0));
        assert_eq!(agg.claimed_this_month, Some(official_month + 20.0));
        assert_eq!(agg.flow_source, "usage");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn first_flow_date_uses_official_rows_and_vendor_scope() {
        let dir = tmpdir("first-flow");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let wb = e
            .add_account(
                Vendor::WorkBuddy,
                "WB",
                Credential::from_refresh_token("tok-first-flow-wb"),
            )
            .unwrap();
        let qoder = e
            .add_account(
                Vendor::QoderCn,
                "Qoder",
                Credential::from_refresh_token("tok-first-flow-q"),
            )
            .unwrap();
        let day = |s: &str| chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap();

        let mut cache = ph_core::UsageCache::default();
        let wb_days = cache.days.entry(wb.id.clone()).or_default();
        // 只有余额、没有获得/消耗的日子不算「积分变化」。
        wb_days.insert("2026-10-18".into(), ph_core::UsageDay::default());
        wb_days.insert(
            "2026-10-19".into(),
            ph_core::UsageDay {
                spent: 0.06,
                gained: 2900.0,
            },
        );
        cache.days.entry(qoder.id.clone()).or_default().insert(
            "2026-11-20".into(),
            ph_core::UsageDay {
                spent: 0.0,
                gained: 400.0,
            },
        );
        e.store.save_usage_cache(&cache).unwrap();

        assert_eq!(e.first_flow_date(None), Some(day("2026-10-19")));
        assert_eq!(
            e.first_flow_date(Some(Vendor::WorkBuddy)),
            Some(day("2026-10-19"))
        );
        assert_eq!(
            e.first_flow_date(Some(Vendor::QoderCn)),
            Some(day("2026-11-20"))
        );
        assert_eq!(e.first_flow_date(Some(Vendor::TraeCn)), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn past_month_total_uses_later_snapshot_and_official_flow() {
        // 历史月份没有当天快照，只剩今天的余额：也要用官方流水倒推出总额，
        // 否则切到上个月时「积分总额」整条线消失。
        let dir = tmpdir("trend-past-month");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let acc = e
            .add_account(
                Vendor::WorkBuddy,
                "主号",
                Credential::from_refresh_token("tok-past-month"),
            )
            .unwrap();
        let today = chrono::Local::now().date_naive();
        let from = today - chrono::Duration::days(20);
        let to = today - chrono::Duration::days(10);
        let at = |d: chrono::NaiveDate, h: u32| local_epoch(d.and_hms_opt(h, 0, 0).unwrap());

        let mut snap = ph_core::VendorSnapshot::empty(&acc, at(today, 18));
        snap.balance = Some(1000.0);
        e.store.append_snapshot(&snap).unwrap();

        // 每天净 +9（获得 10、消耗 1），从今天倒推 10 天到 to。
        let mut cache = ph_core::UsageCache::default();
        let days = cache.days.entry(acc.id.clone()).or_default();
        let mut d = from;
        while d <= today {
            days.insert(
                d.format("%Y-%m-%d").to_string(),
                ph_core::UsageDay {
                    spent: 1.0,
                    gained: 10.0,
                },
            );
            d += chrono::Duration::days(1);
        }
        e.store.save_usage_cache(&cache).unwrap();

        let rows = e.series(Some(Vendor::WorkBuddy), from, to);
        assert!(rows.iter().all(|p| p.known == 1), "过去月份也要有余额点");
        assert_eq!(
            rows.last().unwrap().total,
            910.0,
            "1000 − 10 天 × 9 = 910"
        );
        assert!(rows.iter().all(|p| p.up == Some(10.0)));
        assert!(rows.iter().all(|p| p.down == Some(1.0)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn daily_series_ignores_local_claims_without_official_data() {
        // 只有本机签到、没有官方每日汇总时，新增与消耗都留空；
        // 净值仍然来自余额差，用来画总额曲线。
        let dir = tmpdir("trend-claim");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let acc = e
            .add_account(
                Vendor::WorkBuddy,
                "主号",
                Credential::from_refresh_token("tok-claim-123456"),
            )
            .unwrap();

        let today = chrono::Local::now().date_naive();
        let yesterday = today - chrono::Duration::days(1);
        let at = |d: chrono::NaiveDate, h: u32| local_epoch(d.and_hms_opt(h, 0, 0).unwrap());

        let mut snap = ph_core::VendorSnapshot::empty(&acc, at(yesterday, 20));
        snap.balance = Some(100.0);
        e.store.append_snapshot(&snap).unwrap();
        let mut snap = ph_core::VendorSnapshot::empty(&acc, at(today, 18));
        snap.balance = Some(50.0);
        e.store.append_snapshot(&snap).unwrap();

        e.store
            .append_event(&ph_core::ActivityEvent::checkin(
                &acc,
                at(today, 10),
                "已领取",
                Some(300),
            ))
            .unwrap();
        // 重复签到记的是 None，更不该被算成领取
        e.store
            .append_event(&ph_core::ActivityEvent::checkin(
                &acc,
                at(today, 11),
                "今天已签",
                None,
            ))
            .unwrap();

        let series = e.daily_series(2);
        let last = series.last().unwrap();
        assert_eq!(last.up, None, "没有官方获得时不使用本机签到");
        assert_eq!(last.down, None, "没有官方消耗时不再按余额反推");
        assert_eq!(last.gain, Some(-50.0), "净值仍是余额差");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn official_usage_is_authoritative_even_when_gain_is_zero() {
        // 官方明细覆盖了今天：消耗采信官方；获得为 0 也是事实，不再叠加本机 300。
        let dir = tmpdir("trend-official");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let acc = e
            .add_account(
                Vendor::WorkBuddy,
                "主号",
                Credential::from_refresh_token("tok-official-123456"),
            )
            .unwrap();

        let today = chrono::Local::now().date_naive();
        let yesterday = today - chrono::Duration::days(1);
        let at = |d: chrono::NaiveDate, h: u32| local_epoch(d.and_hms_opt(h, 0, 0).unwrap());

        let mut snap = ph_core::VendorSnapshot::empty(&acc, at(yesterday, 20));
        snap.balance = Some(100.0);
        e.store.append_snapshot(&snap).unwrap();
        let mut snap = ph_core::VendorSnapshot::empty(&acc, at(today, 18));
        snap.balance = Some(50.0);
        e.store.append_snapshot(&snap).unwrap();
        e.store
            .append_event(&ph_core::ActivityEvent::checkin(
                &acc,
                at(today, 10),
                "已领取",
                Some(300),
            ))
            .unwrap();

        let mut cache = ph_core::UsageCache::default();
        cache.days.entry(acc.id.clone()).or_default().insert(
            today.format("%Y-%m-%d").to_string(),
            ph_core::UsageDay {
                spent: 320.0,
                gained: 0.0,
            },
        );
        e.store.save_usage_cache(&cache).unwrap();

        let last = e.daily_series(2).pop().unwrap();
        assert_eq!(last.up, Some(0.0), "官方获得为 0 时不再退回本机签到");
        assert_eq!(last.down, Some(320.0), "官方明细优先于余额反推");
        assert_eq!(last.gain, Some(-50.0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn official_usage_can_report_zero_spend_without_real_previous_snapshot() {
        // 只有官方明细、没有前一天的真实余额时，消耗也应能给出 0，而不是「—」。
        let dir = tmpdir("trend-official-zero");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let acc = e
            .add_account(
                Vendor::WorkBuddy,
                "主号",
                Credential::from_refresh_token("tok-official-zero"),
            )
            .unwrap();
        let today = chrono::Local::now().date_naive();
        let at = |h: u32| local_epoch(today.and_hms_opt(h, 0, 0).unwrap());
        let mut snap = ph_core::VendorSnapshot::empty(&acc, at(18));
        snap.balance = Some(500.0);
        e.store.append_snapshot(&snap).unwrap();
        let mut cache = ph_core::UsageCache::default();
        cache.days.entry(acc.id.clone()).or_default().insert(
            today.format("%Y-%m-%d").to_string(),
            ph_core::UsageDay::default(),
        );
        e.store.save_usage_cache(&cache).unwrap();

        let last = e.daily_series(1).pop().unwrap();
        assert_eq!(last.down, Some(0.0));
        assert_eq!(last.up, Some(0.0));
        // 前一天没有采样，会按官方净变化（这里都是 0）反推出 500，所以净值是 0
        assert_eq!(last.gain, Some(0.0), "反推出来的前一天余额与今天相同");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn daily_series_uses_official_gain_only() {
        // 官方明细当天记了 500（活动积分/礼包奖励等），本机签到流水也有 300：
        // 只采信官方，不叠加本机。
        let dir = tmpdir("trend-official-gain");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let acc = e
            .add_account(
                Vendor::WorkBuddy,
                "主号",
                Credential::from_refresh_token("tok-official-gain-1"),
            )
            .unwrap();

        let today = chrono::Local::now().date_naive();
        let at = |h: u32| local_epoch(today.and_hms_opt(h, 0, 0).unwrap());
        let mut snap = ph_core::VendorSnapshot::empty(&acc, at(18));
        snap.balance = Some(500.0);
        e.store.append_snapshot(&snap).unwrap();
        e.store
            .append_event(&ph_core::ActivityEvent::checkin(
                &acc,
                at(10),
                "已领取",
                Some(300),
            ))
            .unwrap();

        let mut cache = ph_core::UsageCache::default();
        cache.days.entry(acc.id.clone()).or_default().insert(
            today.format("%Y-%m-%d").to_string(),
            ph_core::UsageDay {
                spent: 0.0,
                gained: 500.0,
            },
        );
        e.store.save_usage_cache(&cache).unwrap();

        let last = e.daily_series(1).pop().unwrap();
        assert_eq!(last.up, Some(500.0), "官方有获得时以官方为准，不叠加本机签到");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn daily_series_reports_official_zero_gain_without_local_fallback() {
        // 官方覆盖了当天但获得为 0：0 是事实，不再拿本机签到补成 300。
        let dir = tmpdir("trend-official-gain-zero");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let acc = e
            .add_account(
                Vendor::WorkBuddy,
                "主号",
                Credential::from_refresh_token("tok-official-gain-0"),
            )
            .unwrap();

        let today = chrono::Local::now().date_naive();
        let at = |h: u32| local_epoch(today.and_hms_opt(h, 0, 0).unwrap());
        let mut snap = ph_core::VendorSnapshot::empty(&acc, at(18));
        snap.balance = Some(300.0);
        e.store.append_snapshot(&snap).unwrap();
        e.store
            .append_event(&ph_core::ActivityEvent::checkin(
                &acc,
                at(10),
                "已领取",
                Some(300),
            ))
            .unwrap();

        let mut cache = ph_core::UsageCache::default();
        cache.days.entry(acc.id.clone()).or_default().insert(
            today.format("%Y-%m-%d").to_string(),
            ph_core::UsageDay {
                spent: 0.0,
                gained: 0.0,
            },
        );
        e.store.save_usage_cache(&cache).unwrap();

        let last = e.daily_series(1).pop().unwrap();
        assert_eq!(last.up, Some(0.0), "官方获得为 0 时不再退回本机签到");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn monthly_series_uses_official_gain() {
        // 月度「新增」跟随日口径：官方 500 优先，不叠加本机签到 300。
        let dir = tmpdir("trend-month-official-gain");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let acc = e
            .add_account(
                Vendor::WorkBuddy,
                "主号",
                Credential::from_refresh_token("tok-month-gain-1"),
            )
            .unwrap();

        let today = chrono::Local::now().date_naive();
        let at = |h: u32| local_epoch(today.and_hms_opt(h, 0, 0).unwrap());
        let mut snap = ph_core::VendorSnapshot::empty(&acc, at(18));
        snap.balance = Some(500.0);
        e.store.append_snapshot(&snap).unwrap();
        e.store
            .append_event(&ph_core::ActivityEvent::checkin(
                &acc,
                at(10),
                "已领取",
                Some(300),
            ))
            .unwrap();

        let mut cache = ph_core::UsageCache::default();
        cache.days.entry(acc.id.clone()).or_default().insert(
            today.format("%Y-%m-%d").to_string(),
            ph_core::UsageDay {
                spent: 0.0,
                gained: 500.0,
            },
        );
        e.store.save_usage_cache(&cache).unwrap();

        let key = today.format("%Y-%m").to_string();
        let year = key[..4].parse::<i32>().unwrap();
        let months = e.monthly_series_of_year(None, year);
        let m = months.iter().find(|x| x.month == key).expect("本月应存在");
        assert_eq!(m.up, 500.0, "月度新增也要用官方获得");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn usage_rows_split_spend_and_grant_by_day() {
        // 消耗流水（负数）与发放行（正数）走同一套按天汇总，
        // 这是「统计新增与明细页同源」的前提。
        let day = chrono::NaiveDate::from_ymd_opt(2026, 11, 20).unwrap();
        let at = |h: u32| local_epoch(day.and_hms_opt(h, 0, 0).unwrap());
        let item = |id: &str, at: i64, delta: f64| ph_core::UsageItem {
            id: id.into(),
            at: Some(at),
            time_text: None,
            delta,
            kind: if delta > 0.0 { "grant".into() } else { "usage".into() },
            title: "测试".into(),
            detail: None,
            source: "official".into(),
        };
        let rows = vec![
            item("s1", at(10), -12.5),
            item("g1", at(9), 500.0),
            // 区间外的行不该被算进任何一天
            item("g2", at(9) - 3 * 86400, 300.0),
        ];
        let daily = daily_usage_from_rows(&rows, day, day);
        assert_eq!(daily.len(), 1, "区间内每天占位，区间外不出现");
        let slot = daily.get("2026-11-20").expect("当天应有一格");
        assert_eq!(slot.spent, 12.5);
        assert_eq!(slot.gained, 500.0);
    }

    #[test]
    fn usage_range_covered_requires_every_day() {
        let from = chrono::NaiveDate::from_ymd_opt(2026, 11, 19).unwrap();
        let to = chrono::NaiveDate::from_ymd_opt(2026, 11, 20).unwrap();
        let mut cache = ph_core::UsageCache::default();
        let days = cache.days.entry("a".into()).or_default();
        days.insert("2026-11-19".into(), ph_core::UsageDay::default());
        days.insert("2026-11-20".into(), ph_core::UsageDay::default());
        assert!(usage_range_covered(&cache, "a", from, to));
        assert!(
            !usage_range_covered(&cache, "a", from, to + chrono::Duration::days(1)),
            "缺一天也算没覆盖"
        );
        assert!(!usage_range_covered(&cache, "b", from, to), "没有该账号的缓存");
    }

    #[test]
    fn daily_series_derives_balance_from_official_detail() {
        // 账号今天才重新导入，只有今天有余额采样；更早的日子靠官方明细反推总额，
        // 这样「统计」与「近 7 日」不会只剩今天一个点。
        let dir = tmpdir("trend-derived-balance");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let acc = e
            .add_account(
                Vendor::WorkBuddy,
                "主号",
                Credential::from_refresh_token("tok-derived-balance"),
            )
            .unwrap();

        let today = chrono::Local::now().date_naive();
        let at = |h: u32| local_epoch(today.and_hms_opt(h, 0, 0).unwrap());
        let mut snap = ph_core::VendorSnapshot::empty(&acc, at(18));
        snap.balance = Some(1000.0);
        e.store.append_snapshot(&snap).unwrap();

        let mut cache = ph_core::UsageCache::default();
        for back in 0..3 {
            let d = today - chrono::Duration::days(back);
            cache.days.entry(acc.id.clone()).or_default().insert(
                d.format("%Y-%m-%d").to_string(),
                ph_core::UsageDay {
                    spent: 20.0,
                    gained: 100.0,
                },
            );
        }
        e.store.save_usage_cache(&cache).unwrap();

        let series = e.daily_series(3);
        assert_eq!(series.len(), 3);
        // 今天 1000，昨天 = 1000 − (100 − 20) = 920，前天 = 840
        assert_eq!(series[2].total, 1000.0);
        assert_eq!(series[1].total, 920.0);
        assert_eq!(series[0].total, 840.0);
        assert!(series.iter().all(|p| p.known == 1), "反推出来的日子也算有余额");
        assert!(series.iter().all(|p| p.up == Some(100.0)));
        assert!(series.iter().all(|p| p.down == Some(20.0)));

        // 年度图同一口径：有明细但没采样的月也要标出有数据
        let key = today.format("%Y-%m").to_string();
        let year = key[..4].parse::<i32>().unwrap();
        let m = e
            .monthly_series_of_year(None, year)
            .into_iter()
            .find(|x| x.month == key)
            .unwrap();
        assert!(m.has_flow, "有获得/消耗的月份必须标 has_flow");
        assert!(m.days >= 1, "反推出来的日子要计入天数");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn backfill_skips_account_without_web_login() {
        // Trae 没登录网页时拿不到官方明细：补拉应安静跳过，不留空缓存。
        let dir = tmpdir("usage-backfill-skip");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        e.add_account(
            Vendor::TraeCn,
            "Trae 主号",
            Credential::from_refresh_token("tok-backfill-skip"),
        )
        .unwrap();
        let today = chrono::Local::now().date_naive();
        let did = e
            .backfill_usage_range(None, today - chrono::Duration::days(1), today)
            .await;
        assert!(!did, "没有网页登录态时不该发起补拉");
        assert!(e.store.load_usage_cache().unwrap().days.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn plan_usage_backfill_skips_months_without_data() {
        // 整月没操作时平台也没有流水：只给「有余额采样/签到/已有明细」的月份生成任务。
        use chrono::Datelike;
        let dir = tmpdir("usage-backfill-evidence");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let acc = e
            .add_account(
                Vendor::WorkBuddy,
                "主号",
                Credential::from_refresh_token("tok-evidence-123456"),
            )
            .unwrap();
        let today = chrono::Local::now().date_naive();
        let at = |d: chrono::NaiveDate, h: u32| local_epoch(d.and_hms_opt(h, 0, 0).unwrap());
        let mut snap = ph_core::VendorSnapshot::empty(&acc, at(today, 9));
        snap.balance = Some(100.0);
        e.store.append_snapshot(&snap).unwrap();

        let from = chrono::NaiveDate::from_ymd_opt(today.year(), 1, 1).unwrap();
        let plans = e.plan_usage_backfill(Some(Vendor::WorkBuddy), from, today, None);
        assert_eq!(plans.len(), 1, "只给有数据的账号生成任务");
        let months: Vec<String> = plans[0]
            .chunks
            .iter()
            .map(|(start, _)| start.format("%Y-%m").to_string())
            .collect();
        assert_eq!(
            months,
            vec![today.format("%Y-%m").to_string()],
            "只有本月有采样，历史空月不应补拉"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn plan_usage_backfill_fetches_focused_month_without_evidence() {
        // 本地没有任何快照/签到、也没有明细的月份，平台却可能确实有数据
        // （用户能在明细页手动查到）。用户正在看这个月时必须补拉，
        // 否则统计页会永远停在「该时段还没有官方明细」。
        use chrono::Datelike;
        let dir = tmpdir("usage-backfill-focus");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        e.add_account(
            Vendor::WorkBuddy,
            "主号",
            Credential::from_refresh_token("tok-focus-123456"),
        )
        .unwrap();
        let today = chrono::Local::now().date_naive();
        let focus = if today.month() == 1 {
            chrono::NaiveDate::from_ymd_opt(today.year() - 1, 12, 1).unwrap()
        } else {
            chrono::NaiveDate::from_ymd_opt(today.year(), today.month() - 1, 1).unwrap()
        };
        let key = focus.format("%Y-%m").to_string();
        let months = |plans: &[BackfillAccountPlan]| -> Vec<String> {
            plans
                .first()
                .map(|p| {
                    p.chunks
                        .iter()
                        .map(|(start, _)| start.format("%Y-%m").to_string())
                        .collect()
                })
                .unwrap_or_default()
        };

        let without = e.plan_usage_backfill(Some(Vendor::WorkBuddy), focus, today, None);
        assert!(
            !months(&without).contains(&key),
            "没有证据的月份默认不补拉：{:?}",
            months(&without)
        );

        let with = e.plan_usage_backfill(Some(Vendor::WorkBuddy), focus, today, Some(focus));
        assert!(
            months(&with).contains(&key),
            "用户正在看的月份必须补拉：{:?}",
            months(&with)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn usage_backfill_pending_mirrors_whether_a_fetch_will_run() {
        // 界面靠这个值区分「正在加载」与「确实没有明细」；它必须与规划层同口径：
        // 没覆盖且不在节流窗口内 = 真的会发请求。
        use chrono::Datelike;
        let dir = tmpdir("usage-backfill-pending");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let account = e
            .add_account(
                Vendor::WorkBuddy,
                "主号",
                Credential::from_refresh_token("tok-pending-123456"),
            )
            .unwrap();
        let today = chrono::Local::now().date_naive();
        let focus = if today.month() == 1 {
            chrono::NaiveDate::from_ymd_opt(today.year() - 1, 12, 1).unwrap()
        } else {
            chrono::NaiveDate::from_ymd_opt(today.year(), today.month() - 1, 1).unwrap()
        };
        let scope = TrendScope {
            vendor: Some(Vendor::WorkBuddy),
            account_id: None,
        };

        assert!(
            e.usage_backfill_pending(&scope, focus, today),
            "没覆盖的聚焦月份应当会补拉"
        );

        // 规划之后进入 5 分钟节流：不会再发请求，界面也不该再显示「正在加载」。
        let plans = e.plan_usage_backfill(Some(Vendor::WorkBuddy), focus, today, Some(focus));
        assert!(!plans.is_empty());
        assert!(
            !e.usage_backfill_pending(&scope, focus, today),
            "已经排上补拉的区间在节流窗口内不应再报 pending"
        );

        // 覆盖整月后自然也不再 pending（清掉节流记录，只验覆盖判断）。
        e.usage_backfill_at.clear();
        let start = chrono::NaiveDate::from_ymd_opt(focus.year(), focus.month(), 1).unwrap();
        let end = month_last_day(focus.year(), focus.month()).unwrap().min(today);
        let mut cache = ph_core::UsageCache::default();
        let days = cache.days.entry(account.id.clone()).or_default();
        let mut day = start;
        while day <= end {
            days.insert(day.format("%Y-%m-%d").to_string(), UsageDay::default());
            day += chrono::Duration::days(1);
        }
        e.store.save_usage_cache(&cache).unwrap();
        assert!(
            !e.usage_backfill_pending(&scope, focus, today),
            "整月都覆盖了就不该再补拉"
        );

        // 未来月份没有可补的区间。
        let next_month = today + chrono::Duration::days(31);
        let future = chrono::NaiveDate::from_ymd_opt(next_month.year(), next_month.month(), 1)
            .unwrap();
        assert!(
            !e.usage_backfill_pending(&scope, future, today),
            "未来月份不该显示正在加载"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn usage_detail_without_web_login_has_no_local_rows() {
        let dir = tmpdir("usage-local");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let acc = e
            .add_account(
                Vendor::TraeCn,
                "Trae 主号",
                Credential::from_refresh_token("tok-usage-local"),
            )
            .unwrap();
        let today = chrono::Local::now().date_naive();
        let at = local_epoch(today.and_hms_opt(9, 0, 0).unwrap());
        e.store
            .append_event(&ph_core::ActivityEvent::checkin(
                &acc,
                at,
                "已领取",
                Some(100),
            ))
            .unwrap();

        let page = e
            .usage_detail(&acc.id, today, today, 1, 50, false)
            .await
            .unwrap();
        assert!(!page.official, "没有网页登录态时没有官方明细");
        assert!(
            page.note.is_none(),
            "登录入口统一到账号导入后，明细区不再提示先登录网页"
        );
        assert_eq!(page.total, 0, "本机签到不再补进明细");
        assert!(page.items.is_empty());
        assert_eq!(page.gained, 0.0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn usage_detail_pages_official_rows_only() {
        // 明细分页只切官方行：本机签到即使有 25 条，也不能混进来。
        let dir = tmpdir("usage-local-pages");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let mut cred = Credential::from_refresh_token("tok-usage-pages");
        cred.access_token = Some("at".into());
        cred.expires_at = Some(chrono::Local::now().timestamp() + 86_400);
        cred.refresh_token = None;
        let acc = e.add_account(Vendor::WorkBuddy, "缓存号", cred).unwrap();
        let today = chrono::Local::now().date_naive();
        let at0 = local_epoch(today.and_hms_opt(0, 0, 0).unwrap());
        for i in 0..25 {
            e.store
                .append_event(&ph_core::ActivityEvent::checkin(
                    &acc,
                    at0 + i * 60,
                    "已领取",
                    Some(100),
                ))
                .unwrap();
        }
        let key = format!("{}|{}|{}", acc.id, today, today);
        let rows: Vec<UsageItem> = (0..25)
            .map(|i| UsageItem {
                id: format!("row-{i}"),
                at: Some(at0 + i * 60),
                time_text: None,
                delta: -100.0,
                kind: "usage".into(),
                title: "模型".into(),
                detail: None,
                source: "official".into(),
            })
            .collect();
        e.usage_rows
            .insert(key, (chrono::Local::now().timestamp(), rows, false));

        let first = e
            .usage_detail(&acc.id, today, today, 1, 10, false)
            .await
            .unwrap();
        assert_eq!(first.total, 25);
        assert_eq!(first.items.len(), 10);
        assert!(first.has_more);
        assert_eq!(first.gained, 0.0);
        assert_eq!(first.spent, 2500.0);

        let last = e
            .usage_detail(&acc.id, today, today, 3, 10, false)
            .await
            .unwrap();
        assert_eq!(last.items.len(), 5);
        assert!(!last.has_more);
        // 倒序：第一页最新，最后一页最早。
        assert!(first.items[0].at > last.items[0].at);
        assert!(first.items.iter().all(|i| i.source == "official"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn usage_detail_serves_row_cache_and_marks_stale() {
        // 有缓存就不再打官方接口：翻页/重开应该立刻拿到同一份行；
        // 超过新鲜期只打 stale 标记，由界面后台刷新。
        let dir = tmpdir("usage-row-cache");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let mut cred = Credential::from_refresh_token("tok-row-cache");
        cred.access_token = Some("at".into());
        cred.expires_at = Some(chrono::Local::now().timestamp() + 86_400);
        cred.refresh_token = None;
        let acc = e.add_account(Vendor::WorkBuddy, "缓存号", cred).unwrap();
        let today = chrono::Local::now().date_naive();
        let key = format!("{}|{}|{}", acc.id, today, today);
        let now = chrono::Local::now().timestamp();
        let row = || UsageItem {
            id: "wb-row-1".into(),
            at: Some(now),
            time_text: None,
            delta: -12.5,
            kind: "usage".into(),
            title: "glm-5.3-flash".into(),
            detail: None,
            source: "official".into(),
        };

        e.usage_rows.insert(key.clone(), (now, vec![row()], false));
        let fresh = e
            .usage_detail(&acc.id, today, today, 1, 10, false)
            .await
            .unwrap();
        assert!(fresh.official);
        assert!(!fresh.stale);
        assert_eq!(fresh.items.len(), 1);
        assert_eq!(fresh.spent, 12.5);

        // 10 分钟前的缓存：仍然直接返回，但告诉界面「该刷新了」
        e.usage_rows
            .insert(key.clone(), (now - 600, vec![row()], false));
        let old = e
            .usage_detail(&acc.id, today, today, 1, 10, false)
            .await
            .unwrap();
        assert!(old.official);
        assert!(old.stale, "超过 5 分钟要标记过期");
        assert_eq!(old.items.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn usage_rows_cache_survives_reopen() {
        // 明细行必须跨进程复用，否则每次启动后第一次打开都要全量重拉。
        let dir = tmpdir("usage-row-persist");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let acc = e
            .add_account(
                Vendor::WorkBuddy,
                "持久号",
                Credential::from_refresh_token("tok-persist"),
            )
            .unwrap();
        let key = format!("{}|2026-11-01|2026-11-02", acc.id);
        let row = UsageItem {
            id: "wb-keep-1".into(),
            at: Some(1_700_000_000),
            time_text: None,
            delta: 200.0,
            kind: "grant".into(),
            title: "活动积分".into(),
            detail: None,
            source: "official".into(),
        };
        e.remember_usage_rows(key.clone(), 1_700_000_000, vec![row], false);
        drop(e);

        let reopened = Engine::open(Some(dir.clone())).unwrap();
        let (_, rows, daily) = reopened
            .usage_rows
            .get(&key)
            .unwrap_or_else(|| panic!("重开后应读回 {key}"));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].title, "活动积分");
        assert!(!daily);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn web_login_invalidates_daily_usage_cache() {
        // 登录前统计缓存可能是整月「获得 0」；只清明细行缓存不够，
        // 每日汇总与补拉节流也必须清掉，否则统计页永远不会重拉官方发放。
        let dir = tmpdir("web-login-invalidates-usage");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let acc = e
            .add_account(
                Vendor::QoderCn,
                "Qoder",
                Credential::from_refresh_token("tok-qoder-web-login"),
            )
            .unwrap();
        let day = chrono::NaiveDate::from_ymd_opt(2026, 11, 20).unwrap();
        let mut cache = ph_core::UsageCache::default();
        cache.days.entry(acc.id.clone()).or_default().insert(
            "2026-11-20".into(),
            ph_core::UsageDay {
                spent: 0.0,
                gained: 0.0,
            },
        );
        cache.fetched_at.insert(acc.id.clone(), 1);
        e.store.save_usage_cache(&cache).unwrap();
        let rows_key = format!("{}|2026-11-20|2026-11-20", acc.id);
        e.usage_rows.insert(rows_key.clone(), (1, vec![], false));
        let backfill_key = format!("{}|2026-11-01|2026-11-30", acc.id);
        e.usage_backfill_at.insert(backfill_key.clone(), 1);

        e.set_web_cookie(
            &acc.id,
            "session=abc".into(),
            None,
            None,
            Some("csrf".into()),
        )
        .unwrap();

        let cache = e.store.load_usage_cache().unwrap();
        assert!(
            !cache.days.contains_key(&acc.id),
            "登录后该账号的每日汇总必须作废"
        );
        assert!(!cache.fetched_at.contains_key(&acc.id));
        assert!(!usage_range_covered(&cache, &acc.id, day, day));
        assert!(!e.usage_rows.contains_key(&rows_key));
        assert!(!e.usage_backfill_at.contains_key(&backfill_key));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn web_login_records_when_the_session_was_obtained() {
        // 网页会话不能续期，界面只能靠「什么时候登录的 + 最近一次成功读取」
        // 判断是否可能过期，所以登录时间必须落进凭据（D49）。
        let dir = tmpdir("web-login-at");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let acc = e
            .add_account(
                Vendor::QoderCn,
                "Qoder",
                Credential::from_refresh_token("tok-web-login-at"),
            )
            .unwrap();
        let before = chrono::Local::now().timestamp();
        e.set_web_cookie(&acc.id, "session=abc".into(), None, None, None)
            .unwrap();
        let stored = e.vault.get(&acc.id).unwrap().clone();
        let at = stored.web_login_at.expect("登录时间必须落盘");
        assert!(at >= before && at <= chrono::Local::now().timestamp());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn web_login_new_creates_one_account_per_platform_uid() {
        // 没有 OAuth 的平台（豆包工作）靠网页登录建号：同一个号重复登录
        // 必须只更新凭据，不能每次都多一条。
        let dir = tmpdir("web-new-account");
        let mut e = Engine::open(Some(dir.clone())).unwrap();

        let (first, existed) = e
            .create_web_account(
                Vendor::DoubaoWork,
                None,
                "sessionid=first".into(),
                Some("豆包用户".into()),
                Some("uid-1001".into()),
                None,
            )
            .unwrap();
        assert!(!existed, "第一次登录要新建账号");
        assert_eq!(first.label, "豆包用户", "默认名字取网页昵称");
        assert_eq!(
            first.source.as_deref(),
            Some("browser"),
            "账号来源要标成网页登录，账号行才显示与其它平台一致的标记"
        );

        let (again, existed) = e
            .create_web_account(
                Vendor::DoubaoWork,
                None,
                "sessionid=second".into(),
                Some("豆包用户".into()),
                Some("uid-1001".into()),
                None,
            )
            .unwrap();
        assert!(existed, "同一 uid 再登录只更新凭据");
        assert_eq!(again.id, first.id);
        assert_eq!(e.accounts().len(), 1, "不能留下两条同 uid 的记录");
        assert_eq!(
            e.vault.get(&first.id).and_then(|c| c.cookie.clone()),
            Some("sessionid=second".into()),
            "凭据应换成最新的会话"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn usage_page_reports_whether_a_web_session_exists() {
        // 界面要区分两件事：「没登录过」和「登录过但旧版本没记时间」。
        // 后者 Cookie 还在、明细也读得到，必须照实说明，不能装作没有登录态
        // （v1 只在异常时才显示，正常拉到数据反而一行都没有——D49 返工）。
        let dir = tmpdir("web-cookie-flag");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let mut cred = Credential::from_refresh_token("tok-web-cookie-flag");
        cred.cookie = Some("session=abc".into());
        let acc = e
            .add_account(Vendor::TraeCn, "Trae", cred.clone())
            .unwrap();
        let day = chrono::Local::now().date_naive();
        let now = chrono::Local::now().timestamp();

        let plan = |stored: Credential| UsageDetailPlan {
            account: acc.clone(),
            stored,
            from: day,
            to: day,
            key: format!("{}|{}|{}", acc.id, day, day),
            page: 1,
            page_size: 10,
            official: true,
            cached: Some((now, Vec::new(), false)),
            previous: None,
            need_web_identity: false,
            now,
        };
        let fetched = || UsageDetailFetched {
            cred: Credential::from_refresh_token("tok-web-cookie-flag"),
            identity: None,
            rows: None,
            error: None,
            note: None,
            auth_failed: false,
            grants_ready: false,
            grants_ok: false,
        };

        // 旧凭据：只有 Cookie，没有登录时间
        let page = e.apply_usage_detail(plan(cred.clone()), fetched()).unwrap();
        assert!(page.has_web_cookie, "存了 Cookie 就要告诉界面");
        assert_eq!(page.web_login_at, None, "不知道登录时间时不能编一个");

        // 重新登录一次：时间落进凭据，页面原样带出去
        e.set_web_cookie(&acc.id, "session=def".into(), None, None, None)
            .unwrap();
        let stored = e.vault.get(&acc.id).unwrap().clone();
        let page = e.apply_usage_detail(plan(stored), fetched()).unwrap();
        assert!(page.has_web_cookie);
        assert!(page.web_login_at.is_some(), "重新登录后必须带上登录时间");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn auth_failure_is_flagged_for_the_relogin_hint() {
        // 2026-12-04：门户对失效会话回 200 + 空体，我们判成 Auth 之后，
        // 界面需要知道「这次重登有用」，否则按钮仍是「网页登录」，用户点开一看
        // 还是空。这里锁住字段一路传到 UsagePage。
        let dir = tmpdir("web-auth-flag");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let mut cred = Credential::from_refresh_token("tok-web-auth-flag");
        cred.cookie = Some("session=abc".into());
        let acc = e
            .add_account(Vendor::HuaweiCodeArts, "华为", cred.clone())
            .unwrap();
        let day = chrono::Local::now().date_naive();
        let now = chrono::Local::now().timestamp();
        let plan = UsageDetailPlan {
            account: acc.clone(),
            stored: cred.clone(),
            from: day,
            to: day,
            key: format!("{}|{}|{}", acc.id, day, day),
            page: 1,
            page_size: 10,
            official: true,
            cached: None,
            previous: None,
            need_web_identity: false,
            now,
        };

        let auth = UsageDetailFetched {
            cred: cred.clone(),
            identity: None,
            rows: None,
            error: Some(Error::Auth("网页登录态已失效".into())),
            note: None,
            auth_failed: false,
            grants_ready: false,
            grants_ok: false,
        };
        let page = e.apply_usage_detail(plan, auth).unwrap();
        assert!(page.web_auth_failed, "登录态失效必须单独标出来");
        assert_eq!(page.total, 0);

        // 网络/接口错误不是登录态问题，不能让人白重登一次
        let plan = UsageDetailPlan {
            account: acc.clone(),
            stored: cred.clone(),
            from: day,
            to: day,
            key: format!("{}|{}|{}", acc.id, day, day),
            page: 1,
            page_size: 10,
            official: true,
            cached: None,
            previous: None,
            need_web_identity: false,
            now,
        };
        let network = UsageDetailFetched {
            cred,
            identity: None,
            rows: None,
            error: Some(Error::Network("请求超时".into())),
            note: None,
            auth_failed: false,
            grants_ready: false,
            grants_ok: false,
        };
        let page = e.apply_usage_detail(plan, network).unwrap();
        assert!(!page.web_auth_failed, "网络错误不该提示重新登录");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn web_session_cookies_only_lists_accounts_with_cookies() {
        // 保活任务只该拿到真的有 Cookie 的账号，且不带任何其它凭据。
        let dir = tmpdir("web-keepalive-list");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let mut with = Credential::from_refresh_token("tok-keepalive-a");
        with.cookie = Some("session=a".into());
        let has = e.add_account(Vendor::HuaweiCodeArts, "有Cookie", with).unwrap();
        e.add_account(
            Vendor::HuaweiCodeArts,
            "没Cookie",
            Credential::from_refresh_token("tok-keepalive-b"),
        )
        .unwrap();
        let mut blank = Credential::from_refresh_token("tok-keepalive-c");
        blank.cookie = Some("   ".into());
        e.add_account(Vendor::QoderCn, "空白Cookie", blank).unwrap();

        let list = e.web_session_cookies();
        assert_eq!(list.len(), 1, "空白 Cookie 不算登录态：{list:?}");
        assert_eq!(list[0].account_id, has.id);
        assert_eq!(list[0].cookie, "session=a");
        assert_eq!(list[0].vendor, Vendor::HuaweiCodeArts);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn usage_detail_syncs_official_grants_into_series() {
        // 明细页同一天两笔官方发放 100 + 300；统计页的「新增」必须是 400，
        // 不能因为每日汇总没回写而显示 0。
        let dir = tmpdir("usage-detail-sync-grants");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let mut cred = Credential::from_refresh_token("tok-qoder-sync-grants");
        cred.cookie = Some("session=abc".into());
        cred.web_csrf = Some("csrf".into());
        let acc = e
            .add_account(Vendor::QoderCn, "Qoder", cred.clone())
            .unwrap();
        let day = chrono::NaiveDate::from_ymd_opt(2026, 11, 20).unwrap();
        let at = local_epoch(day.and_hms_opt(10, 0, 0).unwrap());
        let grant = |id: &str, amount: f64| UsageItem {
            id: id.into(),
            at: Some(at),
            time_text: None,
            delta: amount,
            kind: "grant".into(),
            title: "每日登录".into(),
            detail: None,
            source: "official".into(),
        };
        let plan = UsageDetailPlan {
            account: acc.clone(),
            stored: cred.clone(),
            from: day,
            to: day,
            key: format!("{}|{}|{}", acc.id, day, day),
            page: 1,
            page_size: 10,
            official: true,
            cached: None,
            previous: None,
            need_web_identity: false,
            now: chrono::Local::now().timestamp(),
        };
        let fetched = UsageDetailFetched {
            cred,
            identity: None,
            rows: Some((vec![grant("g1", 100.0), grant("g2", 300.0)], false)),
            error: None,
            note: None,
            auth_failed: false,
            grants_ready: true,
            grants_ok: true,
        };

        let page = e.apply_usage_detail(plan, fetched).unwrap();
        assert_eq!(page.gained, 400.0, "明细页两笔发放合计应为 400");
        let cache = e.store.load_usage_cache().unwrap();
        assert_eq!(cache.gained_on(&acc.id, "2026-11-20"), Some(400.0));
        let series = e.series(Some(Vendor::QoderCn), day, day);
        assert_eq!(
            series[0].up,
            Some(400.0),
            "统计页新增必须与明细页的获得合计一致"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn usage_detail_fills_cached_official_gains_when_rows_lack_them() {
        // 旧行缓存只有消耗，但官方每日汇总里已经有 400 获得：
        // 明细页要补一条汇总行，不能只显示消耗。
        let dir = tmpdir("usage-cached-gain-fill");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let cred = Credential::from_refresh_token("tok-cached-gain-fill");
        let acc = e.add_account(Vendor::TraeCn, "Trae", cred.clone()).unwrap();
        let day = chrono::NaiveDate::from_ymd_opt(2026, 11, 20).unwrap();
        let at = local_epoch(day.and_hms_opt(10, 0, 0).unwrap());
        let mut cache = ph_core::UsageCache::default();
        cache.days.entry(acc.id.clone()).or_default().insert(
            "2026-11-20".into(),
            ph_core::UsageDay {
                spent: 12.0,
                gained: 400.0,
            },
        );
        e.store.save_usage_cache(&cache).unwrap();
        let spend = UsageItem {
            id: "s1".into(),
            at: Some(at),
            time_text: None,
            delta: -12.0,
            kind: "usage".into(),
            title: "模型".into(),
            detail: None,
            source: "official".into(),
        };
        let plan = UsageDetailPlan {
            account: acc.clone(),
            stored: cred.clone(),
            from: day,
            to: day,
            key: format!("{}|{}|{}", acc.id, day, day),
            page: 1,
            page_size: 10,
            official: true,
            cached: Some((chrono::Local::now().timestamp(), vec![spend], false)),
            previous: None,
            need_web_identity: false,
            now: chrono::Local::now().timestamp(),
        };
        let fetched = UsageDetailFetched {
            cred,
            identity: None,
            rows: None,
            error: None,
            note: None,
            auth_failed: false,
            grants_ready: true,
            grants_ok: false,
        };

        let page = e.apply_usage_detail(plan, fetched).unwrap();
        assert_eq!(page.gained, 400.0, "明细获得要与官方每日汇总一致");
        assert_eq!(page.spent, 12.0);
        assert_eq!(page.total, 2);
        let grant = page.items.iter().find(|i| i.delta > 0.0).unwrap();
        assert_eq!(grant.delta, 400.0);
        assert_eq!(grant.source, "official");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn usage_detail_heatmap_without_web_session_keeps_cached_grants() {
        // 没有网页登录态时，官方发放接口只能返回空；这个空不能覆盖
        // 之前已经缓存的官方获得，否则统计页会把真实发放抹成 0。
        let dir = tmpdir("usage-detail-keeps-cached-grants");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let mut cred = Credential::from_refresh_token("tok-qoder-heatmap-only");
        cred.access_token = Some("at".into());
        cred.expires_at = Some(chrono::Local::now().timestamp() + 86_400);
        cred.refresh_token = None;
        let acc = e
            .add_account(Vendor::QoderCn, "Qoder", cred.clone())
            .unwrap();
        let day = chrono::NaiveDate::from_ymd_opt(2026, 11, 20).unwrap();
        let mut cache = ph_core::UsageCache::default();
        cache.days.entry(acc.id.clone()).or_default().insert(
            "2026-11-20".into(),
            ph_core::UsageDay {
                spent: 0.0,
                gained: 400.0,
            },
        );
        e.store.save_usage_cache(&cache).unwrap();
        let at = local_epoch(day.and_hms_opt(10, 0, 0).unwrap());
        let spend = UsageItem {
            id: "s1".into(),
            at: Some(at),
            time_text: None,
            delta: -12.0,
            kind: "usage".into(),
            title: "模型".into(),
            detail: None,
            source: "official".into(),
        };
        let plan = UsageDetailPlan {
            account: acc.clone(),
            stored: cred.clone(),
            from: day,
            to: day,
            key: format!("{}|{}|{}", acc.id, day, day),
            page: 1,
            page_size: 10,
            official: true,
            cached: None,
            previous: None,
            need_web_identity: false,
            now: chrono::Local::now().timestamp(),
        };
        let fetched = UsageDetailFetched {
            cred,
            identity: None,
            rows: Some((vec![spend], true)),
            error: None,
            note: None,
            auth_failed: false,
            grants_ready: false,
            grants_ok: false,
        };

        let page = e.apply_usage_detail(plan, fetched).unwrap();
        assert_eq!(page.gained, 400.0, "没有网页登录态时用已缓存的官方获得补齐");
        assert_eq!(page.spent, 12.0);
        assert!(page.items.iter().any(|i| i.delta > 0.0));
        let cache = e.store.load_usage_cache().unwrap();
        assert_eq!(
            cache.gained_on(&acc.id, "2026-11-20"),
            Some(400.0),
            "不能把已缓存的官方获得抹成 0"
        );
        assert_eq!(cache.spent_on(&acc.id, "2026-11-20"), Some(12.0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn yearly_series_is_twelve_slots_and_respects_vendor() {
        use chrono::Datelike;

        let dir = tmpdir("trend-vendor-month");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let wb = e
            .add_account(
                Vendor::WorkBuddy,
                "WB",
                Credential::from_refresh_token("tok-wb-123456"),
            )
            .unwrap();
        let trae = e
            .add_account(
                Vendor::TraeCn,
                "Trae",
                Credential::from_refresh_token("tok-trae-123456"),
            )
            .unwrap();

        let today = chrono::Local::now().date_naive();
        let yesterday = today - chrono::Duration::days(1);
        let at = |d: chrono::NaiveDate, h: u32| local_epoch(d.and_hms_opt(h, 0, 0).unwrap());

        // 昨天：WB 100、Trae 500
        for (acc, bal) in [(&wb, 100.0), (&trae, 500.0)] {
            let mut snap = ph_core::VendorSnapshot::empty(acc, at(yesterday, 10));
            snap.balance = Some(bal);
            e.store.append_snapshot(&snap).unwrap();
        }
        // 今天：WB 领 100 后 200；Trae 不动
        for (acc, bal) in [(&wb, 200.0), (&trae, 500.0)] {
            let mut snap = ph_core::VendorSnapshot::empty(acc, at(today, 10));
            snap.balance = Some(bal);
            e.store.append_snapshot(&snap).unwrap();
        }
        e.store
            .append_event(&ph_core::ActivityEvent::checkin(
                &wb,
                at(today, 9),
                "已领取",
                Some(100),
            ))
            .unwrap();
        // 统计只认官方每日汇总：今天 WB 领了 100，Trae 没有官方数据。
        let mut cache = ph_core::UsageCache::default();
        cache.days.entry(wb.id.clone()).or_default().insert(
            today.format("%Y-%m-%d").to_string(),
            ph_core::UsageDay {
                spent: 0.0,
                gained: 100.0,
            },
        );
        e.store.save_usage_cache(&cache).unwrap();

        // 全平台：总额 700，新增 100
        let all = e.daily_series(2);
        let last = all.last().unwrap();
        assert_eq!(last.total, 700.0);
        assert_eq!(last.up, Some(100.0));

        // 只算 WorkBuddy：总额 200，Trae 的 500 不该出现
        let only = e.series(Some(Vendor::WorkBuddy), yesterday, today);
        assert_eq!(only.last().unwrap().total, 200.0);
        assert_eq!(only.last().unwrap().up, Some(100.0));

        // 只算 Trae：没有官方汇总，新增留空而不是拿本机签到补 0
        let trae_only = e.series(Some(Vendor::TraeCn), yesterday, today);
        assert_eq!(trae_only.last().unwrap().total, 500.0);
        assert_eq!(trae_only.last().unwrap().up, None);

        // 年度视图：固定 12 条，有数据的月填数、没采样的月占位
        let months = e.monthly_series_of_year(None, today.year());
        assert_eq!(months.len(), 12, "年度视图必须固定 12 条，缺月用 days==0 占位");
        let cur_key = format!("{:04}-{:02}", today.year(), today.month());
        let m = months
            .iter()
            .find(|x| x.month == cur_key)
            .expect("本月应在这 12 条里");
        // 今天是 1 号时，昨天已经落在上个月，本月只有今天一天有数据。
        let expect_days = if yesterday.month() == today.month() {
            2
        } else {
            1
        };
        assert_eq!(m.days, expect_days, "有余额数据的天数");
        assert_eq!(m.total, 700.0, "月度总额取该月最后一个有数据日");
        assert_eq!(m.up, 100.0);
        match m.down {
            // 昨天 600 → 今天 700，领了 100：没有消耗
            d => assert!(d.abs() < 1e-9, "消耗应为 0，实际 {d}"),
        }

        // 其余月份（除今天/昨天所在月）必须是空占位
        let prev_key = format!("{:04}-{:02}", yesterday.year(), yesterday.month());
        for other in months.iter().filter(|x| x.month != cur_key && x.month != prev_key) {
            assert_eq!(other.days, 0, "{} 没有采样，应占位为 0 天", other.month);
            assert_eq!(other.total, 0.0, "{} 没有采样，总额应为 0", other.month);
            assert_eq!(other.up, 0.0);
            assert_eq!(other.down, 0.0);
        }
        if prev_key != cur_key {
            let p = months
                .iter()
                .find(|x| x.month == prev_key)
                .expect("昨天所在月应在这 12 条里");
            assert_eq!(p.days, 1, "昨天是唯一有数据的一天");
            assert_eq!(p.total, 600.0);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn monthly_series_of_year_keeps_months_apart_across_year() {
        use chrono::Datelike;

        let dir = tmpdir("trend-across-months");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let acc = e
            .add_account(
                Vendor::WorkBuddy,
                "WB",
                Credential::from_refresh_token("tok-across-123456"),
            )
            .unwrap();

        let today = chrono::Local::now().date_naive();
        // 跨年最容易串月的位置：去年 12 月 31 日 → 今年 1 月 1 日
        let prev_year = today.year() - 1;
        let dec31 = chrono::NaiveDate::from_ymd_opt(prev_year, 12, 31).unwrap();
        let jan1 = chrono::NaiveDate::from_ymd_opt(prev_year + 1, 1, 1).unwrap();
        let at = |d: chrono::NaiveDate, h: u32| local_epoch(d.and_hms_opt(h, 0, 0).unwrap());

        let mut snap = ph_core::VendorSnapshot::empty(&acc, at(dec31, 10));
        snap.balance = Some(500.0);
        e.store.append_snapshot(&snap).unwrap();

        let mut snap = ph_core::VendorSnapshot::empty(&acc, at(jan1, 10));
        snap.balance = Some(600.0);
        e.store.append_snapshot(&snap).unwrap();
        e.store
            .append_event(&ph_core::ActivityEvent::checkin(
                &acc,
                at(jan1, 9),
                "已领取",
                Some(100),
            ))
            .unwrap();
        // 统计只认官方汇总：1-1 官方记了 100 获得。
        let mut cache = ph_core::UsageCache::default();
        cache.days.entry(acc.id.clone()).or_default().insert(
            jan1.format("%Y-%m-%d").to_string(),
            ph_core::UsageDay {
                spent: 0.0,
                gained: 100.0,
            },
        );
        e.store.save_usage_cache(&cache).unwrap();

        // 去年：只有 12 月有数据，且不能把今年 1 月的数算进来
        let last = e.monthly_series_of_year(None, prev_year);
        assert_eq!(last.len(), 12, "固定 12 条");
        let dec_key = format!("{prev_year:04}-12");
        let dec = last.iter().find(|m| m.month == dec_key).expect("12 月应存在");
        assert_eq!(dec.days, 1, "12 月只有 12-31 一天有数据");
        assert_eq!(dec.total, 500.0, "去年 12 月不该混进 1 月的余额");
        assert_eq!(dec.up, 0.0, "12 月没有领取流水");
        assert_eq!(
            last.iter().filter(|m| m.month != dec_key).count(),
            11,
            "其余 11 个月都占位"
        );
        assert!(
            last.iter().all(|m| m.month == dec_key || m.days == 0),
            "没有采样的月必须 days == 0"
        );

        // 今年：1 月的总额是 1-1 的 600，不是 500+600；消耗按去年 12-31 的基线算
        let cur = e.monthly_series_of_year(None, prev_year + 1);
        assert_eq!(cur.len(), 12);
        let jan_key = format!("{:04}-01", prev_year + 1);
        let jan = cur.iter().find(|m| m.month == jan_key).expect("1 月应存在");
        assert_eq!(jan.days, 1, "1 月只有 1-1 一天有数据");
        assert_eq!(jan.total, 600.0, "月度总额取该月最后一个有数据日");
        assert_eq!(jan.up, 100.0);
        match jan.down {
            // 基线 500 + 领取 100 − 今天 600 = 0
            d => assert!(d.abs() < 1e-9, "消耗应为 0，实际 {d}"),
        }

        // 整年都在未来：仍是 12 条空占位，前端不用为未来年份写特例
        let future = e.monthly_series_of_year(None, today.year() + 1);
        assert_eq!(future.len(), 12);
        assert!(future.iter().all(|m| m.days == 0), "未来年份没有采样");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 某账号当前的签到时刻（`HH:MM`），断言用。
    fn hhmm_of(e: &Engine, account_id: &str) -> String {
        let a = e
            .accounts()
            .iter()
            .find(|a| a.id == account_id)
            .expect("账号应当存在");
        format!("{:02}:{:02}", a.schedule.hour, a.schedule.minute)
    }

    /// 把一批账号的时刻排好序再比较：`created_at` 精度到秒，
    /// 同一秒内连续导入时组内先后由 id 兜底，具体谁排第一不该被测试写死。
    fn sorted_hhmm(e: &Engine, ids: &[String]) -> Vec<String> {
        let mut v: Vec<String> = ids.iter().map(|id| hhmm_of(e, id)).collect();
        v.sort();
        v
    }

    /// 改某平台的签到设置（只动这一个平台，其余保持原样）。
    fn set_platform(e: &mut Engine, vendor: Vendor, hour: u8, minute: u8, spread: u8) {
        let mut s = e.settings().clone();
        for p in s.platform_schedules.iter_mut() {
            if p.vendor == vendor {
                p.hour = hour;
                p.minute = minute;
                p.spread_minutes = spread;
            }
        }
        e.update_settings(s).unwrap();
    }

    #[test]
    fn reconcile_schedules_spreads_accounts_within_window() {
        let dir = tmpdir("reconcile-spread");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let mut ids = Vec::new();
        for (i, label) in ["一号", "二号", "三号"].iter().enumerate() {
            let a = e
                .add_account(
                    Vendor::WorkBuddy,
                    *label,
                    Credential::from_refresh_token(format!("tok-wb-spread-{i}-0000")),
                )
                .unwrap();
            ids.push(a.id);
        }
        // 3 个账号、5 分钟窗口：窗口切成 [0,2] [2,3] [3,5]，
        // 起点是 00:10 / 00:12 / 00:13，各自再带 2/1/2 分钟的每日浮动。
        assert_eq!(sorted_hhmm(&e, &ids), vec!["00:10", "00:12", "00:13"]);
        let mut widths: Vec<u8> = ids
            .iter()
            .map(|id| {
                e.accounts()
                    .iter()
                    .find(|a| &a.id == id)
                    .unwrap()
                    .schedule
                    .jitter_minutes
            })
            .collect();
        widths.sort();
        assert_eq!(widths, vec![0, 1, 2], "左闭右开分段：前两段让出右端点，末段保留");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn same_second_imports_keep_import_order() {
        let dir = tmpdir("reconcile-order");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let mut ids = Vec::new();
        // 连续导入 4 个账号：`created_at` 只有秒级精度，大概率全落在同一秒。
        // 时间必须按导入顺序递增，不能因为 uuid 随机就谁先谁后。
        for (i, label) in ["A", "B", "C", "D"].iter().enumerate() {
            let a = e
                .add_account(
                    Vendor::WorkBuddy,
                    *label,
                    Credential::from_refresh_token(format!("tok-wb-order-{i}-0000")),
                )
                .unwrap();
            ids.push(a.id);
        }
        let seq: Vec<String> = ids.iter().map(|id| hhmm_of(&e, id)).collect();
        assert_eq!(
            seq,
            vec!["00:10", "00:11", "00:13", "00:14"],
            "4 个账号按导入顺序切窗口，越早导入的越靠前"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn staggered_accounts_never_share_a_minute() {
        let dir = tmpdir("reconcile-collision");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let mut ids = Vec::new();
        for (i, label) in ["A", "B", "C", "D"].iter().enumerate() {
            let a = e
                .add_account(
                    Vendor::WorkBuddy,
                    *label,
                    Credential::from_refresh_token(format!("tok-wb-collide-{i}-0000")),
                )
                .unwrap();
            ids.push(a.id);
        }
        // 4 个账号、5 分钟窗口：落点段 [0,0] [1,2] [3,3] [4,5] 互不重叠。
        // 这条是行为级断言：曾因段端点双方都能取到 + FNV 低位相关，
        // 4 个账号有 83.6% 的天数会撞在同一分钟（同一秒打上游）。
        for d in 1..=30u32 {
            let date = chrono::NaiveDate::from_ymd_opt(2026, 12, d).unwrap();
            let mut slots: Vec<_> = ids
                .iter()
                .map(|id| {
                    let a = e.accounts().iter().find(|a| &a.id == id).unwrap();
                    a.schedule.slot_on(date, &a.id)
                })
                .collect();
            slots.sort();
            assert!(
                slots.windows(2).all(|w| w[0] != w[1]),
                "第 {d} 天有账号撞在同一分钟：{slots:?}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reconcile_schedules_follows_spread_and_base_time() {
        let dir = tmpdir("reconcile-follow");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let mut ids = Vec::new();
        for (i, label) in ["甲", "乙", "丙"].iter().enumerate() {
            let a = e
                .add_account(
                    Vendor::WorkBuddy,
                    *label,
                    Credential::from_refresh_token(format!("tok-wb-follow-{i}-0000")),
                )
                .unwrap();
            ids.push(a.id);
        }

        // 窗口改 0：三个账号都退回基准时刻，不再错开。
        set_platform(&mut e, Vendor::WorkBuddy, 0, 10, 0);
        assert_eq!(sorted_hhmm(&e, &ids), vec!["00:10", "00:10", "00:10"]);

        // 基准改 09:30、窗口回到 5 分钟：09:30 / 09:33 / 09:35。
        set_platform(&mut e, Vendor::WorkBuddy, 9, 30, 5);
        assert_eq!(sorted_hhmm(&e, &ids), vec!["09:30", "09:32", "09:33"]);

        // 再加第 4 个账号：总数变了，前三个也要重排到 round(i*5/3)。
        let fourth = e
            .add_account(
                Vendor::WorkBuddy,
                "丁",
                Credential::from_refresh_token("tok-wb-follow-3-0000"),
            )
            .unwrap();
        ids.push(fourth.id);
        // 4 个账号重新切窗口：0 / 1 / 3 / 4。
        assert_eq!(
            sorted_hhmm(&e, &ids),
            vec!["09:30", "09:31", "09:33", "09:34"]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reconcile_schedules_after_removal() {
        let dir = tmpdir("reconcile-remove");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let mut ids = Vec::new();
        for (i, label) in ["一", "二", "三"].iter().enumerate() {
            let a = e
                .add_account(
                    Vendor::WorkBuddy,
                    *label,
                    Credential::from_refresh_token(format!("tok-wb-remove-{i}-0000")),
                )
                .unwrap();
            ids.push(a.id);
        }
        assert_eq!(sorted_hhmm(&e, &ids), vec!["00:10", "00:12", "00:13"]);

        // 删掉中间那个：剩下两个要从「00:10 / 00:12」重排成铺满窗口的「00:10 / 00:13」，
        // 否则界面预览会写着「2 个账号 · 00:10 / 00:13」，与错峰规则自相矛盾。
        e.remove_account(&ids[1]).unwrap();
        let rest = vec![ids[0].clone(), ids[2].clone()];
        assert_eq!(sorted_hhmm(&e, &rest), vec!["00:10", "00:13"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reconcile_schedules_keeps_other_platforms_alone() {
        let dir = tmpdir("reconcile-iso");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let wb = e
            .add_account(
                Vendor::WorkBuddy,
                "wb",
                Credential::from_refresh_token("tok-wb-iso-000000"),
            )
            .unwrap();
        let q = e
            .add_account(
                Vendor::QoderCn,
                "q",
                Credential::from_refresh_token("tok-q-iso-0000000"),
            )
            .unwrap();
        assert_eq!(hhmm_of(&e, &q.id), "10:10", "Qoder 默认 10:10");

        set_platform(&mut e, Vendor::WorkBuddy, 3, 7, 5);
        assert_eq!(hhmm_of(&e, &wb.id), "03:07");
        assert_eq!(hhmm_of(&e, &q.id), "10:10", "改 WorkBuddy 不该动 Qoder");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn open_migrates_legacy_jitter_to_spread() {
        let dir = tmpdir("reconcile-migrate");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let acc = e
            .add_account(
                Vendor::TraeCn,
                "旧号",
                Credential::from_refresh_token("tok-trae-legacy-0000"),
            )
            .unwrap();
        // 模拟老数据：账号上还留着按日哈希的抖动。
        let mut accs = e.accounts().to_vec();
        accs[0].schedule.jitter_minutes = 4;
        e.store.save_accounts(&accs).unwrap();
        drop(e);

        let e2 = Engine::open(Some(dir.clone())).unwrap();
        let a = e2.accounts().iter().find(|a| a.id == acc.id).unwrap();
        // 单账号：整段 5 分钟窗口都归它，每天在 00:10~00:15 之间取一个时刻。
        assert_eq!(a.schedule.jitter_minutes, 5, "启动时应收敛到平台窗口");
        assert_eq!(
            (a.schedule.hour, a.schedule.minute),
            Vendor::TraeCn.default_checkin_time(),
            "单账号保持在平台基准时刻"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn infer_source_from_default_labels() {
        let mk = |vendor: Vendor, label: &str| Account::new(vendor, label, "h");
        assert_eq!(
            infer_source(&mk(Vendor::WorkBuddy, "WorkBuddy 本机")).as_deref(),
            Some("local")
        );
        // 多账号时默认名会带序号
        assert_eq!(
            infer_source(&mk(Vendor::WorkBuddy, "WorkBuddy 本机 2")).as_deref(),
            Some("local")
        );
        assert_eq!(
            infer_source(&mk(Vendor::TraeCn, "Trae CN 网页")).as_deref(),
            Some("browser")
        );
        // 默认名「平台 账号」不再对应任何导入方式：不猜来源。
        assert_eq!(infer_source(&mk(Vendor::QoderCn, "Qoder CN 账号")), None);
        // 用户改过名、或平台前缀对不上：不猜
        assert_eq!(infer_source(&mk(Vendor::WorkBuddy, "我的主号")), None);
        assert_eq!(infer_source(&mk(Vendor::WorkBuddy, "Trae CN 本机")), None);
    }

    #[test]
    fn nickname_fills_label_until_user_renames() {
        let dir = tmpdir("nick");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let acc = e
            .add_account(
                Vendor::WorkBuddy,
                "WorkBuddy 本机",
                Credential::from_refresh_token("tok-nick-123456"),
            )
            .unwrap();

        // 首次导入拿到昵称：默认名换成昵称，来源记下来。
        e.apply_identity_meta(&acc.id, Some("毅One".into()), "local")
            .unwrap();
        let a = e.accounts().iter().find(|a| a.id == acc.id).unwrap();
        assert_eq!(a.label, "毅One");
        assert_eq!(a.nickname.as_deref(), Some("毅One"));
        assert_eq!(a.source.as_deref(), Some("local"));
        assert!(!a.label_custom);

        // 拿不到昵称时不把名字改回默认值。
        e.apply_identity_meta(&acc.id, None, "local").unwrap();
        let a = e.accounts().iter().find(|a| a.id == acc.id).unwrap();
        assert_eq!(a.label, "毅One", "没昵称时不该动名字");

        // 用户改名后，重导即使拿到昵称也不覆盖。
        e.rename_account(&acc.id, "我的主号").unwrap();
        e.apply_identity_meta(&acc.id, Some("毅One".into()), "browser")
            .unwrap();
        let a = e.accounts().iter().find(|a| a.id == acc.id).unwrap();
        assert_eq!(a.label, "我的主号");
        assert_eq!(a.nickname.as_deref(), Some("毅One"));
        assert_eq!(a.source.as_deref(), Some("browser"));
        assert!(a.label_custom);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rename_account_rejects_empty_and_too_long() {
        let dir = tmpdir("nick-bad");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let acc = e
            .add_account(
                Vendor::TraeCn,
                "Trae 本机",
                Credential::from_refresh_token("tok-nick-654321"),
            )
            .unwrap();
        assert!(e.rename_account(&acc.id, "   ").is_err(), "空名应被拒绝");
        assert!(
            e.rename_account(&acc.id, &"名".repeat(25)).is_err(),
            "超长名应被拒绝"
        );
        assert!(e.rename_account(&acc.id, "主号").is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn merge_is_idempotent() {
        let (da, db) = (tmpdir("merge-a"), tmpdir("merge-b"));
        let mut a = Engine::open(Some(da.clone())).unwrap();
        let mut b = Engine::open(Some(db.clone())).unwrap();
        a.add_account(
            Vendor::TraeCn,
            "t",
            Credential::from_refresh_token("tok-aaaaaaaaaaaa"),
        )
        .unwrap();

        let p = a.sync_export(0);
        let r1 = b.sync_merge(&p).unwrap();
        assert_eq!(r1.accounts_added, 1);
        let r2 = b.sync_merge(&p).unwrap();
        assert!(r2.is_noop());
        assert_eq!(b.accounts().len(), 1);
        // 对端账号的执行端仍是 A，本机 B 不该抢着签。
        assert!(!b.is_local_executor(&b.accounts()[0]));
        let _ = std::fs::remove_dir_all(&da);
        let _ = std::fs::remove_dir_all(&db);
    }

    #[test]
    fn tombstone_propagates_deletion() {
        let (da, db) = (tmpdir("tomb-a"), tmpdir("tomb-b"));
        let mut a = Engine::open(Some(da.clone())).unwrap();
        let mut b = Engine::open(Some(db.clone())).unwrap();
        let acc = a
            .add_account(
                Vendor::QoderCn,
                "q",
                Credential::from_refresh_token("tok-bbbbbbbbbbbb"),
            )
            .unwrap();
        b.sync_merge(&a.sync_export(0)).unwrap();
        assert_eq!(b.accounts().len(), 1);

        a.remove_account(&acc.id).unwrap();
        let r = b.sync_merge(&a.sync_export(0)).unwrap();
        assert_eq!(r.accounts_removed, 1);
        assert!(b.accounts().is_empty());

        // 对端删掉之后，旧载荷不能把它复活。
        let again = b.sync_merge(&a.sync_export(0)).unwrap();
        assert!(b.accounts().is_empty());
        assert!(again.is_noop());
        let _ = std::fs::remove_dir_all(&da);
        let _ = std::fs::remove_dir_all(&db);
    }

    #[test]
    fn platform_uid_merges_and_remaps_history() {
        let dir = tmpdir("uid");
        let mut b = Engine::open(Some(dir.clone())).unwrap();

        let phone = DeviceInfo::new("Pixel", "android");
        let mut first = Account::new(Vendor::WorkBuddy, "旧记录", "hint");
        first.id = "remote-1".into();
        first.platform_uid = Some("uid-42".into());
        first.executor = Some(phone.id.clone());
        first.origin_device = Some(phone.id.clone());
        first.updated_at = 1_000;

        let mut p1 = SyncPayload::new(&phone, 0);
        p1.accounts = vec![first];
        assert_eq!(b.sync_merge(&p1).unwrap().accounts_added, 1);

        // 同一平台 id、不同本地 id 的第二次同步：应认成同一个账号，并保留本机 id。
        let mut second = Account::new(Vendor::WorkBuddy, "新名字", "hint");
        second.id = "remote-2".into();
        second.platform_uid = Some("uid-42".into());
        second.executor = Some(phone.id.clone());
        second.origin_device = Some(phone.id.clone());
        second.updated_at = 2_000;
        let mut snap = VendorSnapshot::empty(&second, 2_001);
        snap.balance = Some(88.5);

        let mut p2 = SyncPayload::new(&phone, 0);
        p2.accounts = vec![second];
        p2.snapshots = vec![snap];
        let r = b.sync_merge(&p2).unwrap();

        assert_eq!(b.accounts().len(), 1, "同一平台 id 不该出现两个账号");
        assert_eq!(b.accounts()[0].id, "remote-1");
        assert_eq!(b.accounts()[0].label, "新名字");
        assert_eq!(r.accounts_updated, 1);
        // 对端快照按 id_map 改写到本机 id 上，否则总览统计不到。
        assert_eq!(
            b.latest_snapshots().get("remote-1").and_then(|s| s.balance),
            Some(88.5)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn adopt_identity_merges_legacy_trae_record() {
        fn fake_trae_jwt(uid: &str) -> String {
            use base64::Engine as _;
            let enc = |v: &[u8]| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v);
            let payload = serde_json::json!({ "data": { "id": uid, "type": "user" } });
            format!("h.{}.s", enc(&serde_json::to_vec(&payload).unwrap()))
        }

        let dir = tmpdir("adopt-trae");
        let mut e = Engine::open(Some(dir.clone())).unwrap();

        // 旧版本本机导入：账号没有 platform_uid，但 access token 是带 data.id 的 JWT。
        let token = fake_trae_jwt("123456789012345");
        let (old, _, _) = e
            .upsert_account(Vendor::TraeCn, "t 本机", Credential::from_access_token(&token))
            .unwrap();
        assert!(old.platform_uid.is_none());

        // 网页授权建的账号：有 user_id。
        let mut web = Credential::from_access_token("web-token");
        web.platform_uid = Some("123456789012345".into());
        e.upsert_account(Vendor::TraeCn, "t 网页", web).unwrap();
        assert_eq!(e.accounts().len(), 2);

        // 模拟浏览器再导入一次：先补旧记录身份，再 upsert 应把两条并成一条。
        e.adopt_identities(Vendor::TraeCn, "123456789012345")
            .await
            .unwrap();
        assert_eq!(
            e.accounts()
                .iter()
                .find(|a| a.id == old.id)
                .unwrap()
                .platform_uid
                .as_deref(),
            Some("123456789012345")
        );

        let mut again = Credential::from_access_token("web-token-2");
        again.platform_uid = Some("123456789012345".into());
        let (_, updated, merged) = e.upsert_account(Vendor::TraeCn, "t 网页", again).unwrap();
        assert!(updated);
        assert_eq!(merged, 1);
        assert_eq!(e.accounts().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_duplicate_without_uid_is_merged_on_import() {
        let dir = tmpdir("merge-legacy-dup");
        let mut e = Engine::open(Some(dir.clone())).unwrap();

        // 旧版本：本机导入，没有 platform_uid。
        let local = Credential::from_access_token("local-token");
        let (a, _, _) = e.upsert_account(Vendor::QoderCn, "q 本机", local).unwrap();
        assert!(a.platform_uid.is_none());

        // 浏览器授权：有 user_id。
        let mut browser = Credential::from_access_token("browser-token");
        browser.platform_uid = Some("user-1".into());
        let (b, updated, merged) = e
            .upsert_account(Vendor::QoderCn, "q 网页", browser)
            .unwrap();
        assert!(!updated);
        assert_eq!(merged, 0);
        assert_eq!(e.accounts().len(), 2);

        // 再本机导入同一账号（令牌和旧记录相同，且这次解析出了 user_id）：
        // 两条旧记录都要并成一条。
        let mut local_again = Credential::from_access_token("local-token");
        local_again.platform_uid = Some("user-1".into());
        let (keeper, updated, merged) = e
            .upsert_account(Vendor::QoderCn, "q 网页", local_again)
            .unwrap();
        assert!(updated);
        assert_eq!(merged, 1, "同令牌的旧记录应被合并");
        assert_eq!(e.accounts().len(), 1);
        assert_eq!(e.accounts()[0].id, b.id);
        assert_eq!(keeper.id, b.id);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn refresh_only_when_near_expiry() {
        let mut cred = Credential::from_access_token("access");
        assert!(!refresh_due(&cred), "没有 refresh token 不该续期");

        cred.refresh_token = Some("rt".into());
        assert!(refresh_due(&cred), "没有过期时间按老行为续期");

        let now = chrono::Local::now().timestamp();
        cred.expires_at = Some(now + 3600);
        assert!(!refresh_due(&cred), "还有一小时有效不该续期");

        cred.expires_at = Some(now + 60);
        assert!(refresh_due(&cred), "一分钟内过期必须续期");

        cred.expires_at = Some(now - 10);
        assert!(refresh_due(&cred), "已过期必须续期");
    }

    /// 模拟「续期」行为的假适配器，只用于验证 401 后的重试决策。
    struct FakeRefresh {
        calls: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        next_access: Option<&'static str>,
        fail: bool,
    }

    #[async_trait::async_trait]
    impl Provider for FakeRefresh {
        fn vendor(&self) -> Vendor {
            Vendor::WorkBuddy
        }

        fn capabilities(&self) -> ph_providers::Capabilities {
            ph_providers::Capabilities {
                checkin: true,
                travel: false,
                balance: true,
                token_refresh: true,
                usage: false,
                verified: true,
            }
        }

        async fn refresh(&self, cred: &mut Credential) -> Result<()> {
            self.calls
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if self.fail {
                return Err(Error::Auth("长效令牌已失效".into()));
            }
            cred.access_token = self.next_access.map(str::to_string);
            cred.refresh_token = Some("rt-new".into());
            cred.expires_at = Some(chrono::Local::now().timestamp() + 1200);
            Ok(())
        }

        async fn snapshot(&self, account: &Account, _cred: &Credential) -> Result<VendorSnapshot> {
            Ok(VendorSnapshot::empty(account, 0))
        }

        async fn checkin(&self, account: &Account, _cred: &Credential) -> Result<CheckinOutcome> {
            Ok(CheckinOutcome {
                account_id: account.id.clone(),
                vendor: account.vendor,
                status: CheckinStatus::AlreadyDone,
                credit: None,
                streak_days: None,
                message: String::new(),
                at: 0,
            })
        }
    }

    #[tokio::test]
    async fn auth_reject_forces_one_refresh_and_rotates_token() {
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let p = FakeRefresh {
            calls: calls.clone(),
            next_access: Some("access-new"),
            fail: false,
        };
        let mut cred = Credential::from_access_token("access-old");
        cred.refresh_token = Some("rt-old".into());

        assert!(force_refresh_after_auth_reject(&p, &mut cred).await);
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(cred.access_token.as_deref(), Some("access-new"));
        assert_eq!(
            cred.refresh_token.as_deref(),
            Some("rt-new"),
            "轮换后的长效令牌必须带回来，否则下次续期就用不了"
        );
    }

    #[tokio::test]
    async fn auth_reject_without_refresh_token_does_not_retry() {
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let p = FakeRefresh {
            calls: calls.clone(),
            next_access: Some("x"),
            fail: false,
        };
        let mut cred = Credential::from_access_token("access");

        assert!(!force_refresh_after_auth_reject(&p, &mut cred).await);
        assert_eq!(
            calls.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "没有长效令牌时不该白打一次续期请求"
        );
    }

    #[tokio::test]
    async fn auth_reject_when_refresh_fails_keeps_old_credential() {
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let p = FakeRefresh {
            calls: calls.clone(),
            next_access: None,
            fail: true,
        };
        let mut cred = Credential::from_access_token("access-old");
        cred.refresh_token = Some("rt-old".into());

        assert!(!force_refresh_after_auth_reject(&p, &mut cred).await);
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(cred.access_token.as_deref(), Some("access-old"));
        assert_eq!(cred.refresh_token.as_deref(), Some("rt-old"));
    }

    #[test]
    fn auth_reject_retry_is_wired_into_snapshot_and_checkin() {
        // 接线断言：快照、签到、签到后复核三处都要在 401 后强制续期重试。
        let src = include_str!("lib.rs");
        assert!(
            src.matches("force_refresh_after_auth_reject(provider.as_ref()")
                .count()
                >= 3,
            "401 后强制续期的接线少了一处"
        );
    }

    #[tokio::test]
    async fn verified_import_rolls_back_when_verification_fails() {
        let dir = tmpdir("verify-fail");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        // Trae 缺设备 id 时会在本地就拒绝（不发网络请求）：验证必然失败，账号不能落库。
        let err = e
            .upsert_account_verified(
                Vendor::TraeCn,
                "t",
                Credential::from_access_token("whatever"),
            )
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Auth(_)), "实际错误：{err:?}");
        assert!(e.accounts().is_empty(), "验证失败不能留下账号");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn same_subject_updates_instead_of_duplicating() {
        let dir = tmpdir("dedup");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let token = jwt_sub("user-42");

        let (first, updated, merged) = e
            .upsert_account(
                Vendor::WorkBuddy,
                "主号",
                Credential::from_refresh_token(&token),
            )
            .unwrap();
        assert!(!updated);
        assert_eq!(merged, 0);
        assert_eq!(first.platform_uid.as_deref(), Some("user-42"));

        // 同一用户换个导入方式 / 换个别名再来一次：更新凭据，不新建。
        let (again, updated, merged) = e
            .upsert_account(
                Vendor::WorkBuddy,
                "另一个名字",
                Credential::from_refresh_token(&token),
            )
            .unwrap();
        assert!(updated, "同一平台同一用户应识别为已存在");
        assert_eq!(merged, 0);
        assert_eq!(again.id, first.id);
        assert_eq!(again.label, "主号", "已有账号的别名不应被覆盖");
        assert_eq!(e.accounts().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn backfills_identity_for_old_account() {
        let dir = tmpdir("backfill");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let token = jwt_sub("legacy-1");

        // 旧版本导入：账号没有 platform_uid。
        let old = e
            .add_account(
                Vendor::WorkBuddy,
                "老账号",
                Credential::from_refresh_token(&token),
            )
            .unwrap();
        assert!(old.platform_uid.is_none());

        let (acc, updated, merged) = e
            .upsert_account(
                Vendor::WorkBuddy,
                "重导",
                Credential::from_refresh_token(&token),
            )
            .unwrap();
        assert!(updated, "应能从旧凭据补齐身份并认成同一账号");
        assert_eq!(merged, 0);
        assert_eq!(acc.id, old.id);
        assert_eq!(e.accounts().len(), 1);
        assert_eq!(e.accounts()[0].platform_uid.as_deref(), Some("legacy-1"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn identical_opaque_token_updates_instead_of_duplicating() {
        let dir = tmpdir("opaque-dedup");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        // Trae 这类不是 JWT 的令牌：只能靠整串完全相同来认。
        let (first, updated, _) = e
            .upsert_account(
                Vendor::TraeCn,
                "Trae 主号",
                Credential::from_access_token("opaque-token-1234567890"),
            )
            .unwrap();
        assert!(!updated);

        let (again, updated, _) = e
            .upsert_account(
                Vendor::TraeCn,
                "别名不同",
                Credential::from_access_token("opaque-token-1234567890"),
            )
            .unwrap();
        assert!(updated, "整串令牌相同应认成同一账号");
        assert_eq!(again.id, first.id);
        assert_eq!(e.accounts().len(), 1);

        // 不同令牌仍是不同账号。
        e.upsert_account(
            Vendor::TraeCn,
            "Trae 小号",
            Credential::from_access_token("opaque-token-0987654321"),
        )
        .unwrap();
        assert_eq!(e.accounts().len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn merges_duplicates_left_by_earlier_imports() {
        let dir = tmpdir("merge-dups");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let token = jwt_sub("user-7");
        // 旧版本重复导入留下的两条同账号记录（都没有身份字段）。
        e.add_account(
            Vendor::WorkBuddy,
            "重复 A",
            Credential::from_refresh_token(&token),
        )
        .unwrap();
        e.add_account(
            Vendor::WorkBuddy,
            "重复 B",
            Credential::from_refresh_token(&token),
        )
        .unwrap();
        assert_eq!(e.accounts().len(), 2);

        let (acc, updated, merged) = e
            .upsert_account(
                Vendor::WorkBuddy,
                "再导一次",
                Credential::from_refresh_token(&token),
            )
            .unwrap();
        assert!(updated);
        assert_eq!(merged, 1, "应合并掉多余的一条");
        assert_eq!(e.accounts().len(), 1);
        assert_eq!(e.accounts()[0].id, acc.id);
        assert_eq!(e.accounts()[0].platform_uid.as_deref(), Some("user-7"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn refuses_to_take_over_remote_executor_account() {
        let dir = tmpdir("remote-takeover");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let phone = DeviceInfo::new("Pixel", "android");
        let mut remote = Account::new(Vendor::WorkBuddy, "远端账号", "hint");
        remote.id = "remote-9".into();
        remote.platform_uid = Some("user-9".into());
        remote.executor = Some(phone.id.clone());
        remote.origin_device = Some(phone.id.clone());
        let mut payload = SyncPayload::new(&phone, 0);
        payload.accounts = vec![remote];
        e.sync_merge(&payload).unwrap();

        let err = e
            .upsert_account(
                Vendor::WorkBuddy,
                "本机导入",
                Credential::from_refresh_token(&jwt_sub("user-9")),
            )
            .unwrap_err();
        assert!(matches!(err, Error::Unsupported(_)));
        assert_eq!(e.accounts().len(), 1, "不能给远端执行的账号在本机再存一份凭据");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 直接改写落盘的 accounts.json，模拟「设备 id 变过」的历史数据。
    fn rewrite_accounts(dir: &Path, f: impl Fn(&mut Vec<Account>)) {
        let path = dir.join("accounts.json");
        let raw = std::fs::read_to_string(&path).unwrap();
        let mut accounts: Vec<Account> = serde_json::from_str(&raw).unwrap();
        f(&mut accounts);
        std::fs::write(&path, serde_json::to_string_pretty(&accounts).unwrap()).unwrap();
    }

    /// 今天 23:59，保证所有默认排期都已到点。
    fn late_today() -> chrono::NaiveDateTime {
        chrono::Local::now()
            .date_naive()
            .and_hms_opt(23, 59, 0)
            .unwrap()
    }

    #[test]
    fn orphan_executor_is_reclaimed_on_open() {
        let dir = tmpdir("exec-reclaim");
        {
            let mut e = Engine::open(Some(dir.clone())).unwrap();
            e.add_account(
                Vendor::WorkBuddy,
                "主号",
                Credential::from_refresh_token("tok-reclaim-123456"),
            )
            .unwrap();
        }
        // device.json 重新生成后，账号仍记着旧设备 id。
        rewrite_accounts(&dir, |list| {
            list[0].executor = Some("ghost-device-id".into());
        });
        let e = Engine::open(Some(dir.clone())).unwrap();
        assert_eq!(
            e.accounts()[0].executor.as_deref(),
            Some(e.local_device_id()),
            "执行端设备不存在时应收回本机，否则永远签不了到"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn paired_device_executor_is_kept() {
        let dir = tmpdir("exec-paired");
        let phone_id = {
            let mut e = Engine::open(Some(dir.clone())).unwrap();
            e.add_account(
                Vendor::WorkBuddy,
                "主号",
                Credential::from_refresh_token("tok-paired-123456"),
            )
            .unwrap();
            e.pair_device("Pixel", "android", "hash-1".into())
                .unwrap()
                .id
        };
        rewrite_accounts(&dir, |list| {
            list[0].executor = Some(phone_id.clone());
        });
        let e = Engine::open(Some(dir.clone())).unwrap();
        assert_eq!(
            e.accounts()[0].executor.as_deref(),
            Some(phone_id.as_str()),
            "已配对设备的执行端不能被误收回"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn due_accounts_skip_remote_executor() {
        let dir = tmpdir("due-remote");
        let phone_id = {
            let mut e = Engine::open(Some(dir.clone())).unwrap();
            e.add_account(
                Vendor::WorkBuddy,
                "主号",
                Credential::from_refresh_token("tok-due-remote-1234"),
            )
            .unwrap();
            e.pair_device("Pixel", "android", "h".into()).unwrap().id
        };
        rewrite_accounts(&dir, |list| {
            list[0].executor = Some(phone_id.clone());
        });
        let e = Engine::open(Some(dir.clone())).unwrap();
        assert!(
            e.due_accounts(late_today()).is_empty(),
            "非本机执行的账号不该被调度，否则每轮都失败"
        );
        assert!(e.checkin_alerts(late_today()).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn due_accounts_skip_vendor_without_checkin_capability() {
        let dir = tmpdir("due-no-checkin");
        {
            let mut e = Engine::open(Some(dir.clone())).unwrap();
            e.add_account(
                Vendor::DoubaoWork,
                "豆包",
                Credential {
                    cookie: Some("sessionid=test-cookie".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        }
        let e = Engine::open(Some(dir.clone())).unwrap();
        assert!(
            e.due_accounts(late_today()).is_empty(),
            "不能代签的平台不该进自动调度：它永远不会写 last_checkin_at，\
             每轮都会空转并向用户弹一条「签到完成」"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn retry_after_blocks_auto_retry_until_due() {
        let dir = tmpdir("retry-window");
        {
            let mut e = Engine::open(Some(dir.clone())).unwrap();
            e.add_account(
                Vendor::WorkBuddy,
                "主号",
                Credential::from_refresh_token("tok-retry-123456"),
            )
            .unwrap();
        }
        let now = late_today();
        let now_ts = local_epoch(now);
        rewrite_accounts(&dir, |list| {
            list[0].last_checkin_at = Some(now_ts - 86_400);
            list[0].retry_after = Some(now_ts + 600);
        });
        let e = Engine::open(Some(dir.clone())).unwrap();
        assert!(e.due_accounts(now).is_empty(), "退避窗口内不该自动重试");

        rewrite_accounts(&dir, |list| list[0].retry_after = Some(now_ts - 1));
        let e = Engine::open(Some(dir.clone())).unwrap();
        assert_eq!(e.due_accounts(now).len(), 1, "退避到期后应恢复调度");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn retry_delay_is_shorter_for_plain_failures() {
        let at = 1_795_759_157;
        assert_eq!(retry_delay_secs(CheckinStatus::Failed, at), 30 * 60);
        let auth = retry_delay_secs(CheckinStatus::AuthFailed, at);
        assert!(
            (60..=24 * 3600).contains(&auth),
            "凭据失效应至少等到次日，实际 {auth}"
        );
        assert!(auth > 30 * 60);
    }

    #[test]
    fn failure_notice_is_daily_throttled() {
        let dir = tmpdir("notice-throttle");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let acc = e
            .add_account(
                Vendor::WorkBuddy,
                "主号",
                Credential::from_refresh_token("tok-notice-123456"),
            )
            .unwrap();
        assert!(e.mark_failure_notice(&acc.id), "当天第一次失败应发通知");
        assert!(!e.mark_failure_notice(&acc.id), "同一天第二次不再发");
        // 模拟成昨天的标记：跨天后允许再次通知。
        rewrite_accounts(&dir, |list| list[0].last_failure_notice_at = Some(0));
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        assert!(e.mark_failure_notice(&acc.id), "跨天后可以再次通知");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn checkin_alerts_lists_today_unfinished_failures() {
        let dir = tmpdir("alerts");
        {
            let mut e = Engine::open(Some(dir.clone())).unwrap();
            e.add_account(
                Vendor::WorkBuddy,
                "主号",
                Credential::from_refresh_token("tok-alert-123456"),
            )
            .unwrap();
        }
        let now = late_today();
        let now_ts = local_epoch(now);
        rewrite_accounts(&dir, |list| {
            list[0].last_checkin_at = Some(now_ts - 86_400);
            list[0].last_error = Some("网络不通".into());
        });
        let e = Engine::open(Some(dir.clone())).unwrap();
        let alerts = e.checkin_alerts(now);
        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0].label, "主号");
        assert!(alerts[0].message.contains("网络不通"));

        // 今天签成功后不再提示。
        rewrite_accounts(&dir, |list| list[0].last_checkin_at = Some(now_ts));
        let e = Engine::open(Some(dir.clone())).unwrap();
        assert!(e.checkin_alerts(now).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }


    /// 临时诊断：只打印身份相关字段是否存在/是否相等，不输出完整账号名。

    /// 临时诊断：确认网页身份字段是否写入，以及 GetUserInfo 的真实返回结构。

    /// 临时诊断：查看明细行里「使用详情」对应的字段。

    /// 临时诊断：探测官方积分获得流水接口。

    #[test]
    fn trae_identity_uses_unique_uid() {
        let mut cred = Credential::from_access_token("jwt");
        cred.platform_uid = Some("1234".into());
        cred.web_uid = Some("1234".into());
        // 同名同 id：一致
        cred.web_name = Some("Alice".into());
        assert!(web_identity_note(&cred, Some("Alice")).is_none());

        // 同名但 id 不同：仍要判为不一致
        cred.web_uid = Some("9999".into());
        assert!(web_identity_note(&cred, Some("Alice")).is_some());

        // 不同名但 id 相同：以 id 为准，不误报
        cred.web_uid = Some("1234".into());
        assert!(web_identity_note(&cred, Some("Bob")).is_none());

        // 没有网页 id 时不下结论
        cred.web_uid = None;
        assert!(web_identity_note(&cred, Some("Bob")).is_none());
    }

    /// 往历史里追加指定本地日期的快照，用于连签推算测试。
    fn push_snapshot_at(e: &Engine, acc: &Account, day: chrono::NaiveDate, hour: u32, signed: bool) {
        let at = day
            .and_hms_opt(hour, 0, 0)
            .unwrap()
            .and_local_timezone(chrono::Local)
            .single()
            .unwrap()
            .timestamp();
        let mut snap = VendorSnapshot::empty(acc, at);
        snap.checked_in_today = Some(signed);
        e.store.append_snapshot(&snap).unwrap();
    }

    #[test]
    fn streaks_count_strict_consecutive_local_days() {
        let dir = tmpdir("streak");
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let wb = e
            .add_account(
                Vendor::WorkBuddy,
                "主号",
                Credential::from_refresh_token("tok-streak-wb"),
            )
            .unwrap();
        let trae = e
            .add_account(
                Vendor::TraeCn,
                "Trae",
                Credential::from_refresh_token("tok-streak-trae"),
            )
            .unwrap();
        let qoder = e
            .add_account(
                Vendor::QoderCn,
                "Qoder",
                Credential::from_access_token("tok-streak-qoder"),
            )
            .unwrap();
        let fresh = e
            .add_account(
                Vendor::WorkBuddy,
                "新号",
                Credential::from_refresh_token("tok-streak-fresh"),
            )
            .unwrap();

        let today = chrono::Local::now().date_naive();
        let day = |n: i64| today - chrono::Duration::days(n);

        // WorkBuddy：今天两条（一条已签、一条未签）+ 昨天 + 前天，大前天漏签。
        push_snapshot_at(&e, &wb, today, 9, true);
        push_snapshot_at(&e, &wb, today, 20, false);
        push_snapshot_at(&e, &wb, day(1), 9, true);
        push_snapshot_at(&e, &wb, day(2), 9, true);
        push_snapshot_at(&e, &wb, day(3), 9, false);
        // Trae：今天还没签，昨天、前天已签，大前天漏签。
        push_snapshot_at(&e, &trae, day(1), 9, true);
        push_snapshot_at(&e, &trae, day(2), 9, true);
        push_snapshot_at(&e, &trae, day(3), 9, false);
        // Qoder：只有大前天签过，昨天断了。
        push_snapshot_at(&e, &qoder, day(3), 9, true);
        // fresh：没有任何历史。

        let s = e.streaks();
        assert_eq!(
            s.get(&wb.id),
            Some(&3),
            "今天 + 昨天 + 前天；同一天多条快照以任一已签为准"
        );
        assert_eq!(s.get(&trae.id), Some(&2), "今天未签时从昨天起算");
        assert_eq!(s.get(&qoder.id), Some(&0), "昨天没签，连续记录已中断");
        assert_eq!(s.get(&fresh.id), Some(&0), "没有历史记录按 0 天");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn aggregate_keeps_account_whose_last_snapshot_fell_out_of_tail() {
        // 「很久没签」的账号最后一条快照排在最前，之后是 5000 条活跃账号的快照：
        // 旧的「只读尾部 4000 行」会让它在总览里整个消失（余额少一截且不报错）。
        let (dir, e, accs) = stats_engine(
            "stale-tail",
            &[(Vendor::WorkBuddy, "活跃"), (Vendor::WorkBuddy, "很久没签")],
        );
        let (active, stale) = (&accs[0], &accs[1]);
        let line = |acc: &Account, at: i64, balance: f64| {
            let mut snap = VendorSnapshot::empty(acc, at);
            snap.balance = Some(balance);
            serde_json::to_string(&snap).unwrap()
        };

        let mut body = String::new();
        body.push_str(&line(stale, 1_700_000_000, 7.5));
        body.push('\n');
        for i in 1..=5000i64 {
            body.push_str(&line(active, 1_700_000_000 + i, 100.0 + i as f64));
            body.push('\n');
        }
        std::fs::write(e.store.path_of(ph_core::files::HISTORY), body).unwrap();

        let agg = e.aggregate();
        assert_eq!(agg.balance_known, 2, "久未签到的账号不能从总览消失");
        assert_eq!(agg.total_balance, 7.5 + 5100.0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    // --------------------------------- 统计页作用域序列（契约 stats-redesign §9）

    use chrono::Datelike;

    /// 上一自然月（跨年安全）：测试用它当「已经过去的整月」。
    fn prev_month(today: chrono::NaiveDate) -> (i32, u32) {
        if today.month() == 1 {
            (today.year() - 1, 12)
        } else {
            (today.year(), today.month() - 1)
        }
    }

    /// 某年某月最后一天（测试自己算一遍，不借用被测代码）。
    fn month_last(year: i32, month: u32) -> chrono::NaiveDate {
        let (ny, nm) = if month == 12 {
            (year + 1, 1)
        } else {
            (year, month + 1)
        };
        chrono::NaiveDate::from_ymd_opt(ny, nm, 1).unwrap() - chrono::Duration::days(1)
    }

    fn dt(year: i32, month: u32, day: u32) -> chrono::NaiveDate {
        chrono::NaiveDate::from_ymd_opt(year, month, day).unwrap()
    }

    fn all_scope() -> TrendScope {
        TrendScope::default()
    }

    fn vendor_scope(vendor: Vendor) -> TrendScope {
        TrendScope {
            vendor: Some(vendor),
            account_id: None,
        }
    }

    fn account_scope(account: &Account) -> TrendScope {
        TrendScope {
            vendor: None,
            account_id: Some(account.id.clone()),
        }
    }

    /// 临时引擎 + 批量账号。
    fn stats_engine(tag: &str, accounts: &[(Vendor, &str)]) -> (PathBuf, Engine, Vec<Account>) {
        let dir = tmpdir(tag);
        let mut e = Engine::open(Some(dir.clone())).unwrap();
        let mut out = Vec::new();
        for (vendor, label) in accounts {
            let cred = Credential::from_refresh_token(&format!("tok-{tag}-{label}"));
            out.push(e.add_account(*vendor, *label, cred).unwrap());
        }
        (dir, e, out)
    }

    /// 追加一条「有余额」的真实快照。
    fn push_balance(e: &Engine, acc: &Account, day: chrono::NaiveDate, hour: u32, balance: f64) {
        let at = local_epoch(day.and_hms_opt(hour, 0, 0).unwrap());
        let mut snap = ph_core::VendorSnapshot::empty(acc, at);
        snap.balance = Some(balance);
        e.store.append_snapshot(&snap).unwrap();
    }

    /// 整体重写官方每日明细缓存。行 = (账号, 日, 获得, 消耗)。
    fn seed_flow(e: &Engine, rows: &[(&Account, chrono::NaiveDate, f64, f64)]) {
        let mut cache = ph_core::UsageCache::default();
        for (acc, day, gained, spent) in rows {
            cache.days.entry(acc.id.clone()).or_default().insert(
                day.format("%Y-%m-%d").to_string(),
                ph_core::UsageDay {
                    gained: *gained,
                    spent: *spent,
                },
            );
        }
        e.store.save_usage_cache(&cache).unwrap();
    }

    /// 从 `from` 到 `to` 每天一条同样金额的明细行。
    fn daily_flow<'a>(
        acc: &'a Account,
        from: chrono::NaiveDate,
        to: chrono::NaiveDate,
        gained: f64,
        spent: f64,
    ) -> Vec<(&'a Account, chrono::NaiveDate, f64, f64)> {
        let mut out = Vec::new();
        let mut day = from;
        while day <= to {
            out.push((acc, day, gained, spent));
            day += chrono::Duration::days(1);
        }
        out
    }

    /// 按日期取点；取不到直接失败并列出可用日期，排错不用猜。
    fn point_on(series: &CreditSeries, day: chrono::NaiveDate) -> CreditPoint {
        let key = day.format("%Y-%m-%d").to_string();
        series
            .points
            .iter()
            .find(|p| p.date == key)
            .unwrap_or_else(|| {
                panic!(
                    "序列里没有 {key}：{:?}",
                    series.points.iter().map(|p| &p.date).collect::<Vec<_>>()
                )
            })
            .clone()
    }

    /// 契约 §9.1 + §5 红线（倒推减的是**同一天**的净变化）。
    #[test]
    fn credit_lookback_subtracts_same_day_net_not_previous_day() {
        let today = chrono::Local::now().date_naive();
        let prev = today - chrono::Duration::days(1);
        let (dir, e, accs) = stats_engine("v2-anchor-net", &[(Vendor::WorkBuddy, "主号")]);
        let acc = &accs[0];

        push_balance(&e, acc, today, 18, 1000.0);
        // 今天净 +100、昨天净 +40：两个数不同，才分得清用错了哪一天。
        seed_flow(&e, &[(acc, today, 100.0, 0.0), (acc, prev, 40.0, 0.0)]);

        let series = e.credit_points_days(&all_scope(), prev.year(), prev.month());
        assert_eq!(
            point_on(&series, prev).total,
            Some(900.0),
            "昨天 = 1000 − net(今天)100 = 900；若误减 net(昨天)40 会得 960"
        );

        // 锚点当天不得再把自己的流水扣一次。
        let months = e.credit_points_months(&all_scope(), today.year());
        let current = months
            .points
            .iter()
            .find(|p| p.date == today.format("%Y-%m-%d").to_string())
            .expect("本月点的 date 应为今天");
        assert_eq!(current.total, Some(1000.0), "锚点当日仍是原值");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 契约 §9.2：只有一天锚点，也要能连续倒推回上一个自然月。
    #[test]
    fn credit_lookback_spans_previous_month_without_reset() {
        let today = chrono::Local::now().date_naive();
        let (py, pm) = prev_month(today);
        let (start, end) = (dt(py, pm, 1), month_last(py, pm));
        let (dir, e, accs) = stats_engine("v2-cross-month", &[(Vendor::WorkBuddy, "主号")]);
        let acc = &accs[0];

        push_balance(&e, acc, today, 20, 1000.0);
        // 从上一月 1 号到今天，每天净 +9。
        seed_flow(&e, &daily_flow(acc, start, today, 10.0, 1.0));

        let series = e.credit_points_days(&all_scope(), py, pm);
        assert_eq!(
            series.points.len() as i64,
            (end - start).num_days() + 1,
            "月度序列应覆盖整月每一天"
        );
        assert!(
            series.points.iter().all(|p| p.total.is_some()),
            "有锚点 + 有明细，整月都要有余额点"
        );
        // 相邻两天余额差正好等于后一天的净变化：倒推连续，没有在月初重置。
        for pair in series.points.windows(2) {
            let (a, b) = (&pair[0], &pair[1]);
            assert_eq!(
                b.total.unwrap() - a.total.unwrap(),
                9.0,
                "{} → {} 的差应为净 +9",
                a.date,
                b.date
            );
        }
        // 月末的值要能手工从锚点算出来。
        let gap = (today - end).num_days() as f64;
        assert_eq!(point_on(&series, end).total, Some(1000.0 - 9.0 * gap));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 契约 §9.2（前半）：**A 日有真快照 / B 日只有倒推**——同一条曲线上两种点必须
    /// 各按各的来：A 日取实测值、`sampled == true`；B 日只能是倒推值、`sampled == false`。
    #[test]
    fn credit_real_snapshot_day_shows_measured_value() {
        let today = chrono::Local::now().date_naive();
        let (py, pm) = prev_month(today);
        let (first, anchor_day) = (dt(py, pm, 1), month_last(py, pm));
        let gap = (anchor_day - first).num_days(); // 月末到 1 号的间隔天数
        let probe = dt(py, pm, 10); // 一个没有快照的中间日

        // 同一份明细（每天净 +9），唯一差别是 1 号那条快照有没有落。
        let build = |tag: &str, first_snapshot: bool| {
            let (dir, e, accs) = stats_engine(tag, &[(Vendor::WorkBuddy, "主号")]);
            let acc = &accs[0];
            if first_snapshot {
                push_balance(&e, acc, first, 20, 5000.0);
            }
            push_balance(&e, acc, anchor_day, 20, 3000.0);
            seed_flow(&e, &daily_flow(acc, first, anchor_day, 10.0, 1.0));
            (dir, e)
        };

        // A 日（1 号）有实测：展示 5000，不是从锚点倒推出来的 3000 − 9×gap。
        let (dir_a, e_a) = build("v2-self-correct", true);
        let a = e_a.credit_points_days(&all_scope(), py, pm);
        let point = point_on(&a, first);
        assert_eq!(
            point.total,
            Some(5000.0),
            "A 日有实测 5000，不能展示倒推值 {}",
            3000.0 - 9.0 * gap as f64
        );
        assert!(point.sampled, "展示值取自实测，界面不该加 ≈");
        // B 日（10 号）没有快照：只能倒推，且必须标 false。
        let mid = point_on(&a, probe);
        assert_eq!(
            mid.total,
            Some(3000.0 - 9.0 * (anchor_day - probe).num_days() as f64),
            "B 日没有实测，只能从锚点倒推"
        );
        assert!(!mid.sampled, "{} 是倒推值，必须加 ≈", mid.date);

        // 反向：删掉 1 号那条快照，同一天只能倒推，数字变样且 sampled 必须为 false。
        let (dir_b, e_b) = build("v2-self-correct-off", false);
        let b = e_b.credit_points_days(&all_scope(), py, pm);
        let point = point_on(&b, first);
        assert_eq!(point.total, Some(3000.0 - 9.0 * gap as f64), "没有实测就只能倒推");
        assert!(!point.sampled, "倒推值不能声称是实测");
        assert_eq!(
            point_on(&b, probe).total,
            mid.total,
            "A 日有没有快照，都不该改变 B 日的倒推结果"
        );

        let _ = std::fs::remove_dir_all(&dir_a);
        let _ = std::fs::remove_dir_all(&dir_b);
    }

    /// 契约 §5 第 6 步：**倒推点永远不许声称自己是实测**。
    ///
    /// 整月逐点核对 `sampled == 该日确有快照`，并确认被标 false 的那些点
    /// 与「按锚点倒推出来的值」一致——即它们确实是倒推值，不是被别的路径污染。
    #[test]
    fn backtracked_point_never_claims_sampled() {
        let today = chrono::Local::now().date_naive();
        let (py, pm) = prev_month(today);
        let (first, anchor_day) = (dt(py, pm, 1), month_last(py, pm));
        let snap_day = dt(py, pm, 15); // 第三个实测点，让「实测/倒推」交替出现
        let (dir, e, accs) = stats_engine("v2-never-claims", &[(Vendor::WorkBuddy, "主号")]);
        let acc = &accs[0];

        push_balance(&e, acc, first, 20, 5000.0);
        push_balance(&e, acc, snap_day, 20, 3500.0);
        push_balance(&e, acc, anchor_day, 20, 3000.0);
        seed_flow(&e, &daily_flow(acc, first, anchor_day, 10.0, 1.0));

        let series = e.credit_points_days(&all_scope(), py, pm);
        let real_days = [(first, 5000.0), (snap_day, 3500.0), (anchor_day, 3000.0)];
        let mut checked_backcast = 0usize;
        for p in &series.points {
            let day = chrono::NaiveDate::parse_from_str(&p.date, "%Y-%m-%d").unwrap();
            if let Some((_, measured)) = real_days.iter().find(|(d, _)| *d == day) {
                assert!(p.sampled, "{} 有真快照，应是实测点", p.date);
                assert_eq!(p.total, Some(*measured), "{} 应取实测值", p.date);
                continue;
            }
            checked_backcast += 1;
            assert!(!p.sampled, "{} 只有倒推值，不许声称实测", p.date);
            // 倒推基准是「该日之后最近的那个实测点」：漂移不跨快照累积。
            let (base_day, base) = real_days
                .iter()
                .filter(|(d, _)| *d > day)
                .min_by_key(|(d, _)| *d)
                .copied()
                .expect("每个倒推点之后都应该有实测锚点");
            let backcast = base - 9.0 * (base_day - day).num_days() as f64;
            assert_eq!(
                p.total,
                Some(backcast),
                "{} 应从 {base_day} 的 {base} 倒推，而不是一路从锚点滚过来",
                p.date
            );
        }
        assert!(checked_backcast > 0, "必须真的核对到倒推点，否则这条测试空跑");
        // 紧挨 15 号的倒推点必须从 3500 重新起算（不是从锚点 3000 连乘）。
        assert_eq!(
            point_on(&series, snap_day - chrono::Duration::days(1)).total,
            Some(3491.0),
            "14 号应从 15 号的实测 3500 倒推，证明漂移不跨快照累积"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 契约 §9.3：明细缺失不中断倒推，但那两天 up/down 必须是 None 而不是 0。
    #[test]
    fn credit_missing_detail_days_keep_total_and_leave_flow_none() {
        let today = chrono::Local::now().date_naive();
        let (py, pm) = prev_month(today);
        let (dir, e, accs) = stats_engine("v2-gap", &[(Vendor::WorkBuddy, "主号")]);
        let acc = &accs[0];
        push_balance(&e, acc, today, 20, 1000.0);

        let (start, end) = (dt(py, pm, 1), month_last(py, pm));
        let hole = [dt(py, pm, 10), dt(py, pm, 11)];
        let mut rows = Vec::new();
        let mut day = start;
        while day <= end {
            if day != hole[0] && day != hole[1] {
                rows.push((acc, day, 10.0, 1.0));
            }
            day += chrono::Duration::days(1);
        }
        seed_flow(&e, &rows);

        let series = e.credit_points_days(&all_scope(), py, pm);
        for missing in hole {
            let p = point_on(&series, missing);
            assert_eq!(p.up, None, "{} 没有官方明细，up 不能填 0", p.date);
            assert_eq!(p.down, None, "{} 没有官方明细，down 不能填 0", p.date);
            assert!(p.total.is_some(), "{} 明细缺失不中断倒推", p.date);
        }
        // 缺失日净变化按 0 算：它和前一天的余额相等。
        assert_eq!(
            point_on(&series, hole[0]).total,
            point_on(&series, hole[0] - chrono::Duration::days(1)).total
        );
        assert_eq!(point_on(&series, dt(py, pm, 12)).up, Some(10.0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 契约 §9.4：无锚点账号不计 total，但 up/down 照常合计。
    #[test]
    fn credit_account_without_anchor_counts_flow_but_not_total() {
        let today = chrono::Local::now().date_naive();
        let (dir, e, accs) = stats_engine(
            "v2-no-anchor",
            &[(Vendor::WorkBuddy, "有锚点"), (Vendor::WorkBuddy, "无锚点")],
        );
        let (has, blank) = (&accs[0], &accs[1]);
        push_balance(&e, has, today, 20, 1000.0);
        // 无锚点账号只留一条「拿不到余额」的快照：正好是 latest_by_account 会误判的形态。
        let at = local_epoch(today.and_hms_opt(21, 0, 0).unwrap());
        e.store
            .append_snapshot(&ph_core::VendorSnapshot::empty(blank, at))
            .unwrap();
        seed_flow(&e, &[(has, today, 10.0, 1.0), (blank, today, 5.0, 0.0)]);

        let series = e.credit_points_days(&all_scope(), today.year(), today.month());
        let p = point_on(&series, today);
        assert_eq!(p.accounts, 1, "无锚点账号不参与 total");
        assert_eq!(p.total, Some(1000.0), "total 只含有锚点的那个账号");
        assert_eq!(p.up, Some(15.0), "两个账号的官方获得都要计入");
        assert_eq!(p.down, Some(1.0));
        assert_eq!(series.accounts_total, 2, "分母仍是作用域内账号总数");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 契约 §9.5 + §10 裁决：倒推**无下界**（锚点之前两者都参与，`accounts` 恒为 2），
    /// 但**不向前外推**（`date > 锚点日` 的账号不计入 `total`，绝不把锚点余额往前滚）。
    #[test]
    fn credit_no_lower_bound_but_never_extrapolate_forward() {
        let today = chrono::Local::now().date_naive();
        let stale_anchor = today - chrono::Duration::days(3);
        let (dir, e, accs) = stats_engine(
            "v2-two-anchors",
            &[(Vendor::WorkBuddy, "新"), (Vendor::WorkBuddy, "旧")],
        );
        let (fresh, stale) = (&accs[0], &accs[1]);
        push_balance(&e, fresh, today, 20, 1000.0);
        push_balance(&e, stale, stale_anchor, 20, 500.0);

        // 明细从 5 天前开始（早于两个锚点）：它只是倒推的输入，
        // 不能当成「账号从这里才开始有余额」的起点。
        let flow_start = today - chrono::Duration::days(5);
        let mut rows = Vec::new();
        for (acc, to) in [(fresh, today), (stale, stale_anchor)] {
            let mut day = flow_start;
            while day <= to {
                rows.push((acc, day, 10.0, 1.0));
                day += chrono::Duration::days(1);
            }
        }
        seed_flow(&e, &rows);

        // 逐点核对：锚点之前两个账号都算；锚点之后只算还有锚点的那个，且 total 不虚增。
        // 首笔明细之前是「整段空白」（三线全 None），不属于账号覆盖差异，跳过。
        let mut seen = 0usize;
        for (py, pm) in [prev_month(today), (today.year(), today.month())] {
            let series = e.credit_points_days(&all_scope(), py, pm);
            for p in &series.points {
                let day = chrono::NaiveDate::parse_from_str(&p.date, "%Y-%m-%d").unwrap();
                if day < flow_start {
                    assert_eq!(p.total, None, "{} 首笔明细之前应整段空白", p.date);
                    assert_eq!(p.accounts, 0);
                    continue;
                }
                if day > today {
                    // 本月补齐到月末后新增的占位点：不能向前外推。
                    assert_eq!(p.total, None, "{} 今天之后不能外推", p.date);
                    assert_eq!(p.accounts, 0);
                    continue;
                }
                if day <= stale_anchor {
                    assert_eq!(
                        p.accounts, 2,
                        "{} 在锚点之前：倒推无下界，两个账号都要算",
                        p.date
                    );
                    seen += 1;
                } else {
                    assert_eq!(
                        p.accounts, 1,
                        "{} 在旧账号锚点之后：不能再把它算进合计",
                        p.date
                    );
                    // 只剩新账号：锚点余额按天倒推，不是把 500 往后搬。
                    let back = (today - day).num_days() as f64;
                    assert_eq!(p.total, Some(1000.0 - 9.0 * back), "{} 不得虚增 500", p.date);
                }
            }
        }
        assert!(seen > 0, "至少要有锚点之前的点被核对到");

        // 明细起始早于锚点，不代表「账号从那一天才开始有余额」：整月都是 2 个账号。
        let (dir2, e2, accs2) = stats_engine(
            "v2-two-same-anchor",
            &[(Vendor::WorkBuddy, "甲"), (Vendor::WorkBuddy, "乙")],
        );
        let (a, b) = (&accs2[0], &accs2[1]);
        push_balance(&e2, a, today, 19, 1000.0);
        push_balance(&e2, b, today, 20, 500.0);
        let (py, pm) = prev_month(today);
        let start = dt(py, pm, 1);
        let mut rows2 = daily_flow(a, start, today, 10.0, 1.0);
        rows2.extend(daily_flow(b, start, today, 10.0, 1.0));
        seed_flow(&e2, &rows2);

        let same = e2.credit_points_days(&all_scope(), py, pm);
        assert_eq!(same.accounts_total, 2);
        assert!(
            same.points.iter().all(|p| p.accounts == 2 && p.total.is_some()),
            "两个账号锚点相同、明细更早开始时，整月都该算 2 个账号"
        );
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&dir2);
    }

    /// 契约 §9.6：首笔流水之前三线全 None，首笔当天 up 有值。
    #[test]
    fn credit_points_before_first_flow_are_blank() {
        let today = chrono::Local::now().date_naive();
        let (py, pm) = prev_month(today);
        let first = dt(py, pm, 5);
        let end = month_last(py, pm);
        let (dir, e, accs) = stats_engine("v2-first-flow", &[(Vendor::WorkBuddy, "主号")]);
        let acc = &accs[0];
        push_balance(&e, acc, today, 20, 1000.0);
        seed_flow(&e, &daily_flow(acc, first, end, 10.0, 0.0));

        let series = e.credit_points_days(&all_scope(), py, pm);
        assert_eq!(
            series.first_flow,
            Some(first.format("%Y-%m-%d").to_string()),
            "首笔流水应是当月 5 号"
        );
        for day in 1..5 {
            let p = point_on(&series, dt(py, pm, day));
            assert_eq!(p.total, None, "首笔流水之前没有积分线");
            assert_eq!(p.up, None);
            assert_eq!(p.down, None);
            assert_eq!(p.accounts, 0);
        }
        let p = point_on(&series, first);
        assert_eq!(p.up, Some(10.0), "首笔明细当天新增有值");
        assert!(p.total.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 契约 §9.7：年度固定 12 点；本月点取今天、已过月取月末、未来月三线全 None。
    #[test]
    fn credit_year_points_are_fixed_twelve_with_per_month_value_dates() {
        let today = chrono::Local::now().date_naive();
        let (dir, e, accs) = stats_engine("v2-year-shape", &[(Vendor::WorkBuddy, "主号")]);
        let acc = &accs[0];
        push_balance(&e, acc, today, 20, 1000.0);
        seed_flow(
            &e,
            &[
                (acc, today, 10.0, 1.0),
                (acc, today - chrono::Duration::days(40), 10.0, 1.0),
            ],
        );

        let series = e.credit_points_months(&all_scope(), today.year());
        assert_eq!(series.points.len(), 12, "年度图固定 12 点");
        assert_eq!(series.accounts_total, 1);

        let current = &series.points[today.month() as usize - 1];
        assert_eq!(
            current.date,
            today.format("%Y-%m-%d").to_string(),
            "本月点取今天"
        );
        assert_eq!(current.total, Some(1000.0));

        // 已过月取月末。
        let mut any_past = false;
        for month in 1..today.month() {
            let p = &series.points[month as usize - 1];
            assert_eq!(
                p.date,
                month_last(today.year(), month).format("%Y-%m-%d").to_string(),
                "{month} 月应取月末"
            );
            any_past = true;
        }
        if !any_past {
            // 本月是 1 月：只能回看上一年 12 月，同样要取月末。
            let prev_year = e.credit_points_months(&all_scope(), today.year() - 1);
            assert_eq!(
                prev_year.points[11].date,
                format!("{}-12-31", today.year() - 1)
            );
        }

        // 未来月：占位不跳点，但三线全 None。
        for month in (today.month() + 1)..=12 {
            let p = &series.points[month as usize - 1];
            assert_eq!(
                p.date,
                month_last(today.year(), month).format("%Y-%m-%d").to_string()
            );
            assert_eq!(p.total, None, "{month} 月还没到，不能编余额");
            assert_eq!(p.up, None);
            assert_eq!(p.down, None);
            assert_eq!(p.accounts, 0);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 契约 §9.8：年度月合计 == 同月逐日之和（用月度命令交叉验证同一份缓存）。
    #[test]
    fn credit_year_month_flow_equals_sum_of_daily_flow() {
        let today = chrono::Local::now().date_naive();
        let (py, pm) = prev_month(today);
        let (start, end) = (dt(py, pm, 1), month_last(py, pm));
        let (dir, e, accs) = stats_engine("v2-cross-check", &[(Vendor::WorkBuddy, "主号")]);
        let acc = &accs[0];
        push_balance(&e, acc, today, 20, 1000.0);
        let mut rows = daily_flow(acc, start, end, 10.0, 1.0);
        rows.push((acc, today, 3.0, 2.0));
        seed_flow(&e, &rows);

        let days = e.credit_points_days(&all_scope(), py, pm);
        let sum_up: f64 = days.points.iter().filter_map(|p| p.up).sum();
        let sum_down: f64 = days.points.iter().filter_map(|p| p.down).sum();

        let months = e.credit_points_months(&all_scope(), py);
        let slot = &months.points[pm as usize - 1];
        assert_eq!(slot.up, Some(sum_up), "月合计必须等于同月逐日之和");
        assert_eq!(slot.down, Some(sum_down));
        assert_eq!(slot.up, Some(10.0 * days.points.len() as f64));
        assert_eq!(slot.date, end.format("%Y-%m-%d").to_string());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 契约 §9.9：total 受 MAX_LOOKBACK_DAYS(731) 限制，up/down 不受。
    #[test]
    fn credit_total_respects_max_lookback_while_flow_persists() {
        let today = chrono::Local::now().date_naive();
        let (dir, e, accs) = stats_engine("v2-lookback", &[(Vendor::WorkBuddy, "主号")]);
        let acc = &accs[0];
        push_balance(&e, acc, today, 20, 1000.0);
        // 明细覆盖 800 天（远超回看窗口）。
        seed_flow(
            &e,
            &daily_flow(acc, today - chrono::Duration::days(800), today, 1.0, 0.0),
        );

        let edge = today - chrono::Duration::days(731);
        let beyond = today - chrono::Duration::days(732);

        let inside = e.credit_points_days(&all_scope(), edge.year(), edge.month());
        assert_eq!(
            point_on(&inside, edge).total,
            Some(1000.0 - 731.0),
            "第 731 天仍在回看窗口内"
        );

        let outside = e.credit_points_days(&all_scope(), beyond.year(), beyond.month());
        let p = point_on(&outside, beyond);
        assert_eq!(p.total, None, "第 732 天起 total 必须是 None");
        assert_eq!(p.up, Some(1.0), "up/down 不受回看窗口限制");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 契约 §9.10：账号只含该账号；平台不串别家；全部平台 = 各账号之和。
    #[test]
    fn credit_scope_isolates_account_vendor_and_total() {
        let today = chrono::Local::now().date_naive();
        let (dir, e, accs) = stats_engine(
            "v2-scope",
            &[
                (Vendor::WorkBuddy, "主号"),
                (Vendor::WorkBuddy, "小号"),
                (Vendor::TraeCn, "别家"),
            ],
        );
        for (i, acc) in accs.iter().enumerate() {
            push_balance(&e, acc, today, 18 + i as u32, 100.0 * (i as f64 + 1.0));
        }
        let flow: Vec<(&Account, chrono::NaiveDate, f64, f64)> =
            accs.iter().map(|a| (a, today, 1.0, 0.0)).collect();
        seed_flow(&e, &flow);

        let one = e.credit_points_days(&account_scope(&accs[0]), today.year(), today.month());
        assert_eq!(one.accounts_total, 1, "账号作用域只含该账号");
        assert_eq!(point_on(&one, today).total, Some(100.0));

        let by_vendor =
            e.credit_points_days(&vendor_scope(Vendor::WorkBuddy), today.year(), today.month());
        assert_eq!(by_vendor.accounts_total, 2, "平台作用域只含该平台两个账号");
        assert_eq!(
            point_on(&by_vendor, today).total,
            Some(300.0),
            "不能串进 Trae 的余额"
        );

        let all = e.credit_points_days(&all_scope(), today.year(), today.month());
        assert_eq!(all.accounts_total, 3);
        assert_eq!(
            point_on(&all, today).total,
            Some(600.0),
            "全部平台 = 各账号之和"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 前端依赖的不变式：`total` 为 `None` ⟺ `accounts == 0`。
    ///
    /// 三种「没数字」的形态（首笔明细之前、无锚点账号、未来月）都必须满足，
    /// 否则界面会在留白处显示「含 0/3」这种噪声。前端已按这条写死渲染分支。
    #[test]
    fn credit_accounts_is_zero_whenever_total_is_none() {
        use chrono::Datelike;

        let today = chrono::Local::now().date_naive();
        let (dir, e, accs) = stats_engine(
            "v2-total-accounts",
            &[(Vendor::WorkBuddy, "有锚点"), (Vendor::TraeCn, "无锚点")],
        );
        let (has, blank) = (&accs[0], &accs[1]);
        push_balance(&e, has, today, 20, 1000.0);
        // 无锚点账号只留一条「拿不到余额」的快照。
        let at = local_epoch(today.and_hms_opt(21, 0, 0).unwrap());
        e.store
            .append_snapshot(&ph_core::VendorSnapshot::empty(blank, at))
            .unwrap();
        // 明细从本月 3 号到昨天：1–2 号落在首笔明细之前（整段空白）。
        let flow: Vec<(&Account, chrono::NaiveDate, f64, f64)> = if today.day() > 4 {
            daily_flow(
                has,
                dt(today.year(), today.month(), 3),
                today - chrono::Duration::days(1),
                10.0,
                1.0,
            )
        } else {
            Vec::new()
        };
        seed_flow(&e, &flow);

        let check = |series: &CreditSeries| {
            for p in &series.points {
                assert_eq!(
                    p.total.is_none(),
                    p.accounts == 0,
                    "{} 违反「total 为 None ⟺ accounts == 0」：total={:?} accounts={}",
                    p.date,
                    p.total,
                    p.accounts
                );
                assert!(
                    p.accounts <= series.accounts_total,
                    "{} 的 accounts 不能超过分母",
                    p.date
                );
            }
        };
        check(&e.credit_points_days(&all_scope(), today.year(), today.month()));
        check(&e.credit_points_months(&all_scope(), today.year()));
        check(&e.credit_points_months(&all_scope(), 2100));

        // 与「无锚点账号的 up/down 仍计入」并存：accounts 只数余额。
        // 本月已补齐到月末，最后一个点是占位点；今天那个点才是要核对的值。
        let month = e.credit_points_days(&all_scope(), today.year(), today.month());
        let today_point = point_on(&month, today);
        assert_eq!(today_point.total, Some(1000.0));
        assert_eq!(
            today_point.accounts, 1,
            "分母是 2，但只有 1 个账号有余额依据"
        );
        assert_eq!(month.accounts_total, 2);
        if !flow.is_empty() {
            // 昨天的点：明细只写到昨天，所以昨天有 up，今天没有。
            let yesterday = point_on(&month, today - chrono::Duration::days(1));
            assert_eq!(yesterday.up, Some(10.0), "无锚点账号不影响明细合计");
            assert_eq!(today_point.up, None, "今天还没有官方明细");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 契约 §9.11：未来年 / 2100 / 零账号不 panic、定长空点、accounts_total 正确；
    /// 同参数连调两次逐字段相等（不依赖 HashMap 迭代顺序）。
    #[test]
    fn credit_future_year_is_fixed_empty_and_repeatable() {
        let today = chrono::Local::now().date_naive();

        // 零账号。
        let (dir0, e0, none) = stats_engine("v2-empty", &[]);
        assert!(none.is_empty());
        let empty_year = e0.credit_points_months(&all_scope(), 2100);
        assert_eq!(empty_year.points.len(), 12);
        assert_eq!(empty_year.accounts_total, 0);
        assert_eq!(empty_year.first_flow, None);
        assert!(empty_year
            .points
            .iter()
            .all(|p| p.total.is_none() && p.up.is_none() && p.down.is_none()));
        let empty_month = e0.credit_points_days(&all_scope(), 2100, 2);
        assert_eq!(empty_month.points.len(), 28, "未来月也要定长（2100 年 2 月 28 天）");

        // 有账号的未来年：同样是空点，但分母要对。
        let (dir, e, accs) = stats_engine("v2-repeat", &[(Vendor::WorkBuddy, "主号")]);
        let acc = &accs[0];
        push_balance(&e, acc, today, 20, 1000.0);
        seed_flow(
            &e,
            &daily_flow(acc, today - chrono::Duration::days(3), today, 10.0, 1.0),
        );
        let future = e.credit_points_months(&all_scope(), 2100);
        assert_eq!(future.accounts_total, 1);
        assert!(future
            .points
            .iter()
            .all(|p| p.total.is_none() && p.up.is_none()));

        // 幂等：同参数两次逐字段相等。
        let m1 = e.credit_points_months(&all_scope(), today.year());
        let m2 = e.credit_points_months(&all_scope(), today.year());
        assert_eq!(m1, m2, "同参数两次调用必须逐字段相等");
        let d1 = e.credit_points_days(&all_scope(), today.year(), today.month());
        let d2 = e.credit_points_days(&all_scope(), today.year(), today.month());
        assert_eq!(d1, d2);

        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&dir0);
    }

    /// 契约 §6：未来月占位点的 `date` 必须是真实日期（月末）。前端靠
    /// `date > today` 判断「未来月份」，查询年份不是当年时这条闸门同样成立。
    #[test]
    fn credit_future_placeholders_carry_real_month_end_dates() {
        let (dir, e, _) = stats_engine("v2-future-dates", &[]);

        // 月度：整月在将来 → 定长 28 点，逐点精确到日（2100 不是闰年）。
        let feb = e.credit_points_days(&all_scope(), 2100, 2);
        assert_eq!(feb.points.len(), 28);
        for day in 1..=28u32 {
            assert_eq!(
                feb.points[day as usize - 1].date,
                format!("2100-02-{day:02}"),
                "{day} 日的占位点日期必须是真实日期"
            );
        }

        // 年度：固定 12 点，取值日是各月月末。
        let year = e.credit_points_months(&all_scope(), 2100);
        assert_eq!(year.points.len(), 12);
        for month in 1..=12u32 {
            assert_eq!(
                year.points[month as usize - 1].date,
                month_last(2100, month).format("%Y-%m-%d").to_string(),
                "{month} 月的占位点必须带真实月末日期，否则前端判不出未来月"
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 本月也要定长：横轴显示整月（12-01 ~ 12-31），今天之后为占位点。
    ///
    /// 旧行为只返回今天及以前的点，12 月 1 日切到本月时横轴只剩「12-01」，
    /// 看起来像整月都没数据。
    #[test]
    fn credit_current_month_is_padded_to_month_end() {
        use chrono::Datelike;

        let (dir, e, accs) = stats_engine("v2-current-month", &[(Vendor::WorkBuddy, "主号")]);
        let acc = &accs[0];
        let today = chrono::Local::now().date_naive();
        push_balance(&e, acc, today, 9, 500.0);

        let series = e.credit_points_days(&all_scope(), today.year(), today.month());
        let last = month_last(today.year(), today.month());
        let today_key = today.format("%Y-%m-%d").to_string();
        assert_eq!(series.points.len(), last.day() as usize);
        assert_eq!(
            series.points.last().map(|p| p.date.as_str()),
            Some(last.format("%Y-%m-%d").to_string().as_str()),
            "最后一个点必须是月末"
        );
        for p in &series.points {
            if p.date > today_key {
                assert!(
                    p.total.is_none() && p.up.is_none() && p.down.is_none(),
                    "{} 是今天之后，只能占位",
                    p.date
                );
            }
        }
        let today_point = series
            .points
            .iter()
            .find(|p| p.date == today_key)
            .expect("今天必须有点");
        assert_eq!(today_point.total, Some(500.0));

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 契约 §5「一次倒推，两个投影」：同一年合并后，两张图必须逐字段等于
    /// 各自单图入口的结果；分母、起点、月合计也必须出自同一份逐日值。
    #[test]
    fn credit_scope_both_same_year_is_one_source_for_both_projections() {
        let today = chrono::Local::now().date_naive();
        let (py, pm) = prev_month(today);
        let (start, end) = (dt(py, pm, 1), month_last(py, pm));
        let (dir, e, accs) = stats_engine(
            "v2-both-same-year",
            &[(Vendor::WorkBuddy, "主号"), (Vendor::TraeCn, "小号")],
        );
        for acc in &accs {
            push_balance(&e, acc, today, 20, 1000.0);
        }
        let mut rows = Vec::new();
        for acc in &accs {
            rows.extend(daily_flow(acc, start, end, 10.0, 1.0));
            rows.push((acc, today, 3.0, 2.0));
        }
        seed_flow(&e, &rows);

        let both = e.credit_scope_both(&all_scope(), today.year(), today.month(), today.year());
        assert_eq!(
            both.days,
            e.credit_points_days(&all_scope(), today.year(), today.month()),
            "合并后月度投影必须与单图入口逐字段一致"
        );
        assert_eq!(
            both.months,
            e.credit_points_months(&all_scope(), today.year()),
            "合并后年度投影必须与单图入口逐字段一致"
        );

        // 同一份扫描：分母与起点两张图完全一致（不是各算一遍）。
        assert_eq!(both.days.accounts_total, both.months.accounts_total);
        assert_eq!(both.days.first_flow, both.months.first_flow);

        // 本月这一格：年度月合计 = 本月逐日 up/down 之和；余额 = 今天那个点。
        let slot = &both.months.points[today.month() as usize - 1];
        let sum_up: f64 = both.days.points.iter().filter_map(|p| p.up).sum();
        let sum_down: f64 = both.days.points.iter().filter_map(|p| p.down).sum();
        assert_eq!(slot.up, Some(sum_up), "年度月合计必须等于同月逐日之和");
        assert_eq!(slot.down, Some(sum_down));
        // 本月补齐到月末后最后一点是占位点；年度取值日仍是今天。
        assert_eq!(slot.total, point_on(&both.days, today).total);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 契约：月度光标翻到别的年份时两个窗口互不包含，退化为两次扫描；
    /// 每个投影仍必须等于它自己的单图入口（口径没有第二份）。
    #[test]
    fn credit_scope_both_cross_year_falls_back_to_two_projections() {
        let today = chrono::Local::now().date_naive();
        let last_year = today.year() - 1;
        let (dir, e, accs) = stats_engine("v2-both-cross-year", &[(Vendor::WorkBuddy, "主号")]);
        let acc = &accs[0];
        push_balance(&e, acc, today, 20, 1000.0);
        seed_flow(
            &e,
            &daily_flow(acc, dt(last_year, 3, 1), today, 10.0, 1.0),
        );

        // 月度看今年本月、年度看去年的十二个月：跨年。
        let both = e.credit_scope_both(&all_scope(), today.year(), today.month(), last_year);
        assert_eq!(
            both.days,
            e.credit_points_days(&all_scope(), today.year(), today.month()),
            "退化路径的月度投影仍要与单图入口一致"
        );
        assert_eq!(
            both.months,
            e.credit_points_months(&all_scope(), last_year),
            "退化路径的年度投影仍要与单图入口一致"
        );
        assert_eq!(both.months.points.len(), 12, "跨年退化也不能少点");
        assert_eq!(both.months.points[2].up, Some(10.0 * 31.0), "去年 3 月整整一月都有明细");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 契约 §6 + §5：未来月的占位点由投影**自己产出**，`date` 是真实日历日。
    ///
    /// 合并后的扫描窗口右端只到 today，未来月在那里一个点都没有——若改成
    /// 「从并集里筛」，点数会变少，「定长不跳点」当场破。
    #[test]
    fn credit_scope_both_future_month_is_projected_not_filtered() {
        let today = chrono::Local::now().date_naive();
        let (dir, e, _) = stats_engine("v2-both-future", &[]);

        let both = e.credit_scope_both(&all_scope(), 2100, 2, 2100);
        assert_eq!(both.days.points.len(), 28, "未来月也要定长（2100 年 2 月 28 天）");
        for day in 1..=28u32 {
            assert_eq!(
                both.days.points[day as usize - 1].date,
                format!("2100-02-{day:02}"),
                "{day} 日的占位点日期必须是真实日期"
            );
        }
        assert_eq!(both.months.points.len(), 12);
        for month in 1..=12u32 {
            assert_eq!(
                both.months.points[month as usize - 1].date,
                month_last(2100, month).format("%Y-%m-%d").to_string(),
                "{month} 月的占位点必须带真实月末日期"
            );
        }

        // 当年内的未来月：合并扫描（窗口到 today）同样不能少点。
        if today.month() < 12 {
            let next = today.month() + 1;
            let both = e.credit_scope_both(&all_scope(), today.year(), next, today.year());
            assert_eq!(
                both.days.points.len(),
                month_last(today.year(), next).day() as usize,
                "{next} 月还没到，但点数必须定长"
            );
            assert!(
                both.days.points.iter().all(|p| p.date > today.format("%Y-%m-%d").to_string()),
                "未来月的每个占位日期都必须在今天之后"
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    // ------------------------------------------- 性能探针（默认忽略，不进 CI）
    //
    // 只为核对契约 §8 的耗时预算，**不碰生产路径**（没有插桩，只是调公开 API）：
    //   cargo test --release -p ph-engine -- --ignored --nocapture perf_
    //
    // 夹具按「本机真实行均 ~232 B」拼，行数与真实 `history.jsonl` 同构。

    use std::time::{Duration, Instant};

    /// 近邻秩百分位（样本量小，不做插值）。
    fn percentile(mut samples: Vec<Duration>, p: f64) -> Duration {
        samples.sort();
        let n = samples.len();
        let idx = ((p / 100.0 * n as f64).ceil() as usize).clamp(1, n) - 1;
        samples[idx]
    }

    fn report(label: &str, samples: Vec<Duration>, meta: &str) {
        let p50 = percentile(samples.clone(), 50.0);
        let p95 = percentile(samples.clone(), 95.0);
        let max = samples.iter().max().copied().unwrap_or_default();
        println!(
            "{label}\n    P50 {:.1} ms · P95 {:.1} ms · max {:.1} ms | {meta}",
            p50.as_secs_f64() * 1000.0,
            p95.as_secs_f64() * 1000.0,
            max.as_secs_f64() * 1000.0,
        );
    }

    /// 造夹具：`accounts` 个账号 × `days` 天 × 每天 `per_day` 条快照，
    /// 明细缓存按同样的天数覆盖（倒推要靠它）。
    fn perf_fixture(
        tag: &str,
        accounts: usize,
        days: i64,
        per_day: u32,
    ) -> (PathBuf, Engine, String) {
        let today = chrono::Local::now().date_naive();
        let labels: Vec<String> = (0..accounts).map(|i| format!("号{i}")).collect();
        let pairs: Vec<(Vendor, &str)> = labels
            .iter()
            .map(|l| (Vendor::WorkBuddy, l.as_str()))
            .collect();
        let (dir, e, accs) = stats_engine(tag, &pairs);

        let mut lines = String::new();
        let mut cache = ph_core::UsageCache::default();
        for acc in &accs {
            let slot = cache.days.entry(acc.id.clone()).or_default();
            for back in 0..days {
                let day = today - chrono::Duration::days(back);
                for k in 0..per_day {
                    let at = local_epoch(day.and_hms_opt(8 + k * 3, 0, 0).unwrap());
                    let mut snap = ph_core::VendorSnapshot::empty(acc, at);
                    snap.balance = Some(3000.0 + back as f64);
                    lines.push_str(&serde_json::to_string(&snap).unwrap());
                    lines.push('\n');
                }
                slot.insert(
                    day.format("%Y-%m-%d").to_string(),
                    ph_core::UsageDay {
                        gained: 10.0,
                        spent: 1.0,
                    },
                );
            }
        }
        std::fs::write(dir.join(ph_core::files::HISTORY), &lines).unwrap();
        e.store.save_usage_cache(&cache).unwrap();

        let line_count = lines.lines().count();
        let history_kb = lines.len() as f64 / 1024.0;
        let cache_kb = std::fs::metadata(dir.join(ph_core::files::USAGE_CACHE))
            .map(|m| m.len() as f64 / 1024.0)
            .unwrap_or(0.0);
        let meta = format!(
            "{accounts} 账号 / history {line_count} 行 {history_kb:.0} KB（行均 {:.0} B）/ 明细 {cache_kb:.0} KB（{} 条日汇总）",
            lines.len() as f64 / line_count as f64,
            accounts as i64 * days,
        );
        (dir, e, meta)
    }

    #[test]
    #[ignore = "性能探针：需 release + 手动跑"]
    fn perf_walk_scope_p50_p95() {
        use chrono::Datelike;

        let today = chrono::Local::now().date_naive();
        let shapes = [
            ("① 真实形态：6 账号 × 700 天 × 每天 1 条", 6usize, 700i64, 1u32),
            ("② 重度：6 账号 × 730 天 × 每天 4 次刷新", 6, 730, 4),
            ("③ 硬上限：100 账号 × 200 天", 100, 200, 1),
        ];
        for (label, accounts, days, per_day) in shapes {
            let (dir, e, meta) =
                perf_fixture(&format!("perf-{accounts}-{days}-{per_day}"), accounts, days, per_day);
            let (mut month, mut year, mut read, mut cache) =
                (Vec::new(), Vec::new(), Vec::new(), Vec::new());
            for _ in 0..20 {
                let t = Instant::now();
                let _ = e.credit_points_days(&all_scope(), today.year(), today.month());
                month.push(t.elapsed());
                let t = Instant::now();
                let _ = e.credit_points_months(&all_scope(), today.year());
                year.push(t.elapsed());
                let t = Instant::now();
                let _ = e.store.load_snapshots(20000).unwrap();
                read.push(t.elapsed());
                let t = Instant::now();
                let _ = e.store.load_usage_cache().unwrap();
                cache.push(t.elapsed());
            }
            report(&format!("{label}｜月度 credit_points_days"), month, &meta);
            report(&format!("{label}｜年度 credit_points_months"), year, &meta);
            report(&format!("{label}｜仅 load_snapshots(20000)（尾部读）"), read, &meta);
            report(&format!("{label}｜仅 load_usage_cache"), cache, &meta);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// 真实数据副本上的实测：`PH_PERF_DIR` 指向复制出来的数据目录（别指向原件，
    /// 引擎打开会做迁移写盘）。
    #[test]
    #[ignore = "性能探针：需 PH_PERF_DIR + release"]
    fn perf_real_data_dir() {
        use chrono::Datelike;

        let Ok(dir) = std::env::var("PH_PERF_DIR") else {
            println!("未设置 PH_PERF_DIR，跳过");
            return;
        };
        let history = std::path::Path::new(&dir).join(ph_core::files::HISTORY);
        let raw = std::fs::read_to_string(&history).unwrap_or_default();
        let meta = format!(
            "真实数据 / history {} 行 {:.0} KB",
            raw.lines().filter(|l| !l.trim().is_empty()).count(),
            raw.len() as f64 / 1024.0
        );
        let e = Engine::open(Some(PathBuf::from(&dir))).unwrap();
        let today = chrono::Local::now().date_naive();
        let accounts = e.accounts().len();
        let (mut month, mut year) = (Vec::new(), Vec::new());
        for _ in 0..20 {
            let t = Instant::now();
            let _ = e.credit_points_days(&all_scope(), today.year(), today.month());
            month.push(t.elapsed());
            let t = Instant::now();
            let _ = e.credit_points_months(&all_scope(), today.year());
            year.push(t.elapsed());
        }
        let meta = format!("{meta} / {accounts} 账号");
        report("真实数据｜月度", month, &meta);
        report("真实数据｜年度", year, &meta);
    }
}
