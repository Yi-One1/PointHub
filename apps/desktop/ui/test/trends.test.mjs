/**
 * 统计页（上一版叫「趋势」）：月度统计 + 年度统计两张曲线图 + 平滑曲线。
 *
 * 用户验收的问题逐条落成断言：
 * 1. 曲线要平滑（单调三次插值，不过冲）；
 * 2. 「月度 ›」不再开弹窗，改为切到左侧「统计」页，页内可切月份与年份；
 * 3. 平台弹窗只留近 7 日；
 * 4. 总览「近 7 日积分变化」卡片保留，按钮改成跳转；
 * 5. 图例按图独立，不能共用一份 state；
 * 6. 菜单与平台按钮不再叫「趋势」，年度图逐月标注，页面字号放大，
 *    右上角「返回总览」删除。
 *
 * 这些都是「源码里看得见的结构约束」，跑不了组件就守源码：一次改动把某条
 * 约束抹掉时，这里必须红。
 */
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const UI_DIR = path.resolve(HERE, "..");
const APP = readFileSync(path.join(UI_DIR, "src", "App.tsx"), "utf8");
const CHART = readFileSync(path.join(UI_DIR, "src", "TrendChart.tsx"), "utf8");
const MODAL = readFileSync(path.join(UI_DIR, "src", "TrendModal.tsx"), "utf8");
const TRENDS = readFileSync(path.join(UI_DIR, "src", "TrendsScreen.tsx"), "utf8");
const USAGE_SCREEN = readFileSync(path.join(UI_DIR, "src", "UsageScreen.tsx"), "utf8");
const USAGE_MODAL = readFileSync(path.join(UI_DIR, "src", "UsageModal.tsx"), "utf8");
const ICONS = readFileSync(path.join(UI_DIR, "src", "icons.tsx"), "utf8");
const API = readFileSync(path.join(UI_DIR, "src", "api.ts"), "utf8");
const CSS = readFileSync(path.join(UI_DIR, "src", "styles.css"), "utf8");
const COMMANDS = readFileSync(path.join(UI_DIR, "..", "src-tauri", "src", "commands.rs"), "utf8");
const ENGINE = readFileSync(
  path.resolve(UI_DIR, "..", "..", "..", "crates", "ph-engine", "src", "lib.rs"),
  "utf8"
);

test("左侧菜单新增「统计」一栏，且在远程模式下不出现", () => {
  assert.match(
    APP,
    /type Tab = "overview" \| "accounts" \| "trends" \| "usage";/,
    "Tab 要含 trends 与 usage",
  );
  assert.ok(ICONS.includes("export function IconTrend"), "需要一枚趋势图标");
  assert.ok(APP.includes("<IconTrend />"), "菜单项要用趋势图标");
  assert.ok(APP.includes('label="统计"'));
  // 远程模式下 credit_* 命令会被后端拒绝，入口直接隐藏而不是点了报错
  assert.match(APP, /view\.mode !== "remote" && \(\s*<NavItem[\s\S]{0,200}label="统计"/);
});

test("「趋势」这个说法在两处用户可见位置都换掉（菜单 / 平台按钮）", () => {
  // 菜单与页面标题一致，都叫「统计」——页面装的是按月、按年的汇总，不是预测
  assert.ok(APP.includes('label="统计"'));
  assert.ok(TRENDS.includes("<h1>统计</h1>"));
  assert.ok(!APP.includes('label="趋势"'), "菜单不该再出现「趋势」");
  assert.ok(!TRENDS.includes("<h1>趋势</h1>"));
  // 平台卡片右上角的按钮直接说明弹窗内容（曲线），与菜单名刻意不同
  assert.match(
    APP,
    /title=\{`查看 \$\{g\.display\} 的积分曲线`\}\s*>\s*曲线\s*<\/button>/,
    "平台按钮文案应为「曲线」"
  );
  assert.ok(!/>\s*趋势\s*</.test(APP), "总览里不该再有「趋势」按钮字样");
});

test("统计页有「月度统计」与「年度统计」两个区块，各取各的数据", () => {
  assert.ok(TRENDS.includes("月度统计"));
  assert.ok(TRENDS.includes("年度统计"));
  // 新版命令：作用域结构体整体传参，月度带 year/month、年度只带 year
  assert.match(TRENDS, /\.creditScopeDays\(scopeObj,/, "本月每日走 credit_scope_days");
  assert.match(TRENDS, /\.creditScopeMonths\(scopeObj, year\)/, "本年度走 credit_scope_months");
  // 两条曲线都走共用映射（唯一口径在 stats.toStatsPoints，null 原样保留）
  assert.ok(TRENDS.includes("toStatsPoints(days.points, false)"));
  assert.ok(TRENDS.includes("toStatsPoints(months.points, true)"));
  // 年度图必须是 12 个点：接口固定返回 12 条，标签用 1月…12月
  assert.ok(CHART.includes("`${Number(m.month.slice(5))}月`"));
  // 没数据的月/年给空状态，不画空白坐标轴
  assert.ok(TRENDS.includes("所选时段还没有官方数据"));
  assert.ok(TRENDS.includes("所选年份还没有官方数据"));
});

test("两张图的请求错误各记各的，不互相抹掉", () => {
  assert.ok(TRENDS.includes("const [dayError, setDayError]"));
  assert.ok(TRENDS.includes("const [monthError, setMonthError]"));
  assert.ok(!/const \[error, setError\] = useState/.test(TRENDS), "不该再共用一个 error");
  // 月度卡片只渲染 dayError，年度卡片只渲染 monthError
  const dayCard = TRENDS.slice(TRENDS.indexOf("月度统计 ·"), TRENDS.indexOf("年度统计 ·"));
  assert.ok(dayCard.includes("{dayError &&"), "本月区块应只显示 dayError");
  assert.ok(!dayCard.includes("monthError"), "本月区块不该显示年份请求的错误");
  const yearCard = TRENDS.slice(TRENDS.indexOf("年度统计 ·"));
  assert.ok(yearCard.includes("{monthError &&"), "本年度区块应只显示 monthError");
  assert.ok(!yearCard.includes("dayError"), "本年度区块不该显示月份请求的错误");
});

test("远程模式配对成功时把用户从趋势页送回总览（不留白屏）", () => {
  assert.match(
    APP,
    /useEffect\(\(\) => \{\s*if \(view\?\.mode === "remote" && tab === "trends"\) setTab\("overview"\);\s*\}, \[view\?\.mode, tab\]\);/,
    "缺这条兜底，停在趋势页时配对成功会只剩空白主区"
  );
});

test("月份/年份切换器：不越过今天，越界时按钮 disabled", () => {
  // 文案仍是四条 aria-label，只是改由 PeriodNav 的 prevAria/nextAria 传进去
  // （两处共用同一个切换器，避免两份复制粘贴的按钮）。
  for (const t of ['"上一个月"', '"下一个月"', '"上一年"', '"下一年"']) {
    assert.ok(TRENDS.includes(t), `缺少切换器文案 ${t}`);
  }
  assert.match(TRENDS, /aria-label=\{prevAria\}/);
  assert.match(TRENDS, /aria-label=\{nextAria\}/);
  assert.ok(TRENDS.includes("canNext={canNextMonth}"), "已到当前月时「下一个」应禁用");
  assert.ok(TRENDS.includes("canNext={canNextYear}"), "已到今年时「下一年」应禁用");
  assert.match(TRENDS, /disabled=\{!canNext\}/, "禁用态要真的落到按钮上");
  assert.match(TRENDS, /const atCurMonth = cursor\.year === curYear && cursor\.month === curMonth;/);
  // stepMonth/stepYear 自己也要兜底，不能只靠按钮 disabled
  assert.match(TRENDS, /nextYear > curYear \|\| \(nextYear === curYear && nextMonth > curMonth\)/);
  assert.match(CSS, /\.seg-item:disabled\s*\{[^}]*opacity/);
});

test("图例按图独立：趋势页两次 useTrendVisible，不共用一份 state", () => {
  const calls = TRENDS.match(/useTrendVisible\(\)/g) ?? [];
  assert.ok(calls.length >= 2, `趋势页要两次独立调用，实际 ${calls.length} 次`);
  assert.ok(TRENDS.includes("const [monthVisible, toggleMonth] = useTrendVisible();"));
  assert.ok(TRENDS.includes("const [yearVisible, toggleYear] = useTrendVisible();"));
  // 两张图各用各的变量，绝不能拿同一个 visible 喂两张图
  assert.ok(TRENDS.includes("visible={monthVisible}"));
  assert.ok(TRENDS.includes("visible={yearVisible}"));
  // 趋势页不从父组件接 visible（接了就又变成共用一份）
  assert.ok(!/visible\??\s*:\s*TrendKey\[\]/.test(TRENDS), "趋势页不该有 visible 入参");
  // 总览卡片、平台弹窗各自也是独立一份
  assert.ok((APP.match(/useTrendVisible\(\)/g) ?? []).length >= 1);
  assert.ok(MODAL.includes("useTrendVisible()"));
  assert.ok(!/visible=\{trend\.visible\}/.test(APP));
});

test("平台弹窗里不再有月度/年度两级的任何残留", () => {
  assert.ok(!MODAL.includes("creditYearMonths"), "弹窗不该再取月度汇总");
  assert.ok(!MODAL.includes("openMonth"), "弹窗不该再有「进入某月」状态");
  assert.ok(!MODAL.includes("返回月度"), "弹窗不该再有二级返回");
  assert.ok(!MODAL.includes("monthDays"));
  assert.ok(!MODAL.includes("mlist"));
  // 只保留曲线 + 去统计页的入口
  assert.ok(MODAL.includes("<h4>曲线</h4>"));
  assert.ok(MODAL.includes("更多"));
});

test("总览卡片按钮触发切页，而不是开弹窗", () => {
  assert.match(APP, /const openTrends = useCallback\(\(vendor: string \| null\) => \{\s*setTrendScope\(vendor\);\s*setTab\("trends"\);/);
  assert.ok(APP.includes("onOpenMonths={view.mode === \"remote\" ? undefined : () => onOpenTrends(null)}"));
  // 弹窗底部按钮同样走这条路径（先关弹窗再切页）
  assert.match(APP, /onOpenTrends=\{\(\) => \{[\s\S]{0,160}setModalScope\(null\);[\s\S]{0,80}onOpenTrends\(vendor\);/);
  // 趋势页平台筛选受控：从弹窗进来只显示该平台
  assert.ok(APP.includes("scope={trendScope}"));
  assert.ok(APP.includes("onScope={setTrendScope}"));
});

test("平滑曲线的接线：贝塞尔、双条件免过冲、按空值切段", () => {
  // 真正的「不过冲」由 smooth.test.mjs 按采样点数值验证；这里只守接线没被拆掉。
  assert.ok(CHART.includes("export function smoothPath("), "平滑函数要在，且可被审查");
  assert.match(CHART, /out \+= ` C\$/, "相邻点之间用三次贝塞尔的 C 段");
  // 免过冲的两个条件：切向量与斜率同号 + 圆盘限幅
  assert.match(CHART, /if \(a < 0 \|\| b < 0\)/, "异号切线必须归零，否则拐点处必然过冲");
  assert.ok(CHART.includes("s > 9"), "缺少 s > 9 的单调性限幅，曲线会在 0 附近探头");
  assert.ok(CHART.includes("const t = 3 / Math.sqrt(s);"));
  // 平坦段切线归零，避免平台段鼓包
  assert.match(CHART, /if \(d\[i\] === 0\) \{[\s\S]{0,120}m\[i\] = 0;\s*m\[i \+ 1\] = 0;/);
  // 空值按连续段切开，各自平滑（跨空档平滑会把「没数据」画成斜线）
  assert.ok(CHART.includes("export function segmentsOf("), "断线切段逻辑要可被审查");
  assert.match(CHART, /segmentsOf\(values\)[\s\S]{0,200}smoothPath\(/s, "line() 要按段平滑");
  // 只有一个有效点时保持 ±9px 横线；两个点时直线即可
  assert.ok(CHART.includes("pts.length === 1"));
  assert.ok(CHART.includes("pts.length === 2"));
  assert.ok(!/drawn\.map\(\(pt, i\) => `\$\{i === 0 \? "M" : "L"\}/.test(CHART), "旧的折线直连应已删除");
});

test("统计起点：首次官方积分变化；起点后三条线同时存在", () => {
  // 后端给出当前平台范围的第一条官方变化。
  assert.ok(ENGINE.includes("pub fn first_flow_date("));
  assert.ok(COMMANDS.includes("pub async fn credit_first_change("));
  assert.ok(API.includes('"credit_first_change"'));
  // 命令必须在 Tauri 里注册，否则前端调用会直接报错。
  const LIB = readFileSync(
    path.join(UI_DIR, "..", "src-tauri", "src", "lib.rs"),
    "utf8"
  );
  assert.ok(LIB.includes("commands::credit_first_change"));

  // 新版不再单独查一次「首次变化」：`CreditSeries.first_flow` 已经带回来了，
  // 多打一次命令就多一个可能对不上的口径。两类空状态都靠它：
  // 整图没有官方明细 → 提示去刷新；该时段没数据 → 换个月/年。
  assert.ok(TRENDS.includes("days.first_flow === null"));
  assert.ok(TRENDS.includes("months.first_flow === null"));
  assert.ok(TRENDS.includes("还没有官方明细数据，点刷新补拉"), "整图空状态要给下一步动作");
  assert.ok(!TRENDS.includes("creditFirstChange("), "不得再发第二次请求取起点");

  // 坐标系固定完整：月 1 号到月末、年 1–12 月，点数由后端保证（定长、不跳点），
  // 前端不再用 maskTrend 前后裁、也不补 0。
  assert.ok(
    TRENDS.includes("monthSpan = daysInMonth(cursor.year, cursor.month)"),
    "月度时段边界要算出来（补拉事件与覆盖说明共用一份）",
  );
  assert.ok(TRENDS.includes("setDays(series)"), "月度取整月数据");
  assert.ok(TRENDS.includes("setMonths(series)"), "年度取完整 12 个月，不裁剪");
  assert.ok(!TRENDS.includes("maskTrend("), "左边界空白由后端给，前端不再裁");
  // 左边界造成的空白要有交代：时段早于 first_flow 时给一句「数据自 … 起」
  assert.match(TRENDS, /coverageLine\(monthStart, monthEnd, days\.first_flow\)/);
  assert.match(TRENDS, /coverageLine\(yearStart, yearEnd, months\.first_flow\)/);
  assert.ok(TRENDS.includes('className="hint stats-coverage"'));
  assert.ok(CHART.includes("i >= from && i < to"));

  // fillTrend 的数值口径：新增/消耗补 0，总额向前沿用/回填（总览卡片仍在用）。
  const start = CHART.indexOf("export function fillTrend");
  assert.ok(start >= 0, "fillTrend 必须存在");
  const bodyStart = CHART.indexOf("{", start);
  const bodyEnd = CHART.indexOf("\n}", bodyStart);
  assert.ok(bodyStart > 0 && bodyEnd > bodyStart, "取不到 fillTrend 函数体");
  const fillTrend = new Function("points", CHART.slice(bodyStart + 1, bodyEnd));
  const got = fillTrend([
    { label: "10-19", total: null, up: null, down: null },
    { label: "10-20", total: null, up: 100, down: null },
    { label: "10-21", total: 500, up: null, down: 20 },
    { label: "10-22", total: null, up: null, down: null },
  ]);
  assert.deepEqual(
    got.map((p) => [p.total, p.up, p.down]),
    [
      [500, 0, 0],
      [500, 100, 0],
      [500, 0, 20],
      [500, 0, 0],
    ],
    "起点后新增/消耗不能断线，总额要连续",
  );
});

test("缺数据的口径只有一处：三张图共用 toTrendPoints", () => {
  // 三个量各按各的可用性断线：总额要有余额，新增/消耗有值就画
  assert.match(CHART, /export function toTrendPoints\(/);
  assert.match(CHART, /total: r\.hasTotal \? r\.total : null/);
  assert.match(CHART, /up: r\.up,/, "新增按自己的 null 断线");
  assert.match(CHART, /down: r\.down,/, "消耗按自己的 null 断线");
  assert.ok(CHART.includes("export function dayTrendPoints("));
  assert.ok(CHART.includes("export function monthTrendPoints("));
  assert.ok(CHART.includes("hasTotal: d.known > 0"), "总额仍要求余额采样/反推");
  assert.ok(CHART.includes("has_flow ? m.up : null"), "年度图按 has_flow 画新增");
  // 三个调用点都不许再各写一份
  for (const [name, src] of [
    ["App.tsx 总览卡片", APP],
    ["TrendModal 曲线", MODAL],
  ]) {
    assert.ok(
      src.includes("dayTrendPoints("),
      `${name} 应调用 dayTrendPoints，而不是自己 map 一份`
    );
    assert.ok(
      !/total: d\.known > 0 \? d\.total : null/.test(src),
      `${name} 里还留着局部的断线规则`
    );
  }
  // 统计页换成新契约的映射（`CreditPoint` 已经带 null，不需要再判 known）
  assert.ok(TRENDS.includes("toStatsPoints("), "统计页应调用 stats.toStatsPoints");
  assert.ok(
    !/total: d\.known > 0 \? d\.total : null/.test(TRENDS),
    "统计页里还留着局部的断线规则"
  );
});

test("后端按年取 12 个月：固定 12 条、空月占位、删掉旧口径", () => {
  assert.ok(ENGINE.includes("pub fn monthly_series_of_year(&self, vendor: Option<Vendor>, year: i32) -> Vec<MonthPoint>"));
  assert.ok(!ENGINE.includes("pub fn monthly_series("), "旧的两套月口径已删除");
  assert.match(ENGINE, /\(1\.\.=12\)/);
  assert.ok(COMMANDS.includes("pub async fn credit_year_months("));
  assert.ok(!COMMANDS.includes("credit_months("), "旧命令已删除");
  assert.ok(COMMANDS.includes("年份应落在 2000–2100 之间"));
  assert.match(API, /creditYearMonths: \(vendor: string \| null, year: number\)/);
  assert.ok(!API.includes("creditMonths"));
});

// ---------------------------------------------------------------- 第二轮验收

/// 取出 `labelStep` 的函数体并编译成可执行函数（结构变了就报错，不静默跳过）。
function compileLabelStep(src) {
  const m = src.match(/export function labelStep\([^)]*\)[^{]*\{([\s\S]*?)\n\}/);
  assert.ok(m, "取不到 labelStep：函数被改名或不再是单层花括号的简单函数");
  return new Function("count", "all", m[1]);
}

test("年度图逐月标注（日线仍按 6 档抽稀）", () => {
  const step = compileLabelStep(CHART);
  assert.equal(step(12, true), 1, "12 个月必须逐点标注，缺哪个月一眼看得出");
  assert.equal(step(31), 6, "31 天仍要抽稀，否则标签糊成一团");
  assert.equal(step(12, false), 2, "不传 labelAll 时保持原来的 6 档");
  assert.equal(step(7), 2);
  assert.equal(step(1), 1, "只有一个点时不能除出 0 步长");

  // 年度那张图要真的把 labelAll 打开，日线那张不能打开
  assert.match(TRENDS, /points=\{mPoints\}[\s\S]{0,120}labelAll/);
  assert.ok(!/points=\{dPoints\}[^\n]*labelAll/.test(TRENDS), "本月每日不该逐日标注");
  // 组件侧确实用 labelStep 决定抽稀，而不是另写一份取整
  assert.match(CHART, /const step = labelStep\(points\.length, labelAll\);/);
});

test("统计页右上角只有刷新入口，不再有「返回总览」按钮", () => {
  assert.ok(!TRENDS.includes("返回总览"), "按钮文案应已删除");
  assert.ok(!TRENDS.includes("onBack"), "TrendsScreen 不该再收 onBack");
  assert.ok(!APP.includes("onBack="), "App 也不该再传 onBack");
  // 顶部按钮区只放「刷新」：余额与明细一起刷新，与总览 / 明细页同一条路径。
  const head = TRENDS.slice(TRENDS.indexOf('<div className="head">'), TRENDS.indexOf('<div className="field">'));
  assert.ok(head.includes('className="acts"'), "head 需要按钮区放刷新");
  assert.match(head, /title="刷新积分余额与明细"/);
  assert.ok(head.includes('{refreshing ? "刷新中…" : "刷新"}'), "刷新按钮要显示进行中");
});

test("统计页「刷新」调用总览同一条刷新路径，完成后重读起点并静默重绘两张图", () => {
  // App 把 total refresh 传进来，避免统计页另造一套刷新口径。
  assert.match(APP, /<TrendsScreen[\s\S]{0,200}?onRefresh=\{refresh\}/);
  assert.match(TRENDS, /onRefresh: \(\) => void \| Promise<void>;/);
  assert.match(TRENDS, /await onRefresh\(\)/);
  // 刷新会落新快照、补上明细 → 缓存整体作废，再静默重绘两张图（不闪空白）。
  assert.match(
    TRENDS,
    /cache\.current\.clear\(\);\s*loadDays\(true\);\s*loadMonths\(true\);/,
    "刷新后必须先作废缓存再静默重绘",
  );
  // 刷新期间禁用按钮，防连点叠请求。
  assert.match(TRENDS, /disabled=\{busy !== null\}/);
});

test("三页刷新按钮共用 App 的忙碌态：任何一页刷新，切页后仍显示「刷新中」", () => {
  // 唯一状态源：App 的 busy；各页不再自己维护 refreshingAll。
  assert.match(APP, /<TrendsScreen[\s\S]{0,240}?busy=\{busy\}/);
  assert.match(APP, /<UsageScreen[\s\S]{0,200}?busy=\{busy\}/);
  assert.match(APP, /<UsageModal[\s\S]{0,240}?busy=\{busy\}/);
  for (const src of [TRENDS, USAGE_SCREEN, USAGE_MODAL]) {
    assert.ok(
      src.includes('busy === "refresh"'),
      "刷新文案必须由 App 的 busy 推导",
    );
    assert.ok(!src.includes("setRefreshingAll"), "不得再各自维护刷新状态");
  }
  // 刷新期间所有入口都不可点，而不只是当前页。
  assert.match(TRENDS, /disabled=\{busy !== null\}/);
  assert.match(USAGE_SCREEN, /disabled=\{busy !== null \|\| !account\}/);
  assert.match(USAGE_MODAL, /disabled=\{busy !== null\}/);
});

test("统计页按需补拉官方明细：先秒开，补完静默重绘", () => {
  // 命令层：立刻返回现有序列，缺失日期在后台补
  assert.match(COMMANDS, /fn spawn_usage_backfill\(/);
  assert.match(COMMANDS, /"ph:\/\/usage-backfill",\s*UsageBackfillEvent/);
  assert.ok(COMMANDS.includes("plan_usage_backfill("));
  assert.ok(COMMANDS.includes("apply_backfill_account("));
  // 引擎：按自然月切段、已覆盖的区间跳过
  assert.ok(ENGINE.includes("pub async fn backfill_usage_range("));
  assert.ok(ENGINE.includes("usage_range_covered(&cache, id, *start, *end)"));
  // 发放行必须并入按天汇总，统计的「新增」才有官方数据可画
  assert.ok(ENGINE.includes("provider.usage_grants(account, cred, from, to).await"));
  assert.ok(ENGINE.includes("fn daily_usage_from_rows("));
  // 界面：静默重绘（不清空旧图），不再弹出「已按官方明细更新」提示
  assert.ok(TRENDS.includes('listen<BackfillPayload>("ph://usage-backfill"'));
  assert.ok(TRENDS.includes("loadDays(true)"));
  assert.ok(TRENDS.includes("loadMonths(true)"));
  assert.ok(!TRENDS.includes("已按官方明细更新"), "刷新完成提示应已删除");
});

test("年度图中间月无数据时总额线接上", () => {
  // 中间月完全没操作/采样，但前后月有余额：沿用前一个已知总额，避免断点。
  assert.ok(CHART.includes("let last: number | null = null;"));
  assert.ok(CHART.includes("const hasLater = points.slice(i + 1).some"));
  assert.ok(CHART.includes("total: last"));
  // 新增/消耗不伪造：没有流水仍保持 null。
  assert.ok(CHART.includes("up: m.has_flow ? m.up : null"));
  // 事件只重绘受影响的图，不再全部重载。
  assert.ok(TRENDS.includes("coversDay"));
  assert.ok(TRENDS.includes("payloadYear === year"));
});

test("有明细但当天没有余额采样：总额反推，新增/消耗照画", () => {
  // 后端：以采样为锚点，用「次日余额 − 次日净变化」向前补齐
  assert.ok(ENGINE.includes("let mut balance = per_day.clone();"));
  assert.ok(ENGINE.includes("insert((*id).to_string(), cur - (up - down))"));
  // 空状态按实际曲线点判断：只有明细、没有余额采样的时段也要画。
  assert.ok(TRENDS.includes("p.total !== null || p.up !== null || p.down !== null"));
  assert.ok(APP.includes("d.known > 0 || d.up !== null || d.down !== null"));
});

test("统计页字号与图高放大，且不波及总览卡片与平台弹窗", () => {
  // 放大挂在页面容器下
  assert.match(CSS, /\.trends-page \.tsec-head h4\s*\{\s*font-size: 15px/);
  assert.match(CSS, /\.trends-page \.taxis\s*\{\s*font-size: 11\.5px/);
  assert.match(CSS, /\.trends-page \.tlegend-item\s*\{[^}]*font-size: 12\.5px/);
  assert.match(TRENDS, /height=\{250\}/, "月度图要加高");
  assert.match(TRENDS, /height=\{230\}/, "年度图要加高");
  // 全局仍是原来的紧凑尺寸——否则总览卡片、弹窗会被一起顶大
  assert.match(CSS, /\.tsec-head h4 \{\s*margin: 0 auto 0 0;\s*font-size: 12px/, "全局小节标题保持 12px");
  assert.match(CSS, /^\.taxis \{\s*font-size: 9\.5px/m, "全局坐标轴保持 9.5px");
  assert.match(CSS, /\.tlegend-item \{\s*display: inline-flex;[\s\S]{0,200}?font-size: 11px/, "全局图例保持 11px");
});

test("网页登录成功后统计页立即重载，并作废旧每日汇总缓存", () => {
  // 后端：Qoder 网页登录补上官方发放能力后，必须作废该账号的每日汇总，
  // 否则整月「获得 0」会被 usage_range_covered 当成已覆盖，永远不重拉。
  assert.match(ENGINE, /cache\.days\.remove\(account_id\)/);
  assert.match(
    ENGINE,
    /usage_backfill_at[\s\S]{0,120}retain\(\|k, _\| !k\.starts_with\(&prefix\)\)/,
  );
  assert.ok(ENGINE.includes("sync_usage_cache_from_official"));
  // 前端：统计页监听网页登录事件，先作废缓存再静默重载月度/年度两张图。
  assert.match(
    TRENDS,
    /listen\("ph:\/\/web-login"[\s\S]{0,160}cache\.current\.clear\(\)[\s\S]{0,80}loadDays\(true\)[\s\S]{0,80}loadMonths\(true\)/,
  );
});

test("曲线起点不能晚于第一个有数据的点（上个月的总额不再整条消失）", () => {
  // 安装版实测：账号 11-01 才有官方流水，10-30 / 10-31 的余额由次日流水反推。
  // 旧逻辑把起点定在「首次变化」（11-01），整月都排在起点之前，maskTrend
  // 连那两天有余额的点一起抹掉 —— 切到上一个月时「积分总额」整条消失。
  const at = CHART.indexOf("export function startIndex");
  assert.ok(at >= 0, "startIndex 必须存在");
  const bodyStart = CHART.indexOf("{", at);
  const bodyEnd = CHART.indexOf("\n}", bodyStart);
  assert.ok(bodyStart > 0 && bodyEnd > bodyStart, "取不到 startIndex 函数体");
  const startIndex = new Function("fallback", "hasData", CHART.slice(bodyStart + 1, bodyEnd));

  const october = Array.from({ length: 31 }, (_, i) => i >= 29);
  assert.equal(startIndex(31, october), 29, "十月 30/31 有余额，起点要提前到 30 号");
  assert.equal(startIndex(31, Array(31).fill(false)), 31, "整月没数据才保持原起点");
  assert.equal(startIndex(5, Array(31).fill(true)), 0, "数据比首次变化更早时以数据为准");
  assert.equal(startIndex(0, october), 0, "起点已经是 1 号时不能再往前走");

  // 新版统计页不再自己算起点：左边界（回看窗口 + 该作用域首笔明细）由后端
  // 一次算好，`date < left` 的点三线全 null，前端原样画即可。startIndex 保留在
  // TrendChart 里，总览卡片将来若要按同样口径取起点可以直接用。
  assert.ok(!TRENDS.includes("startIndex("), "统计页不该自己裁剪起点（口径在后端）");
  assert.ok(TRENDS.includes("days.first_flow === null"), "整图空状态由信封的 first_flow 决定");
});
