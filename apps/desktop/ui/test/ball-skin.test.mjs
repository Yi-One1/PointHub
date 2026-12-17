/**
 * 悬浮胶囊（B 方案「能量胶囊」）的结构与窗口尺寸契约。
 *
 * 只校验前后端尺寸对得上、造型字段可扩展，不校验观感。
 */
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const UI_DIR = path.resolve(HERE, "..");
const TAURI_SRC = path.resolve(UI_DIR, "..", "src-tauri", "src");
const REPO = path.resolve(UI_DIR, "../../..");
const BALL = readFileSync(path.join(UI_DIR, "src", "Ball.tsx"), "utf8");
const CSS = readFileSync(path.join(UI_DIR, "src", "styles.css"), "utf8");
const TYPES = readFileSync(path.join(UI_DIR, "src", "types.ts"), "utf8");
const COMMANDS = readFileSync(path.join(TAURI_SRC, "commands.rs"), "utf8");
const LIB = readFileSync(path.join(TAURI_SRC, "lib.rs"), "utf8");
const SETTINGS = readFileSync(path.join(REPO, "crates", "ph-core", "src", "settings.rs"), "utf8");

test("悬浮窗 html/body 透明，胶囊不出现不透明底板", () => {
  assert.match(CSS, /html\[data-window="ball"\],\s*html\[data-window="ball"\] body,\s*html\[data-window="ball"\] #root\s*\{[\s\S]*?background:\s*transparent\s*!important;/);
});

test("悬浮球改成横向能量胶囊，不再是 96px 圆球", () => {
  assert.match(BALL, /className=\{`ball-capsule/, "Ball.tsx 应渲染 ball-capsule 胶囊");
  assert.match(BALL, /ball-ring-wrap/, "胶囊右侧应有进度环 / 待签徽标");
  assert.match(BALL, /ball-ring-core/, "环心应是玉色圆形徽标");
  assert.doesNotMatch(CSS, /^\s*\.ball\s*\{/m, "旧的 .ball 圆形样式应已移除");
  assert.match(CSS, /\.ball-capsule\s*\{[\s\S]*?width:\s*276px;[\s\S]*?height:\s*72px;[\s\S]*?border-radius:\s*36px;/);
  assert.match(CSS, /\.ball-capsule\s*\{[\s\S]*?backdrop-filter:\s*blur\(/, "胶囊应有磨砂玻璃质感");
  assert.match(CSS, /\.ball-capsule::before\s*\{[\s\S]*?linear-gradient\(/, "胶囊应有顶部玻璃高光");
  assert.match(CSS, /html\[data-theme="dark"\]\s+\.ball-capsule\s*\{/, "深色主题要有独立胶囊配色");
});

test("展开面板与胶囊纵向排列，固定内容尺寸避免扩窗时重排闪烁", () => {
  assert.match(BALL, /className="ball-stack"/);
  assert.match(BALL, /className="ball-panel"/);
  assert.match(CSS, /\.ball-stack\s*\{[\s\S]*?min-width:\s*0;[\s\S]*?flex-direction:\s*column;[\s\S]*?align-items:\s*flex-end;/);
  assert.match(
    CSS,
    /\.ball-panel\s*\{[\s\S]*?width:\s*332px;[\s\S]*?height:\s*398px;[\s\S]*?margin-top:\s*4px;[\s\S]*?flex:\s*none;[\s\S]*?border-radius:\s*24px;/,
    "面板应固定为展开后的尺寸，收起时位于裁剪区下方（y=100），不会露出来",
  );
  // 面板 72 + 10 + 4 + 398 + 28 留白 = 512，和窗口高度一致。
  assert.equal(14 * 2 + 72 + 10 + 4 + 398, 512);
});

test("展开先渲染面板再放大窗口，收起先缩窗口再卸载面板", () => {
  const expand = BALL.indexOf("if (next) {");
  const collapse = BALL.indexOf("} else {", expand);
  assert.ok(expand >= 0 && collapse > expand, "toggle 应有展开与收起两条分支");
  assert.match(
    BALL.slice(expand, collapse),
    /setExpanded\(true\);\s*await nextPaint\(\);\s*try\s*\{\s*await api\.setBallExpanded\(true\)/,
    "展开时先渲染面板并等一帧，再改窗口尺寸",
  );
  assert.match(
    BALL.slice(collapse),
    /await api\.setBallExpanded\(false\)[\s\S]*?setExpanded\(false\)/,
    "收起时先缩窗口，再卸载面板",
  );
});

test("面板外投影等窗口放大后再开启，避免从收起窗口底边漏出", () => {
  const panelRule = CSS.match(/\.ball-panel\s*\{([\s\S]*?)\}/)?.[1] ?? "";
  assert.ok(panelRule, "缺少 .ball-panel 基础样式");
  assert.ok(!panelRule.includes("box-shadow"), "基础面板样式里不能带外投影");
  assert.match(CSS, /\.ball-shell\.is-expanded \.ball-panel\s*\{[\s\S]*?box-shadow:/);
  assert.match(CSS, /html\[data-theme="dark"\] \.ball-shell\.is-expanded \.ball-panel/);
  assert.match(BALL, /const \[windowExpanded, setWindowExpanded\] = useState\(false\)/);
  assert.match(BALL, /await api\.setBallExpanded\(true\);\s*setWindowExpanded\(true\)/);
  assert.match(BALL, /windowExpanded \? "is-expanded" : ""/);
});

test("悬浮窗展开用单次原生 SetWindowPos 完成移动与缩放", () => {
  const start = COMMANDS.indexOf("pub fn set_ball_expanded(");
  const end = COMMANDS.indexOf("/// 悬浮球绑定哪个账号", start);
  assert.ok(start >= 0 && end > start, "缺少 set_ball_expanded");
  const body = COMMANDS.slice(start, end);
  const winStart = body.indexOf("#[cfg(windows)]");
  assert.ok(winStart >= 0, "缺少 Windows 原生分支");
  const fallback = body.indexOf("#[cfg(not(windows))]", winStart);
  const native = body.slice(winStart, fallback > winStart ? fallback : undefined);
  assert.match(native, /SetWindowPos\(/);
  assert.ok(!/\.set_position\(/.test(native), "不能先异步移动窗口");
  assert.ok(!/\.set_size\(/.test(native), "不能后异步缩放窗口");
  assert.match(native, /SWP_NOZORDER \| SWP_NOACTIVATE/);
});

test("窗口尺寸：收起 304×100 / 展开 360×512，与胶囊 276×72 + 14px 留白一致", () => {
  assert.match(COMMANDS, /const BALL_COLLAPSED_W: f64 = 304\.0;/);
  assert.match(COMMANDS, /const BALL_COLLAPSED_H: f64 = 100\.0;/);
  assert.match(COMMANDS, /const BALL_PANEL_W: f64 = 360\.0;/);
  assert.match(COMMANDS, /const BALL_PANEL_H: f64 = 512\.0;/);
  assert.match(COMMANDS, /\(BALL_COLLAPSED_W, BALL_COLLAPSED_H\)/);
  assert.doesNotMatch(COMMANDS, /BALL_SIZE/, "旧的正方形常量应已移除");
  assert.match(LIB, /\.inner_size\(304\.0,\s*100\.0\)/, "open_ball 初始窗口应与收起尺寸一致");
  assert.match(CSS, /\.ball-shell\s*\{[\s\S]*?padding:\s*14px;/);
});

test("胶囊显示完整积分数字，不缩写成分 / 万", () => {
  assert.match(BALL, /toLocaleString\("zh-CN",\s*\{\s*maximumFractionDigits:\s*1\s*\}\)/);
  assert.ok(!BALL.includes("toFixed(0)}k"), "余额不应被缩写");
  const valueStart = BALL.indexOf('<span className="ball-value">');
  const valueEnd = BALL.indexOf("</span>", valueStart);
  assert.ok(valueStart >= 0 && valueEnd > valueStart);
  assert.ok(!BALL.slice(valueStart, valueEnd).includes("PointsIcon"), "胶囊主数字不再叠加小积分图标");
});

test("悬浮造型字段默认 capsule，为以后多造型切换留好入口", () => {
  assert.match(SETTINGS, /pub skin: BallSkin/);
  assert.match(SETTINGS, /pub enum BallSkin\s*\{\s*Capsule,/);
  assert.match(SETTINGS, /skin: BallSkin::Capsule/);
  assert.match(TYPES, /export type BallSkin = "capsule";/);
  assert.match(TYPES, /skin: BallSkin;/);
  assert.match(BALL, /data-ball-skin=\{skin\}/, "根节点应带 data-ball-skin，便于按造型切换样式");
});

test("胶囊交互保留：单击展开/收起、拖动阈值、双击动作、Esc 收起", () => {
  assert.match(BALL, /Math\.hypot\(e\.clientX - d\.x, e\.clientY - d\.y\) > 5/);
  assert.match(BALL, /const CLICK_DELAY_MS = 260;/);
  assert.match(BALL, /clickTimer\.current = window\.setTimeout/);
  assert.match(BALL, /performAction\(singleAction\)/);
  assert.match(BALL, /clearPendingClick\(\);\s*performAction\(doubleAction\)/, "双击要取消待执行的单击并执行双击动作");
  assert.match(BALL, /Date\.now\(\) - dblHandledAt\.current < 500/, "慢速双击由原生 dblclick 补执行，快速双击不重复触发");
  assert.match(BALL, /onDoubleClick=\{onDoubleClick\}/);
  assert.match(BALL, /e\.key === "Escape"/);
  assert.match(BALL, /await api\.setBallExpanded\(true\)/);
  assert.match(BALL, /api\.currentState\(\)/);
});

test("点击动作读取设置并分派：toggle 切换卡片、open 打开主界面、none 不动作", () => {
  assert.match(BALL, /view\?\.settings\.ball\.single_click/);
  assert.match(BALL, /view\?\.settings\.ball\.double_click/);
  assert.match(BALL, /action === "toggle"\) void toggle\(!expandedRef\.current\)/);
  assert.match(BALL, /action === "open"\) void openMain\(\)/);
});

test("展开卡片底部按钮已删除，状态小字紧跟标题并替换旧进度文案", () => {
  assert.ok(!BALL.includes("bp-foot"), "展开卡片底部整行按钮应删除");
  assert.ok(!BALL.includes("checkinAll"), "底部一键签到按钮的处理函数应删除");
  assert.ok(!BALL.includes("今日已全部完成\""), "旧文案「今日已全部完成」应补成「今日已全部完成签到」");
  const headStart = BALL.indexOf('className="bp-head"');
  const headEnd = BALL.indexOf('className="bp-body"', headStart);
  assert.ok(headStart >= 0 && headEnd > headStart, "缺少展开卡片头部");
  const head = BALL.slice(headStart, headEnd);
  const title = head.indexOf("积分枢纽");
  const sub = head.indexOf("bp-sub");
  const close = head.indexOf("bp-close");
  assert.ok(title >= 0 && sub > title, "状态小字应位于「积分枢纽」右侧");
  assert.ok(close > sub, "关闭按钮应位于最右侧");
  assert.ok(head.includes("今日已全部完成签到"), "全部完成时应显示「今日已全部完成签到」");
  assert.ok(head.includes("个待签"), "有待签账号时应显示待签数量");
  assert.ok(!head.includes("已签</span>"), "旧的 x/y 已签进度文案应删除");
  assert.match(CSS, /\.bp-close\s*\{[\s\S]*?margin-left:\s*auto;/);
  assert.ok(!CSS.includes(".bp-foot"), "底部按钮样式应清掉");
});

test("关闭按钮 × 居中：清零默认内边距并让 SVG 块级居中", () => {
  const rule = CSS.match(/\.bp-close\s*\{([\s\S]*?)\}/)?.[1] ?? "";
  assert.ok(rule, "缺少 .bp-close 样式");
  assert.match(rule, /width:\s*22px;/);
  assert.match(rule, /height:\s*22px;/);
  assert.match(rule, /padding:\s*0;/, "必须清零按钮默认 padding，否则 12px 的 × 会被挤偏");
  assert.match(rule, /line-height:\s*0;/);
  assert.match(rule, /display:\s*grid;/);
  assert.match(rule, /place-items:\s*center;/);
  assert.match(CSS, /\.bp-close svg\s*\{[\s\S]*?display:\s*block;/);
  assert.match(BALL, /<button className="bp-close"[\s\S]*?<svg[^>]*width="12"[^>]*height="12"/);
  assert.match(BALL, /<path d="M5 5l10 10M15 5L5 15"/, "× 路径在 20×20 viewBox 中应上下左右对称");
});