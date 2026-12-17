// 与 Rust 侧 `StateView` 一一对应。改 Rust 结构时这里必须同步，否则运行期静默变 undefined。

export type ThemeMode = "light" | "dark" | "system";
export type BallContent = "total_credits" | "pending_count";
/** 悬浮造型；目前只有 B 方案「能量胶囊」，其余三套留待后续接入。 */
export type BallSkin = "capsule";
/** 运行模式：安卓端可选「本机」或「连接电脑」；桌面端固定本机。 */
export type AppMode = "local" | "remote";
/** 托盘左键单击 / 双击的动作：无操作 / 打开软件界面 */
export type TrayAction = "none" | "open";
/** 悬浮胶囊左键单击 / 双击的动作：无操作 / 展开收起卡片 / 打开软件界面 */
export type BallAction = "none" | "toggle" | "open";
/** 主窗口顶层页面 */
export type MainPage = "overview" | "accounts" | "trends" | "usage";
export interface MainViewState {
  page: MainPage;
  settings_open: boolean;
}

export interface BallSettings {
  enabled: boolean;
  x: number | null;
  y: number | null;
  size: number;
  opacity: number;
  show: BallContent;
  /** 球面绑定的账号；null = 全部合计 */
  selected: string | null;
  /** 悬浮造型（默认能量胶囊） */
  skin: BallSkin;
  /** 左键单击悬浮胶囊的动作：无操作 / 展开收起卡片（默认） / 打开软件界面 */
  single_click: BallAction;
  /** 左键双击悬浮胶囊的动作：无操作 / 展开收起卡片 / 打开软件界面（默认） */
  double_click: BallAction;
}

export interface SyncSettings {
  enabled: boolean;
  port: number;
  allow_remote_checkin: boolean;
}

/** 更新来源：直连 GitHub / 走镜像前缀 */
export type UpdateSource = "github" | "mirror";

export interface UpdateSettings {
  enabled: boolean;
  source: UpdateSource;
  /** 镜像前缀，拼在完整 GitHub 地址前面 */
  mirror: string;
}

/** 发布里当前平台的安装包 */
export interface ReleaseAsset {
  name: string;
  url: string;
  size: number | null;
}

export interface ReleaseInfo {
  version: string;
  notes: string;
  page_url: string;
  published_at: string | null;
  asset: ReleaseAsset | null;
}

export interface UpdateCheck {
  current: string;
  /** null = 已是最新 */
  latest: ReleaseInfo | null;
  source: UpdateSource;
  /** 当前运行形态：预览版 / 安装版 / 便携版 */
  install_form: "preview" | "installed" | "portable";
}

/** `ph://update-progress` 事件的载荷 */
export interface UpdateProgress {
  version: string;
  downloaded: number;
  total: number | null;
  percent: number | null;
}

export interface UpdateApply {
  /** latest | installing | installer | downloaded | permission */
  action: string;
  detail: string;
  version: string;
  path: string | null;
}

export interface LanInfo {
  enabled: boolean;
  running: boolean;
  url: string | null;
  port: number;
  code: string | null;
  code_left_secs: number;
  allow_checkin: boolean;
}

/** 一个平台的自动签到时间；账号时间 = 基准 + 同平台序号错峰。 */
export interface PlatformSchedule {
  vendor: string;
  hour: number;
  minute: number;
  /** 同平台多账号错开的总窗口（分钟）；0 = 不错开 */
  spread_minutes: number;
}

export interface Settings {
  mode: AppMode;
  theme: ThemeMode;
  autostart: boolean;
  /** 开机自启启动时不显示主窗口，只留托盘；手动打开仍显示窗口 */
  startup_minimized: boolean;
  /** 左键单击托盘图标的动作：无操作 / 打开软件界面 */
  tray_single_click: TrayAction;
  /** 左键双击托盘图标的动作：无操作 / 打开软件界面 */
  tray_double_click: TrayAction;
  /** 关闭窗口时隐藏到托盘；false = 退出程序 */
  minimize_to_tray: boolean;
  notify_on_checkin: boolean;
  notify_on_failure: boolean;
  ball: BallSettings;
  sync: SyncSettings;
  scheduler_enabled: boolean;
  catch_up_missed: boolean;
  /** 积分余额自动刷新开关（后台运行，与明细刷新独立） */
  auto_balance_refresh_enabled: boolean;
  /** 积分余额自动刷新间隔（秒）：30 / 60 / 300 / 600 */
  auto_balance_refresh_secs: number;
  /** 积分明细自动刷新开关（后台运行，与余额刷新独立） */
  auto_usage_refresh_enabled: boolean;
  /** 积分明细自动刷新间隔（秒）：600 / 1800 / 3600 / 7200 */
  auto_usage_refresh_secs: number;
  update: UpdateSettings;
  platform_schedules: PlatformSchedule[];
  /** 平台显示顺序（vendor id）；缺省项由后端补在末尾 */
  platform_order: string[];
  /** 每个平台内的账号显示顺序：vendor id -> 账号 id 列表 */
  account_order: Record<string, string[]>;
}

export interface Aggregate {
  total_balance: number;
  account_count: number;
  pending_count: number;
  balance_known: number;
  last_sampled_at: number | null;
  /** 本月获得（官方明细聚合；官方缺失的账号回退本机签到）；null = 没有任何数据 */
  claimed_this_month: number | null;
  /** 今日获得（官方明细聚合；官方缺失的账号回退本机签到） */
  today_gained: number | null;
  /** 今日消耗（只认官方明细）；null = 没有官方数据 */
  today_spent: number | null;
  /** 上面三项的来源：usage 官方明细 / checkin 本机签到 / none 没有数据 */
  flow_source: "usage" | "checkin" | "none";
}

export interface AccountView {
  id: string;
  vendor: string;
  vendor_display: string;
  label: string;
  hint: string;
  enabled: boolean;
  checkin_enabled: boolean;
  travel_enabled: boolean;
  schedule_text: string;
  /** 该账号实际执行的时刻（HH:MM）；设置页按平台列账号时直接显示它 */
  schedule_hhmm: string;
  balance: number | null;
  checked_in_today: boolean | null;
  streak_days: number | null;
  today_gain: number | null;
  travel_state: string | null;
  travel_location: string | null;
  captured_at: number | null;
  /** 最近一次采样的平台说明，例如「当前不在领取窗口」。 */
  snapshot_note: string | null;
  /** 该账号是否有可执行的签到活动；false = 显示「无签到活动」并暂停自动签到。 */
  checkin_available: boolean | null;
  last_checkin_at: number | null;
  /** 失败后的自动重试最早时间（epoch 秒）；用于展示「稍后自动重试」。 */
  retry_after: number | null;
  last_error: string | null;
  has_credential: boolean;
  can_checkin: boolean;
  can_travel: boolean;
  verified: boolean;
  /** 平台昵称；账号默认名从这里来 */
  nickname: string | null;
  /** 名字是否用户手动改过；true 时重导不覆盖 */
  label_custom: boolean;
  /** 导入来源：local / browser / token；老数据为 null */
  source: "local" | "browser" | null;
}

export interface PlatformCap {
  vendor: string;
  display: string;
  checkin: boolean;
  travel: boolean;
  balance: boolean;
  token_refresh: boolean;
  /** 是否支持官方积分明细 */
  usage: boolean;
  verified: boolean;
}

/** 一条积分明细：delta > 0 是获得，< 0 是消耗。 */
export interface UsageItem {
  id: string;
  at: number | null;
  /** 平台原始时间文本，有就优先展示 */
  time_text: string | null;
  delta: number;
  /** usage（消耗）| grant（获得） */
  kind: string;
  /** 模型名或奖励来源 */
  title: string;
  detail: string | null;
  /** official；local 仅用于兼容旧缓存，新数据不会再返回 */
  source: string;
}

/** 一页积分明细 */
export interface UsagePage {
  items: UsageItem[];
  /** 所选时间范围内的总条数（只含官方数据） */
  total: number;
  has_more: boolean;
  /** false 表示这次没有拿到官方明细（未登录网页 / 接口失败），列表为空 */
  official: boolean;
  /** 网页登录账号与导入账号不一致；有官方记录时也要保留「重新登录」入口 */
  identity_mismatch?: boolean;
  /** 官方明细只有每日合计（Qoder 未登录网页时） */
  daily_aggregate?: boolean;
  /** 结果来自本地缓存且已过期；界面先展示，再在后台静默刷新 */
  stale?: boolean;
  /** 所选时间范围内的消耗合计（正数） */
  spent: number;
  /** 所选时间范围内的获得合计（正数，只含官方发放） */
  gained: number;
  note: string | null;
  /** 是否存了网页登录态（旧版本登录的账号有时间缺省但 Cookie 仍在） */
  has_web_cookie?: boolean;
  /** 网页登录时间（epoch 秒）；没有网页登录态时为 null */
  web_login_at?: number | null;
  /** 最近一次成功读到官方明细的时间（epoch 秒） */
  web_last_ok_at?: number | null;
  /** 这次失败是「登录态失效」——只有这种情况重登有用 */
  web_auth_failed?: boolean;
}

/** 月度汇总（趋势页「本年度」里的一格；固定 12 条，没有任何数据的月 days 为 0） */
export interface MonthPoint {
  /** 形如 `2026-11` */
  month: string;
  /** 该月最后一个有数据日的余额合计 */
  total: number;
  /** 该月有余额数据的天数（采样或按明细反推）；0 表示整月没有锚点 */
  days: number;
  /** 该月获得之和 */
  up: number;
  /** 该月消耗之和（正数） */
  down: number;
  /** 该月是否有获得/消耗数据（含只有官方明细、没有余额采样的月份） */
  has_flow?: boolean;
}

/** 近 7 日里的一天 */
export interface DayPoint {
  date: string;
  total: number;
  known: number;
  /** 相对前一天的新增；前一天无数据时为 null */
  gain: number | null;
  /** 各账号正增长之和；与后端 DayPoint.up 同口径 */
  up: number | null;
  /** 各账号下降之和（正数，表示消耗了多少）；与后端 DayPoint.down 同口径 */
  down: number | null;
}

/**
 * 统计图的一个点：月度图 = 一天，年度图 = 一月。与 Rust `CreditPoint` 一一对应。
 *
 * 与 `DayPoint` 刻意分开：`DayPoint.total` 是 `f64`（0 与「未知」分不开）、
 * `date` 是 `MM-DD`（年度图跨年歧义）、也没有「含几个账号」的表达。
 */
export interface CreditPoint {
  /** `YYYY-MM-DD`；年度图为该月取值日 */
  date: string;
  /** 余额合计；null = 无锚点 / 超出回看窗口，界面留空不连线，**不是 0** */
  total: number | null;
  /** 参与 total 的账号数；total 为 null 时 0 */
  accounts: number;
  /** 官方获得之和；null = 该点没有任何官方明细 */
  up: number | null;
  /** 官方消耗之和（正数）；同上 */
  down: number | null;
  /**
   * true = 当天有实测快照，**且**展示值就取自那次实测；
   * false = 展示值不是实测值（必然是倒推出来的，读数加 ≈）。
   * 「有快照但展示值是倒推的」也算 false：不能让编出来的数看着像实测。
   */
  sampled: boolean;
}

/** 统计页一次请求的整体信封（`credit_scope_days` / `credit_scope_months`）。 */
export interface CreditSeries {
  /** 作用域内账号总数，「含 2/3 个账号」的分母 */
  accounts_total: number;
  /** 该作用域最早一笔官方明细；null = 整图空状态 */
  first_flow: string | null;
  /** 升序、定长（月度 28–31，年度 12）、不跳点 */
  points: CreditPoint[];
}

/**
 * 统计页两张图一次取回（`credit_scope_both`）。
 *
 * 同一年时后端只扫一遍数据文件，两个投影同源；跨年退化为两次扫描但只有一次 IPC。
 */
export interface CreditScopeBoth {
  /** 月度图：该月逐日 */
  days: CreditSeries;
  /** 年度图：固定 12 点 */
  months: CreditSeries;
  /**
   * 正在看的这个月还会不会补拉官方明细。
   *
   * true = 后台马上会发请求：空态应显示「正在加载」而不是「还没有官方明细」，
   * 否则用户会先看到一句错的结论，等补拉回来才变。
   */
  backfill_pending: boolean;
}

/**
 * 统计页的作用域：两张图共用一份。
 *
 * 只传 `account_id`（全局唯一）即可定位账号；`vendor` 与账号平台冲突时后端报错。
 * 两个都为 null = 全部平台。
 */
export interface CreditScope {
  vendor: string | null;
  account_id: string | null;
}

/** 一条活动流水 */
export interface ActivityEvent {
  at: number;
  account_id: string;
  label: string;
  vendor: string;
  kind: string;
  delta: number | null;
  text: string;
}

export interface StateView {
  version: string;
  data_dir: string;
  vault_kind: string;
  history_count: number;
  accounts: AccountView[];
  aggregate: Aggregate;
  trend: DayPoint[];
  events: ActivityEvent[];
  next_run_at: number | null;
  /** 今天到点但仍未签成功、且有错误信息的账号。 */
  checkin_alerts: CheckinAlert[];
  settings: Settings;
  platforms: PlatformCap[];
  mode: AppMode;
  remote: RemoteLink | null;
}

/** 今日签到异常（总览页提示用）。 */
export interface CheckinAlert {
  account_id: string;
  label: string;
  message: string;
}

/** 本机导入：某平台在当前电脑上的可用性 */
export interface LocalImportStatus {
  vendor: string;
  display: string;
  available: boolean;
  /** 登录态已找到，但读取它需要用户允许一次额外的本地操作 */
  needs_key: boolean;
  detail: string;
}

/** 远程模式下的连接信息 */
export interface RemoteLink {
  paired: boolean;
  base_url: string | null;
  server_name: string | null;
  device_id: string | null;
  error: string | null;
}

export interface ClientStatus {
  mode: AppMode;
  paired: boolean;
  base_url: string | null;
  server_name: string | null;
  device_id: string | null;
}

export interface OutcomeView {
  account_id: string;
  label: string;
  status: string;
  status_text: string;
  message: string;
  credit: number | null;
}

/**
 * 「客户端签到」的结果。
 *
 * 豆包工作的签到只能在官方客户端完成，这个命令只负责打开客户端；
 * `opened=false` 表示没找到安装、已退回打开官网。
 */
export interface ClientLaunch {
  opened: boolean;
  detail: string;
}
