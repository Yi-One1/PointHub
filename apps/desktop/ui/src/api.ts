import { invoke } from "@tauri-apps/api/core";
import type {
  ClientLaunch,
  ClientStatus,
  CreditScope,
  CreditScopeBoth,
  DayPoint,
  LanInfo,
  LocalImportStatus,
  MainViewState,
  MonthPoint,
  OutcomeView,
  Settings,
  StateView,
  UpdateApply,
  UpdateCheck,
  UsagePage,
} from "./types";

// 所有后端调用集中在这里：前端组件不直接写命令名，
// 命令改名时只改这一处。

export const api = {
  bootstrap: () => invoke<StateView>("bootstrap"),
  /** 只读当前状态，不触发任何后台网络补拉 */
  currentState: () => invoke<StateView>("current_state"),
  lanInfo: () => invoke<LanInfo>("lan_info"),
  refreshAll: () => invoke<StateView>("refresh_all"),
  checkin: (ids?: string[]) => invoke<OutcomeView[]>("checkin", { ids: ids ?? null }),
  /** 豆包工作：打开官方客户端（找不到时打开官网），签到仍需在客户端里点 */
  openClientCheckin: (vendor: string) =>
    invoke<ClientLaunch>("open_client_checkin", { vendor }),
  travel: (id: string, action: "auto" | "status" | "claim" | "depart" = "auto", location?: number) =>
    invoke<string>("travel", { id, action, location: location ?? null }),
  removeAccount: (id: string) => invoke<void>("remove_account", { id }),
  /** 指定平台（null 为全部）与区间的每日积分序列；趋势页「本月」传该月 1 号与天数 */
  creditDays: (vendor: string | null, from: string, days: number) =>
    invoke<DayPoint[]>("credit_days", { vendor, from, days }),
  /** 指定平台第一笔官方积分变化的日期；统计图从这天开始画 */
  creditFirstChange: (vendor: string | null) =>
    invoke<string | null>("credit_first_change", { vendor }),
  /** 某一年 1~12 月的三项汇总，固定 12 条（没采样的月 days 为 0） */
  creditYearMonths: (vendor: string | null, year: number) =>
    invoke<MonthPoint[]>("credit_year_months", { vendor, year }),
  /**
   * 统计页两张图一次取：月度（某月逐日）与年度（某年 12 个月）。
   *
   * 结构体整体传参（`scope` 里的 `account_id` 落 snake_case），避开 Tauri
   * 参数名的 camelCase 歧义。同一年时后端只扫一遍数据文件，两个投影同源；
   * 跨年（月度光标翻到别的年份）退化为两次扫描，但仍只有一次 IPC。
   */
  creditScopeBoth: (scope: CreditScope, monthYear: number, month: number, year: number) =>
    invoke<CreditScopeBoth>("credit_scope_both", { scope, monthYear, month, year }),
  /** 某账号的积分明细；只返回官方数据，未登录网页或接口失败时为空并带提示 */
  usageDetail: (
    accountId: string,
    from: string,
    to: string,
    page = 1,
    pageSize = 10,
    force = false,
  ) =>
    invoke<UsagePage>("usage_detail", {
      accountId,
      from,
      to,
      page,
      pageSize,
      force,
    }),
  /** 打开软件内网页登录窗口，成功后把 Cookie 保存到该账号并发 ph://web-login 事件 */
  webLogin: (accountId: string) => invoke<void>("web_login", { accountId }),
  /**
   * 没有 OAuth 授权页的平台用：打开同一个登录窗口，登录成功后直接建账号。
   * 豆包工作走这条，入口位置与其它平台的「网页登录」一致。
   */
  webLoginNew: (vendor: string) => invoke<void>("web_login_new", { vendor }),
  /** 重复导入时回答：用这次的新登录信息覆盖，还是保留原来的 */
  confirmReimport: (requestId: string, useNew: boolean) =>
    invoke<void>("confirm_reimport", { requestId, useNew }),
  /** 改账号名；改过之后重复导入不再用平台昵称覆盖 */
  renameAccount: (id: string, label: string) =>
    invoke<string>("rename_account", { id, label }),
  /** 扫描本机客户端登录态（只读、不联网） */
  localImportScan: () => invoke<LocalImportStatus[]>("local_import_scan"),
  /** 从本机客户端登录态导入；后端先验证余额再落库。allowKeyFetch 只在用户明确同意后传 true。 */
  localImport: (vendor: string, allowKeyFetch = false) =>
    invoke<string>("local_import", { vendor, allowKeyFetch }),
  /** 打开该平台官方登录页；登录成功后后端自动建账号并发 ph://login 事件 */
  browserLogin: (vendor: string) => invoke<void>("browser_login", { vendor }),
  setAccountEnabled: (id: string, enabled: boolean) =>
    invoke<void>("set_account_enabled", { id, enabled }),
  saveSettings: (settings: Settings) => invoke<StateView>("save_settings", { settings }),
  /** 保存平台显示顺序（总览 / 账号页拖拽结束后调用） */
  setPlatformOrder: (platforms: string[]) =>
    invoke<StateView>("set_platform_order", { platforms }),
  /** 保存某平台内的账号显示顺序（拖拽结束后调用） */
  setAccountOrder: (vendor: string, accounts: string[]) =>
    invoke<StateView>("set_account_order", { vendor, accounts }),
  /** 各分区的出厂默认值，用于「恢复默认设置」 */
  defaultSettings: () => invoke<Settings>("default_settings"),
  setBall: (enabled: boolean) => invoke<void>("set_ball", { enabled }),
  setBallExpanded: (expanded: boolean) => invoke<void>("set_ball_expanded", { expanded }),
  setBallAccount: (accountId: string | null) =>
    invoke<void>("set_ball_account", { accountId }),
  openDataDir: () => invoke<void>("open_data_dir"),
  /** 默认数据目录：发行版为程序目录下的 data，预览为项目里的 dist\data */
  defaultDataDir: () => invoke<string>("default_data_dir"),
  relocateData: (path: string) => invoke<string>("relocate_data", { path }),
  /** 把数据搬回默认目录，重启后生效并清理旧目录 */
  resetDataDir: () => invoke<string>("reset_data_dir"),
  /** 打开系统「选择文件夹」对话框；取消返回 null */
  pickDataDir: () => invoke<string | null>("pick_data_dir"),
  showMain: () => invoke<void>("show_main"),
  /** 记录关闭到托盘时所在的页面，供重建主窗口后恢复 */
  setMainView: (view: MainViewState) => invoke<void>("set_main_view", { view }),
  /** 取回上次隐藏前的页面（重启后是默认的总览） */
  resumeMainView: () => invoke<MainViewState>("resume_main_view"),
  quit: () => invoke<void>("quit_app"),
  /** 远程模式：当前连接状态 */
  clientStatus: () => invoke<ClientStatus>("client_status"),
  /** 远程模式：用配对码连接电脑 */
  clientPair: (baseUrl: string, code: string) =>
    invoke<ClientStatus>("client_pair", { baseUrl, code }),
  /** 远程模式：断开并回到本机模式 */
  clientUnpair: () => invoke<ClientStatus>("client_unpair"),
  /** 查最新版本；latest 为 null 表示已是最新 */
  updateCheck: () => invoke<UpdateCheck>("update_check"),
  /** 下载并安装更新（Windows 安装版静默安装并自动重启；安卓走应用内安装器） */
  updateApply: () => invoke<UpdateApply>("update_apply"),
  /** 运行已下载的安装包（只允许 updates 目录内的文件） */
  updateRunInstaller: (path?: string | null) =>
    invoke<string>("update_run_installer", { path: path ?? null }),
  /** 手动下载兜底：打开 Releases 页面 */
  updateOpenPage: () => invoke<void>("update_open_page"),
  openProjectLink: (link: "repo" | "issues") =>
    invoke<void>("open_project_link", { link }),
};
