/**
 * 统计页重做后的接线约束（用户逐条确认的交互规格）。
 *
 * 为什么守源码：这一页依赖 Tauri 命令与真实数据才有意义，跑不起组件；
 * 但下面每一条都是**一句话能说清的承诺**，被改动抹掉时必须红。
 * 曲线是否「平滑且不过冲」由 smooth.test.mjs 按采样点数值验证，
 * 读数口径由 stats.test.mjs 按返回值验证——这里只守「有没有接上」。
 */
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const UI_DIR = path.resolve(HERE, "..");
const read = (p) => readFileSync(path.join(UI_DIR, ...p.split("/")), "utf8");

const STATS = read("src/StatsChart.tsx");
const TRENDS = read("src/TrendsScreen.tsx");
const USAGE = read("src/UsageScreen.tsx");
const PICKER = read("src/PlatformSelect.tsx");
const STATS_LIB = read("src/stats.ts");
const API = read("src/api.ts");
const TYPES = read("src/types.ts");
const CSS = read("src/styles.css");
const APP = read("src/App.tsx");
const PKG = JSON.parse(read("package.json"));

test("新契约：类型与命令一层不落（字段名与 Rust 严格同名）", () => {
  for (const field of ["date", "total", "accounts", "up", "down", "sampled"]) {
    assert.match(TYPES, new RegExp(`^\\s+${field}[:?]`, "m"), `CreditPoint 缺字段 ${field}`);
  }
  for (const field of ["accounts_total", "first_flow", "points"]) {
    assert.match(TYPES, new RegExp(`^\\s+${field}[:?]`, "m"), `CreditSeries 缺字段 ${field}`);
  }
  assert.ok(TYPES.includes("account_id: string | null;"), "CreditScope 的账号字段必须落 snake_case");
  assert.ok(TYPES.includes("export interface CreditScopeBoth"), "两张图一次取的返回结构要落类型");
  // 结构体整体传参：命令名只在 api.ts 出现，组件不写命令名
  assert.match(
    API,
    /creditScopeBoth: \(scope: CreditScope, monthYear: number, month: number, year: number\) =>\s*invoke<CreditScopeBoth>\("credit_scope_both", \{ scope, monthYear, month, year \}\)/,
    "两张图必须共用一个合并命令（inc/dec 两个旧命令不再由本页调用）",
  );
  assert.ok(!API.includes("creditScopeDays"), "旧单图入口已从 api 层移除，避免悄悄退回两次请求");
  assert.ok(!API.includes("creditScopeMonths"), "旧单图入口已从 api 层移除，避免悄悄退回两次请求");
  assert.ok(!TRENDS.includes('invoke("'), "组件不得直接 invoke：命令名只在 api.ts 出现");
});

test("三条曲线复用 TrendChart 的平滑与切段，不重写贝塞尔", () => {
  assert.match(STATS, /from "\.\/TrendChart"/, "必须从现有模块引入，别抄一份");
  for (const name of ["smoothPath", "segmentsOf", "TREND_LABEL"]) {
    assert.ok(STATS.includes(name), `缺 ${name}：曲线公式不许在这里重写`);
  }
  // 每段单独平滑：先按空值切段，再逐段 smoothPath
  assert.match(STATS, /segmentsOf\(raw\)[\s\S]{0,220}smoothPath\(/);
  assert.ok(!STATS.includes("C${"), "这里不该出现自写的三次贝塞尔拼装");
  assert.ok(!/bezier|catmull/i.test(STATS), "不该自写插值公式");
  // 三条线的颜色沿用既有 token，不引入新色板
  assert.match(STATS, /total: "var\(--chart-total\)"/);
  assert.match(STATS, /up: "var\(--accent\)"/);
  assert.match(STATS, /down: "var\(--danger\)"/);
  assert.ok(!/linear-gradient|purple|pink/i.test(STATS + TRENDS), "不许紫粉渐变那一套");
});

test("补 0 只出现在画线那一处，读数里不许再有", () => {
  const plots = STATS.match(/\?\? 0/g) ?? [];
  assert.equal(plots.length, 1, `「?? 0」只允许出现在 plot()，实际 ${plots.length} 处`);
  assert.match(STATS, /const plot = \(v: number \| null\): number => v \?\? 0;/);
  // 画线用 plot，切段用原始值（否则 null 被填平，断线就消失了）
  assert.match(STATS, /segmentsOf\(raw\)/);
  assert.match(STATS, /yOf\(key\)\(plot\(raw\[i\]\)\)/);
  assert.ok(!STATS.includes("|| 0"), "StatsChart 里出现了 || 0：缺数据会被显示成 0");
  assert.ok(!TRENDS.includes("|| 0"), "TrendsScreen 里出现了 || 0：缺数据会被显示成 0");
  assert.ok(!TRENDS.includes("?? 0"), "TrendsScreen 不该补 0（补 0 只在 StatsChart 画线那一步）");
});

test("悬停读数：null 是破折号、倒推加 ≈、部分账号要说明", () => {
  assert.match(
    STATS,
    /readout\(cur\[k\], cur\.sampled, k !== "total", credits\)/,
    "读数必须走 stats.readout：null → —，倒推 → ≈",
  );
  // 副行文案由 pointNote（四态 + 长/短两版）产出，宽度判据由 fitNote 实测决定
  assert.match(
    STATS,
    /pointNote\(noteArgs\[0\], noteArgs\[1\], noteArgs\[2\], noteArgs\[3\], false, noteArgs\[4\]\)/,
  );
  assert.match(STATS, /fitNote\(/);
  assert.ok(!STATS.includes("width < 520"), "不许再用像素阈值决定文案长版/短版");
  assert.match(STATS, /<em>\{noteText\}<\/em>/, "「含 N/M 个账号」要出现在悬停卡里");
  // 读数说明只在 stats.ts 拼一次，两处图共用
  assert.match(STATS_LIB, /return `含 \$\{accounts\}\/\$\{accountsTotal\} 个账号`;/);
  assert.match(STATS_LIB, /return `只含 \$\{accounts\}\/\$\{accountsTotal\} 个账号`;/);
  assert.match(STATS_LIB, /return compact \? "只有流水" : "这段只有流水，无余额快照";/);
  assert.ok(!/`含 \$\{/.test(TRENDS), "页面不得自己拼「含 N/M 个账号」的模板串");
});

test("单点段画实心点 + 数值，不用 smoothPath 的短横线", () => {
  // 真机形态：年度图只有 11 月有数据 → 每段长度 1，smoothPath 会画成 9px 短横线，
  // 在整年坐标里就是三个悬空的记号，用户判定「图坏了」。
  assert.match(STATS, /const segmentsOfKey = \(key: TrendKey\) => \{/);
  assert.match(
    STATS,
    /idx\.length === 1\s*\?\s*""\s*:/,
    "段长 1 时必须不给路径（空串），smoothPath 不被调用",
  );
  assert.match(STATS, /\{singleMarks\.map\(\(m\) => \(/, "单点圆点与数值标签共用同一份布局");
  assert.match(STATS, /className="stats-val"/);
  assert.match(STATS, /r=\{3\}/, "单点画实心点（r=3）");
  // 防重叠的排布规则在 stats.stackLabels（行为断言见 stats.test.mjs）；
  // 这里只守接线：组件必须用那条规则，不能自己再写一份坐标计算。
  assert.match(STATS, /stackLabels\(/, "标签落点要走共用的排布规则");
  // 横向同理：标签不能居中对齐在点那一列，否则同 x 的其它线圆点会盖住数字。
  assert.match(STATS, /valueLabelAnchor\(/, "标签横向要给点让位，走共用规则");
  // 同一个点不许既画实心点又画小圈
  assert.match(STATS, /if \(singles\[k\]\?\.has\(i\)\) return null;/);
  // 短横线那段逻辑仍然只在 TrendChart 里（总览卡片继续用）
  assert.ok(!STATS.includes("pts.length === 1"), "统计页不该复制 smoothPath 的单点逻辑");
});

test("单点标签与圆点取自同一次布局：x 与 cx 同源，不是各算一遍", () => {
  // 真机缺陷的根因是接线：标签 x 用了点中心 cx，而不是布局算出的左边界。
  // 两个纯函数彼此自洽挡不住这种错，所以这里守「两处消费同一个布局结果」。
  assert.match(
    STATS,
    /const singleMarks = ordered\.map\(\(l, n\) => \{\s*const cx = x\(l\.i\);[\s\S]{0,220}?valueLabelAnchor\(cx,/,
    "标签锚点必须由点中心 cx 一次算出",
  );
  assert.match(
    STATS,
    /const markOf = new Map\(singleMarks\.map\(/,
    "圆点要按 key+下标取同一份布局",
  );
  assert.match(
    STATS,
    /<circle[\s\S]{0,160}?cx=\{m\.cx\}[\s\S]{0,80}?cy=\{m\.cy\}/,
    "单点圆点的 cx/cy 必须来自 singleMarks",
  );
  assert.match(
    STATS,
    /className="stats-val"[\s\S]{0,80}?x=\{m\.at\.x\}[\s\S]{0,60}?y=\{m\.ly\}[\s\S]{0,60}?textAnchor=\{m\.at\.anchor\}/,
    "标签的 x / text-anchor 必须来自 valueLabelAnchor 的返回",
  );
  assert.ok(!STATS.includes("x={x(l.i)}"), "标签不得直接拿点中心当文字起点");
  assert.ok(
    !/className="stats-val"[\s\S]{0,200}?textAnchor="middle"/.test(STATS),
    "单点标签不得居中压点",
  );
});

test("双轴：总额走左轴、新增消耗共用右轴，隐藏的线不撑轴", () => {
  assert.ok(STATS.includes("yTotal") && STATS.includes("yFlow"));
  assert.match(STATS, /const dom = domainOf\(points, visible\);/);
  // 轴跟着可见性走：某条线关掉后对应的轴整组不渲染
  assert.match(STATS, /\{showTotal && \(/);
  assert.match(STATS, /\{showFlow && \(/);
  // 但「开着却没有数据」的线也不能留轴：老年份只有官方明细、没有余额快照时，
  // 左轴会挂着 0–1 的假刻度，看起来像图画失败了。
  // 薄接线断言：显隐**规则本身**的矩阵在 stats.test.mjs（presenceOf / visibilityOf），
  // 这里只守「组件把规则的结果接到了渲染」，不匹配规则内部的写法——断写法会在
  // 重构时假红一次，白白消耗 QA 一轮复核。
  assert.match(STATS, /visibilityOf\(/, "组件必须用共用的显隐规则，不自己算布尔");
  assert.equal((STATS.match(/\{shown\.map\(/g) ?? []).length, 2, "线与点都按同一份结果画");
});

test("曲线图键盘可达：Tab 能进、方向键逐点读数", () => {
  assert.match(STATS, /role="img"/);
  assert.match(STATS, /tabIndex=\{0\}/);
  assert.match(STATS, /aria-label=\{`积分曲线/);
  for (const k of ["ArrowRight", "ArrowLeft", "Home", "End", "Escape"]) {
    assert.ok(STATS.includes(k), `缺 ${k}：键盘没法读数`);
  }
  assert.ok(STATS.includes("onBlur={() => setHover(null)}"), "失焦要收起悬停卡");
  assert.match(CSS, /\.stats-chart svg:focus-visible\s*\{[^}]*outline/, "焦点必须可见");
});

test("作用域三级：平台下拉 → 账号下拉，两张图共用一份", () => {
  // 第一级：与「积分明细」页同一个带图标的平台下拉；「全部平台」是空值选项
  assert.match(TRENDS, /<PlatformSelect\s+id="stats-platform"/);
  assert.match(TRENDS, /\{ value: "", label: "全部平台" \}/);
  assert.match(TRENDS, /\.\.\.view\.platforms\.map\(\(p\) => \(\{/);
  assert.ok(!TRENDS.includes("<VendorIcon"), "平台改成下拉后不再用图标按钮");
  // 账号下拉在平台右侧（同一行），选中具体平台后才出现
  assert.match(TRENDS, /<div className="stats-picker">/);
  assert.match(TRENDS, /\{vendor !== null && \(/);
  assert.ok(TRENDS.includes("<option value=\"\">全部账号</option>"));
  assert.match(TRENDS, /view\.accounts\.filter\(\(a\) => a\.vendor === vendor\)/);
  // 同一个 scopeObj 喂两张图，切平台/账号即重取（不做前端过滤）
  assert.match(TRENDS, /const scopeObj = useMemo<CreditScope>\(/);
  assert.equal(
    (TRENDS.match(/creditScopeBoth\(scopeObj, cursor\.year, cursor\.month, year\)/g) ?? []).length,
    1,
    "两张图共用一次合并请求，作用域都来自 scopeObj",
  );
  assert.ok(!TRENDS.includes("creditScopeDays("), "不得再各发一次月度请求");
  assert.ok(!TRENDS.includes("creditScopeMonths("), "不得再各发一次年度请求");
  // 换平台时账号必须一起清掉，否则会拿旧账号去查新平台
  assert.match(TRENDS, /const pickVendor = \(v: string \| null\) => \{\s*setVendor\(v\);\s*setAccountId\(null\);\s*onScope\(v\);/);
});

test("作用域 state 在本页内部：App 只给进入时的初始平台", () => {
  // 只作初始值读一次 scope，之后本页自己维护（否则父组件的旧值会把它弹回去）
  assert.match(TRENDS, /const \[vendor, setVendor\] = useState<string \| null>\(scope\);/);
  assert.ok(!/useEffect\(\(\) => \{\s*setVendor\(scope\)/.test(TRENDS), "不许把 scope 再同步回来");
  // App 侧仍是同一个入口，只是语义变成「种子」
  assert.match(APP, /scope=\{trendScope\}/);
  assert.match(APP, /onScope=\{setTrendScope\}/);
  assert.match(APP, /const openTrends = useCallback\(\(vendor: string \| null\) => \{\s*setTrendScope\(vendor\);\s*setTab\("trends"\);/);
});

test("补拉事件按作用域过滤，静默重绘不闪空白", () => {
  assert.match(TRENDS, /listen<BackfillPayload>\("ph:\/\/usage-backfill"/);
  assert.ok(TRENDS.includes("account_id?: string | null;"), "事件已带 account_id，要用来过滤");
  assert.match(TRENDS, /if \(p\?\.account_id && accountId && p\.account_id !== accountId\) return;/);
  assert.match(TRENDS, /if \(p\?\.vendor && vendor && p\.vendor !== vendor\) return;/);
  // 一次请求供两张图：补完整体静默重绘；silent 路径不把 days 置空（置空就是闪一下白）
  assert.match(TRENDS, /cache\.current\.clear\(\);\s*loadBoth\(true\);/);
  assert.match(TRENDS, /if \(!silent\) \{[\s\S]{0,400}setDays\(null\)/);
});

test("时段切换：标签可点开选择器，未来时段禁用，浮层能逃逸", () => {
  // 中间标签是按钮，点开 12 个月 / 到今年的年份
  assert.match(TRENDS, /aria-haspopup="listbox"/);
  assert.match(TRENDS, /aria-expanded=\{at !== null\}/);
  assert.match(TRENDS, /role="listbox"/);
  assert.match(TRENDS, /role="option"/);
  assert.ok(TRENDS.includes("yearOptions(curYear, MIN_YEAR)"), "年份只列到今年");
  // 浮层 portal 到 body + 边界夹取，不被滚动容器裁掉
  assert.match(TRENDS, /createPortal\(/);
  assert.match(TRENDS, /Math\.min\(Math\.max\(8, /, "边界要夹取，屏幕边上也要看得见");
  assert.match(TRENDS, /window\.addEventListener\("scroll", onScroll, true\)/, "页面滚动时关掉，避免和触发点错位");
  assert.match(TRENDS, /if \(e\.key === "Escape"\) close\(\);/);
  assert.match(CSS, /\.per-menu \{[\s\S]{0,200}position: fixed/);
});

test("S2 切换器：点图不抢焦点，弹层内滚动不关闭，选项不折行，符号放大", () => {
  // ③ 点击图表只用来读数，不抢焦点——否则整张图外面会多出一圈焦点框
  assert.match(STATS, /onMouseDown=\{\(e\) => e\.preventDefault\(\)\}/);
  // Tab 进入时焦点环仍要在（键盘可达性不降级）
  assert.match(CSS, /\.stats-chart svg:focus-visible \{[^}]*outline: 2px solid var\(--accent\)/);

  // ④ 年份列表要滚 26 项：浮层自己的滚动（滚轮 / 拖滚动条）不能把它关掉，
  //    判据是 scroll 事件的 target 是否落在 .per-menu 里；页面滚动仍然关闭。
  assert.match(
    TRENDS,
    /const onScroll = \(e: Event\) => \{[\s\S]{0,200}closest\?\.\("\.per-menu"\)[\s\S]{0,60}return;[\s\S]{0,60}close\(\);/,
  );
  assert.match(CSS, /\.per-menu \{[^}]*overscroll-behavior: contain/);

  // ④ 选中项加粗后也不能折成两行：弹层加宽，选项禁止换行，定位常量与 CSS 同宽
  assert.match(TRENDS, /const W = 216;/);
  assert.match(CSS, /\.per-menu \{[^}]*width: 216px/);
  assert.match(CSS, /\.per-opt \{[^}]*white-space: nowrap/);

  // ⑧ 翻页键改用内联 SVG：字体里的 ‹ › ▾ 被 `.trends-page .tsec-head .seg-item`
  //    的字号规则（权重更高）压住，放大也发灰；16px 矢量箭头不受字号影响。
  //    前后两个翻页键各一个 16px SVG，中间标签的 ▾ 是 10px SVG。
  assert.match(TRENDS, /className="seg-item per-arrow"/);
  assert.equal(
    (TRENDS.match(/<svg width="16" height="16" viewBox="0 0 16 16" aria-hidden="true">/g) || []).length,
    2,
    "两个翻页键都要用 16px 矢量箭头",
  );
  assert.match(TRENDS, /<svg width="10" height="10" viewBox="0 0 10 10">/);
  assert.match(CSS, /\.per-arrow svg \{[^}]*display: block/);
  assert.match(CSS, /\.per-caret svg \{[^}]*display: block/);
});

test("空状态与空图：没有官方明细就提示去刷新，不画假线", () => {
  assert.ok(TRENDS.includes("还没有官方明细数据，点刷新补拉"));
  assert.match(TRENDS, /days\.first_flow === null \?/);
  assert.match(TRENDS, /months\.first_flow === null \?/);
  // 整图没数据时不渲染曲线组件，连坐标轴都不画
  assert.ok(!/first_flow === null[\s\S]{0,80}<StatsChart/.test(TRENDS));
  // 整页都没有官方明细时，只在页级留一处提示，而不是两张卡各写一遍；
  // 但后端已排上补拉时要先说「正在加载」，不能先下「没有明细」的结论。
  assert.match(TRENDS, /const noOfficial = days\?\.first_flow === null && months\?\.first_flow === null;/);
  assert.match(
    TRENDS,
    /\{noOfficial \? \(\s*<section className="bcard">\s*<p className="panel-empty">\s*\{dayPending \|\| yearPending\s*\?\s*"正在加载官方明细…"\s*:\s*"还没有官方明细数据，点刷新补拉"\}/,
  );
});

test("补拉进行中先说「正在加载」，结束事件撤掉加载态", () => {
  // 用户切到没有本地快照的月份时，后端会先返回空信封、再补拉；
  // 这期间空态必须显示加载中，否则会先看到「该时段还没有官方明细」。
  assert.match(TRENDS, /if \(both\.backfill_pending\) \{/);
  assert.match(TRENDS, /dayPending\s*\?\s*"正在加载官方明细…"\s*:\s*dayCoverage/);
  assert.match(TRENDS, /yearPending\s*\?\s*"正在加载官方明细…"\s*:\s*yearCoverage/);
  // 补拉结束（包括失败）要撤掉加载态并重绘，不能把界面卡在加载中
  assert.match(
    TRENDS,
    /reloadRef\.current = \(p\) => \{[\s\S]{0,400}setPending\(new Set\(\)\);[\s\S]{0,200}loadBoth\(true\);/,
  );
  // 兜底：事件丢失也不能永远加载
  assert.match(TRENDS, /setTimeout\(\(\) => setPending\(new Set\(\)\), 60000\)/);
});

test("未来时段在选择器里也禁用（不只是 ‹ › 按钮）", () => {
  assert.match(
    TRENDS,
    /disabled: cursor\.year === curYear && m > curMonth/,
    "选到今年时，未来的月份不该能点",
  );
  assert.match(TRENDS, /disabled=\{it\.disabled\}/);
  assert.match(CSS, /\.per-opt:disabled\s*\{[^}]*opacity/, "禁用态要看得见");
});

test("图高与窄屏：月度 ≥240、年度 ≥230，≤760px 单列且横轴标签不超过 6 个", () => {
  assert.match(TRENDS, /height=\{250\}/);
  assert.match(TRENDS, /height=\{230\}/);
  const m = TRENDS.match(/height=\{(\d+)\}/g) ?? [];
  assert.ok(m.length >= 2);
  assert.match(CSS, /@media \(max-width: 760px\) \{[\s\S]{0,400}\.stats-picker \{/);
  // 抽稀按可用宽度算（纯函数在 stats.ts，行为见 stats.test.mjs）
  assert.match(STATS, /const step = labelStride\(points\.length, innerW, labelAll\);/);
});

test("不引新依赖：图表仍是手写 SVG", () => {
  assert.deepEqual(Object.keys(PKG.dependencies).sort(), [
    "@tauri-apps/api",
    "react",
    "react-dom",
  ]);
  assert.deepEqual(Object.keys(PKG.devDependencies).filter((k) => /chart|d3|dayjs|date-fns/i.test(k)), []);
  assert.ok(!/from "(recharts|d3|chart\.js|dayjs|date-fns)"/.test(STATS + TRENDS));
});

test("图例与读数叫「积分 / 新增 / 消耗」，不叫「积分总额」", () => {
  // TREND_LABEL 在 TrendChart 里被总览与平台弹窗共用，不能改那个文件
  assert.match(STATS, /export const STATS_LABEL: Record<TrendKey, string> = \{\s*total: "积分",\s*up: "新增",\s*down: "消耗",/);
  assert.match(STATS, /\{STATS_LABEL\[k\]\} \{readout\(/, "悬停读数也用这套叫法");
  assert.ok(!STATS.includes('total: "积分总额"'), "统计页不该再出现「积分总额」");
  // 图例要真的换成统计页这份（TrendLegend 仍留给总览卡片与平台弹窗）
  assert.match(TRENDS, /<StatsLegend visible=\{monthVisible\} onToggle=\{toggleMonth\} \/>/);
  assert.match(TRENDS, /<StatsLegend visible=\{yearVisible\} onToggle=\{toggleYear\} \/>/);
  assert.ok(!TRENDS.includes("<TrendLegend"), "统计页不再用总览那份图例（标签不同）");
  assert.ok(STATS.includes("aria-pressed={on}"), "图例仍是开关");
});

test("统计页图例改成带边框的胶囊复选按钮（只改统计页）", () => {
  // 结构：容器加 stats-legend，按钮加 stats-legend-item，内部有复选框标记。
  assert.ok(STATS.includes('className="tlegend stats-legend"'));
  assert.ok(STATS.includes("tlegend-item stats-legend-item ${on ? \"on\" : \"off\"}"));
  assert.ok(STATS.includes('className="stats-legend-check"'), "缺复选框标记");
  assert.ok(STATS.includes('<path d="M2 5.2l2 2 4-4.4" />'), "显示态复选框里应有对勾");
  assert.ok(STATS.includes("{on && ("), "隐藏态复选框应为空框");
  assert.ok(STATS.includes('type="button"'), "图例应是明确的按钮");
  // 样式只挂统计页容器：胶囊边框 + 手型光标 + 悬停反馈 + 隐藏态置灰。
  assert.match(CSS, /\.trends-page \.stats-legend-item\s*\{[^}]*border:\s*1px solid var\(--line\)/);
  assert.match(CSS, /\.trends-page \.stats-legend-item\s*\{[^}]*border-radius:\s*999px/);
  assert.match(CSS, /\.trends-page \.stats-legend-item\s*\{[^}]*cursor:\s*pointer/);
  assert.match(CSS, /\.trends-page \.stats-legend-item:hover\s*\{[^}]*border-color:\s*var\(--accent\)/);
  assert.match(CSS, /\.trends-page \.stats-legend-item\.off\s*\{[^}]*color:\s*var\(--muted\)/);
  assert.match(CSS, /\.stats-legend-item\.on \.stats-legend-check\s*\{[^}]*border-color:\s*var\(--accent\)/);
  assert.match(CSS, /\.stats-legend-item\.off \.stats-legend-check\s*\{[^}]*border-color:\s*var\(--muted\)/);
  // 总览卡片与平台弹窗仍用 TrendLegend 的原始类名，没有被套上统计页样式。
  assert.ok(!TRENDS.includes("stats-legend"), "TrendsScreen 不自己生成图例 DOM");
  const trendChart = readFileSync(path.join(UI_DIR, "src", "TrendChart.tsx"), "utf8");
  assert.ok(trendChart.includes('className={`tlegend-item ${on ? "" : "off"}`}'));
  assert.ok(!trendChart.includes("stats-legend"));
});

test("时段左侧空白有交代：数据自 … 起 / 该时段还没有官方明细", () => {
  assert.match(TRENDS, /coverageLine\(monthStart, monthEnd, days\.first_flow\)/);
  assert.match(TRENDS, /coverageLine\(yearStart, yearEnd, months\.first_flow\)/);
  // 与图例同一行、靠右：这句话出现/消失时行高不变，不会把图往下挤
  assert.match(
    TRENDS,
    /<div className="tlegend-line">\s*<StatsLegend[\s\S]{0,400}\{dayCoverage && <p className="hint stats-coverage">\{dayCoverage\}<\/p>\}\s*<\/div>/,
  );
  assert.match(
    TRENDS,
    /<div className="tlegend-line">\s*<StatsLegend[\s\S]{0,400}\{yearCoverage && <p className="hint stats-coverage">\{yearCoverage\}<\/p>\}\s*<\/div>/,
  );
  // 一行 12px 次要文字，不再占用图表上方的一整行
  assert.match(CSS, /\.stats-coverage \{[^}]*font-size: 12px/);
  assert.match(CSS, /\.stats-coverage \{[^}]*margin: 0 0 0 auto/);
  assert.match(CSS, /\.tlegend-line \{[^}]*display: flex/);
  // 副标题只说用户视角的一句话，不写「每月 1 号到月末」「悬停显示 —」这类实现细节
  assert.ok(TRENDS.includes('<p className="sub">看积分的来去：新增了多少、消耗了多少、还剩多少。</p>'));
  assert.ok(!TRENDS.includes("缺官方明细的日子按无变化连线"), "实现口径从页头小字里拿掉");
  assert.ok(!TRENDS.includes("不倒推成 0"), "旧口径的句子要删掉");
});

test("两张图的图例各一份 state（不联动）", () => {
  assert.ok(TRENDS.includes("const [monthVisible, toggleMonth] = useTrendVisible();"));
  assert.ok(TRENDS.includes("const [yearVisible, toggleYear] = useTrendVisible();"));
  assert.ok(TRENDS.includes("visible={monthVisible}"));
  assert.ok(TRENDS.includes("visible={yearVisible}"));
});

test("悬停卡的横向几何只算一处：位置与可用宽度都走 tipLayout", () => {
  // 几何真值复制两份就会漂移：「量可用宽度用的位置」和「实际渲染的位置」各算一套，
  // 改一处忘了另一处，卡片就会慢慢跑出绘图区。所以组件里不许再自己写夹取。
  assert.match(STATS, /tipLayout\(/, "悬停卡位置要走共用的几何函数");
  assert.ok(
    !/Math\.min\(Math\.max\(x\(hover\)/.test(STATS),
    "夹取公式不许在组件里再写一遍（原来那行 `Math.min(Math.max(x(hover) + 12, padL), …)` 要删掉）",
  );
  // 两个候选各自的宽度都要真的量过：长版、短版各调一次 pointNote
  assert.match(STATS, /pointNote\([^)]*false,\s*noteArgs\[4\]\)/);
  assert.match(STATS, /pointNote\([^)]*true,\s*noteArgs\[4\]\)/);
  // 未来月份这一态要接到悬停卡上，不能只活在 stats.ts 里
  assert.match(STATS, /cur\.future/);
});

test("量字宽的字体必须逐字等于副行实际渲染的字体", () => {
  // canvas 默认字体是 10px sans-serif。忘了设 ctx.font，量出来的宽度不是显示出来的
  // 宽度（差 5–15%），「放不下就退短版」整套判据全白算，而且看不出来。
  const decl = /const NOTE_FONT = '([^']+)'/.exec(STATS);
  assert.ok(decl, "StatsChart 要有一个集中的 NOTE_FONT 常量，别在调用处内联字符串");
  const noteFont = decl[1];
  const cut = noteFont.indexOf(" ");
  const noteSize = noteFont.slice(0, cut);
  const noteFamily = noteFont.slice(cut + 1);

  assert.match(STATS, /measureCtx\.font = NOTE_FONT;/, "量宽度前必须把 ctx.font 设成同一个值");

  // 副行字号：.stats-tip em 的 font-size 必须等于 NOTE_FONT 的 px
  const em = /\.stats-tip em \{([\s\S]*?)\n\}/.exec(CSS);
  assert.ok(em, "找不到 .stats-tip em 的样式块");
  assert.match(em[1], new RegExp(`font-size:\\s*${noteSize};`), `副行字号要等于 ${noteSize}`);
  assert.ok(!/font-weight/.test(em[1]), "副行没改字重，量宽度用的默认 400 才对得上");

  // 字族：副行不写 font-family，继承 body；body 的 font 简写里的字族必须逐字相同
  const bodyFont = /font:\s*[\d.]+px\/[\d.]+\s+([^;]+);/.exec(CSS);
  assert.ok(bodyFont, "找不到 body 的 font 简写");
  assert.equal(
    noteFamily,
    bodyFont[1].trim(),
    "NOTE_FONT 的字族要和 body 逐字一致，否则量出来的宽度不是渲染出来的宽度",
  );
});

test("S3 返工：两页筛选框同宽、平台下拉带图标、月份弹层能换年", () => {
  // ① 统计页与积分明细页的平台/账号框同宽：都是 min-width 220（上限沿用 .select 的 260）
  assert.match(CSS, /\.usage-select \{\s*min-width: 220px;/, "积分明细页的筛选框宽度");
  assert.match(CSS, /\.stats-select \{\s*min-width: 220px;/, "统计页的账号框要跟上同一宽度");
  assert.match(CSS, /\.pselect \{\s*min-width: 220px;/, "自定义平台下拉与原生 select 同宽");

  // ③ 原生 select 的 option 放不了图标，两个页面都改用 PlatformSelect
  assert.match(TRENDS, /<PlatformSelect\s+id="stats-platform"/);
  assert.match(USAGE, /<PlatformSelect\s+id="usage-platform"/);
  assert.match(USAGE, /choices=\{groups\.map\(\(g\) => \(\{/);
  assert.ok(!/<select[\s\S]{0,120}value=\{platformId/.test(USAGE), "平台那一级不再是原生 select");
  // 触发按钮与每个选项都带当前平台的图标
  assert.match(PICKER, /current\?\.vendor \? <VendorIcon vendor=\{current\.vendor\} size=\{14\} \/>/);
  assert.match(PICKER, /c\.vendor \? \(\s*<VendorIcon vendor=\{c\.vendor\} size=\{14\} \/>/);
  // 浮层同样要能逃逸、页面滚动关闭、自己滚动不关闭
  assert.match(PICKER, /createPortal\(/);
  assert.match(PICKER, /closest\?\.\("\.pselect-menu"\)/);
  assert.match(CSS, /\.pselect-menu \{[^}]*overscroll-behavior: contain/);

  // ② 月份弹层顶部要有年份条：否则只能选「今年」的 12 个月，回不到别的年份
  assert.match(TRENDS, /yearNav=\{\{\s*year: cursor\.year,/);
  assert.match(TRENDS, /const stepCursorYear = \(delta: number\) => \{/);
  // 换回今年时月份要夹到今天，不能停在未来的月份上
  assert.match(TRENDS, /month: next === curYear \? Math\.min\(prev\.month, curMonth\) : prev\.month/);
  assert.match(TRENDS, /canPrev: cursor\.year > MIN_YEAR/);
  assert.match(TRENDS, /canNext: cursor\.year < curYear/);
  assert.match(TRENDS, /\{yearNav && \(/);
  assert.match(CSS, /\.per-year \{[^}]*grid-column: 1 \/ -1/);
});
