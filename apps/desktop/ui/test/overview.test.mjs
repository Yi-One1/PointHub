/**
 * G2：总览 KPI 改造（含「今日变化」拆分为新增 / 消耗）。
 *
 * 断言的是「口径」而不是像素：
 * - 五张卡的顺序与文案按确认方案固定，防止后续改动又把合并卡塞回来；
 * - 积分总额卡不再用进度条，改用「已签 x/y · 最近采样」小字；
 * - 今日新增涨绿、今日消耗跌红，且消耗用 ruby 图标（不是灰化的绿图标）；
 * - 本月领取必须来自后端聚合（前端自己累加 events 会和电脑端口径打架）。
 */
import assert from "node:assert/strict";
import { existsSync, readFileSync, statSync } from "node:fs";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const UI_DIR = path.resolve(HERE, "..");
const APP = readFileSync(path.join(UI_DIR, "src", "App.tsx"), "utf8");
const CSS = readFileSync(path.join(UI_DIR, "src", "styles.css"), "utf8");
const TYPES = readFileSync(path.join(UI_DIR, "src", "types.ts"), "utf8");
const ASSETS = readFileSync(path.join(UI_DIR, "src", "assets.ts"), "utf8");
const COMMANDS = readFileSync(
  path.resolve(UI_DIR, "..", "src-tauri", "src", "commands.rs"),
  "utf8",
);
const ENGINE = readFileSync(
  path.resolve(UI_DIR, "..", "..", "..", "crates", "ph-engine", "src", "lib.rs"),
  "utf8",
);

test("KPI 顺序为 积分总额 → 今日新增 → 今日消耗 → 本月领取总积分 → 已签到", () => {
  const labels = ["积分总额", "今日新增", "今日消耗", "本月领取总积分", "已签到"];
  const positions = labels.map((label) => {
    const i = APP.indexOf(`<div className="klabel">${label}</div>`);
    assert.ok(i > 0, `缺少 KPI 卡：${label}`);
    return i;
  });
  const sorted = [...positions].sort((a, b) => a - b);
  assert.deepEqual(positions, sorted, "KPI 顺序与确认方案不一致");
});

test("旧的合并卡与历史文案不再出现在卡片标题里", () => {
  for (const old of ["今日变化", "积分合计", "下一次自动"]) {
    assert.ok(
      !APP.includes(`<div className="klabel">${old}</div>`),
      `仍有旧 KPI 标题：${old}`,
    );
  }
});

test("五张卡一行放得下，且窄窗规则仍在", () => {
  assert.match(CSS, /grid-template-columns: repeat\(5, minmax\(0, 1fr\)\);/);
  assert.match(CSS, /@media \(max-width: 980px\)[\s\S]*?\.kpis \{\s*grid-template-columns: repeat\(2,/);
});

test("积分总额卡用文字小字替代进度条", () => {
  assert.ok(!APP.includes('className="prog"'), "仍在渲染进度条");
  assert.ok(!/^\.prog\b/m.test(CSS), "样式里仍保留 .prog 规则");
  assert.match(APP, /已签 \$\{done\}\/\$\{enabled\.length\}/);
});

test("今日新增涨绿、今日消耗跌红，消耗显示负数并用 ruby 图标", () => {
  assert.ok(APP.includes('className={`kval ${upPositive ? "up" : ""}`}'));
  assert.ok(APP.includes('className={`kval ${downPositive ? "down" : ""}`}'));
  assert.ok(APP.includes('{downPositive ? "-" : ""}'), "消耗应带负号");
  assert.ok(APP.includes("credits(downPositive ? (todayDown ?? 0) : 0)"));
  assert.ok(APP.includes('tone={downPositive ? "ruby" : "ink"}'));
  assert.ok(APP.includes('tone={upPositive ? "jade" : "ink"}'));
  assert.match(CSS, /\.kval\.up \{\s*color: var\(--accent\);/);
  assert.match(CSS, /\.kval\.down \{\s*color: var\(--danger\);/);
});

test("正负号定宽，两张卡的数字起点对齐", () => {
  // Segoe UI 26px 下「+」≈17.6px、「-」≈9.9px；不定宽会让数字起点差 7.6px。
  assert.ok(APP.includes('<span className="ksign">{upPositive ? "+" : ""}</span>'));
  assert.ok(APP.includes('<span className="ksign">{downPositive ? "-" : ""}</span>'));
  assert.match(
    CSS,
    /\.kval \.ksign \{[\s\S]*?min-width:\s*0\.7em;[\s\S]*?text-align:\s*center;/,
  );
});

test("图标不再用滤镜把绿色染灰", () => {
  assert.ok(!CSS.includes(".kval.down .pts"), "仍在使用灰度滤镜方案");
});

test("三项 KPI 的小字说明使用积分明细聚合口径（G4）", () => {
  assert.ok(APP.includes("const flowLabel ="), "缺少 KPI 数据来源标签");
  assert.ok(APP.includes('"官方明细聚合"'), "缺少官方明细口径文案");
  assert.ok(APP.includes('"本机签到流水"'), "缺少签到兜底口径文案");
  assert.ok(
    APP.includes('<div className="kfoot">{flowLabel}</div>'),
    "今日新增 / 今日消耗 / 本月领取的小字应统一显示来源",
  );
  for (const old of ["签到实际到账", "含当天已用掉的", "较昨日余额"]) {
    assert.ok(
      !APP.includes(`<div className="kfoot">${old}</div>`),
      `旧口径小字应已移除：${old}`,
    );
  }
});

test("红色积分图标已登记且资源存在", () => {
  assert.ok(ASSETS.includes('import pointsRuby from "./assets/points/points-ruby.png";'));
  assert.ok(ASSETS.includes("ruby: pointsRuby,"), "POINTS_ICON 缺少 ruby 映射");
  assert.ok(ASSETS.includes('"bronze" | "ink" | "jade" | "ruby"'), "PointsTone 未包含 ruby");
  const png = path.join(UI_DIR, "src", "assets", "points", "points-ruby.png");
  assert.ok(existsSync(png), "points-ruby.png 不存在");
  assert.ok(statSync(png).size > 1000, "points-ruby.png 体积异常，可能是空文件");
});

test("三项 KPI 来自后端积分明细聚合，不在前端自行累加", () => {
  assert.match(TYPES, /interface DayPoint \{[\s\S]*up: number \| null;[\s\S]*down: number \| null;/);
  assert.match(
    TYPES,
    /interface Aggregate \{[\s\S]*today_gained: number \| null;[\s\S]*today_spent: number \| null;[\s\S]*flow_source: "usage" \| "checkin" \| "none";/,
  );
  assert.ok(APP.includes("view.aggregate.today_gained ?? todayPoint?.up ?? null"));
  assert.ok(APP.includes("view.aggregate.today_spent ?? todayPoint?.down ?? null"));
  assert.ok(
    !/events[^\n]*filter\([^\n]*kind === "checkin"/.test(APP),
    "前端不应自己从 events 汇总",
  );
});

test("G4/D47：bootstrap 只读本地数据，官方明细丢到后台补", () => {
  assert.match(COMMANDS, /const BOOTSTRAP_USAGE_TTL: i64 = 300;/);
  assert.match(COMMANDS, /engine\.plan_refresh_usage_all\(/);
  assert.match(COMMANDS, /Engine::fetch_backfill_batch\(batch\)/);
  const start = COMMANDS.indexOf("pub async fn bootstrap(");
  const end = COMMANDS.indexOf("pub async fn refresh_all(", start);
  const body = COMMANDS.slice(start, end);
  // 启动路径里不能再等补拉：界面必须立刻拿到本地数据（D47）。
  assert.ok(
    !body.includes("refresh_usage_on_bootstrap"),
    "bootstrap 里不能再直接 await 补拉明细",
  );
  assert.match(body, /kick_usage_refresh\(/, "补拉应丢到后台任务");
  // 后台补完要通知，否则 KPI 永远停在旧值。
  assert.match(COMMANDS, /app\.emit\("ph:\/\/changed", \(\)\)/);
  assert.match(COMMANDS, /app\.emit\("ph:\/\/usage-refreshed", \(\)\)/);
});

test("最近活动：卡片只留 4 条，「更多」弹窗复用同一行", () => {
  assert.ok(APP.includes("events.slice(0, 4)"), "卡片应只取前 4 条");
  assert.ok(APP.includes("events.length > list.length"), "超过 4 条时才显示「更多」");
  assert.match(APP, /className="btitle-btn"[\s\S]{0,60}?更多/, "缺少「更多」入口");
  assert.ok(APP.includes('className="modal-ev"'), "弹窗应使用加宽样式");
  assert.ok(APP.includes('className="ev-list"'), "弹窗列表需要独立滚动容器");
  assert.match(CSS, /\.ev-list \{[\s\S]*?max-height:[\s\S]*?overflow-y: auto;/);
  assert.match(CSS, /\.modal-ev \{\s*width: min\(520px, 100%\);/);
  // 后端一次多取一些流水，弹窗才能看到比卡片更多的记录。
  assert.match(COMMANDS, /recent_events\(48\)/);
});

test("最近活动始终显示平台标签，用于区分同名账号", () => {
  assert.match(ASSETS, /export const VENDOR_NAME/);
  assert.ok(ASSETS.includes('"workbuddy": "WorkBuddy"'));
  assert.ok(ASSETS.includes('"trae-cn": "Trae"'));
  assert.ok(ASSETS.includes('"qoder-cn": "Qoder"'));
  assert.ok(APP.includes("VENDOR_NAME[e.vendor]"), "活动行应显示平台名");
  assert.ok(APP.includes('className="ev-vendor"'));
  assert.match(CSS, /\.ev-vendor \{[\s\S]*?flex: none;/);
});

test("已签到优先于历史失败：今天的官方快照盖过上一次报错", () => {
  // 旧令牌失效留下的 last_error 不能在今天签到时继续显示「签到失败」。
  const fn = APP.slice(APP.indexOf("function statusOf("), APP.indexOf("function statusOf(") + 1200);
  const ok = fn.indexOf("a.checked_in_today === true && sampledToday(a.captured_at)");
  const err = fn.indexOf("if (a.last_error)");
  assert.ok(ok > 0, "缺少「已签到」判定");
  assert.ok(err > 0, "缺少「签到失败」判定");
  assert.ok(ok < err, "已签到必须排在 last_error 前面");
  assert.ok(APP.includes('text: "已签到"'), "状态文案应为「已签到」");
  assert.ok(APP.includes('text: "签到失败"'), "状态文案应为「签到失败」");
  assert.match(APP, /function sampledToday\(ts: number \| null\): boolean \{\s*if \(ts == null\) return false;\s*return new Date\(ts \* 1000\)\.toDateString\(\) === new Date\(\)\.toDateString\(\);/);
  // 今天已签仍要求采样时间是今天，昨天的快照不能冒充。
  assert.ok(APP.includes("sampledToday(a.captured_at)"));
});

// ========== G1 新增 ==========

test("G1 曲线卡片按钮：「月度 ›」改名为「更多 ›」", () => {
  // 曲线卡片的 btitle-btn 从「月度 ›」改为「更多 ›」（活动卡片本身已经叫「更多」，不受影响）
  assert.ok(
    !/曲线[\s\S]{0,200}?月度[\s\u00a0]*›/.test(APP),
    "曲线卡片不应再有「月度 ›」文案",
  );
  assert.match(
    APP,
    /title="去统计页看月度统计与年度统计"[\s\S]{0,40}?更多[\s\u00a0]*›/,
    "曲线卡片的 btitle-btn 应为「更多 ›」",
  );
  // 活动卡片的「更多」保持不变（overview.test.mjs 已有对应测试）
  assert.ok(APP.includes('className="modal-ev"'), "活动弹窗仍是 modal-ev 加宽样式");
});

// ========== G2 新增 ==========

test("G2 连签口径：界面用本机快照严格推算，不再直接读平台字段", () => {
  assert.match(COMMANDS, /let streaks = engine\.streaks\(\);/);
  assert.match(COMMANDS, /streak_days: streaks\.get\(&a\.id\)\.copied\(\)/);
  assert.ok(
    !COMMANDS.includes("snap.and_then(|s| s.streak_days)"),
    "平台返回的 streak_days 是活动累计天数，不能直接给界面",
  );
  assert.match(
    COMMANDS,
    /pub streak_days: Option<i64>/,
    "AccountView 仍保留 streak_days 字段，供前端统一显示",
  );
});

// ========== 总览状态语义：未知并入待签到 ==========

test("今天已采样但平台未给出签到状态时归入「待签到」，不再有「未开始」", () => {
  assert.ok(!APP.includes('text: "未开始"'), "「未开始」已合并到「待签到」");
  const todo = APP.indexOf('text: "待签到"');
  const notSampled = APP.indexOf('text: "未采样"');
  assert.ok(todo > 0, "缺少「待签到」状态");
  assert.ok(notSampled > todo, "「未采样」只留给今天完全没快照的账号");
  assert.ok(
    APP.includes("if (sampledToday(a.captured_at)) {"),
    "已采样但状态未知必须以今天是否采样为前置条件",
  );
  assert.ok(
    APP.includes("a.snapshot_note?.trim()"),
    "待签到要带上快照里的平台说明",
  );
  // 真失败仍优先于待签到。
  assert.ok(
    APP.indexOf("if (a.last_error)") < todo,
    "last_error（真失败）必须优先于「待签到」",
  );
});

test("AccountView 暴露 snapshot_note 并完成本地/远程映射", () => {
  assert.match(COMMANDS, /pub snapshot_note: Option<String>/);
  assert.match(COMMANDS, /snapshot_note: snap\.and_then\(\|s\| s\.note\.clone\(\)\)/);
  assert.match(COMMANDS, /snapshot_note: None/);
  assert.match(TYPES, /snapshot_note: string \| null;/);
});

// ========== 无签到活动：状态与调度 ==========

test("平台明确没有签到活动时显示「无签到活动」", () => {
  assert.ok(APP.includes("a.checkin_available === false"), "状态判定要读 checkin_available");
  assert.ok(APP.includes('text: "无签到活动"'), "缺少「无签到活动」文案");
  const fail = APP.indexOf("if (a.last_error)");
  const none = APP.indexOf('text: "无签到活动"');
  const todo = APP.indexOf('text: "待签到"');
  assert.ok(fail < none && none < todo, "无活动应排在真失败之后、待签到之前");
  assert.match(TYPES, /checkin_available: boolean \| null;/);
  assert.match(COMMANDS, /pub checkin_available: Option<bool>/);
  assert.match(COMMANDS, /checkin_available: snap\.and_then\(\|s\| s\.checkin_available\)/);
});

test("没有签到活动的账号不再进入自动签到队列", () => {
  assert.ok(
    ENGINE.includes(".filter(|a| latest.get(&a.id).and_then(|s| s.checkin_available) != Some(false))"),
    "due_accounts 必须跳过平台明确说没有活动的账号",
  );
});

test("本机导入面板统一提示退出/换号会让令牌失效", () => {
  assert.ok(
    APP.includes("账号在本机客户端退出登录后，令牌可能会同步失效"),
    "所有平台都要有失效提醒",
  );
  assert.ok(APP.includes("推荐优先使用网页登录"), "提醒要推荐网页登录");
  assert.ok(!APP.includes('vendor === "trae-cn"'), "提示不再只绑定 Trae");
});

// ========== G8：豆包工作「客户端签到」可点击 ==========

test("G8 豆包工作的「客户端签到」按钮可点击，点击后打开客户端", () => {
  // 只有豆包工作在不支持代签时才改走「打开客户端」，其它平台仍保持禁用。
  assert.ok(APP.includes('const clientOnly = a.vendor === "doubao-work" && !a.can_checkin;'));
  assert.ok(
    APP.includes("onClick={() => (clientOnly ? onOpenClient(a) : onCheckinOne(a))}"),
    "按钮点击要按平台分流",
  );
  assert.ok(
    APP.includes("(!clientOnly && (!a.has_credential || !a.can_checkin))"),
    "打开客户端不需要本机凭据；只有真正的代签才要求 can_checkin",
  );
  assert.ok(APP.includes("busy === `client-${a.id}`"), "打开客户端期间要显示处理中");
  assert.ok(APP.includes("<Overview\n"), "总览组件仍在渲染");
  assert.ok(APP.includes("onOpenClient={openClientCheckin}"));
  assert.match(APP, /openClientCheckin = \(a: AccountView\)[\s\S]{0,220}?api\.openClientCheckin\(a\.vendor\)/);

  // 前端只调命令，不自己拼注册表路径。
  assert.match(
    readFileSync(path.join(UI_DIR, "src", "api.ts"), "utf8"),
    /openClientCheckin: \(vendor: string\) =>\s*invoke<ClientLaunch>\("open_client_checkin", \{ vendor \}\)/,
  );
  assert.match(TYPES, /interface ClientLaunch \{[\s\S]*?opened: boolean;[\s\S]*?detail: string;/);
});

test("G8 后端按注册表线索找客户端，找不到时只提示、不开官网", () => {
  assert.match(COMMANDS, /pub async fn open_client_checkin/);
  assert.ok(COMMANDS.includes("crate::client_app::find_doubao_work_exe()"));
  assert.ok(COMMANDS.includes("crate::client_app::spawn_doubao_work(&exe)"));
  // 连接电脑模式不能打开本机客户端，也不能替电脑点。
  const start = COMMANDS.indexOf("pub async fn open_client_checkin(");
  const end = COMMANDS.indexOf("pub async fn open_data_dir(", start);
  const body = COMMANDS.slice(start, end);
  assert.ok(body.includes("AppMode::Remote"), "远程模式要单独处理");
  assert.ok(body.includes("请在电脑上打开豆包工作客户端签到"));
  assert.ok(body.includes("未检测到豆包工作客户端，请先安装客户端后再签到"));
  assert.ok(!body.includes("open_url"), "未安装时不应打开官网");
  const LIB = readFileSync(
    path.resolve(UI_DIR, "..", "src-tauri", "src", "lib.rs"),
    "utf8",
  );
  assert.ok(LIB.includes("pub mod client_app;"));
  assert.ok(LIB.includes("commands::open_client_checkin"));
});
