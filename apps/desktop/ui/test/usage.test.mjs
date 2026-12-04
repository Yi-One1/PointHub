/**
 * G1：官方积分明细（WorkBuddy 先行）。
 *
 * 断言的是「数据链路与入口」，不测像素：
 * - 后端有统一的明细模型与命令，WorkBuddy 走官方消耗接口；
 * - 统计消耗优先用官方每日汇总，缺失时才退回余额反推；
 * - 软件里有两个入口：账号卡片弹窗 + 左侧「明细」独立页；
 * - 官方与本机记录必须逐条标注来源，不能混在一起冒充官方数据。
 */
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const UI_DIR = path.resolve(HERE, "..");
const ROOT = path.resolve(UI_DIR, "..", "..", "..");
const read = (...p) => readFileSync(path.join(...p), "utf8");

import { loginRowText } from "../src/webSession.ts";

const APP = read(UI_DIR, "src", "App.tsx");
const TYPES = read(UI_DIR, "src", "types.ts");
const API = read(UI_DIR, "src", "api.ts");
const CSS = read(UI_DIR, "src", "styles.css");
const USAGE_LIST = read(UI_DIR, "src", "UsageList.tsx");
const USAGE_MODAL = read(UI_DIR, "src", "UsageModal.tsx");
const USAGE_SCREEN = read(UI_DIR, "src", "UsageScreen.tsx");
const COMMANDS = read(ROOT, "apps", "desktop", "src-tauri", "src", "commands.rs");
const ENGINE = read(ROOT, "crates", "ph-engine", "src", "lib.rs");
const WORKBUDDY = read(ROOT, "crates", "ph-providers", "src", "workbuddy.rs");
const TRAE = read(ROOT, "crates", "ph-providers", "src", "trae.rs");
const QODER = read(ROOT, "crates", "ph-providers", "src", "qoder.rs");
const WEB_LOGIN = read(ROOT, "apps", "desktop", "src-tauri", "src", "web_login.rs");
const LIB = read(ROOT, "apps", "desktop", "src-tauri", "src", "lib.rs");

test("统一明细模型：正负号表示获得/消耗，来源可区分官方与本机", () => {
  assert.match(TYPES, /export interface UsageItem \{[\s\S]*delta: number;[\s\S]*source: string;/);
  assert.match(TYPES, /export interface UsagePage \{[\s\S]*official: boolean;[\s\S]*spent: number;[\s\S]*gained: number;/);
  assert.match(TYPES, /interface PlatformCap \{[\s\S]*usage: boolean;/);
  assert.ok(USAGE_LIST.includes('it.source === "official" ? "官方" : "本机"'));
});

test("WorkBuddy 使用官方消耗明细接口，并带平台头", () => {
  assert.ok(WORKBUDDY.includes('const USAGE_PATH: &str = "/billing/meter/get-user-request-usage";'));
  assert.ok(WORKBUDDY.includes('.header("X-Client-Platform", "workbuddy")'));
  assert.ok(WORKBUDDY.includes("async fn usage_page("));
  assert.ok(WORKBUDDY.includes('"startTime"'));
  assert.ok(WORKBUDDY.includes('"pageNum"'));
  assert.match(WORKBUDDY, /has_more: \(page as u64\) \* \(page_size as u64\) < total as u64/);
});

test("后端命令：明细按日期区间与分页读取，远程模式拒绝", () => {
  assert.match(COMMANDS, /pub async fn usage_detail\(/);
  assert.match(COMMANDS, /account_id: String,[\s\S]*from: String,[\s\S]*to: String,/);
  assert.ok(COMMANDS.includes("plan_usage_detail("));
  assert.ok(COMMANDS.includes("fetch_usage_detail(&plan)"));
  assert.ok(COMMANDS.includes("apply_usage_detail(plan, fetched)"));
  assert.match(COMMANDS, /remote_guard\(state\.inner\(\)\)\.await\?;[\s\S]*parse_from_str/);
  assert.ok(COMMANDS.includes("page.unwrap_or(1)"));
  assert.ok(COMMANDS.includes("page_size.unwrap_or(10)"));
  assert.ok(COMMANDS.includes("force.unwrap_or(false)"));
  assert.ok(COMMANDS.includes("单次最多查看 30 天"));
});

test("统计与明细同源：只认官方每日汇总，缺数据留空", () => {
  assert.match(
    COMMANDS,
    /refresh_usage_all\(30, if force_usage \{ 0 \} else \{ 600 \}\)/,
  );
  assert.ok(
    COMMANDS.includes("run_refresh_impl(Some(&app), state.inner(), true)"),
    "手动刷新要强制更新",
  );
  // 已覆盖到昨天时只补两天，首次才回填 30 天
  assert.match(ENGINE, /let span = if covered \{ 2 \} else \{ days\.clamp\(1, 60\) \};/);
  // 首页按平台页大小请求，剩余页并发翻，不再串行 20 次
  assert.ok(ENGINE.includes("provider.usage_page_size().max(1)"));
  assert.ok(ENGINE.includes("join_all("));
  assert.match(ENGINE, /let usage = self\.store\.load_usage_cache\(\)\.unwrap_or_default\(\);/);
  // 获得/消耗都只取官方缓存；官方没有覆盖就返回 None
  assert.match(
    ENGINE,
    /let up = usage\.gained_on\(id, &key\)\.map\(\|g\| g\.max\(0\.0\)\);[\s\S]{0,160}let down = usage\.spent_on\(id, &key\)\.map\(\|s\| s\.max\(0\.0\)\);/,
  );
  // 本机签到兜底已删除，明细也只保留官方行
  assert.ok(!ENGINE.includes("local_grant_items"));
  assert.ok(ENGINE.includes('official_rows.retain(|i| i.source == "official")'));
  assert.ok(ENGINE.includes('all.retain(|i| i.source == "official")'));
  assert.ok(ENGINE.includes("官方明细读取失败："));
  // 明细页一次取全官方行，再统一分页
  assert.ok(ENGINE.includes("async fn fetch_usage_rows("));
  assert.ok(ENGINE.includes("let start = ((page as usize - 1) * page_size as usize).min(total);"));
});

test("明细两个入口：账号卡片弹窗 + 左侧独立页", () => {
  assert.match(APP, /type Tab = "overview" \| "accounts" \| "trends" \| "usage";/);
  assert.ok(APP.includes('label="积分明细"'), "左侧菜单要叫「积分明细」");
  assert.ok(!APP.includes('label="明细"'), "不能再显示旧名称「明细」");
  assert.match(APP, /<UsageScreen[\s\S]{0,160}onRefresh=\{refresh\}/);
  assert.ok(APP.includes("<UsageModal"));
  // 总览账号行整块可点开弹窗
  assert.ok(APP.includes('className="acell acell-btn"'));
  assert.ok(APP.includes("onClick={() => onOpenUsage(a.id)}"));
  // 账号页每行也有一个明细按钮
  assert.ok(APP.includes('title="积分明细"'));
  // 弹窗能跳到独立页
  assert.ok(USAGE_MODAL.includes("查看完整明细"));
  assert.ok(APP.includes("openUsage(usageAccountView.id)"));
  // 两个入口的刷新按钮完全等价：都刷新余额 + 明细，文案统一「刷新」。
  assert.ok(APP.includes('busy === "refresh" ? "刷新中…" : "刷新"'));
  assert.ok(!APP.includes("刷新积分"));
  assert.ok(!USAGE_SCREEN.includes("刷新明细"));
  assert.ok(!USAGE_MODAL.includes("刷新明细"));
  assert.ok(USAGE_SCREEN.includes('{refreshingAll ? "刷新中…" : "刷新"}'));
  assert.ok(USAGE_MODAL.includes('{refreshingAll ? "刷新中…" : "刷新"}'));
  // 刷新状态由 App 统一持有：明细页与弹窗都读 busy，切页后仍显示「刷新中」。
  assert.ok(USAGE_SCREEN.includes('const refreshingAll = busy === "refresh";'));
  assert.ok(USAGE_MODAL.includes('const refreshingAll = busy === "refresh";'));
  assert.ok(!USAGE_SCREEN.includes("setRefreshingAll"));
  assert.ok(!USAGE_MODAL.includes("setRefreshingAll"));
  // 手动/自动刷新后，明细页靠事件静默重取，不需要各自加定时器。
  assert.ok(USAGE_LIST.includes('"ph://usage-refreshed"'));
});

test("默认看近 7 天：今天 / 7 天 / 30 天，7 天在 30 天前面", () => {
  assert.ok(USAGE_MODAL.includes('presetRange("7")'));
  assert.ok(USAGE_SCREEN.includes('presetRange("7")'));
  assert.ok(USAGE_LIST.includes('["today", "今天"]'));
  assert.ok(USAGE_LIST.includes('["7", "7 天"]'));
  assert.ok(USAGE_LIST.includes('["30", "30 天"]'));
  const today = USAGE_LIST.indexOf('["today", "今天"]');
  const seven = USAGE_LIST.indexOf('["7", "7 天"]');
  const thirty = USAGE_LIST.indexOf('["30", "30 天"]');
  assert.ok(today >= 0 && seven > today && thirty > seven, "按钮顺序应为 今天 → 7 天 → 30 天");
});

test("明细列表有表头：时间 / 模型或对话 / 来源 / 积分，且滚动时冻结", () => {
  assert.ok(USAGE_LIST.includes('className="usage-head"'));
  assert.ok(USAGE_LIST.includes("<span>时间</span>"));
  assert.ok(USAGE_LIST.includes("<span>模型 / 请求</span>"));
  assert.ok(USAGE_LIST.includes("<span>来源</span>"));
  assert.ok(USAGE_LIST.includes("<span>积分</span>"));
  assert.match(
    CSS,
    /\.usage-head \{[\s\S]*grid-template-columns: 86px minmax\(0, 1fr\) 38px 96px;/,
  );
  assert.match(CSS, /\.usage-head \{[\s\S]*position: sticky;[\s\S]*top: 0;/);
  assert.match(CSS, /\.usage-scroll \{[\s\S]*overflow-y: auto;/);
});

test("总结行：获得在左、消耗在右，数值后带积分符号，并与列表分隔", () => {
  const gain = USAGE_LIST.indexOf("获得{");
  const spend = USAGE_LIST.indexOf("消耗{");
  assert.ok(gain >= 0 && spend > gain, "获得要排在消耗前面");
  assert.ok(USAGE_LIST.includes('PointsIcon tone="jade" size={10}'));
  assert.ok(USAGE_LIST.includes('PointsIcon tone="ruby" size={10}'));
  assert.match(CSS, /\.usage-summary \{[\s\S]*margin-bottom: 10px;/);
});

test("官方唯一：合计只标官方数据，缓存时明示「缓存」", () => {
  // 不再宣称获得含本机签到；数据来源只有官方。
  assert.ok(!USAGE_LIST.includes("获得含本机签到记录"));
  assert.ok(USAGE_LIST.includes('stale ? "缓存 · 官方数据" : "官方数据"'));
  assert.ok(USAGE_LIST.includes("官方接口暂时不可用"));
  assert.ok(CSS.includes(".usage-summary small.stale"));
  // 两个入口都把后端的 stale 传进合计行
  assert.ok(USAGE_SCREEN.includes("stale={data?.stale}"));
  assert.ok(USAGE_MODAL.includes("stale={data?.stale}"));
  // 空列表提示不再提本机签到
  assert.ok(!USAGE_LIST.includes("本机签到记录"));
  assert.ok(USAGE_LIST.includes("还没有官方明细"));
});

test("自定义时间范围：点击日期文本弹出两个日期框，最多 30 天", () => {
  assert.ok(USAGE_LIST.includes('type="date"'));
  assert.ok(USAGE_LIST.includes("最多可选 30 天"));
  assert.ok(USAGE_LIST.includes("rangeDayCount"));
  assert.ok(USAGE_LIST.includes('preset: "custom"'));
  assert.ok(USAGE_LIST.includes("formatRange"));
});

test("账号下拉顺序与「账号」页一致：按平台顺序分组", () => {
  assert.match(USAGE_SCREEN, /rank\.get\(a\.vendor\)/);
  assert.match(USAGE_SCREEN, /view\.platforms\.map\(\(p, i\) => \[p\.vendor, i\]\)/);
  assert.ok(!USAGE_SCREEN.includes('label="共 "'), "不再单独渲染账号名/条数行");
});

test("明细页按需取数，不进 bootstrap；按页替换而不是无限追加", () => {
  assert.ok(API.includes("usageDetail: ("));
  assert.ok(API.includes("accountId: string,"));
  assert.ok(API.includes('invoke<UsagePage>("usage_detail"'));
  assert.ok(!USAGE_LIST.includes("setItems((prev) => [...prev, ...res.items]);"));
  assert.ok(USAGE_LIST.includes("setState({ accountId, data: res });"), "翻页后直接替换当前页，并记住所属账号");
  assert.ok(USAGE_SCREEN.includes("data?.official"));
  assert.ok(!USAGE_SCREEN.includes('vendor === "workbuddy"'));
});

test("分页：默认 10 条/页，可切 10/50/100，页码可输入跳转", () => {
  assert.ok(USAGE_LIST.includes("USAGE_PAGE_SIZES = [10, 50, 100]"));
  assert.ok(USAGE_LIST.includes("条/页"));
  assert.ok(USAGE_MODAL.includes("useState(10)"));
  assert.ok(USAGE_SCREEN.includes("useState(10)"));
  assert.match(CSS, /\.usage-footer \{[\s\S]*justify-content: space-between;/);
  assert.match(CSS, /\.usage-footer-right \{[\s\S]*margin-left: auto;/);
  // 上一页/下一页只留符号，中间一个页码按钮，点击后变成输入框
  assert.ok(USAGE_LIST.includes('aria-label="上一页"'));
  assert.ok(USAGE_LIST.includes('aria-label="下一页"'));
  assert.ok(USAGE_LIST.includes("&lt;"));
  assert.ok(USAGE_LIST.includes("&gt;"));
  assert.ok(USAGE_LIST.includes('className="usage-page-input"'));
  assert.ok(USAGE_LIST.includes('type="number"'));
  assert.ok(!USAGE_LIST.includes("pageNumbers("));
});

test("独立明细页：列表随窗口高度伸缩，内部滚动，页脚留白", () => {
  assert.match(CSS, /\.usage-page \{\s*padding: 14px;\s*flex: 1;/);
  assert.match(
    CSS,
    /\.usage-page \.usage-scroll \{\s*flex: 1;\s*min-height: 180px;\s*max-height: none;\s*overflow-y: auto;/,
  );
  // 账号/时间范围/合计不随列表滚动
  assert.match(CSS, /\.usage-screen \{[\s\S]*height: 100%;[\s\S]*flex-direction: column;/);
  assert.ok(USAGE_SCREEN.includes('className="usage-screen"'));
});

test("G2 Trae：用网页登录态读官方明细，缺 Cookie 时提示登录网页", () => {
  assert.ok(TRAE.includes(
    'const USAGE_PATH: &str = "/trae/api/v1/pay/query_user_usage_group_by_session";',
  ));
  assert.ok(TRAE.includes("usage: true"));
  assert.ok(TRAE.includes("fn usage_ready(&self, cred: &Credential) -> bool"));
  assert.ok(TRAE.includes("cred.cookie"));
  assert.ok(TRAE.includes("fn parse_usage_page(body: &Value, page: u32, page_size: u32)"));
  assert.ok(TRAE.includes("delta: -credit.abs()"));
  // 实测：秒级时间戳、积分口径 usage_type=[7]、page_size 最大 50
  assert.ok(TRAE.includes("fn usage_body("));
  assert.ok(TRAE.includes("const USAGE_MAX_PAGE: u32 = 50;"));
  assert.ok(TRAE.includes("user_usage_group_by_sessions"));
  assert.ok(TRAE.includes('"usage_type": [7]'));
  assert.ok(TRAE.includes("amount_float"));
  assert.ok(TRAE.includes("usage_group_details"));
  assert.ok(TRAE.includes("user_input_preview"));
  assert.ok(TRAE.includes("fn parse_entitlement_grants"));
  assert.ok(TRAE.includes("user_entitlement_pack_list"));
  assert.ok(ENGINE.includes("usage_grants"));
  assert.ok(ENGINE.includes("provider.usage_ready(&stored)"));
  assert.ok(ENGINE.includes("pub fn set_web_cookie("));
  assert.ok(ENGINE.includes("web_name"));
  assert.ok(TRAE.includes("pub async fn web_user_info"));
  assert.ok(TRAE.includes("GetUserInfo"));
  assert.ok(TRAE.includes("ScreenName"));
  assert.ok(ENGINE.includes("官方明细需要先登录网页"));
});

test("G2 网页登录：软件内开窗、只存 Cookie、成功后通知明细刷新", () => {
  assert.ok(LIB.includes("pub mod web_login;"));
  assert.ok(LIB.includes("web_login::web_login"));
  assert.ok(WEB_LOGIN.includes('const WINDOW: &str = "web-login";'));
  assert.ok(WEB_LOGIN.includes('login_url: "https://www.trae.cn/login"'));
  assert.ok(WEB_LOGIN.includes('login_url: "https://qoder.com.cn/account/usage"'));
  assert.ok(WEB_LOGIN.includes("WebviewUrl::External"));
  assert.ok(WEB_LOGIN.includes("window.cookies()"));
  assert.ok(WEB_LOGIN.includes("sessionid"));
  assert.ok(WEB_LOGIN.includes("web_user_info(&cookie)"));
  assert.ok(
    WEB_LOGIN.includes(".set_web_cookie(&account_id, cookie, web_name, web_uid, csrf)"),
  );
  // 没有 OAuth 授权页的平台（豆包工作）：同一个窗口，登录成功后直接建账号。
  assert.ok(LIB.includes("web_login::web_login_new"));
  assert.ok(
    WEB_LOGIN.includes(".create_web_account(*v, None, cookie, web_name, web_uid, csrf)"),
  );
  assert.ok(API.includes('invoke<void>("web_login_new"'));
  // 每次打开先清掉旧网页登录态，保证登错号后能换号
  assert.ok(WEB_LOGIN.includes("clear_all_browsing_data"));
  // 只看到 sessionid 不能算登录完成：登录页的匿名会话也会带 sessionid
  assert.ok(WEB_LOGIN.includes('name == "uid_tt"'));
  assert.ok(WEB_LOGIN.includes("Err(Error::Auth(_))"));
  assert.ok(WEB_LOGIN.includes("网页账号与导入账号不一致"));
  assert.ok(WEB_LOGIN.includes('"ph://web-login"'));
  assert.ok(!WEB_LOGIN.includes("cookie={cookie}"), "Cookie 不能写日志");
  assert.ok(API.includes('invoke<void>("web_login"'));
  assert.ok(
    USAGE_LIST.includes(
      'const needRelogin = identityMismatch || session?.tone === "warn" || Boolean(webAuthFailed);',
    ),
    "登错号 / 可能过期 / 后端说登录态失效时，按钮文案应为「重新登录」",
  );
  assert.ok(
    USAGE_LIST.includes('const label = needRelogin ? "重新登录" : "网页登录";'),
    "其它失败（网络、5xx）不该让人白重登一次",
  );
  assert.ok(USAGE_LIST.includes('"ph://web-login"'));
  assert.ok(USAGE_SCREEN.includes("<UsageLoginHint"));
  assert.ok(USAGE_MODAL.includes("<UsageLoginHint"));
  // 已连接且身份一致时，即使当前范围 0 条也不显示入口；只在未登录或身份不一致时显示
  assert.ok(USAGE_LIST.includes("return !official || identityMismatch || dailyAggregate;"));
  assert.ok(USAGE_LIST.includes('"重新登录"'));
  assert.ok(!USAGE_LIST.includes("hasOfficialRows"), "无数据不再作为换号依据");
  assert.ok(!USAGE_SCREEN.includes("hasOfficialRows"));
  assert.ok(!USAGE_MODAL.includes("hasOfficialRows"));
  // 身份不一致时即使官方有数据（其实是登错号的数据）也必须保留换号入口
  assert.ok(TYPES.includes("identity_mismatch"));
  assert.ok(ENGINE.includes("let mut identity_mismatch = false;"));
  assert.ok(ENGINE.includes("identity_mismatch,"));
  assert.ok(USAGE_LIST.includes("identityMismatch"));
  assert.ok(
    USAGE_LIST.includes("shouldShowUsageLogin(official, vendor, identityMismatch, dailyAggregate)"),
  );
  assert.ok(USAGE_SCREEN.includes("identity_mismatch"));
  assert.ok(USAGE_MODAL.includes("identity_mismatch"));
  // 红字提醒排在登录按钮下方，并带左内边距
  // 切出再回来保留上次查看的账号
  assert.ok(USAGE_SCREEN.includes("ph.usage.last-account"));
  assert.ok(USAGE_SCREEN.includes("const selectAccount"));
  // 登录按钮上下间距对称
  assert.ok(CSS.includes("margin: 0 0 12px"));

  assert.ok(USAGE_SCREEN.indexOf("<UsageLoginHint") < USAGE_SCREEN.indexOf("data?.note"));
  assert.ok(USAGE_MODAL.indexOf("<UsageLoginHint") < USAGE_MODAL.indexOf("data?.note"));
  // 有登录入口时红字排在按钮右侧；无入口时单独一行
  assert.ok(USAGE_LIST.includes("usage-login-note"));
  assert.ok(CSS.includes(".usage-login-note"));
  assert.ok(USAGE_SCREEN.includes("note={showLogin ? data?.note : null}"));
  assert.ok(USAGE_MODAL.includes("note={showLogin ? data?.note : null}"));
  assert.ok(USAGE_SCREEN.includes("!showLogin && data?.note"));
  assert.ok(USAGE_MODAL.includes("!showLogin && data?.note"));
  assert.ok(USAGE_SCREEN.includes("usage-note"));
  assert.ok(USAGE_MODAL.includes("usage-note"));
  // 平台标识必须认后端序列化的 trae-cn，否则入口永远不显示
  assert.ok(USAGE_LIST.includes('vendor === "trae-cn"'));
  assert.ok(!USAGE_LIST.includes('vendor !== "trae"'));
  assert.ok(USAGE_SCREEN.includes("usageEmptyText"));
  assert.ok(USAGE_MODAL.includes("usageEmptyText"));
});

test("G3 Qoder：导入即看每日合计，网页登录后按对话", () => {
  // 令牌鉴权：热力图给出每日消耗，导入账号即可用
  assert.ok(QODER.includes("usage: true,"));
  assert.ok(QODER.includes("const HEATMAP_PATH"));
  assert.ok(QODER.includes("credits-heatmap"));
  assert.ok(QODER.includes("fn parse_heatmap"));
  assert.ok(QODER.includes("daily_aggregate: true"));
  // 网页会话：Cookie + CSRF，按对话读取消耗与官方获得
  assert.ok(QODER.includes("const WEB_USAGE_PATH"));
  assert.ok(QODER.includes("big_model_credits/histories"));
  assert.ok(QODER.includes("fn web_get("));
  assert.ok(QODER.includes("X-CSRF-TOKEN"));
  assert.ok(QODER.includes("fn has_web_session("));
  assert.ok(QODER.includes("fn parse_web_usage"));
  assert.ok(QODER.includes("quota_histories"));
  assert.ok(QODER.includes("pub async fn web_csrf"));
  assert.ok(QODER.includes("pub async fn web_user_info"));
  // 会话失效时退回每日合计，提示重新登录
  assert.ok(QODER.includes("网页登录态已失效"));
  // 引擎透传每日合计并保留缓存标记
  assert.ok(ENGINE.includes("daily_aggregate"));
  assert.ok(ENGINE.includes("Vendor::QoderCn"));
  assert.ok(TYPES.includes("daily_aggregate"));
  // 前端：Qoder 也显示登录入口，按钮文案区分「查看对话明细」
  assert.ok(USAGE_LIST.includes("supportsWebLogin"));
  assert.ok(USAGE_LIST.includes('vendor === "qoder-cn"'));
  // 这句文案在 v2 搬进了 loginRowText：直接跑那条规则，比 grep 文案更硬。
  assert.equal(
    loginRowText({
      session: null,
      needButton: true,
      dailyAggregate: true,
      busy: false,
    })?.text,
    "当前为官方每日合计；登录网页后可查看按对话明细",
  );
  assert.ok(USAGE_SCREEN.includes("daily_aggregate"));
  assert.ok(USAGE_MODAL.includes("daily_aggregate"));
  // 网页登录窗口支持 Qoder 并保存 CSRF
  assert.ok(WEB_LOGIN.includes("qoder::web_csrf"));
  assert.ok(WEB_LOGIN.includes("qoder.com.cn"));
  assert.ok(WEB_LOGIN.includes("web_csrf: csrf.clone()"));
});

test("明细打开与翻页：缓存优先，不整块闪成「正在读取」", () => {
  // 后端：明细行缓存落盘，过期只打 stale 标记，不再每次打开都阻塞等官方接口
  assert.ok(ENGINE.includes("load_usage_rows"));
  assert.ok(ENGINE.includes("save_usage_rows"));
  assert.ok(ENGINE.includes("remember_usage_rows"));
  assert.ok(ENGINE.includes("const USAGE_ROWS_TTL: i64 = 300;"));
  assert.ok(ENGINE.includes("stale = now - fetched_at >= USAGE_ROWS_TTL"));
  // 发放行并入同一次抓取：缓存命中（翻页）不再重复请求发放接口
  assert.ok(ENGINE.includes("rows.extend(grants)"));
  // 两处调用各司其职：明细页抓行、统计的每日汇总刷新；
  // 都不在翻页路径上，翻页只切内存里的同一份行。
  // 发放行分别服务：明细抓取、统计补拉、每日汇总刷新、内部组合方法。
  assert.ok(
    (ENGINE.match(/usage_grants\(/g) || []).length >= 3,
    "发放行要在明细抓取与统计刷新路径上取",
  );
  // 前端：只有完全没有数据时才显示整块占位，翻页/换账号保留旧列表
  assert.ok(USAGE_SCREEN.includes("const firstLoad = loading && data === null;"));
  assert.ok(USAGE_MODAL.includes("const firstLoad = loading && data === null;"));
  assert.ok(USAGE_SCREEN.includes('`usage-scroll${refreshing ? " refreshing" : ""}`'));
  assert.ok(USAGE_MODAL.includes('`usage-scroll${refreshing ? " refreshing" : ""}`'));
  // 缓存过期：先展示旧结果，再后台静默刷新
  assert.ok(USAGE_LIST.includes("res.stale"));
  assert.ok(USAGE_LIST.includes("load(true, true)"));
  assert.ok(TYPES.includes("stale?: boolean"));
  assert.match(CSS, /\.usage-scroll\.refreshing \{[\s\S]*opacity: 0\.55;/);
});

test("缓存命中后的静默刷新不会把加载态卡在 true", () => {
  // 静默刷新会推进请求序号；收尾若用序号判断，就会跳过 setLoading(false)，
  // 列表一直灰着（.usage-scroll.refreshing）直到切走再回来。
  assert.ok(USAGE_LIST.includes("loadingMine"), "加载态要单独记非静默请求的序号");
  assert.ok(
    USAGE_LIST.includes("if (!silent && loadingMine.current === mine) setLoading(false);"),
    "收尾必须按非静默序号清加载态",
  );
  assert.ok(
    !USAGE_LIST.includes("if (mine === seq.current && !silent) setLoading(false);"),
    "不能再用静默刷新也会推进的 seq 去清加载态",
  );
});

test("积分为 0 的行显示灰色「0」，不带加减号", () => {
  // 0 不能落进 gain 分支：既不该绿，也不该带「+」
  assert.ok(USAGE_LIST.includes("const zero = it.delta === 0;"));
  assert.ok(USAGE_LIST.includes('const sign = zero ? "" : spend ? "-" : "+";'));
  assert.ok(USAGE_LIST.includes('const tone = zero ? "ink" : spend ? "ruby" : "jade";'));
  assert.ok(
    USAGE_LIST.includes('`usage-delta ${zero ? "zero" : spend ? "spend" : "gain"}`'),
  );
  assert.match(CSS, /\.usage-delta\.zero \{\s*color: var\(--muted\);/);
});

test("明细列表在窄窗口也能读：来源列与金额列固定宽", () => {
  assert.match(CSS, /\.usage-row \{[\s\S]*grid-template-columns: 86px minmax\(0, 1fr\) 38px 96px;/);
  assert.match(CSS, /\.usage-delta\.spend \{\s*color: var\(--danger\);/);
  assert.match(CSS, /\.usage-delta\.gain \{\s*color: var\(--accent\);/);
  assert.match(CSS, /\.usage-modal \{[\s\S]*max-height: min\(780px, 88vh\);/);
});

// ========== G1 新增 ==========

test("G1 时间范围：超 30 天自动收敛（替换报错），锚点固定另一端", () => {
  // clampRange 替代 validateRange：不再返回错误文本，直接钳位返回
  assert.ok(!USAGE_LIST.includes("validateRange"), "旧的 validateRange 应被移除");
  assert.ok(USAGE_LIST.includes("export function clampRange("), "应有 clampRange 函数");
  assert.match(USAGE_LIST, /anchor: "from" \| "to" \| "both"/, "应有 anchor 参数指明锚点");
  // 三条钳位规则都要在
  assert.ok(USAGE_LIST.includes("if (a > today) a = today"), "规则1：from 不能选未来");
  assert.ok(USAGE_LIST.includes("if (b > today) b = today"), "规则1：to 不能选未来");
  assert.ok(USAGE_LIST.includes("if (a > b)"), "规则2：from ≤ to");
  assert.ok(USAGE_LIST.includes("rangeDayCount(a, b) > 30"), "规则3：区间 ≤ 30 天");
  // anchor="to" 时固定 to 改 from；anchor="from" 时固定 from 改 to
  assert.ok(USAGE_LIST.includes('if (anchor === "to")'), "to 锚点时改 from");
  assert.ok(USAGE_LIST.includes("a = addDays(b, -29)"), "to 锚点：from = to - 29");
  assert.ok(USAGE_LIST.includes("b = addDays(a, 29)"), "from 锚点：to = from + 29");
  assert.ok(USAGE_LIST.includes("if (b > today) b = today"), "收敛后 to 还要再卡今天");
});

test("G1 UsageRangeBar：选日期时即时收敛，不再有报错和禁用确定按钮", () => {
  // changeFrom / changeTo 两个回调里直接调 clampRange 并双写 draft
  assert.match(
    USAGE_LIST,
    /const changeFrom = \(val: string\) => \{\s*const \{ from, to \} = clampRange\(val, draftTo, "from"\);/,
    "选 from 时以 from 为锚点调 clampRange",
  );
  assert.match(
    USAGE_LIST,
    /const changeTo = \(val: string\) => \{\s*const \{ from, to \} = clampRange\(draftFrom, val, "to"\);/,
    "选 to 时以 to 为锚点调 clampRange",
  );
  // 不再有 draftError / disabled 按钮
  assert.ok(!USAGE_LIST.includes("draftError"), "不应再有 draftError 报错态");
  assert.ok(!USAGE_LIST.includes("disabled={draftError !== null}"), "确定按钮不应再因错误而禁用");
  assert.ok(!USAGE_LIST.includes("useMemo"), "不再需要 useMemo 算错误");
  assert.ok(USAGE_LIST.includes('className="usage-range-hint">最多可选 30 天'), "hint 改为静态提示");
  // 禁用手动键盘输入，只允许点日历选
  assert.ok(USAGE_LIST.includes('onKeyDown={(e) => e.preventDefault()}'), "键盘输入被阻止");
  assert.ok(USAGE_LIST.includes('onInput={(e) => e.preventDefault()}'), "input 事件也被阻止，防粘贴");
});

test("G1 明细页底部：显示条目数和总页数", () => {
  assert.ok(
    USAGE_LIST.includes("{total} 条数据，共 {pages} 页"),
    "底部文案应同时显示条数和页数",
  );
  assert.ok(!USAGE_LIST.includes('共 {total} 条数据"'), "旧的只显示条数的文案已移除");
  assert.ok(USAGE_LIST.includes("const pages = Math.max(1, Math.ceil(total / pageSize))"), "pages 变量已在组件内计算");
});

// ========== G1 明细隔离与行 key ==========

test("明细行 key 唯一且切账号不沿用上一个账号的数据", () => {
  // 官方 id 可能与旧缓存或同会话重复，前端用索引兜底。
  assert.match(USAGE_LIST, /export function usageRowKey\(item: UsageItem, index: number\): string/);
  assert.ok(USAGE_LIST.includes("key={usageRowKey(it, idx)}"), "明细行必须用稳定 key");
  // 数据带账号归属：旧账号的响应不显示。
  assert.match(
    USAGE_LIST,
    /const data = state && state\.accountId === accountId \? state\.data : null;/,
  );
  assert.ok(USAGE_LIST.includes("setState({ accountId, data: res })"), "请求结果要记录所属账号");
});

test("明细页平台与账号选择始终同源", () => {
  assert.match(
    USAGE_SCREEN,
    /const a = accounts\.find\(\(x\) => x\.id === accountId\);\s*if \(a\) return a\.vendor;/,
  );
  assert.ok(
    USAGE_SCREEN.includes("if (a && a.vendor !== platformId) setPlatformId(a.vendor);"),
    "账号换了平台也要同步平台框",
  );
});

test("豆包工作的网页登录入口与其它平台同处：明细页，不在账号行", () => {
  // 入口只放在明细区域是本项目的既有约定（见 UsageLoginHint 注释）。
  // 豆包此前在账号行单独放了一个 ↻ 按钮，这正是「和其它平台不一致」的来源。
  assert.ok(USAGE_LIST.includes('vendor === "doubao-work"'), "豆包要能显示网页登录入口");
  assert.ok(!APP.includes("登录网页"), "账号行不再单独放「登录网页」按钮");
});
