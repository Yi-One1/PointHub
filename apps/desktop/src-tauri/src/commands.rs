//! Tauri 命令层：前端能调的全部能力都在这里，一个不多。
//!
//! 约定：
//! - 命令只做「参数整形 + 调引擎 + 转成前端友好的结构」；
//! - 任何用户可见的错误都返回人话，不把 Rust 错误类型漏给前端；
//! - 需要通知用户的动作（签到完成/失败）在这里统一发系统通知。

#[cfg_attr(mobile, allow(unused_imports))]
use crate::{close_ball, open_ball, ops, SharedState};
use ph_core::{Account, AppMode, Settings, Vendor};
use ph_engine::Aggregate;
use ph_providers::{provider_for, TravelAction};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::oneshot;

// ------------------------------------------------------------------ 视图结构

#[derive(Serialize)]
pub struct PlatformCapView {
    pub vendor: String,
    pub display: String,
    pub checkin: bool,
    pub travel: bool,
    pub balance: bool,
    pub token_refresh: bool,
    /// 是否支持官方积分明细。
    pub usage: bool,
    pub verified: bool,
}

#[derive(Serialize)]
pub struct AccountView {
    pub id: String,
    pub vendor: String,
    pub vendor_display: String,
    pub label: String,
    pub hint: String,
    pub enabled: bool,
    pub checkin_enabled: bool,
    pub travel_enabled: bool,
    pub schedule_text: String,
    /// 该账号**今天**实际执行的时刻（`HH:MM`），给设置页「各平台签到时间」的预览用。
    /// 不是平台基准：每个账号在平台窗口里各占一段，段内每天还会浮动。
    pub schedule_hhmm: String,
    pub balance: Option<f64>,
    pub checked_in_today: Option<bool>,
    /// 严格连续签到天数：由引擎按本机每日快照推算，三平台同一口径。
    /// 平台返回的同名字段是活动累计天数（会把中断算进去），不用于界面。
    pub streak_days: Option<i64>,
    pub today_gain: Option<f64>,
    pub travel_state: Option<String>,
    pub travel_location: Option<String>,
    pub captured_at: Option<i64>,
    /// 最近一次采样的平台说明（例如「当前不在领取窗口」）；总览用它区分
    /// 「已采样但平台未给出签到状态」与「完全没采样」。
    pub snapshot_note: Option<String>,
    /// 该账号当前是否有可执行的签到活动；`Some(false)` 时界面显示「无签到活动」。
    pub checkin_available: Option<bool>,
    pub last_checkin_at: Option<i64>,
    /// 失败后的自动重试最早时间（epoch 秒）；给界面展示「稍后重试」用。
    pub retry_after: Option<i64>,
    pub last_error: Option<String>,
    pub has_credential: bool,
    pub can_checkin: bool,
    pub can_travel: bool,
    pub verified: bool,
    /// 平台昵称；界面把它当作「这个名字是平台给的」的说明。
    pub nickname: Option<String>,
    /// 名字是否用户手动改过；true 时重复导入不会覆盖。
    pub label_custom: bool,
    /// 导入来源：local / browser / token；老数据为 None。
    pub source: Option<String>,
}

#[derive(Serialize)]
pub struct EventView {
    pub at: i64,
    pub account_id: String,
    pub label: String,
    pub vendor: String,
    pub kind: String,
    pub delta: Option<i64>,
    pub text: String,
}

#[derive(Serialize)]
pub struct StateView {
    pub version: String,
    pub data_dir: String,
    pub vault_kind: String,
    pub history_count: usize,
    pub accounts: Vec<AccountView>,
    pub aggregate: Aggregate,
    pub trend: Vec<ph_engine::DayPoint>,
    pub events: Vec<EventView>,
    /// 下一次自动签到的时刻（epoch 秒）；没有启用账号时为 None。
    pub next_run_at: Option<i64>,
    /// 今天到点但仍未签成功、且有错误信息的账号（总览页提示用）。
    pub checkin_alerts: Vec<ph_engine::CheckinAlert>,
    pub settings: Settings,
    pub platforms: Vec<PlatformCapView>,
    /// `local` | `remote`。
    pub mode: String,
    /// 远程连接信息；本机模式为 None。
    pub remote: Option<RemoteLinkView>,
}

/// 远程模式下的连接信息。
#[derive(Serialize, Clone)]
pub struct RemoteLinkView {
    pub paired: bool,
    pub base_url: Option<String>,
    pub server_name: Option<String>,
    pub device_id: Option<String>,
    /// 拉取失败时的原因；正常为 None。
    pub error: Option<String>,
}

#[derive(Serialize)]
pub struct ClientStatusView {
    pub mode: String,
    pub paired: bool,
    pub base_url: Option<String>,
    pub server_name: Option<String>,
    pub device_id: Option<String>,
}

#[derive(Serialize)]
pub struct OutcomeView {
    pub account_id: String,
    pub label: String,
    pub status: String,
    pub status_text: String,
    pub message: String,
    pub credit: Option<i64>,
}

/// 按 `settings` 里的用户顺序重排账号视图。
///
/// 平台顺序优先，其次平台内账号顺序；不在用户列表里的（新导入）保持原相对顺序，
/// 追加到该平台末尾。`sort_by_key` 是稳定排序，所以「未排过」的账号不会乱跳。
pub(crate) fn order_account_views(accounts: &mut Vec<AccountView>, settings: &Settings) {
    let vendors = settings.ordered_vendors();
    accounts.sort_by_key(|a| {
        let vendor = Vendor::parse(&a.vendor);
        let vendor_rank = vendor
            .and_then(|v| vendors.iter().position(|x| *x == v))
            .unwrap_or(usize::MAX);
        let account_rank = vendor
            .map(|v| settings.account_rank(v, &a.id))
            .unwrap_or(usize::MAX);
        (vendor_rank, account_rank)
    });
}

/// 按 `settings.platform_order` 重排平台能力表；缺项按 `Vendor::ALL` 补齐。
pub(crate) fn order_platform_views(platforms: &mut Vec<PlatformCapView>, settings: &Settings) {
    let vendors = settings.ordered_vendors();
    platforms.sort_by_key(|p| {
        Vendor::parse(&p.vendor)
            .and_then(|v| vendors.iter().position(|x| *x == v))
            .unwrap_or(usize::MAX)
    });
}

pub(crate) fn build_state(engine: &ph_engine::Engine) -> StateView {
    let latest = engine.latest_snapshots();
    let streaks = engine.streaks();
    let mut accounts: Vec<AccountView> = engine
        .accounts()
        .iter()
        .map(|a| {
            let provider = provider_for(a.vendor);
            let cap = provider.capabilities();
            let snap = latest.get(&a.id);
            AccountView {
                id: a.id.clone(),
                vendor: a.vendor.id().to_string(),
                vendor_display: a.vendor.display().to_string(),
                label: a.label.clone(),
                hint: a.hint.clone(),
                enabled: a.enabled,
                checkin_enabled: a.checkin_enabled,
                travel_enabled: a.travel_enabled,
                schedule_text: a.schedule.describe(),
                schedule_hhmm: a
                    .schedule
                    .slot_on(chrono::Local::now().date_naive(), &a.id)
                    .format("%H:%M")
                    .to_string(),
                balance: snap.and_then(|s| s.balance),
                checked_in_today: snap.and_then(|s| s.checked_in_today),
                streak_days: streaks.get(&a.id).copied(),
                today_gain: snap.and_then(|s| s.today_gain),
                travel_state: snap
                    .and_then(|s| s.travel.as_ref())
                    .map(|t| t.state.label().to_string()),
                travel_location: snap.and_then(|s| s.travel.as_ref()).and_then(|t| t.location.clone()),
                captured_at: snap.map(|s| s.captured_at),
                snapshot_note: snap.and_then(|s| s.note.clone()),
                checkin_available: snap.and_then(|s| s.checkin_available),
                last_checkin_at: a.last_checkin_at,
                retry_after: a.retry_after,
                last_error: a.last_error.clone(),
                has_credential: engine.has_credential(&a.id),
                can_checkin: cap.checkin,
                can_travel: cap.travel && a.travel_enabled,
                verified: cap.verified,
                nickname: a.nickname.clone(),
                label_custom: a.label_custom,
                source: a.source.clone(),
            }
        })
        .collect();

    let mut platforms: Vec<PlatformCapView> = ph_providers::all_capabilities()
        .into_iter()
        .map(|(v, c)| PlatformCapView {
            vendor: v.id().to_string(),
            display: v.display().to_string(),
            checkin: c.checkin,
            travel: c.travel,
            balance: c.balance,
            token_refresh: c.token_refresh,
            usage: c.usage,
            verified: c.verified,
        })
        .collect();

    order_account_views(&mut accounts, engine.settings());
    order_platform_views(&mut platforms, engine.settings());

    StateView {
        version: ph_core::VERSION.to_string(),
        data_dir: engine.data_dir().to_string_lossy().to_string(),
        vault_kind: engine.vault_kind().to_string(),
        history_count: engine.history_count(),
        accounts,
        aggregate: engine.aggregate(),
        trend: engine.daily_series(7),
        events: engine
            .recent_events(48)
            .into_iter()
            .map(|e| EventView {
                at: e.at,
                account_id: e.account_id,
                label: e.label,
                vendor: e.vendor.id().to_string(),
                kind: e.kind,
                delta: e.delta,
                text: e.text,
            })
            .collect(),
        next_run_at: engine.next_run_at(),
        checkin_alerts: engine.checkin_alerts(chrono::Local::now().naive_local()),
        settings: engine.settings().clone(),
        platforms,
        mode: "local".into(),
        remote: None,
    }
}

/// 从「每天 00:10 + 0~5 分钟随机」这类描述里取出 `HH:MM`。
///
/// 远程端（手机协议）只传一句描述文本，本轮不新增协议字段，
/// 所以界面要的时刻直接从文本里挑：找到第一段「两位数字:两位数字」即可。
/// 找不到就返回空串，界面自己降级成不显示时刻。
fn hhmm_from_text(text: &str) -> String {
    text.split(|c: char| !(c.is_ascii_digit() || c == ':'))
        .find(|seg| {
            let b = seg.as_bytes();
            b.len() == 5
                && b[0].is_ascii_digit()
                && b[1].is_ascii_digit()
                && b[2] == b':'
                && b[3].is_ascii_digit()
                && b[4].is_ascii_digit()
        })
        .unwrap_or("")
        .to_string()
}

/// 把远程载荷算出的视图拼成与本地一致的 `StateView`。
fn build_remote_state(
    view: ph_client::RemoteView,
    settings: Settings,
    remote: RemoteLinkView,
) -> StateView {
    let ph_client::RemoteView {
        server_name,
        accounts: remote_accounts,
        total_balance,
        account_count,
        pending_count,
        balance_known,
        last_sampled_at,
        trend,
        events,
        next_run_at,
        claimed_this_month,
        today_gained,
        today_spent,
        flow_source,
        ..
    } = view;

    let mut accounts = remote_accounts
        .into_iter()
        .map(|a| {
            let verified = Vendor::parse(&a.vendor)
                .map(|v| ph_client::capabilities(v).verified)
                .unwrap_or(false);
            // 先取出来再 move 字段：`schedule_text` 随后会被移进 AccountView。
            let schedule_hhmm = hhmm_from_text(&a.schedule_text);
            AccountView {
                id: a.id,
                vendor: a.vendor,
                vendor_display: a.vendor_display,
                label: a.label,
                hint: a.hint,
                enabled: a.enabled,
                checkin_enabled: a.checkin_enabled,
                travel_enabled: a.travel_enabled,
                schedule_text: a.schedule_text,
                // 远程端的载荷只带描述文本（本轮不改手机协议），这里从文本里取时刻。
                schedule_hhmm,
                balance: a.balance,
                checked_in_today: a.checked_in_today,
                streak_days: a.streak_days,
                today_gain: a.today_gain,
                travel_state: a.travel_state,
                travel_location: a.travel_location,
                captured_at: a.captured_at,
                snapshot_note: None,
                checkin_available: None,
                last_checkin_at: None,
                retry_after: None,
                last_error: a.last_error,
                has_credential: a.has_credential,
                can_checkin: a.can_checkin,
                can_travel: a.can_travel,
                verified,
                nickname: a.nickname,
                label_custom: a.label_custom,
                source: a.source,
            }
        })
        .collect();

    let mut platforms: Vec<PlatformCapView> = ph_providers::all_capabilities()
        .into_iter()
        .map(|(v, c)| PlatformCapView {
            vendor: v.id().to_string(),
            display: v.display().to_string(),
            checkin: c.checkin,
            travel: c.travel,
            balance: c.balance,
            token_refresh: c.token_refresh,
            usage: c.usage,
            verified: c.verified,
        })
        .collect();

    order_account_views(&mut accounts, &settings);
    order_platform_views(&mut platforms, &settings);

    // 新版电脑端直接下发今日口径；旧版没有这两个字段时退回走势最后一天。
    let remote_today_up = today_gained.or_else(|| trend.last().and_then(|d| d.up));
    let remote_today_down = today_spent.or_else(|| trend.last().and_then(|d| d.down));
    let flow_source = flow_source.unwrap_or_else(|| {
        if remote_today_up.is_some() || remote_today_down.is_some() {
            "usage".into()
        } else if claimed_this_month.is_some() {
            "checkin".into()
        } else {
            "none".into()
        }
    });

    StateView {
        version: ph_core::VERSION.to_string(),
        data_dir: format!("远程 · {server_name}"),
        vault_kind: "凭据在电脑上".into(),
        history_count: 0,
        accounts,
        aggregate: Aggregate {
            total_balance,
            account_count,
            pending_count,
            balance_known,
            last_sampled_at,
            claimed_this_month,
            today_gained: remote_today_up,
            today_spent: remote_today_down,
            flow_source: flow_source.into(),
        },
        trend: trend
            .into_iter()
            .map(|d| ph_engine::DayPoint {
                date: d.date,
                total: d.total,
                known: d.known,
                gain: d.gain,
                up: d.up,
                down: d.down,
            })
            .collect(),
        events: events
            .into_iter()
            .map(|e| EventView {
                at: e.at,
                account_id: e.account_id,
                label: e.label,
                vendor: e.vendor.id().to_string(),
                kind: e.kind,
                delta: e.delta,
                text: e.text,
            })
            .collect(),
        next_run_at,
        // 远程模式只展示电脑的数据，异常提示由电脑端负责，避免两端重复提示。
        checkin_alerts: Vec::new(),
        settings,
        platforms,
        mode: "remote".into(),
        remote: Some(remote),
    }
}

fn mode_str(m: AppMode) -> &'static str {
    match m {
        AppMode::Local => "local",
        AppMode::Remote => "remote",
    }
}

/// 远程模式下取一次电脑的数据；失败时回退到本机视图并带上错误原因，
/// 而不是整页报错——用户至少还能切回设置页重连。
async fn remote_state(state: &SharedState, settings: Settings, fallback: StateView) -> StateView {
    let client = state.client.lock().await;
    let Some(cfg) = client.config().cloned() else {
        let mut v = fallback;
        v.mode = "remote".into();
        v.remote = Some(RemoteLinkView {
            paired: false,
            base_url: None,
            server_name: None,
            device_id: None,
            error: Some("还没有连接电脑".into()),
        });
        return v;
    };
    let link = RemoteLinkView {
        paired: true,
        base_url: Some(cfg.base_url.clone()),
        server_name: Some(cfg.server_name.clone()),
        device_id: Some(cfg.device_id.clone()),
        error: None,
    };
    match client.pull(0).await {
        Ok(p) => build_remote_state(ph_client::RemoteView::build(&p, &cfg), settings, link),
        Err(e) => {
            let mut v = fallback;
            v.mode = "remote".into();
            v.remote = Some(RemoteLinkView {
                error: Some(e.user_message()),
                ..link
            });
            v
        }
    }
}

/// 远程模式下禁止修改账号；账号归电脑管。
pub(crate) async fn remote_guard(state: &SharedState) -> Result<(), String> {
    let engine = state.engine.lock().await;
    if engine.settings().mode == AppMode::Remote {
        return Err("远程模式下账号由电脑管理，请到电脑上操作".into());
    }
    Ok(())
}

// ------------------------------------------------------------------ 查询

/// bootstrap 补拉明细的节流：同一账号 5 分钟内只拉一次，避免每次状态请求都打网络。
const BOOTSTRAP_USAGE_TTL: i64 = 300;

/// 打开主界面时先把今天（以及本月尚未覆盖的部分）的官方明细补一次。
///
/// G4：总览「今日新增 / 今日消耗 / 本月领取」改用积分明细聚合，启动时必须先拉齐
/// 今天的数据，否则看到的是昨晚的旧值。网络请求在锁外并发执行（D32）。
/// 启动时补一次本月官方明细，返回「真正写入了数据的账号数」。
///
/// 0 表示没有活要干（都在节流窗口内），调用方据此决定要不要再通知界面，
/// 避免「补完 → 通知 → 界面重拉 → 又补一次」的空转。
async fn refresh_usage_on_bootstrap(state: &SharedState) -> usize {
    let plans = {
        let engine = state.engine.lock().await;
        // 至少覆盖到本月 1 日，保证「本月领取」有完整的官方逐日数据。
        let days = chrono::Datelike::day(&chrono::Local::now().date_naive()) as i64;
        engine.plan_refresh_usage_all(days.max(1), BOOTSTRAP_USAGE_TTL)
    };
    let mut applied = 0;
    for batch in plans.chunks(2) {
        let results = ph_engine::Engine::fetch_backfill_batch(batch).await;
        let mut engine = state.engine.lock().await;
        for result in results {
            engine.apply_backfill_account(result);
            applied += 1;
        }
    }
    applied
}

/// 启动补明细改成后台跑，不让界面等网络（D47）。
///
/// 同时只允许一个在跑：界面每次 `bootstrap` 都会调到这里，包括被
/// `ph://changed` 触发的那次；没有闸门就会叠一堆相同的请求。
fn kick_usage_refresh(app: AppHandle, state: SharedState) {
    if state.boot_refreshing.swap(true, Ordering::SeqCst) {
        return;
    }
    tauri::async_runtime::spawn(async move {
        let applied = refresh_usage_on_bootstrap(&state).await;
        state.boot_refreshing.store(false, Ordering::SeqCst);
        // 没有新数据就不通知：通知会让界面再 bootstrap 一次，形成空转。
        if applied > 0 {
            let _ = app.emit("ph://changed", ());
            let _ = app.emit("ph://usage-refreshed", ());
        }
    });
}

#[tauri::command]
pub async fn bootstrap(app: AppHandle, state: State<'_, SharedState>) -> Result<StateView, String> {
    let settings = {
        let engine = state.engine.lock().await;
        engine.settings().clone()
    };
    if settings.mode == AppMode::Local {
        // 先把本地已有的数据还给界面，官方明细在后台补（D47）。
        kick_usage_refresh(app, state.inner().clone());
    }
    let local = {
        let engine = state.engine.lock().await;
        build_state(&engine)
    };
    if settings.mode == AppMode::Remote {
        return Ok(remote_state(state.inner(), settings, local).await);
    }
    Ok(local)
}

/// 全量采样后刷新视图。单个账号失败不影响其它账号。
///
/// 远程模式下这一步是「让电脑采样，再把结果拉回来」。
/// 只读取当前视图，不触发任何网络补拉。
///
/// 后台事件（例如余额自动刷新完成的 `ph://changed`）只需要重拉界面状态；
/// 如果走 `bootstrap` 会顺手触发 `kick_usage_refresh`，把明细刷新间隔绑死到
/// 余额刷新频率上（D63）。
#[tauri::command]
pub async fn current_state(state: State<'_, SharedState>) -> Result<StateView, String> {
    let settings = {
        let engine = state.engine.lock().await;
        engine.settings().clone()
    };
    let local = {
        let engine = state.engine.lock().await;
        build_state(&engine)
    };
    if settings.mode == AppMode::Remote {
        return Ok(remote_state(state.inner(), settings, local).await);
    }
    Ok(local)
}

#[tauri::command]
pub async fn refresh_all(
    app: AppHandle,
    state: State<'_, SharedState>,
) -> Result<StateView, String> {
    // 手动刷新把明细缓存也强制更新一次：用户点了刷新，就该看到最新的消耗。
    ops::log(&app, "手动刷新：开始更新全部余额与明细");
    let result = run_refresh_impl(Some(&app), state.inner(), true).await;
    match &result {
        Ok(v) => ops::log(&app, format!("手动刷新：完成（{} 个账号）", v.accounts.len())),
        Err(e) => ops::log(&app, format!("手动刷新：失败（{e}）")),
    }
    result
}

/// 供后台余额自动刷新调用：只重新采样余额，不拉明细、不清明细行缓存（D63）。
pub async fn run_balance_refresh_inner(app: &AppHandle) -> Result<StateView, String> {
    let state = app.state::<SharedState>();
    let settings = {
        let engine = state.engine.lock().await;
        engine.settings().clone()
    };
    if settings.mode == AppMode::Remote {
        let local = {
            let engine = state.engine.lock().await;
            build_state(&engine)
        };
        {
            let client = state.client.lock().await;
            if client.is_paired() {
                client.refresh().await.map_err(|e| e.user_message())?;
            }
        }
        return Ok(remote_state(state.inner(), settings, local).await);
    }
    {
        let mut engine = state.engine.lock().await;
        let _ = engine.snapshot_all().await;
    }
    let engine = state.engine.lock().await;
    Ok(build_state(&engine))
}

/// 供后台明细自动刷新调用：只拉官方明细，不重采余额（D63）。
/// 返回实际写入数据的账号数；0 表示没有活可干。
pub async fn run_usage_refresh_inner(app: &AppHandle) -> Result<usize, String> {
    let state = app.state::<SharedState>();
    let plans = {
        let mut engine = state.engine.lock().await;
        if engine.settings().mode == AppMode::Remote {
            return Ok(0);
        }
        let plans = engine.plan_refresh_usage_all(30, 0);
        if !plans.is_empty() {
            engine.clear_usage_rows();
        }
        plans
    };
    let mut applied = 0;
    for batch in plans.chunks(2) {
        let results = ph_engine::Engine::fetch_backfill_batch(batch).await;
        let mut engine = state.engine.lock().await;
        for result in results {
            if engine.apply_backfill_account(result) {
                applied += 1;
            }
        }
    }
    Ok(applied)
}

async fn run_refresh_impl(
    app: Option<&AppHandle>,
    state: &SharedState,
    force_usage: bool,
) -> Result<StateView, String> {
    let (settings, local) = {
        let engine = state.engine.lock().await;
        (engine.settings().clone(), build_state(&engine))
    };
    if settings.mode == AppMode::Remote {
        {
            let client = state.client.lock().await;
            if client.is_paired() {
                client.refresh().await.map_err(|e| e.user_message())?;
            }
        }
        return Ok(remote_state(state, settings, local).await);
    }
    // 采样仍在锁内（每个账号一次余额请求）；明细聚合成任务后在锁外拉取，
    // 避免用户点刷新时整个界面被网络 IO 卡住。
    let plans = {
        let mut engine = state.engine.lock().await;
        let (_snaps, _errs) = engine.snapshot_all().await;
        // 余额刚更新，旧明细行不再可信；清掉后明细页会通过事件静默重取。
        engine.clear_usage_rows();
        engine.plan_refresh_usage_all(30, if force_usage { 0 } else { 600 })
    };
    for batch in plans.chunks(2) {
        let results = ph_engine::Engine::fetch_backfill_batch(batch).await;
        let mut engine = state.engine.lock().await;
        for result in results {
            engine.apply_backfill_account(result);
        }
    }
    let engine = state.engine.lock().await;
    if let Some(app) = app {
        let _ = app.emit("ph://usage-refreshed", ());
    }
    Ok(build_state(&engine))
}

// ------------------------------------------------------------------ 趋势

/// 把前端传来的平台串解析成枚举；空串与 None 都表示「全部平台」。
fn parse_vendor_filter(vendor: Option<String>) -> Result<Option<Vendor>, String> {
    match vendor.as_deref().map(str::trim) {
        None | Some("") => Ok(None),
        Some(id) => Vendor::parse(id)
            .map(Some)
            .ok_or_else(|| format!("不认识的平台：{id}")),
    }
}

/// 指定平台（`None` 为全部）与日期区间的每日积分序列。
///
/// 趋势页的「本月每日」也走这一个命令：`from` 给该月 1 号、`days` 给该月天数即可。
///
/// 先用现有缓存/本机记录立刻返回（秒开），缺官方明细的日期在后台补拉，
/// 补完发 `ph://usage-backfill` 让界面重绘。
#[tauri::command]
pub async fn credit_days(
    app: AppHandle,
    state: State<'_, SharedState>,
    vendor: Option<String>,
    from: String,
    days: i64,
) -> Result<Vec<ph_engine::DayPoint>, String> {
    remote_guard(state.inner()).await?;
    let vendor = parse_vendor_filter(vendor)?;
    let start = chrono::NaiveDate::parse_from_str(&from, "%Y-%m-%d")
        .map_err(|_| format!("日期格式应为 YYYY-MM-DD：{from}"))?;
    let span = days.clamp(1, 400);
    let end = start + chrono::Duration::days(span - 1);
    let engine = state.engine.lock().await;
    let rows = engine.series(vendor, start, end);
    drop(engine);
    spawn_usage_backfill(&app, vendor, start, end);
    Ok(rows)
}

/// 指定平台（`None` 为全部）第一条官方积分变化的日期。
///
/// 统计页用它决定曲线起点；没有官方数据时返回 null。
#[tauri::command]
pub async fn credit_first_change(
    app: AppHandle,
    state: State<'_, SharedState>,
    vendor: Option<String>,
) -> Result<Option<String>, String> {
    use chrono::Datelike;

    remote_guard(state.inner()).await?;
    let vendor = parse_vendor_filter(vendor)?;
    let first = {
        let engine = state.engine.lock().await;
        engine.first_flow_date(vendor)
    };
    // 还没有任何官方数据时，顺手补拉当前年份：否则统计页会一直空着，
    // 因为没有起点就不会触发 credit_days 的按需补拉。
    if first.is_none() {
        let today = chrono::Local::now().date_naive();
        let start = chrono::NaiveDate::from_ymd_opt(today.year(), 1, 1)
            .unwrap_or(today - chrono::Duration::days(365));
        spawn_usage_backfill(&app, vendor, start, today);
    }
    Ok(first.map(|d| d.format("%Y-%m-%d").to_string()))
}

/// 某一年 1~12 月的三项汇总（口径见 `Engine::monthly_series_of_year`）。
///
/// 固定返回 12 条：没采样的月 `days == 0`，由前端决定断线还是空状态。
#[tauri::command]
pub async fn credit_year_months(
    app: AppHandle,
    state: State<'_, SharedState>,
    vendor: Option<String>,
    year: i32,
) -> Result<Vec<ph_engine::MonthPoint>, String> {
    remote_guard(state.inner()).await?;
    let vendor = parse_vendor_filter(vendor)?;
    // 越界年份不必查库：时间戳范围之外只会得到一堆空月份，直接说清楚更好。
    if !(2000..=2100).contains(&year) {
        return Err(format!("年份应落在 2000–2100 之间：{year}"));
    }
    let engine = state.engine.lock().await;
    let rows = engine.monthly_series_of_year(vendor, year);
    drop(engine);
    let start = chrono::NaiveDate::from_ymd_opt(year, 1, 1)
        .ok_or_else(|| format!("年份不合法：{year}"))?;
    let end = chrono::NaiveDate::from_ymd_opt(year, 12, 31)
        .ok_or_else(|| format!("年份不合法：{year}"))?;
    spawn_usage_backfill(&app, vendor, start, end);
    Ok(rows)
}

/// 统计页的作用域入参（整体传一个结构体）。
///
/// `account_id` 落 snake_case：Tauri 默认会把命令参数名转成 camelCase，
/// 用结构体整体传 `scope` 就不存在这个歧义。
#[derive(Debug, Clone, Deserialize)]
pub struct ScopeInput {
    #[serde(default)]
    pub vendor: Option<String>,
    #[serde(default)]
    pub account_id: Option<String>,
}

/// 把前端传的作用域解析成引擎口径。
///
/// 账号只认全局唯一的 `Account.id`（不按 label 模糊匹配）；不存在与平台矛盾
/// 都在这里报错，文案与契约 §3 一致。
fn resolve_scope(
    engine: &ph_engine::Engine,
    scope: ScopeInput,
) -> Result<ph_engine::TrendScope, String> {
    let vendor = parse_vendor_filter(scope.vendor)?;
    let account_id = match scope.account_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        None => None,
        Some(id) => {
            let account = engine
                .accounts()
                .iter()
                .find(|a| a.id == id)
                .ok_or_else(|| format!("账号不存在：{id}"))?;
            if let Some(v) = vendor {
                if account.vendor != v {
                    return Err(format!("账号 {id} 不属于平台 {}", v.id()));
                }
            }
            Some(id.to_string())
        }
    };
    Ok(ph_engine::TrendScope { vendor, account_id })
}

/// 统计页月度序列：作用域内该月逐日（本月到今天为止）。
///
/// 先用缓存秒开，缺的官方明细在后台按作用域补拉，补完发 `ph://usage-backfill`
/// （事件里带 `account_id`，前端据此决定重绘哪张图）。
#[tauri::command]
pub async fn credit_scope_days(
    app: AppHandle,
    state: State<'_, SharedState>,
    scope: ScopeInput,
    year: i32,
    month: u32,
) -> Result<ph_engine::CreditSeries, String> {
    remote_guard(state.inner()).await?;
    if !(2000..=2100).contains(&year) {
        return Err(format!("年份应落在 2000–2100 之间：{year}"));
    }
    if !(1..=12).contains(&month) {
        return Err(format!("月份应落在 1–12 之间：{month}"));
    }

    let (scope, series) = {
        let engine = state.engine.lock().await;
        let scope = resolve_scope(&engine, scope)?;
        let series = engine.credit_points_days(&scope, year, month);
        (scope, series)
    };

    // 补拉区间：本月 1 号到月末（未来日期由规划层截到今天）。
    if let (Some(start), Some(end)) = (
        chrono::NaiveDate::from_ymd_opt(year, month, 1),
        month_end(year, month),
    ) {
        // 用户正在看的这个月必须补拉，不看证据。
        spawn_usage_backfill_for(&app, &scope, start, end, Some(start));
    }
    Ok(series)
}

/// 统计页年度序列：固定 12 个点，口径见 `Engine::credit_points_months`。
///
/// 未来年不报错，返回 12 个三线全 `None` 的占位点。
#[tauri::command]
pub async fn credit_scope_months(
    app: AppHandle,
    state: State<'_, SharedState>,
    scope: ScopeInput,
    year: i32,
) -> Result<ph_engine::CreditSeries, String> {
    remote_guard(state.inner()).await?;
    if !(2000..=2100).contains(&year) {
        return Err(format!("年份应落在 2000–2100 之间：{year}"));
    }

    let (scope, series) = {
        let engine = state.engine.lock().await;
        let scope = resolve_scope(&engine, scope)?;
        let series = engine.credit_points_months(&scope, year);
        (scope, series)
    };

    if let (Some(start), Some(end)) = (
        chrono::NaiveDate::from_ymd_opt(year, 1, 1),
        chrono::NaiveDate::from_ymd_opt(year, 12, 31),
    ) {
        // 年度图一屏 12 个月，没有「正在看的那一个月」可强制，仍按证据补拉。
        spawn_usage_backfill_for(&app, &scope, start, end, None);
    }
    Ok(series)
}

/// 统计页两张图一次取：同一年只扫一遍，跨年退化为两次扫描（契约 §5）。
///
/// `month_year` 是月度光标的年份（可翻到别的年份），`year` 是年度图的年份。
/// 两条旧命令保留给老客户端，内部同样走引擎的合并入口。
///
/// `backfill_pending` 回答「聚焦月份的后台补拉会不会真的发生」：界面拿到空信封
/// 时据此显示「正在加载」，而不是先下「该时段还没有官方明细」的结论。
#[derive(Serialize)]
pub struct CreditScopeBothView {
    days: ph_engine::CreditSeries,
    months: ph_engine::CreditSeries,
    backfill_pending: bool,
}

#[tauri::command]
pub async fn credit_scope_both(
    app: AppHandle,
    state: State<'_, SharedState>,
    scope: ScopeInput,
    month_year: i32,
    month: u32,
    year: i32,
) -> Result<CreditScopeBothView, String> {
    remote_guard(state.inner()).await?;
    if !(2000..=2100).contains(&month_year) {
        return Err(format!("年份应落在 2000–2100 之间：{month_year}"));
    }
    if !(1..=12).contains(&month) {
        return Err(format!("月份应落在 1–12 之间：{month}"));
    }
    if !(2000..=2100).contains(&year) {
        return Err(format!("年份应落在 2000–2100 之间：{year}"));
    }

    let (scope, both, backfill_pending) = {
        let engine = state.engine.lock().await;
        let scope = resolve_scope(&engine, scope)?;
        let both = engine.credit_scope_both(&scope, month_year, month, year);
        // 必须在下面 spawn 规划之前问：规划会把该月标进 5 分钟节流表，
        // 之后再问就永远是 false，界面会退回「没有明细」。
        let today = chrono::Local::now().date_naive();
        let focus = chrono::NaiveDate::from_ymd_opt(month_year, month, 1).unwrap_or(today);
        let pending = engine.usage_backfill_pending(&scope, focus, today);
        (scope, both, pending)
    };

    // 补拉：同一年时年度窗口已含该月，只规划一次；跨年两个窗口各补一次。
    if let (Some(month_start), Some(month_end_day), Some(year_start), Some(year_end)) = (
        chrono::NaiveDate::from_ymd_opt(month_year, month, 1),
        month_end(month_year, month),
        chrono::NaiveDate::from_ymd_opt(year, 1, 1),
        chrono::NaiveDate::from_ymd_opt(year, 12, 31),
    ) {
        if month_year == year {
            // 用户正在看的那个月必须补拉（证据只说明本地见过，不说明平台没有）。
            spawn_usage_backfill_for(&app, &scope, year_start, year_end, Some(month_start));
        } else {
            spawn_usage_backfill_for(&app, &scope, month_start, month_end_day, Some(month_start));
            spawn_usage_backfill_for(&app, &scope, year_start, year_end, None);
        }
    }
    Ok(CreditScopeBothView {
        days: both.days,
        months: both.months,
        backfill_pending,
    })
}

/// 某月最后一天（补拉区间要按整月切，超出今天的部分由规划层截断）。
fn month_end(year: i32, month: u32) -> Option<chrono::NaiveDate> {
    let (next_year, next_month) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    chrono::NaiveDate::from_ymd_opt(next_year, next_month, 1)
        .map(|d| d - chrono::Duration::days(1))
}

/// 后台补拉**某个作用域**需要的官方明细，完成后通知界面重绘。
///
/// 与旧 `spawn_usage_backfill` 的差别只有两点：按作用域规划（账号作用域只补
/// 该账号），以及事件里带上 `account_id`。旧命令仍走旧函数，行为不变。
fn spawn_usage_backfill_for(
    app: &AppHandle,
    scope: &ph_engine::TrendScope,
    from: chrono::NaiveDate,
    to: chrono::NaiveDate,
    focus: Option<chrono::NaiveDate>,
) {
    let app = app.clone();
    let scope = scope.clone();
    tauri::async_runtime::spawn(async move {
        let state = app.state::<SharedState>();
        // 持锁只做任务规划；网络请求在锁外，不会卡住统计图与明细页。
        let plans = {
            let mut engine = state.engine.lock().await;
            engine.plan_usage_backfill_for(&scope, from, to, focus)
        };
        if plans.is_empty() {
            return;
        }
        for batch in plans.chunks(2) {
            let results = ph_engine::Engine::fetch_backfill_batch(batch).await;
            let mut engine = state.engine.lock().await;
            for result in results {
                engine.apply_backfill_account(result);
            }
        }
        // 不论有没有账号真的补到数据，都要发这条「结束」事件：
        // 统计页靠它撤掉「正在加载」，拉取失败时也不能把界面卡在加载态。
        let _ = app.emit(
            "ph://usage-backfill",
            UsageBackfillEvent {
                vendor: scope.vendor.map(|v| v.id().to_string()),
                account_id: scope.account_id.clone(),
                from: from.format("%Y-%m-%d").to_string(),
                to: to.format("%Y-%m-%d").to_string(),
            },
        );
    });
}

/// 后台补拉统计所需的官方明细，完成后通知界面重绘。
///
/// 必须异步：统计页要先按缓存秒开，不能等平台接口。
/// 补拉完成事件：带上平台与区间，界面据此只重绘受影响的图。
#[derive(Clone, Serialize)]
struct UsageBackfillEvent {
    vendor: Option<String>,
    /// 账号作用域补拉时才有值；前端按 `(vendor, account_id)` 判断是否重绘。
    /// 没有就是 `null`（不用 skip——前端按 `=== null` 判断，字段缺失会变成 undefined）。
    account_id: Option<String>,
    from: String,
    to: String,
}

fn spawn_usage_backfill(
    app: &AppHandle,
    vendor: Option<Vendor>,
    from: chrono::NaiveDate,
    to: chrono::NaiveDate,
) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = app.state::<SharedState>();
        // 持锁只做任务规划；网络请求在锁外，不会卡住统计图与明细页。
        let plans = {
            let mut engine = state.engine.lock().await;
            engine.plan_usage_backfill(vendor, from, to, None)
        };
        if plans.is_empty() {
            return;
        }
        let mut applied = false;
        for batch in plans.chunks(2) {
            let results = ph_engine::Engine::fetch_backfill_batch(batch).await;
            let mut engine = state.engine.lock().await;
            for result in results {
                applied |= engine.apply_backfill_account(result);
            }
        }
        if applied {
            let _ = app.emit(
                "ph://usage-backfill",
                UsageBackfillEvent {
                    vendor: vendor.map(|v| v.id().to_string()),
                    account_id: None,
                    from: from.format("%Y-%m-%d").to_string(),
                    to: to.format("%Y-%m-%d").to_string(),
                },
            );
        }
    });
}

/// 某账号的积分明细：只返回官方数据。
///
/// 未登录网页或接口失败时返回空列表并带 `note`；不再用本机签到兜底。
/// `page` / `page_size` 只翻官方流水（消耗 + 官方发放）。
#[tauri::command]
pub async fn usage_detail(
    state: State<'_, SharedState>,
    account_id: String,
    from: String,
    to: String,
    page: Option<u32>,
    page_size: Option<u32>,
    force: Option<bool>,
) -> Result<ph_core::UsagePage, String> {
    remote_guard(state.inner()).await?;
    let from = chrono::NaiveDate::parse_from_str(&from, "%Y-%m-%d")
        .map_err(|_| format!("开始日期格式应为 YYYY-MM-DD：{from}"))?;
    let to = chrono::NaiveDate::parse_from_str(&to, "%Y-%m-%d")
        .map_err(|_| format!("结束日期格式应为 YYYY-MM-DD：{to}"))?;
    if to < from {
        return Err("结束日期不能早于开始日期".into());
    }
    if (to - from).num_days() >= 30 {
        return Err("单次最多查看 30 天".into());
    }
    // 三段式：持锁准备 → 锁外拉取 → 持锁写回。
    // 切换账号时上一个慢请求不再占着引擎锁，WorkBuddy/Trae 之间可以立即切换。
    let plan = {
        let engine = state.engine.lock().await;
        engine
            .plan_usage_detail(
                &account_id,
                from,
                to,
                page.unwrap_or(1),
                page_size.unwrap_or(10),
                force.unwrap_or(false),
            )
            .map_err(|e| e.user_message())?
    };
    let fetched = ph_engine::Engine::fetch_usage_detail(&plan).await;
    let mut engine = state.engine.lock().await;
    engine
        .apply_usage_detail(plan, fetched)
        .map_err(|e| e.user_message())
}

// ------------------------------------------------------------------ 签到

#[tauri::command]
pub async fn checkin(
    app: AppHandle,
    ids: Option<Vec<String>>,
) -> Result<Vec<OutcomeView>, String> {
    let start = match &ids {
        Some(list) if !list.is_empty() => format!("手动签到：{} 个账号", list.len()),
        _ => "手动一键签到".into(),
    };
    ops::log(&app, start);
    run_checkin_inner(&app, ids).await
}

/// 供托盘菜单与命令共用的签到执行体（含通知）。
pub async fn run_checkin_inner(
    app: &AppHandle,
    ids: Option<Vec<String>>,
) -> Result<Vec<OutcomeView>, String> {
    let state = app.state::<SharedState>();
    let mode = {
        let engine = state.engine.lock().await;
        engine.settings().mode
    };
    // 远程模式：本机没有凭据，只能请求电脑执行。
    if mode == AppMode::Remote {
        let results = {
            let client = state.client.lock().await;
            client.checkin(ids).await.map_err(|e| e.user_message())?
        };
        ops::log(app, format!("签到完成（远程）：{} 个账号", results.len()));
        let _ = app.emit("ph://changed", ());
        return Ok(results
            .into_iter()
            .map(|r| OutcomeView {
                account_id: String::new(),
                label: r.label,
                status: r.status,
                status_text: r.status_text,
                message: "已由电脑执行".into(),
                credit: None,
            })
            .collect());
    }
    let mut engine = state.engine.lock().await;
    let settings = engine.settings().clone();

    let raw = match ids {
        Some(list) if !list.is_empty() => {
            let mut out = Vec::new();
            for id in list {
                out.push(engine.checkin_one(&id).await);
            }
            out.into_iter().map(|r| r.map_err(|e| e.user_message())).collect::<Vec<_>>()
        }
        _ => engine
            .checkin_all()
            .await
            .into_iter()
            .map(Ok)
            .collect::<Vec<_>>(),
    };

    let mut views = Vec::new();
    let mut claimed = 0;
    let mut already = 0;
    let mut failed = 0;
    // 失败通知按「账号 + 自然日」去重：当天第一次失败才弹系统通知，
    // 后续失败只在总览页的「今日签到异常」里提示，避免每分钟刷屏。
    let mut notify_failure = false;
    for r in raw {
        match r {
            Ok(o) => {
                let label = engine
                    .find(&o.account_id)
                    .map(|a| a.label.clone())
                    .unwrap_or_else(|| o.account_id.clone());
                match o.status {
                    ph_core::CheckinStatus::Claimed => claimed += 1,
                    ph_core::CheckinStatus::AlreadyDone => already += 1,
                    ph_core::CheckinStatus::NotEligible => {}
                    _ => {
                        failed += 1;
                        if engine.mark_failure_notice(&o.account_id) {
                            notify_failure = true;
                        }
                    }
                }
                views.push(OutcomeView {
                    account_id: o.account_id,
                    label,
                    status: format!("{:?}", o.status).to_lowercase(),
                    status_text: o.status.label().to_string(),
                    message: o.message,
                    credit: o.credit,
                });
            }
            Err(msg) => {
                failed += 1;
                // 没有账号 id 的程序性错误无法按账号去重，直接提示一次。
                notify_failure = true;
                views.push(OutcomeView {
                    account_id: String::new(),
                    label: "未知账号".into(),
                    status: "failed".into(),
                    status_text: "失败".into(),
                    message: msg,
                    credit: None,
                });
            }
        }
    }
    drop(engine);

    // 系统通知：签到是后台行为，不给反馈用户会以为没跑。
    let travel_acted = views
        .iter()
        .filter(|v| {
            v.message.contains("派猫猫：已派出")
                || v.message.contains("派猫猫：已领取")
                || v.message.contains("派猫猫：已补领")
        })
        .count();
    let should_notify = checkin_notice_wanted(
        claimed,
        travel_acted,
        failed,
        notify_failure,
        settings.notify_on_checkin,
        settings.notify_on_failure,
    );
    if should_notify {
        use tauri_plugin_notification::NotificationExt;
        let body = format!(
            "新领 {claimed} 个 · 已签 {already} 个{}{}",
            if travel_acted > 0 {
                format!(" · 派猫猫 {travel_acted} 个")
            } else {
                String::new()
            },
            if failed > 0 {
                format!(" · 失败 {failed} 个")
            } else {
                String::new()
            }
        );
        let _ = app
            .notification()
            .builder()
            .title("积分枢纽 · 签到完成")
            .body(body)
            .show();
    }

    if !views.is_empty() {
        let mut summary = format!("签到完成：新领 {claimed} · 已签 {already}");
        if travel_acted > 0 {
            summary.push_str(&format!(" · 派猫猫 {travel_acted}"));
        }
        if failed > 0 {
            summary.push_str(&format!(" · 失败 {failed}"));
        }
        ops::log(app, summary);
    }

    Ok(views)
}

/// 这一轮签到要不要弹系统通知。
///
/// 只有「真的发生了事」才打扰用户：新领到积分、派/领了猫猫、或者有失败。
/// 全部already（今天早就签完）不弹——常驻调度会在一天里反复跑，
/// 每轮都弹一条「新领 0 个」就是刷屏，用户看到的就是「一启动就弹签到完成」。
fn checkin_notice_wanted(
    claimed: usize,
    travel_acted: usize,
    failed: usize,
    notify_failure: bool,
    notify_on_checkin: bool,
    notify_on_failure: bool,
) -> bool {
    if failed > 0 {
        return notify_on_failure && notify_failure;
    }
    notify_on_checkin && (claimed > 0 || travel_acted > 0)
}

// ------------------------------------------------------------------ 派猫猫

#[tauri::command]
pub async fn travel(
    app: AppHandle,
    state: State<'_, SharedState>,
    id: String,
    action: Option<String>,
    location: Option<u32>,
) -> Result<String, String> {
    let act = match action.as_deref().unwrap_or("auto") {
        "status" => TravelAction::Status,
        "claim" => TravelAction::ClaimOnly,
        "depart" => TravelAction::DepartOnly,
        _ => TravelAction::Auto,
    };
    let mode = {
        let engine = state.engine.lock().await;
        engine.settings().mode
    };
    if mode == AppMode::Remote {
        let client = state.client.lock().await;
        let result = client.travel(&id).await.map_err(|e| e.user_message());
        match &result {
            Ok(msg) => ops::log(&app, format!("派猫猫：{msg}")),
            Err(e) => ops::log(&app, format!("派猫猫：失败（{e}）")),
        }
        return result;
    }
    let mut engine = state.engine.lock().await;
    let label = engine
        .accounts()
        .iter()
        .find(|a| a.id == id)
        .map(|a| a.label.clone())
        .unwrap_or_else(|| id.clone());
    let snap = match engine.travel_one(&id, act, location).await {
        Ok(s) => s,
        Err(e) => {
            let msg = e.user_message();
            ops::log(&app, format!("派猫猫「{label}」：失败（{msg}）"));
            return Err(msg);
        }
    };
    let msg = format!(
        "{} {}{}",
        snap.state.label(),
        snap.location.unwrap_or_default(),
        snap.note
            .map(|n| format!("（{n}）"))
            .unwrap_or_default()
    );
    ops::log(&app, format!("派猫猫「{label}」：{msg}"));
    Ok(msg)
}

// ------------------------------------------------------------------ 账号

// ------------------------------------------------------------------ 本机导入

#[derive(Serialize)]
pub struct LocalImportView {
    pub vendor: String,
    pub display: String,
    pub available: bool,
    /// 登录态已找到，但读取它需要用户允许一次额外的本地操作。
    pub needs_key: bool,
    pub detail: String,
}

/// 扫描本机客户端登录态（只读、不联网）。手机端恒为空列表。
#[tauri::command]
pub async fn local_import_scan(
    state: State<'_, SharedState>,
) -> Result<Vec<LocalImportView>, String> {
    remote_guard(state.inner()).await?;
    Ok(ph_providers::local_import::scan()
        .into_iter()
        .map(|s| LocalImportView {
            vendor: s.vendor.id().to_string(),
            display: s.vendor.display().to_string(),
            available: s.available,
            needs_key: s.needs_key,
            detail: s.detail,
        })
        .collect())
}

/// 读取本机客户端登录态并导入：先联网验证余额，通过后才落库。
#[tauri::command]
pub async fn local_import(
    app: AppHandle,
    state: State<'_, SharedState>,
    vendor: String,
    allow_key_fetch: Option<bool>,
) -> Result<String, String> {
    remote_guard(state.inner()).await?;
    let v = Vendor::parse(&vendor).ok_or_else(|| format!("不认识的平台：{vendor}"))?;
    let found = ph_providers::local_import::import(v, allow_key_fetch.unwrap_or(false))
        .map_err(|e| e.user_message())?;
    // 昵称优先用登录态里自带的（WorkBuddy 的 account.nickname、Trae 的 auth 字段）；
    // 没有再去问平台（Qoder 走 userinfo）。拿不到不是错误。
    let nickname = match found.nickname.clone() {
        Some(name) => Some(name),
        None => provider_for(v)
            .nickname(&found.credential)
            .await
            .ok()
            .flatten(),
    };

    // 同一账号再次本机导入：先问用户这次要不要用新登录信息覆盖旧的。
    if let Some(existing) =
        existing_same_account(state.inner(), v, found.credential.platform_uid.as_deref()).await
    {
        if !ask_reimport(&app, v, &existing.label).await {
            let msg = format!("已保留「{}」原来的登录信息", existing.label);
            ops::log(&app, format!("本机导入：{msg}"));
            let _ = app.emit("ph://login", &msg);
            return Ok(msg);
        }
    }

    let (label, snap, updated, merged) = {
        let mut engine = state.engine.lock().await;
        let base = format!("{} 本机", v.display());
        let label = unique_label(&engine, v, &base);
        let (acc, snap, updated, merged) = engine
            .upsert_account_verified(v, label, found.credential)
            .await
            .map_err(|e| e.user_message())?;
        // 落库后再写元信息：昵称会替换掉「平台 本机」这种默认名，
        // 但用户手动改过的名字不动。
        engine
            .apply_identity_meta(&acc.id, nickname, "local")
            .map_err(|e| e.user_message())?;
        let label = engine
            .accounts()
            .iter()
            .find(|a| a.id == acc.id)
            .map(|a| a.label.clone())
            .unwrap_or(acc.label);
        (label, snap, updated, merged)
    };

    let bal = snap
        .balance
        .map(|b| b.to_string())
        .unwrap_or_else(|| "未知".into());
    let done = match snap.checked_in_today {
        Some(true) => "，已签到",
        Some(false) => "，今日待签",
        None => "",
    };
    let message = if updated {
        let tail = if merged > 0 {
            format!("，并合并了 {merged} 条重复记录")
        } else {
            String::new()
        };
        format!("该账号已存在，已用本机登录态更新「{label}」{tail}：余额 {bal}{done}")
    } else {
        format!("已从本机导入「{label}」：余额 {bal}{done}")
    };
    let _ = app.emit("ph://login", &message);
    let _ = app.emit("ph://changed", ());
    ops::log(&app, format!("本机导入：{message}"));
    Ok(message)
}

#[tauri::command]
pub async fn remove_account(
    app: AppHandle,
    state: State<'_, SharedState>,
    id: String,
) -> Result<(), String> {
    remote_guard(state.inner()).await?;
    let label = {
        let mut engine = state.engine.lock().await;
        let label = engine
            .accounts()
            .iter()
            .find(|a| a.id == id)
            .map(|a| a.label.clone())
            .unwrap_or_else(|| id.clone());
        engine.remove_account(&id).map_err(|e| e.user_message())?;
        label
    };
    ops::log(&app, format!("删除账号：「{label}」"));
    Ok(())
}

/// 改账号名。改过之后重复导入不会用平台昵称覆盖它。
#[tauri::command]
pub async fn rename_account(
    app: AppHandle,
    state: State<'_, SharedState>,
    id: String,
    label: String,
) -> Result<String, String> {
    remote_guard(state.inner()).await?;
    let (old, renamed) = {
        let mut engine = state.engine.lock().await;
        let old = engine
            .accounts()
            .iter()
            .find(|a| a.id == id)
            .map(|a| a.label.clone())
            .unwrap_or_else(|| id.clone());
        let renamed = engine
            .rename_account(&id, &label)
            .map_err(|e| e.user_message())?;
        (old, renamed)
    };
    ops::log(&app, format!("重命名账号：「{old}」→「{}」", renamed.label));
    let _ = app.emit("ph://changed", ());
    Ok(renamed.label)
}

#[tauri::command]
pub async fn set_account_enabled(
    app: AppHandle,
    state: State<'_, SharedState>,
    id: String,
    enabled: bool,
) -> Result<(), String> {
    remote_guard(state.inner()).await?;
    let mut engine = state.engine.lock().await;
    let label = engine
        .accounts()
        .iter()
        .find(|a| a.id == id)
        .map(|a| a.label.clone())
        .unwrap_or_else(|| id.clone());
    engine
        .set_account_enabled(&id, enabled)
        .map_err(|e| e.user_message())?;
    drop(engine);
    ops::log(
        &app,
        format!("{}账号：「{label}」", if enabled { "启用" } else { "停用" }),
    );
    Ok(())
}

// ------------------------------------------------------------------ 浏览器登录导入

/// 打开某平台的官方登录页。拿到令牌后会自动建账号并回一条 `ph://login` 事件。
///
/// Trae / Qoder / 华为云码道 / WorkBuddy 只走应用内授权窗口：一次登录同时拿到令牌
/// 与需要的网页会话，导入完就能看官方明细。**不退回系统浏览器**——退回去就又变成
/// 「导入一次、明细再登一次」。
#[tauri::command]
pub async fn browser_login(
    app: AppHandle,
    state: State<'_, SharedState>,
    vendor: String,
) -> Result<(), String> {
    remote_guard(state.inner()).await?;
    let v = Vendor::parse(&vendor).ok_or_else(|| format!("不认识的平台：{vendor}"))?;
    ops::log(&app, format!("登录：开始 {} 官方登录", v.display()));
    #[cfg(desktop)]
    if matches!(
        v,
        Vendor::TraeCn | Vendor::QoderCn | Vendor::HuaweiCodeArts | Vendor::WorkBuddy
    ) {
        return crate::auth_window::start(app, v);
    }
    crate::browser_login::start(app, v)
}

/// 重复导入时用户的选择结果。
pub enum ImportOutcome {
    /// 已按新登录信息导入（或更新），带上账号 id。
    Imported(String),
    /// 用户选择保留原来的登录信息，本次不落库。
    KeptOld,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ReimportAsk {
    request_id: String,
    vendor: String,
    display: String,
    label: String,
}

/// 等待界面回答「是否用新登录信息覆盖」的通道；一次只可能有少量并发。
static REIMPORT_WAITS: OnceLock<Mutex<HashMap<String, oneshot::Sender<bool>>>> = OnceLock::new();
static REIMPORT_SEQ: AtomicU64 = AtomicU64::new(1);

fn reimport_waits() -> &'static Mutex<HashMap<String, oneshot::Sender<bool>>> {
    REIMPORT_WAITS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 识别到同一账号时，问用户要不要用这次拿到的新登录信息覆盖旧的。
///
/// 返回 `true` = 用新的；`false` = 保留原来的。
/// 没有主窗口、超时、界面关掉，一律保留原来的——**不擅自覆盖**已有凭据。
pub(crate) async fn ask_reimport(app: &AppHandle, vendor: Vendor, label: &str) -> bool {
    // 没有可见的主窗口就没人能点按钮（例如纯命令行调试、开机隐藏），直接保留旧的。
    let Some(main) = app.get_webview_window("main") else {
        return false;
    };
    if !main.is_visible().unwrap_or(false) {
        return false;
    }
    // 授权窗口可能盖在主窗口上面：先把主窗口叫到前面，弹窗才看得见。
    // 手机上没有最小化概念，unminimize 也是桌面端专有 API。
    #[cfg(desktop)]
    let _ = main.unminimize();
    let _ = main.set_focus();
    let request_id = format!(
        "{}-{}",
        std::process::id(),
        REIMPORT_SEQ.fetch_add(1, Ordering::Relaxed)
    );
    let (tx, rx) = oneshot::channel();
    reimport_waits()
        .lock()
        .unwrap()
        .insert(request_id.clone(), tx);
    let _ = app.emit(
        "ph://reimport-confirm",
        ReimportAsk {
            request_id: request_id.clone(),
            vendor: vendor.id().to_string(),
            display: vendor.display().to_string(),
            label: label.to_string(),
        },
    );
    match tokio::time::timeout(std::time::Duration::from_secs(120), rx).await {
        Ok(Ok(use_new)) => use_new,
        _ => {
            reimport_waits().lock().unwrap().remove(&request_id);
            crate::login::logln(
                app,
                "等待「是否更新登录信息」的选择超时，已保留原来的登录信息",
            );
            false
        }
    }
}

/// 前端在确认弹窗里做出选择后调用。
#[tauri::command]
pub async fn confirm_reimport(request_id: String, use_new: bool) -> Result<(), String> {
    let Some(tx) = reimport_waits().lock().unwrap().remove(&request_id) else {
        return Err("这次确认已经失效，请重新操作".into());
    };
    let _ = tx.send(use_new);
    Ok(())
}

/// 同平台、同身份的已有账号；没有身份字段的记录先补齐再找。
async fn existing_same_account(
    state: &SharedState,
    vendor: Vendor,
    platform_uid: Option<&str>,
) -> Option<Account> {
    let uid = platform_uid?;
    let mut engine = state.engine.lock().await;
    let _ = engine.adopt_identities(vendor, uid).await;
    engine
        .accounts()
        .iter()
        .find(|a| a.vendor == vendor && a.platform_uid.as_deref() == Some(uid))
        .cloned()
}

/// 浏览器授权成功后落库：建账号 -> 立刻读一次余额验证 -> 通知界面。
///
/// 「验证」这一步是刻意的：导入成功但令牌不可用，比导入失败更让人误判。
pub async fn import_from_browser(
    app: &AppHandle,
    vendor: Vendor,
    auth: crate::login::CapturedAuth,
) -> Result<(), String> {
    let cred = crate::login::build_credential(vendor, &auth);
    import_credential(app, vendor, cred).await.map(|_| ())
}

/// 三种浏览器授权流程共用的落库入口：建账号 → 读一次余额验证 → 通知界面。
///
/// 返回 `ImportOutcome::Imported(id)` 时，应用内授权（`auth_window`）还要把同一次
/// 登录的网页会话写进这一条账号，所以必须知道落到了哪个 id 上；
/// 返回 `KeptOld` 表示识别到同一账号后用户选择保留原来的登录信息。
pub async fn import_credential(
    app: &AppHandle,
    vendor: Vendor,
    cred: ph_core::Credential,
) -> Result<ImportOutcome, String> {
    let state = app.state::<SharedState>();
    // 昵称要在凭据被 move 进 upsert 之前取。
    let nickname = provider_for(vendor).nickname(&cred).await.ok().flatten();

    // 同一账号再次授权：先问用户这次要不要用新登录信息覆盖旧的，不擅自覆盖。
    if let Some(existing) =
        existing_same_account(state.inner(), vendor, cred.platform_uid.as_deref()).await
    {
        if !ask_reimport(app, vendor, &existing.label).await {
            let msg = format!("已保留「{}」原来的登录信息", existing.label);
            ops::log(app, format!("网页登录导入：{msg}"));
            let _ = app.emit("ph://login", &msg);
            return Ok(ImportOutcome::KeptOld);
        }
    }

    let (account_id, label, updated, merged) = {
        let mut engine = state.engine.lock().await;
        // 浏览器授权拿到的是权威 user_id：先给旧的无身份记录补上，再 upsert 合并。
        if let Some(uid) = cred.platform_uid.clone() {
            let _ = engine.adopt_identities(vendor, &uid).await;
        }
        let base = format!("{} 网页", vendor.display());
        let label = unique_label(&engine, vendor, &base);
        let (acc, updated, merged) = engine
            .upsert_account(vendor, label, cred)
            .map_err(|e| e.user_message())?;
        engine
            .apply_identity_meta(&acc.id, nickname, "browser")
            .map_err(|e| e.user_message())?;
        let label = engine
            .accounts()
            .iter()
            .find(|a| a.id == acc.id)
            .map(|a| a.label.clone())
            .unwrap_or(acc.label);
        (acc.id, label, updated, merged)
    };

    let message = {
        let mut engine = state.engine.lock().await;
        let verb = if updated { "已更新" } else { "已导入" };
        match engine.snapshot_one(&account_id).await {
            Ok(s) => {
                let bal = s
                    .balance
                    .map(|b| b.to_string())
                    .unwrap_or_else(|| "未知".into());
                let done = match s.checked_in_today {
                    Some(true) => "，已签到",
                    Some(false) => "，今日待签",
                    None => "",
                };
                if updated {
                    let tail = if merged > 0 {
                        format!("，并合并了 {merged} 条重复记录")
                    } else {
                        String::new()
                    };
                    format!("该账号已存在，{verb}凭据「{label}」{tail}：余额 {bal}{done}")
                } else {
                    format!("{verb}「{label}」：余额 {bal}{done}")
                }
            }
            Err(e) => format!("{verb}「{label}」，但读取余额失败：{}", e.user_message()),
        }
    };

    let _ = app.emit("ph://login", &message);
    let _ = app.emit("ph://changed", ());
    ops::log(app, format!("网页登录导入：{message}"));
    Ok(ImportOutcome::Imported(account_id))
}

/// 同平台重名会让引擎拒绝新增，所以导入时自动编号。
fn unique_label(engine: &ph_engine::Engine, vendor: Vendor, base: &str) -> String {
    let used: Vec<&str> = engine
        .accounts()
        .iter()
        .filter(|a| a.vendor == vendor)
        .map(|a| a.label.as_str())
        .collect();
    if !used.contains(&base) {
        return base.to_string();
    }
    for n in 2..100 {
        let cand = format!("{base} {n}");
        if !used.iter().any(|l| *l == cand) {
            return cand;
        }
    }
    format!("{base} {}", chrono::Local::now().timestamp())
}

// ------------------------------------------------------------------ 局域网

/// 手机访问面板要的信息：地址、配对码、还剩多久。
#[derive(Serialize)]
pub struct LanInfo {
    /// 设置里的总开关。
    pub enabled: bool,
    /// 服务是否真的在跑（端口被占用时会启动失败）。
    pub running: bool,
    pub url: Option<String>,
    pub port: u16,
    pub code: Option<String>,
    /// 配对码剩余有效秒数。
    pub code_left_secs: u64,
    pub allow_checkin: bool,
}

#[tauri::command]
pub async fn lan_info(state: State<'_, SharedState>) -> Result<LanInfo, String> {
    use std::sync::atomic::Ordering;

    let (enabled, port) = (
        state.sync_enabled.load(Ordering::Relaxed),
        state.sync_port.load(Ordering::Relaxed),
    );
    let allow_checkin = {
        let engine = state.engine.lock().await;
        engine.settings().sync.allow_remote_checkin
    };

    // 配对码只在服务真的起来之后才有意义
    let ctx = state
        .lan
        .lock()
        .ok()
        .and_then(|slot| slot.as_ref().map(|c| (c.current_code(), c.code_left_secs(), c.port)));

    Ok(match ctx {
        Some((code, left, real_port)) => LanInfo {
            enabled,
            running: true,
            url: crate::lan::lan_ip().map(|ip| format!("http://{ip}:{real_port}")),
            port: real_port,
            code: Some(code),
            code_left_secs: left,
            allow_checkin,
        },
        None => LanInfo {
            enabled,
            running: false,
            url: None,
            port,
            code: None,
            code_left_secs: 0,
            allow_checkin,
        },
    })
}

// ------------------------------------------------------------------ 远程模式（安卓连电脑）

#[tauri::command]
pub async fn client_status(state: State<'_, SharedState>) -> Result<ClientStatusView, String> {
    let mode = {
        let engine = state.engine.lock().await;
        engine.settings().mode
    };
    let client = state.client.lock().await;
    let cfg = client.config().cloned();
    Ok(ClientStatusView {
        mode: mode_str(mode).to_string(),
        paired: client.is_paired(),
        base_url: cfg.as_ref().map(|c| c.base_url.clone()),
        server_name: cfg.as_ref().map(|c| c.server_name.clone()),
        device_id: cfg.as_ref().map(|c| c.device_id.clone()),
    })
}

async fn set_mode(state: &SharedState, mode: AppMode) -> Result<(), String> {
    let mut engine = state.engine.lock().await;
    let mut s = engine.settings().clone();
    s.mode = mode;
    engine.update_settings(s).map_err(|e| e.user_message())
}

#[tauri::command]
pub async fn client_pair(
    app: AppHandle,
    state: State<'_, SharedState>,
    base_url: String,
    code: String,
) -> Result<ClientStatusView, String> {
    {
        let mut client = state.client.lock().await;
        client
            .pair(&base_url, &code)
            .await
            .map_err(|e| e.user_message())?;
    }
    set_mode(state.inner(), AppMode::Remote).await?;
    let _ = app.emit("ph://changed", ());
    client_status(state).await
}

#[tauri::command]
pub async fn client_unpair(
    app: AppHandle,
    state: State<'_, SharedState>,
) -> Result<ClientStatusView, String> {
    {
        let mut client = state.client.lock().await;
        client.unpair().map_err(|e| e.user_message())?;
    }
    set_mode(state.inner(), AppMode::Local).await?;
    let _ = app.emit("ph://changed", ());
    client_status(state).await
}

// ------------------------------------------------------------------ 设置

#[tauri::command]
pub fn default_settings() -> Settings {
    Settings::default()
}

#[tauri::command]
/// 对比两份设置，生成给终端看的变更摘要（只列改到的分组，避免刷整份 JSON）。
fn settings_change_summary(prev: &Settings, next: &Settings) -> String {
    let mut parts = Vec::new();
    if prev.mode != next.mode {
        parts.push("运行模式");
    }
    if prev.theme != next.theme {
        parts.push("主题");
    }
    if prev.autostart != next.autostart || prev.startup_minimized != next.startup_minimized {
        parts.push("启动与关闭");
    }
    if prev.tray_single_click != next.tray_single_click
        || prev.tray_double_click != next.tray_double_click
    {
        parts.push("托盘左键");
    }
    if prev.minimize_to_tray != next.minimize_to_tray {
        parts.push("关闭窗口时");
    }
    if prev.notify_on_checkin != next.notify_on_checkin
        || prev.notify_on_failure != next.notify_on_failure
    {
        parts.push("通知");
    }
    if prev.ball != next.ball {
        parts.push("悬浮球");
    }
    if prev.sync.enabled != next.sync.enabled
        || prev.sync.port != next.sync.port
        || prev.sync.allow_remote_checkin != next.sync.allow_remote_checkin
    {
        parts.push("局域网");
    }
    if prev.scheduler_enabled != next.scheduler_enabled
        || prev.catch_up_missed != next.catch_up_missed
        || prev.platform_schedules != next.platform_schedules
    {
        parts.push("签到调度");
    }
    if prev.auto_balance_refresh_enabled != next.auto_balance_refresh_enabled
        || prev.auto_balance_refresh_secs != next.auto_balance_refresh_secs
        || prev.auto_usage_refresh_enabled != next.auto_usage_refresh_enabled
        || prev.auto_usage_refresh_secs != next.auto_usage_refresh_secs
    {
        parts.push("自动刷新");
    }
    if prev.update.enabled != next.update.enabled
        || prev.update.source != next.update.source
        || prev.update.mirror != next.update.mirror
    {
        parts.push("自动更新");
    }
    if prev.platform_order != next.platform_order || prev.account_order != next.account_order {
        parts.push("显示顺序");
    }
    if parts.is_empty() {
        "保存设置：已应用".into()
    } else {
        format!("保存设置：{}", parts.join("、"))
    }
}

#[tauri::command]
pub async fn save_settings(
    app: AppHandle,
    state: State<'_, SharedState>,
    settings: Settings,
) -> Result<StateView, String> {
    let prev_settings = {
        let mut engine = state.engine.lock().await;
        let prev = engine.settings().clone();
        engine
            .update_settings(settings.clone())
            .map_err(|e| e.user_message())?;
        prev
    };
    let prev_ball = prev_settings.ball.clone();

    state
        .minimize_to_tray
        .store(settings.minimize_to_tray, Ordering::Relaxed);
    // 托盘左键动作即时生效：托盘事件读原子量，不重建托盘图标。
    state.tray_single_open.store(
        settings.tray_single_click == ph_core::TrayAction::Open,
        Ordering::Relaxed,
    );
    state.tray_double_open.store(
        settings.tray_double_click == ph_core::TrayAction::Open,
        Ordering::Relaxed,
    );

    // 自启状态对齐（仅桌面；安卓没有这个机制）。
    // 统一走 `apply_autostart`：预览版不写系统项、要开就幂等重写一次路径。
    #[cfg(desktop)]
    crate::apply_autostart(&app, settings.autostart);

    // 悬浮球开关
    if settings.ball.enabled != state.ball_enabled.load(Ordering::Relaxed) {
        let _ = apply_ball(&app, settings.ball.enabled);
    }

    // 局域网开关改为即时生效：先停旧监听，再按新设置决定是否重启。
    let was_enabled = state.sync_enabled.swap(settings.sync.enabled, Ordering::Relaxed);
    let old_port = state.sync_port.swap(settings.sync.port, Ordering::Relaxed);
    if was_enabled != settings.sync.enabled || old_port != settings.sync.port {
        if let Ok(mut slot) = state.lan.lock() {
            if let Some(ctx) = slot.take() {
                ctx.stop();
            }
        }
        if settings.sync.enabled {
            match crate::lan::start(app.clone()) {
                Ok(ctx) => {
                    if let Ok(mut slot) = state.lan.lock() {
                        *slot = Some(ctx);
                    }
                }
                Err(e) => eprintln!("局域网服务启动失败：{e}"),
            }
        }
    }

    let (saved, local) = {
        let engine = state.engine.lock().await;
        (engine.settings().clone(), build_state(&engine))
    };
    // 悬浮球是独立窗口：设置里改了球面内容或点击动作后立刻通知它重读，不用等轮询。
    if prev_ball != saved.ball {
        let _ = app.emit("ph://changed", ());
    }
    ops::log(&app, settings_change_summary(&prev_settings, &saved));
    if saved.mode == AppMode::Remote {
        return Ok(remote_state(state.inner(), saved, local).await);
    }
    Ok(local)
}

/// 只改设置里的顺序并返回新视图；远程模式下同样返回电脑端视图。
async fn save_order(
    state: &SharedState,
    mutate: impl FnOnce(&mut Settings),
) -> Result<StateView, String> {
    let (saved, local) = {
        let mut engine = state.engine.lock().await;
        let mut settings = engine.settings().clone();
        mutate(&mut settings);
        engine
            .update_settings(settings)
            .map_err(|e| e.user_message())?;
        (engine.settings().clone(), build_state(&engine))
    };
    if saved.mode == AppMode::Remote {
        return Ok(remote_state(state, saved, local).await);
    }
    Ok(local)
}

/// 保存平台显示顺序（拖拽结束后调用）。
#[tauri::command]
pub async fn set_platform_order(
    state: State<'_, SharedState>,
    platforms: Vec<String>,
) -> Result<StateView, String> {
    save_order(state.inner(), |s| s.platform_order = platforms).await
}

/// 保存某平台内的账号显示顺序（拖拽结束后调用）。
#[tauri::command]
pub async fn set_account_order(
    state: State<'_, SharedState>,
    vendor: String,
    accounts: Vec<String>,
) -> Result<StateView, String> {
    let v = Vendor::parse(&vendor).ok_or_else(|| format!("未知平台：{vendor}"))?;
    save_order(state.inner(), |s| {
        s.account_order.insert(v.id().to_string(), accounts);
    })
    .await
}

#[tauri::command]
pub fn set_ball(app: AppHandle, enabled: bool) -> Result<(), String> {
    apply_ball(&app, enabled)
}

/// 悬浮胶囊窗口的固定尺寸（逻辑像素，始终按展开态创建）。
///
/// 透明 WebView2 窗口只要 resize 就会整窗闪一下，所以展开 / 收起绝不再改窗口尺寸；
/// 收起时用指针轮询 + `set_ignore_cursor_events` 把胶囊之外的透明区域点击穿透出去。
pub(crate) const BALL_WINDOW_W: f64 = 360.0;
pub(crate) const BALL_WINDOW_H: f64 = 512.0;

/// 收起时胶囊（含 14px 投影留白）在窗口右上角占用的命中区域：276+28 × 72+28。
pub(crate) const BALL_HIT_W: f64 = 304.0;
pub(crate) const BALL_HIT_H: f64 = 100.0;

/// 把固定尺寸的悬浮窗夹回当前显示器内（只挪位置，不改大小）。
fn clamp_ball_window(
    pos_x: i32,
    pos_y: i32,
    win_w: i32,
    win_h: i32,
    monitor: Option<(i32, i32, i32, i32)>,
) -> (i32, i32) {
    let mut x = pos_x;
    let mut y = pos_y;
    if let Some((mx, my, mw, mh)) = monitor {
        let (left, top) = (mx, my);
        let (right_lim, bottom_lim) = (mx + mw, my + mh);
        if x + win_w > right_lim {
            x = right_lim - win_w;
        }
        if x < left {
            x = left;
        }
        if y + win_h > bottom_lim {
            y = bottom_lim - win_h;
        }
        if y < top {
            y = top;
        }
    }
    (x, y)
}

/// 展开 / 收起悬浮球窗口。
///
/// 窗口始终是固定的 360×512，**绝不调整尺寸**：透明 WebView2 窗口每次 resize 都会闪一下，
/// 之前无论怎么调移动/缩放顺序都治不好，根因就在这里。展开时只做一件事：
/// 若胶囊被拖到屏幕边缘、展开面板会露到屏幕外，就把窗口位置夹回显示器内（`SWP_NOSIZE`，
/// 不改变大小）；默认右上角位置下连位置都不会动。
#[tauri::command]
pub fn set_ball_expanded(app: AppHandle, expanded: bool) -> Result<(), String> {
    #[cfg(desktop)]
    {
        let w = match app.get_webview_window("ball") {
            Some(w) => w,
            None => return Ok(()),
        };
        crate::BALL_EXPANDED.store(expanded, Ordering::Relaxed);
        if expanded {
            // 展开时整窗恢复接收鼠标（含透明边距），与旧版展开窗口行为一致。
            #[cfg(windows)]
            let _ = w.set_ignore_cursor_events(false);
            let pos = w.outer_position().map_err(|e| e.to_string())?;
            let size = w.outer_size().map_err(|e| e.to_string())?;
            let monitor = w.current_monitor().ok().flatten().map(|m| {
                let ms = m.size();
                let mp = m.position();
                (mp.x, mp.y, ms.width as i32, ms.height as i32)
            });
            let (x, y) = clamp_ball_window(
                pos.x,
                pos.y,
                size.width as i32,
                size.height as i32,
                monitor,
            );
            if x != pos.x || y != pos.y {
                #[cfg(windows)]
                {
                    use windows_sys::Win32::Foundation::HWND;
                    use windows_sys::Win32::UI::WindowsAndMessaging::{
                        SetWindowPos, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
                    };

                    let hwnd = w.hwnd().map_err(|e| e.to_string())?.0 as HWND;
                    let ok = unsafe {
                        SetWindowPos(
                            hwnd,
                            0,
                            x,
                            y,
                            0,
                            0,
                            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                        )
                    };
                    if ok == 0 {
                        return Err("调整悬浮窗位置失败".into());
                    }
                }
                #[cfg(not(windows))]
                {
                    w.set_position(tauri::PhysicalPosition::new(x, y))
                        .map_err(|e| e.to_string())?;
                }
            }
        }
        ops::log(
            &app,
            if expanded {
                "悬浮卡片：展开账户列表"
            } else {
                "悬浮卡片：收起账户列表"
            },
        );
    }
    #[cfg(mobile)]
    {
        let _ = (app, expanded);
    }
    Ok(())
}

/// 悬浮球绑定哪个账号（`None` = 全部合计）。
///
/// 单独开一个命令而不是复用 `save_settings`：球窗口若拿旧快照整包回写，
/// 会把主窗口刚改的别的设置覆盖掉。
#[tauri::command]
pub async fn set_ball_account(
    app: AppHandle,
    state: State<'_, SharedState>,
    account_id: Option<String>,
) -> Result<(), String> {
    let mut engine = state.engine.lock().await;
    let mut s = engine.settings().clone();
    s.ball.selected = account_id.clone();
    engine.update_settings(s).map_err(|e| e.user_message())?;
    let label = account_id
        .as_deref()
        .and_then(|id| engine.accounts().iter().find(|a| a.id == id))
        .map(|a| a.label.clone())
        .unwrap_or_else(|| "全部账号合计".into());
    drop(engine);
    ops::log(&app, format!("悬浮胶囊：切换显示为「{label}」"));
    Ok(())
}

pub fn apply_ball(app: &AppHandle, enabled: bool) -> Result<(), String> {
    let state = app.state::<SharedState>();
    state.ball_enabled.store(enabled, Ordering::Relaxed);
    #[cfg(desktop)]
    {
        if enabled {
            open_ball(app).map_err(|e| format!("悬浮球创建失败：{e}"))?;
        } else {
            close_ball(app);
        }
    }
    #[cfg(mobile)]
    {
        let _ = (open_ball, close_ball, enabled);
    }
    ops::log(app, if enabled { "悬浮球：已开启" } else { "悬浮球：已关闭" });
    // 记住开关，下次启动沿用
    let engine_locked = state.engine.try_lock();
    if let Ok(mut engine) = engine_locked {
        let mut s = engine.settings().clone();
        s.ball.enabled = enabled;
        let _ = engine.update_settings(s);
    }
    Ok(())
}

// ------------------------------------------------------------------ 更新

#[derive(Serialize)]
pub struct UpdateCheckView {
    pub current: String,
    /// 有更新时才是 `Some`。
    pub latest: Option<ph_update::ReleaseInfo>,
    /// `github` | `mirror`
    pub source: String,
    /// 当前程序的运行形态：`preview` | `installed` | `portable`。
    /// 界面据此提前说明「更新」会走到哪一步，而不是点完才发现只能下载。
    pub install_form: String,
}

/// 下载进度：前端拿它画进度条与百分比。
#[derive(Serialize, Clone)]
pub struct UpdateProgressView {
    pub version: String,
    pub downloaded: u64,
    pub total: Option<u64>,
    pub percent: Option<u8>,
}

#[derive(Serialize)]
pub struct UpdateApplyView {
    /// `latest` | `installing` | `installer` | `downloaded` | `permission`
    pub action: String,
    pub detail: String,
    pub version: String,
    /// 安装包落盘路径。
    pub path: Option<String>,
}

/// 更新设置与数据目录。**锁只在函数内持有**：后面要发网络请求，
/// 把锁带过去会把签到/刷新一起堵住。
async fn update_ctx(state: &SharedState) -> (ph_core::UpdateSettings, std::path::PathBuf) {
    let engine = state.engine.lock().await;
    (
        engine.settings().update.clone(),
        engine.data_dir().to_path_buf(),
    )
}

fn update_source_str(s: ph_core::UpdateSource) -> &'static str {
    match s {
        ph_core::UpdateSource::Github => "github",
        ph_core::UpdateSource::Mirror => "mirror",
    }
}

/// 安卓 APK 落盘目录。
///
/// `Context.getDataDir()`（引擎的数据目录）是应用数据根，FileProvider 的
/// `<files-path>` 只能覆盖根下的 `files/`，所以 APK 必须放在 `files/updates`。
#[cfg(any(target_os = "android", test))]
fn android_apk_dir(data_dir: &std::path::Path) -> std::path::PathBuf {
    data_dir.join("files").join(ph_core::files::UPDATES_DIR)
}

#[tauri::command]
pub async fn update_check(state: State<'_, SharedState>) -> Result<UpdateCheckView, String> {
    let (u, _) = update_ctx(state.inner()).await;
    let current = ph_core::VERSION.to_string();
    let latest = ph_update::check(&current, &u)
        .await
        .map_err(|e| e.user_message())?;
    Ok(UpdateCheckView {
        current,
        latest,
        source: update_source_str(u.source).to_string(),
        install_form: install_form().as_str().to_string(),
    })
}

/// 当前程序的运行形态，决定「更新」能走到哪一步。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InstallForm {
    /// 开发/预览构建：不覆盖安装，只下载并提示用户运行安装包。
    Preview,
    /// 安装版：目录与安装记录一致，可以静默覆盖并自动重开。
    Installed,
    /// 便携版：目录对不上安装记录，只能下载后由用户替换/手动安装。
    Portable,
}

impl InstallForm {
    fn as_str(self) -> &'static str {
        match self {
            InstallForm::Preview => "preview",
            InstallForm::Installed => "installed",
            InstallForm::Portable => "portable",
        }
    }
}

/// 判断本机是预览版、安装版还是便携版。
///
/// 预览版优先：`cfg!(debug_assertions)` 为真时，即使目录碰巧和安装记录一致，
/// 也不允许静默覆盖，否则开发机上的调试进程会把正式安装顶掉。
#[cfg(windows)]
fn desktop_install_form(
    is_debug: bool,
    current_exe: Option<&Path>,
    recorded_install_dir: Option<&Path>,
) -> InstallForm {
    if is_debug {
        return InstallForm::Preview;
    }
    match (current_exe.and_then(Path::parent), recorded_install_dir) {
        (Some(exe_dir), Some(dir)) if norm_dir(exe_dir) == norm_dir(dir) => InstallForm::Installed,
        _ => InstallForm::Portable,
    }
}

/// 非 Windows（安卓）没有「覆盖安装」概念，安装包交给系统安装器。
fn install_form() -> InstallForm {
    #[cfg(windows)]
    {
        let exe = std::env::current_exe().ok();
        desktop_install_form(
            cfg!(debug_assertions),
            exe.as_deref(),
            recorded_install_dir().as_deref(),
        )
    }
    #[cfg(not(windows))]
    {
        InstallForm::Installed
    }
}

/// Windows 更新计划：只有从安装目录运行时才静默覆盖。
#[cfg(windows)]
#[derive(Debug, Clone, PartialEq, Eq)]
enum WindowsUpdatePlan {
    /// 静默安装到该目录；安装器会结束旧进程、覆盖文件并用 `/R` 拉起新版本。
    Silent(PathBuf),
    /// 便携版、安装目录不明或没有安装包：只下载，交给用户手动处理。
    Manual,
}

/// 当前 exe 是否就装在安装器记录的目录里。
///
/// 只认「目录完全一致」：便携副本即使碰到旧的注册表记录，也不会被误装到系统目录。
/// 预览构建一律走手动，避免调试进程把正式安装覆盖掉。
#[cfg(windows)]
fn windows_update_plan(
    asset_name: &str,
    current_exe: Option<&Path>,
    recorded_install_dir: Option<&Path>,
    is_debug: bool,
) -> WindowsUpdatePlan {
    if !ph_update::is_setup_asset(asset_name) {
        return WindowsUpdatePlan::Manual;
    }
    if is_debug {
        return WindowsUpdatePlan::Manual;
    }
    let (Some(exe), Some(install_dir)) = (current_exe, recorded_install_dir) else {
        return WindowsUpdatePlan::Manual;
    };
    let Some(exe_dir) = exe.parent() else {
        return WindowsUpdatePlan::Manual;
    };
    if norm_dir(exe_dir) == norm_dir(install_dir) {
        WindowsUpdatePlan::Silent(install_dir.to_path_buf())
    } else {
        WindowsUpdatePlan::Manual
    }
}

/// Windows 路径不区分大小写，结尾斜杠也不算差异。
#[cfg(windows)]
fn norm_dir(p: &Path) -> String {
    p.to_string_lossy()
        .trim_end_matches(['\\', '/'])
        .to_ascii_lowercase()
}

/// 安装器把安装目录写在 `HKCU\Software\pointhub\PointHub` 的默认值里。
#[cfg(windows)]
fn recorded_install_dir() -> Option<PathBuf> {
    let key = windows_registry::CURRENT_USER
        .open(r"Software\pointhub\PointHub")
        .ok()?;
    let dir: String = key.get_string("").ok()?;
    let dir = dir.trim().trim_matches('"');
    (!dir.is_empty()).then(|| PathBuf::from(dir))
}

/// 静默安装，并让安装器在完成后拉起新版本。
///
/// - `/S`：不显示安装向导；
/// - `/UPDATE`：不新建或改动快捷方式；
/// - `/R`：安装完成后启动新版本；
/// - `/D=`：必须最后、且不能加引号（NSIS 规定），所以用 `raw_arg` 原样拼接。
#[cfg(windows)]
fn spawn_silent_install(setup: &Path, install_dir: &Path) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;

    let mut cmd = std::process::Command::new(setup);
    cmd.arg("/S").arg("/UPDATE").arg("/R");
    cmd.raw_arg(format!("/D={}", install_dir.display()));
    cmd.spawn().map(|_| ())
}

/// 下载并安装更新。
///
/// Windows 安装版：下载 NSIS 安装包后静默覆盖安装，安装完成后自动重新打开；
/// 便携版（或读不到安装目录）只下载，提示手动替换。
/// 安卓：下载到应用私有目录后交给系统安装器；缺少「安装未知应用」授权时
/// 打开系统设置页，用户回来会自动继续。
#[tauri::command]
pub async fn update_apply(
    app: AppHandle,
    state: State<'_, SharedState>,
) -> Result<UpdateApplyView, String> {
    let (u, data_dir) = update_ctx(state.inner()).await;
    let current = ph_core::VERSION.to_string();

    let Some(release) = ph_update::check(&current, &u)
        .await
        .map_err(|e| e.user_message())?
    else {
        return Ok(UpdateApplyView {
            action: "latest".into(),
            detail: "已经是最新版本".into(),
            version: current,
            path: None,
        });
    };

    let Some(asset) = release.asset.clone() else {
        return Err(format!(
            "v{} 还没有上传本平台的安装包，可点「手动下载」到发布页自取",
            release.version
        ));
    };

    // 两个平台分支各自只用其中一部分参数；显式消费掉，避免编译告警。
    let _ = (&app, &data_dir);

    #[cfg(target_os = "android")]
    {
        let dir = android_apk_dir(&data_dir);
        // 用户去系统设置授权后回来会再点一次；已下好就直接复用，不重复走网络。
        let path = match ph_update::cached(&asset, &dir) {
            Some(p) => p,
            None => ph_update::download(&asset, &dir)
                .await
                .map_err(|e| e.user_message())?,
        };
        let outcome = crate::android_apk::install(&path)?;
        let (action, detail) = if outcome.ok {
            (
                "installer",
                "安装器已打开，按提示完成安装后重新打开应用".to_string(),
            )
        } else if outcome.need_permission {
            ("permission", outcome.message)
        } else if outcome.message.is_empty() {
            (
                "downloaded",
                "无法调起安装器，可点「手动下载」到发布页自取".to_string(),
            )
        } else {
            ("downloaded", outcome.message)
        };
        return Ok(UpdateApplyView {
            action: action.into(),
            detail,
            version: release.version,
            path: Some(path.display().to_string()),
        });
    }

    #[cfg(not(target_os = "android"))]
    {
        let dir = data_dir.join(ph_core::files::UPDATES_DIR);
        let app_for_progress = app.clone();
        let version_for_progress = release.version.clone();
        let mut last_percent: Option<u8> = None;
        let path = ph_update::download_with_progress(&asset, &dir, move |done, total| {
            let percent = ph_update::percent(done, total);
            // 只在百分比变化时发事件，避免每块都刷一次界面。
            if percent == last_percent {
                return;
            }
            last_percent = percent;
            let _ = app_for_progress.emit(
                "ph://update-progress",
                UpdateProgressView {
                    version: version_for_progress.clone(),
                    downloaded: done,
                    total,
                    percent,
                },
            );
        })
        .await
        .map_err(|e| e.user_message())?;

        #[cfg(windows)]
        {
            let current_exe = std::env::current_exe().ok();
            let recorded = recorded_install_dir();
            match windows_update_plan(
                &asset.name,
                current_exe.as_deref(),
                recorded.as_deref(),
                cfg!(debug_assertions),
            ) {
                WindowsUpdatePlan::Silent(install_dir) => {
                    spawn_silent_install(&path, &install_dir)
                        .map_err(|e| format!("安装程序启动失败：{e}"))?;
                    Ok(UpdateApplyView {
                        action: "installing".into(),
                        detail: "正在安装更新，应用会自动重新打开，请稍候。".into(),
                        version: release.version,
                        path: Some(path.display().to_string()),
                    })
                }
                WindowsUpdatePlan::Manual => Ok(UpdateApplyView {
                    action: "downloaded".into(),
                    detail: if ph_update::is_setup_asset(&asset.name) {
                        match install_form() {
                            InstallForm::Preview => {
                                "当前是预览版，更新包已下载。点「运行安装包」按提示完成安装。"
                                    .into()
                            }
                            _ => "已下载安装包；点「运行安装包」按提示完成安装。".into(),
                        }
                    } else {
                        "已下载便携包；请退出本程序后解压覆盖旧文件".into()
                    },
                    version: release.version,
                    path: Some(path.display().to_string()),
                }),
            }
        }

        #[cfg(not(windows))]
        {
            Ok(UpdateApplyView {
                action: "downloaded".into(),
                detail: "已下载安装包；请退出本程序后手动安装".into(),
                version: release.version,
                path: Some(path.display().to_string()),
            })
        }
    }
}

/// 运行已下载好的安装包（GUI 安装向导，用户自己点下一步）。
///
/// 只允许运行更新目录里真实存在的文件：前端传来的路径不能被用来拉起任意程序。
#[tauri::command]
pub async fn update_run_installer(
    state: State<'_, SharedState>,
    path: Option<String>,
) -> Result<String, String> {
    let (_, data_dir) = update_ctx(state.inner()).await;
    let dir = data_dir.join(ph_core::files::UPDATES_DIR);
    let candidate = match path.filter(|p| !p.trim().is_empty()) {
        Some(p) => PathBuf::from(p),
        None => latest_installer(&dir).ok_or("还没有下载好的安装包，请先点「更新」")?,
    };
    let file = verify_installer_path(&candidate, &dir)?;

    #[cfg(windows)]
    {
        std::process::Command::new(&file)
            .spawn()
            .map_err(|e| format!("启动安装包失败：{e}"))?;
        Ok(file.display().to_string())
    }
    #[cfg(not(windows))]
    {
        let _ = file;
        Err("当前平台不支持直接运行安装包".into())
    }
}

/// 更新目录里修改时间最新的 `.exe`；没有则返回 `None`。
fn latest_installer(dir: &Path) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("exe")))
        .max_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok())
}

/// 安装包必须真实存在、且在 `dir` 目录内；Windows 还要求扩展名是 `.exe`。
fn verify_installer_path(candidate: &Path, dir: &Path) -> Result<PathBuf, String> {
    let dir =
        std::fs::canonicalize(dir).map_err(|_| "更新目录不存在，请先下载安装包".to_string())?;
    let file =
        std::fs::canonicalize(candidate).map_err(|_| "安装包不存在，请先重新下载".to_string())?;
    if !file.is_file() {
        return Err("安装包不存在，请先重新下载".into());
    }
    if file.parent() != Some(dir.as_path()) {
        return Err("只允许运行更新目录里的安装包".into());
    }
    #[cfg(windows)]
    if !file
        .extension()
        .is_some_and(|x| x.eq_ignore_ascii_case("exe"))
    {
        return Err("不是可执行的安装包".into());
    }
    Ok(file)
}

#[cfg(all(test, windows))]
mod update_plan_tests {
    use super::*;

    #[test]
    fn installed_build_updates_in_place_silently() {
        let exe = Path::new(r"C:\Users\me\AppData\Local\PointHub\pointhub.exe");
        let install = Path::new(r"C:\Users\me\AppData\Local\PointHub");
        assert_eq!(
            windows_update_plan(
                "PointHub-v0.28.0-x64-setup.exe",
                Some(exe),
                Some(install),
                false
            ),
            WindowsUpdatePlan::Silent(install.to_path_buf())
        );
        // 大小写与结尾斜杠不影响判断。
        let install_other = Path::new(r"c:\users\me\appdata\local\pointHub\");
        assert!(matches!(
            windows_update_plan(
                "PointHub-v0.28.0-x64-setup.exe",
                Some(exe),
                Some(install_other),
                false
            ),
            WindowsUpdatePlan::Silent(_)
        ));
    }

    #[test]
    fn portable_or_unknown_install_falls_back_to_manual() {
        let exe = Path::new(r"D:\Tools\PointHub\pointhub.exe");
        let install = Path::new(r"C:\Users\me\AppData\Local\PointHub");
        // 便携运行：目录与安装记录不一致。
        assert_eq!(
            windows_update_plan(
                "PointHub-v0.28.0-x64-setup.exe",
                Some(exe),
                Some(install),
                false
            ),
            WindowsUpdatePlan::Manual
        );
        // 没有安装记录（从未装过）。
        assert_eq!(
            windows_update_plan("PointHub-v0.28.0-x64-setup.exe", Some(exe), None, false),
            WindowsUpdatePlan::Manual
        );
        // 没有安装包（只有便携 exe）不能静默覆盖。
        assert_eq!(
            windows_update_plan(
                "PointHub-v0.28.0-x64-portable.zip",
                Some(exe),
                Some(exe.parent().unwrap()),
                false
            ),
            WindowsUpdatePlan::Manual
        );
    }

    #[test]
    fn legacy_setup_name_never_installs_silently() {
        // 旧名安装包只发给旧版更新器，新版认不出就不该走静默覆盖。
        let exe = Path::new(r"C:\Users\me\AppData\Local\PointHub\pointhub.exe");
        let install = Path::new(r"C:\Users\me\AppData\Local\PointHub");
        assert_eq!(
            windows_update_plan(
                "PointHub_v0.28.0_Setup.exe",
                Some(exe),
                Some(install),
                false
            ),
            WindowsUpdatePlan::Manual
        );
    }

    #[test]
    fn preview_build_never_silently_installs() {
        // 即使目录与安装记录完全一致，调试构建也只能手动安装。
        let exe = Path::new(r"C:\Users\me\AppData\Local\PointHub\pointhub.exe");
        let install = Path::new(r"C:\Users\me\AppData\Local\PointHub");
        assert_eq!(
            windows_update_plan(
                "PointHub-v0.28.0-x64-setup.exe",
                Some(exe),
                Some(install),
                true
            ),
            WindowsUpdatePlan::Manual
        );
    }

    #[test]
    fn install_form_distinguishes_preview_installed_and_portable() {
        let exe = Path::new(r"D:\Apps\PointHub\pointhub.exe");
        let dir = Path::new(r"D:\Apps\PointHub");
        assert_eq!(
            desktop_install_form(true, Some(exe), Some(dir)),
            InstallForm::Preview
        );
        assert_eq!(
            desktop_install_form(false, Some(exe), Some(dir)),
            InstallForm::Installed
        );
        assert_eq!(
            desktop_install_form(false, Some(exe), None),
            InstallForm::Portable
        );
        assert_eq!(
            desktop_install_form(false, Some(exe), Some(Path::new(r"C:\Other"))),
            InstallForm::Portable
        );
    }

    #[test]
    fn only_installers_inside_updates_dir_can_run() {
        let dir = std::env::temp_dir().join(format!("ph-run-installer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let inside = dir.join("PointHub-v0.28.0-x64-setup.exe");
        std::fs::write(&inside, b"x").unwrap();
        assert!(verify_installer_path(&inside, &dir).is_ok());
        assert_eq!(latest_installer(&dir), Some(inside.clone()));

        // 目录外的程序不能借这个命令启动。
        let outside = dir
            .parent()
            .unwrap()
            .join(format!("ph-evil-{}.exe", std::process::id()));
        std::fs::write(&outside, b"x").unwrap();
        assert!(verify_installer_path(&outside, &dir).is_err());
        std::fs::remove_file(&outside).ok();

        // 目录里的非 exe 文件也不行。
        let text = dir.join("notes.txt");
        std::fs::write(&text, b"x").unwrap();
        assert!(verify_installer_path(&text, &dir).is_err());

        // 不存在的文件给出明确错误。
        assert!(verify_installer_path(&dir.join("missing.exe"), &dir).is_err());

        std::fs::remove_dir_all(&dir).ok();
    }
}

/// 手动下载兜底：在系统浏览器里打开 Releases 页面。
#[tauri::command]
pub async fn update_open_page(
    app: AppHandle,
    state: State<'_, SharedState>,
) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let (u, _) = update_ctx(state.inner()).await;
    app.opener()
        .open_url(ph_update::releases_page(&u), None::<&str>)
        .map_err(|e| format!("打开浏览器失败：{e}"))
}

/// 关于页的固定外链：只认仓库与 Issues 两个地址，
/// 不开放任意 URL 参数，避免前端被注入后能拉起任意页面。
#[tauri::command]
pub async fn open_project_link(app: AppHandle, link: String) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let url = match link.as_str() {
        "repo" => "https://github.com/Yi-One1/PointHub",
        "issues" => "https://github.com/Yi-One1/PointHub/issues",
        _ => return Err("未知的链接".into()),
    };
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|e| format!("打开浏览器失败：{e}"))
}

/// 总览页「客户端签到」：豆包工作的签到只能在官方客户端完成，
/// 这里只负责把客户端拉起来，不向平台发任何签到请求。
///
/// 找不到安装时只返回提示，不打开官网。
#[tauri::command]
pub async fn open_client_checkin(
    state: State<'_, SharedState>,
    vendor: Vendor,
) -> Result<crate::client_app::ClientLaunch, String> {
    if vendor != Vendor::DoubaoWork {
        return Err(format!("{} 的签到不在客户端里完成", vendor.display()));
    }
    // 远程模式（手机连电脑）：本机没有客户端可开，也不能替电脑点。
    let remote = {
        let engine = state.engine.lock().await;
        engine.settings().mode == AppMode::Remote
    };
    if remote {
        return Ok(crate::client_app::ClientLaunch {
            opened: false,
            detail: "当前是「连接电脑」模式，请在电脑上打开豆包工作客户端签到".into(),
        });
    }
    if let Some(exe) = crate::client_app::find_doubao_work_exe() {
        crate::client_app::spawn_doubao_work(&exe)
            .map_err(|e| format!("打开豆包工作客户端失败：{e}"))?;
        return Ok(crate::client_app::ClientLaunch {
            opened: true,
            detail: "已打开豆包工作客户端，请在客户端里点「立即签到」".into(),
        });
    }
    // 未安装时只提示，不替用户打开官网：按钮的语义是「打开客户端」，
    // 把人带到浏览器会让人以为点错了。
    Ok(crate::client_app::ClientLaunch {
        opened: false,
        detail: "未检测到豆包工作客户端，请先安装客户端后再签到".into(),
    })
}

// ------------------------------------------------------------------ 目录 / 退出

#[tauri::command]
pub async fn open_data_dir(app: AppHandle, state: State<'_, SharedState>) -> Result<(), String> {
    let engine = state.engine.lock().await;
    let dir = engine.data_dir().to_path_buf();
    drop(engine);
    #[cfg(windows)]
    {
        std::process::Command::new("explorer")
            .arg(&dir)
            .spawn()
            .map_err(|e| format!("打开目录失败：{e}"))?;
    }
    #[cfg(not(windows))]
    {
        let _ = &dir;
    }
    ops::log(&app, "打开数据目录");
    Ok(())
}

/// 打开系统「选择文件夹」对话框；取消返回 None。
#[tauri::command]
pub async fn pick_data_dir() -> Option<String> {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        tauri::async_runtime::spawn_blocking(|| {
            rfd::FileDialog::new()
                .set_title("选择数据目录")
                .pick_folder()
                .map(|p| p.to_string_lossy().to_string())
        })
        .await
        .ok()
        .flatten()
    }
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        None
    }
}

/// 搬迁数据目录：复制现有文件到新位置，写指针，重启后生效。
#[tauri::command]
pub async fn relocate_data(
    state: State<'_, SharedState>,
    path: String,
) -> Result<String, String> {
    let target = std::path::PathBuf::from(path.trim());
    if target.as_os_str().is_empty() {
        return Err("路径不能为空".into());
    }
    let from = current_data_dir(&state).await;
    move_data_dir(&from, &target, true)
}

/// 恢复默认数据目录：复制回程序所在目录，并清掉指针（继续跟随程序）。
#[tauri::command]
pub async fn reset_data_dir(state: State<'_, SharedState>) -> Result<String, String> {
    let from = current_data_dir(&state).await;
    move_data_dir(&from, &ph_store::locate::default_dir(), false)
}

/// 默认数据目录：发行版是程序所在目录下的 `data`，预览是项目里的 `dist\data`。
#[tauri::command]
pub fn default_data_dir() -> String {
    ph_store::locate::default_dir().to_string_lossy().to_string()
}

async fn current_data_dir(state: &State<'_, SharedState>) -> std::path::PathBuf {
    let engine = state.engine.lock().await;
    let dir = engine.data_dir().to_path_buf();
    drop(engine);
    dir
}

/// `pin` 为 true 时写指针记住用户选的位置；恢复默认则清指针，让目录继续跟着程序走。
fn move_data_dir(
    from: &std::path::Path,
    target: &std::path::Path,
    pin: bool,
) -> Result<String, String> {
    if from == target {
        return Ok(if pin {
            "目标与当前目录相同，无需搬迁。".into()
        } else {
            "数据目录已经是默认位置。".into()
        });
    }
    if target.starts_with(from) {
        return Err("目标目录不能在当前数据目录内部".into());
    }
    if from.starts_with(target) {
        return Err("目标目录不能包含当前数据目录".into());
    }

    std::fs::create_dir_all(target).map_err(|e| format!("无法创建目标目录：{e}"))?;
    let mut copied = 0usize;
    copy_dir(from, target, &mut copied).map_err(|e| format!("复制失败：{e}"))?;
    // 先在新目录记下旧路径，再切指针；下次启动时按标记清理旧目录。
    ph_store::locate::write_cleanup_marker(target, from).map_err(|e| e.user_message())?;
    if pin {
        ph_store::locate::write_pointer(Some(target)).map_err(|e| e.user_message())?;
    } else {
        ph_store::locate::write_pointer(None).map_err(|e| e.user_message())?;
    }
    Ok(if pin {
        format!(
            "已复制 {copied} 个文件到 {}；重启程序后生效，启动时会自动清理旧目录。",
            target.display()
        )
    } else {
        format!(
            "已复制 {copied} 个文件回默认目录 {}；重启程序后生效，启动时会自动清理旧目录。",
            target.display()
        )
    })
}

fn copy_dir(from: &std::path::Path, to: &std::path::Path, count: &mut usize) -> std::io::Result<()> {
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let path = entry.path();
        let dest = to.join(entry.file_name());
        if path.is_dir() {
            std::fs::create_dir_all(&dest)?;
            copy_dir(&path, &dest, count)?;
        } else {
            std::fs::copy(&path, &dest)?;
            *count += 1;
        }
    }
    Ok(())
}

/// 打开主窗口（悬浮胶囊双击等入口）。
///
/// 必须异步并投递回主线程事件循环：主窗口被销毁过时，这里要重建 WebView2。
/// 如果作为同步命令在 WebView2 的 IPC 回调里直接建窗，主线程会等自己，悬浮窗和
/// 主窗口一起卡死。投递到主循环后，命令先正常返回，再由事件循环安全地建窗。
#[tauri::command]
pub async fn show_main(app: AppHandle) {
    ops::log(&app, "悬浮胶囊：打开软件界面");
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || crate::bring_main_window(&handle));
}

/// 记住关闭到托盘时所在的页面（只在本次运行内保留，重启回总览）。
#[tauri::command]
pub fn set_main_view(state: State<'_, SharedState>, view: crate::MainViewState) {
    if let Ok(mut guard) = state.last_view.lock() {
        *guard = view;
    }
}

/// 主窗口重建时取回上次隐藏前的页面。
#[tauri::command]
pub fn resume_main_view(state: State<'_, SharedState>) -> crate::MainViewState {
    state
        .last_view
        .lock()
        .map(|guard| guard.clone())
        .unwrap_or_default()
}

#[tauri::command]
pub fn quit_app(app: AppHandle) {
    ops::log(&app, "退出软件");
    app.exit(0);
}

#[cfg(all(test, not(target_os = "android")))]
mod android_install_tests {
    use super::android_apk_dir;

    #[test]
    fn apk_lands_under_files_dir() {
        // FileProvider 的 <files-path> 只映射 getFilesDir()，即数据根下的 files/。
        let dir = android_apk_dir(std::path::Path::new("/data/user/0/cn.pointhub.desktop"));
        assert_eq!(
            dir,
            std::path::Path::new("/data/user/0/cn.pointhub.desktop/files/updates")
        );
    }

    /// Kotlin 源与构建补丁是 Android 安装链路的三个约定点，任何一处被改掉
    /// 都只会在真机上失败（桌面编译不报错），所以在这里钉死。
    #[test]
    fn install_contract_is_wired() {
        let kotlin = include_str!("../../android/src/cn/pointhub/desktop/ApkInstaller.kt");
        assert!(kotlin.contains("@JvmStatic"), "Kotlin 安装入口必须是静态方法");
        assert!(
            kotlin.contains("canRequestPackageInstalls"),
            "缺少「安装未知应用」授权检查"
        );
        assert!(
            kotlin.contains(".fileprovider"),
            "FileProvider authority 与 manifest 不一致"
        );
        assert!(
            kotlin.contains("resumePending"),
            "从系统设置返回后没有继续安装"
        );

        let patch = include_str!("../../../../scripts/patch-android-sources.ps1");
        assert!(
            patch.contains("REQUEST_INSTALL_PACKAGES"),
            "构建补丁没有加安装权限"
        );
        assert!(
            patch.contains("files-path name="),
            "构建补丁没有暴露 files/updates 给 FileProvider"
        );
        assert!(
            patch.contains("ApkInstaller"),
            "构建补丁没有保留安装器类（R8 会把它剥掉）"
        );
    }
}

#[cfg(all(test, not(target_os = "android")))]
mod android_vault_tests {
    /// 安卓凭据仓改用 AndroidKeyStore 后，Kotlin、构建补丁、后台任务三处
    /// 必须同时成立；桌面编译看不出来，只能在真机上踩，所以这里钉死。
    #[test]
    fn keystore_contract_is_wired() {
        let keystore = include_str!("../../android/src/cn/pointhub/desktop/VaultKeystore.kt");
        assert!(keystore.contains("@JvmStatic"), "加解密入口必须是静态方法");
        assert!(
            keystore.contains("AndroidKeyStore"),
            "密钥没有托管到系统密钥库"
        );
        assert!(
            keystore.contains("AES/GCM/NoPadding"),
            "加解密算法必须与 Rust 侧的密文格式一致"
        );

        let keys = include_str!("../../android/src/cn/pointhub/desktop/VaultKeys.kt");
        assert!(
            keys.contains("loadLibrary"),
            "上下文桥必须先加载原生库"
        );

        let worker = include_str!("../../android/src/cn/pointhub/desktop/CheckinWorker.kt");
        assert!(
            worker.contains("VaultKeys.init"),
            "后台任务冷启动时没有初始化密钥服务"
        );

        let patch = include_str!("../../../../scripts/patch-android-sources.ps1");
        assert!(
            patch.contains("VaultKeystore"),
            "构建补丁没有保留密钥类（R8 会把它剥掉）"
        );
        assert!(
            patch.contains("VaultKeys.init(this)"),
            "Activity 启动前没有把上下文交给 Rust"
        );
    }
}

#[cfg(test)]
mod order_tests {
    use super::{order_account_views, order_platform_views, AccountView, PlatformCapView};
    use ph_core::Settings;

    fn account(vendor: &str, id: &str) -> AccountView {
        AccountView {
            id: id.into(),
            vendor: vendor.into(),
            vendor_display: vendor.into(),
            label: id.into(),
            hint: String::new(),
            enabled: true,
            checkin_enabled: true,
            travel_enabled: false,
            schedule_text: String::new(),
            schedule_hhmm: String::new(),
            balance: None,
            checked_in_today: None,
            streak_days: None,
            today_gain: None,
            travel_state: None,
            travel_location: None,
            captured_at: None,
            snapshot_note: None,
            checkin_available: None,
            last_checkin_at: None,
            retry_after: None,
            last_error: None,
            has_credential: true,
            can_checkin: true,
            can_travel: false,
            verified: true,
            nickname: None,
            label_custom: false,
            source: None,
        }
    }

    fn platform(vendor: &str) -> PlatformCapView {
        PlatformCapView {
            vendor: vendor.into(),
            display: vendor.into(),
            checkin: true,
            travel: false,
            balance: true,
            token_refresh: true,
            usage: true,
            verified: true,
        }
    }

    #[test]
    fn accounts_follow_platform_order_then_saved_account_order() {
        let mut settings = Settings::default();
        settings.platform_order = vec!["qoder-cn".into(), "workbuddy".into()];
        settings.account_order.insert(
            "workbuddy".into(),
            vec!["wb-2".into(), "wb-1".into()],
        );

        let mut accounts = vec![
            account("workbuddy", "wb-1"),
            account("trae-cn", "trae-1"),
            account("qoder-cn", "q-1"),
            account("workbuddy", "wb-2"),
            account("workbuddy", "wb-new"),
        ];
        order_account_views(&mut accounts, &settings);

        let ids: Vec<&str> = accounts.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["q-1", "wb-2", "wb-1", "wb-new", "trae-1"],
            "平台按用户顺序；平台内按账号顺序；未排过的账号追加到末尾"
        );
    }

    #[test]
    fn platforms_follow_saved_order_and_backfill() {
        let mut settings = Settings::default();
        settings.platform_order = vec!["qoder-cn".into()];
        let mut platforms = vec![
            platform("workbuddy"),
            platform("trae-cn"),
            platform("qoder-cn"),
        ];
        order_platform_views(&mut platforms, &settings);
        let ids: Vec<&str> = platforms.iter().map(|p| p.vendor.as_str()).collect();
        assert_eq!(ids, vec!["qoder-cn", "workbuddy", "trae-cn"]);
    }
}

#[cfg(test)]
mod schedule_text_tests {
    use super::hhmm_from_text;

    #[test]
    fn reads_the_new_one_line_description() {
        // 去掉按日抖动后，`AccountSchedule::describe()` 就是「每天 HH:MM」。
        assert_eq!(hhmm_from_text("每天 00:10"), "00:10");
        assert_eq!(hhmm_from_text("每天 10:05"), "10:05");
    }

    #[test]
    fn reads_the_old_description_with_jitter() {
        // 老版本账号的描述带「+ 0~5 分钟随机」：取前面那段时刻，
        // 不能把后面的「0」「5」当成时刻。
        assert_eq!(hhmm_from_text("每天 00:10 + 0~5 分钟随机"), "00:10");
        assert_eq!(hhmm_from_text("每天 09:58 + 0~12 分钟随机"), "09:58");
    }

    #[test]
    fn returns_empty_when_there_is_no_time() {
        // 远程端描述变了也不能崩：界面自己降级成不显示时刻。
        assert_eq!(hhmm_from_text(""), "");
        assert_eq!(hhmm_from_text("没有时刻"), "");
        assert_eq!(hhmm_from_text("每天 00:1"), "");
    }

    #[test]
    fn ignores_leading_numbers() {
        // 「0~5 分钟」里的数字比时刻更早出现时，不能错拿它当时刻。
        assert_eq!(hhmm_from_text("0~5 分钟，每天 07:30"), "07:30");
    }
}

#[cfg(test)]
mod bootstrap_tests {
    const SRC: &str = include_str!("commands.rs");

    /// 接线断言：`bootstrap` 里不能再出现「等明细跑完」的调用。
    ///
    /// 之前这里是 `refresh_usage_on_bootstrap(state.inner()).await`，界面必须等
    /// 网络回来才拿到 `view`，启动就卡在「正在读取账号数据…」。这类回退靠单测
    /// 抓不到（它不改变任何函数签名），只能盯调用点。
    #[test]
    fn bootstrap_never_waits_for_usage_network() {
        let start = SRC
            .find("pub async fn bootstrap(")
            .expect("bootstrap 应存在");
        let end = SRC[start..]
            .find("pub async fn refresh_all(")
            .expect("bootstrap 后面应是 refresh_all")
            + start;
        let body = &SRC[start..end];
        assert!(
            body.contains("kick_usage_refresh("),
            "启动补明细必须丢到后台：{}",
            body
        );
        assert!(
            !body.contains("refresh_usage_on_bootstrap"),
            "bootstrap 里不能再直接调用（更不能再 await）补明细"
        );
    }

    /// 空转会放大成无限刷新：补完 → 通知 → 界面 bootstrap → 再补。
    /// 所以「有活才通知」这条必须写在代码里。
    #[test]
    fn usage_refresh_only_announces_when_it_applied_something() {
        let start = SRC
            .find("fn kick_usage_refresh(")
            .expect("kick_usage_refresh 应存在");
        let end = SRC[start..]
            .find("#[tauri::command]")
            .expect("kick 后面应是 bootstrap")
            + start;
        let body = &SRC[start..end];
        assert!(
            body.contains("if applied > 0"),
            "没有新数据时不能发 ph://changed，否则界面会再 bootstrap 一次"
        );
        assert!(body.contains("swap(true"), "必须用单飞闸门挡住并发补明细");
    }
}

#[cfg(test)]
mod checkin_notice_tests {
    use super::checkin_notice_wanted;

    /// 用户遇到的就是这一条：豆包工作每天都被调度选中、每次都「无活动」，
    /// 于是每 45 秒弹一次「新领 0 个 · 已签 0 个」。
    #[test]
    fn stays_quiet_when_nothing_happened() {
        assert!(
            !checkin_notice_wanted(0, 0, 0, false, true, true),
            "没有新领、没有派猫猫、没有失败时不该弹通知"
        );
    }

    #[test]
    fn speaks_up_when_credit_arrives() {
        assert!(checkin_notice_wanted(1, 0, 0, false, true, true));
    }

    #[test]
    fn speaks_up_when_travel_acted() {
        assert!(checkin_notice_wanted(0, 1, 0, false, true, true));
    }

    #[test]
    fn honours_checkin_switch() {
        assert!(!checkin_notice_wanted(2, 1, 0, false, false, true));
    }

    #[test]
    fn failure_notice_needs_both_switch_and_flag() {
        assert!(
            !checkin_notice_wanted(0, 0, 1, false, true, true),
            "同一账号当天已提醒过失败时不再弹"
        );
        assert!(checkin_notice_wanted(0, 0, 1, true, true, true));
        assert!(
            !checkin_notice_wanted(0, 0, 1, true, true, false),
            "关掉失败通知后即使有新失败也不弹"
        );
    }
}

#[cfg(test)]
mod show_main_tests {
    const SRC: &str = include_str!("commands.rs");

    /// 主窗口关闭后会被销毁；从悬浮胶囊打开时必须在主循环重建 WebView2。
    /// 同步命令直接建窗会卡住 WebView2 的 IPC 回调，胶囊和主窗口一起无响应。
    #[test]
    fn defers_window_rebuild_to_main_loop() {
        let start = SRC.find("pub async fn show_main(").expect("show_main 应存在");
        let end = SRC[start..]
            .find("/// 记住关闭到托盘时所在的页面")
            .map(|i| start + i)
            .expect("show_main 后面应是 set_main_view");
        let body = &SRC[start..end];
        assert!(
            body.contains("run_on_main_thread"),
            "重建主窗口必须投递回主线程事件循环"
        );
        assert!(
            !body.contains("crate::bring_main_window(&app);"),
            "不能在 IPC 回调里同步调用 bring_main_window"
        );
    }
}

#[cfg(test)]
mod ball_frame_tests {
    use super::clamp_ball_window;
    use super::{BALL_HIT_H, BALL_HIT_W, BALL_WINDOW_H, BALL_WINDOW_W};

    const COMMANDS_SRC: &str = include_str!("commands.rs");
    const LIB_SRC: &str = include_str!("lib.rs");

    #[test]
    fn window_size_is_fixed_for_collapsed_and_expanded() {
        assert_eq!((BALL_WINDOW_W, BALL_WINDOW_H), (360.0, 512.0));
        assert_eq!((BALL_HIT_W, BALL_HIT_H), (304.0, 100.0));
        assert_eq!(14.0 * 2.0 + 276.0, BALL_HIT_W);
        assert_eq!(14.0 * 2.0 + 72.0, BALL_HIT_H);
        assert_eq!(14.0 * 2.0 + 72.0 + 10.0 + 4.0 + 398.0, BALL_WINDOW_H);
    }

    #[test]
    fn clamps_window_position_without_changing_size() {
        // 默认右上角位置已完整在屏内：不动。
        assert_eq!(
            clamp_ball_window(1500, 60, 360, 512, Some((0, 0, 1920, 1080))),
            (1500, 60)
        );
        // 拖到右下角：整体上移并左移贴边，避免展开面板出屏。
        assert_eq!(
            clamp_ball_window(1600, 700, 360, 512, Some((0, 0, 1920, 1080))),
            (1560, 568)
        );
        // 拖出左上角：夹回 0,0。
        assert_eq!(
            clamp_ball_window(-500, -300, 360, 512, Some((0, 0, 1920, 1080))),
            (0, 0)
        );
        // 高 DPI 下按实际物理尺寸夹紧。
        assert_eq!(
            clamp_ball_window(2800, 1400, 540, 768, Some((0, 0, 2880, 1620))),
            (2340, 852)
        );
    }

    #[test]
    fn expand_never_resizes_the_window() {
        let start = COMMANDS_SRC
            .find("pub fn set_ball_expanded(")
            .expect("set_ball_expanded 应存在");
        let end = start
            + COMMANDS_SRC[start..]
                .find("/// 悬浮球绑定哪个账号")
                .expect("后面应是 set_ball_account");
        let body = &COMMANDS_SRC[start..end];
        let win_start = body
            .find("#[cfg(windows)]")
            .expect("Windows 分支应调用原生窗口 API");
        let win_end = body[win_start..]
            .find("#[cfg(not(windows))]")
            .map(|i| win_start + i)
            .unwrap_or(body.len());
        let native = &body[win_start..win_end];
        assert!(
            native.contains("SWP_NOSIZE"),
            "贴边修正位置时必须带 SWP_NOSIZE，绝不能改变窗口尺寸"
        );
        assert!(
            !native.contains(".set_size(") && !native.contains(".set_position("),
            "不能调用 Tauri 的异步窗口移动 / 缩放接口"
        );
        assert!(
            native.contains("SWP_NOZORDER | SWP_NOACTIVATE"),
            "原生调用不能改变置顶层级或抢焦点"
        );
        assert!(
            !body.contains("ball_frame") && !COMMANDS_SRC.contains(concat!("BALL_", "COLLAPSED")),
            "旧的随展开 / 收起改窗口尺寸的逻辑应已移除"
        );
    }

    #[test]
    fn ball_window_is_fixed_size_and_uses_pointer_click_through() {
        assert!(
            LIB_SRC.contains(".inner_size(commands::BALL_WINDOW_W, commands::BALL_WINDOW_H)"),
            "open_ball 必须按固定展开尺寸 360×512 建窗"
        );
        assert!(
            LIB_SRC.contains("set_ignore_cursor_events(true)"),
            "收起态初始应整窗忽略鼠标"
        );
        assert!(
            LIB_SRC.contains("fn spawn_ball_pointer_watcher"),
            "应有指针轮询线程按光标位置切换点击穿透"
        );
        assert!(
            LIB_SRC.contains("GetCursorPos")
                && LIB_SRC.contains("ScreenToClient")
                && LIB_SRC.contains("set_ignore_cursor_events(want_ignore)")
                && LIB_SRC.contains("GetAsyncKeyState"),
            "轮询必须按屏幕光标位于胶囊区域与否切换 ignore，并在按住鼠标时不打断拖动"
        );
        assert!(
            !LIB_SRC.contains(".inner_size(304.0, 100.0)"),
            "窗口不能再按收起尺寸创建"
        );
    }
}
