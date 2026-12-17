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

test("展开面板与胶囊纵向排列，不再铺满整窗盖住胶囊", () => {
  assert.match(BALL, /className="ball-stack"/);
  assert.match(BALL, /className="ball-panel"/);
  assert.match(CSS, /\.ball-stack\s*\{[\s\S]*?min-width:\s*0;[\s\S]*?flex-direction:\s*column;[\s\S]*?align-items:\s*flex-end;/);
  assert.match(CSS, /\.ball-panel\s*\{[\s\S]*?min-width:\s*0;[\s\S]*?flex:\s*1;[\s\S]*?border-radius:\s*24px;/);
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

test("胶囊交互保留：单击展开/收起、拖动阈值、双击主窗口、Esc 收起", () => {
  assert.match(BALL, /Math\.hypot\(e\.clientX - d\.x, e\.clientY - d\.y\) > 5/);
  assert.match(BALL, /const CLICK_DELAY_MS = 260;/);
  assert.match(BALL, /clickTimer\.current = window\.setTimeout/);
  assert.match(BALL, /void toggle\(!expanded\)/);
  assert.match(BALL, /clearPendingClick\(\);\s*void openMain\(\)/, "双击要取消待执行的单击并打开主窗口");
  assert.ok(!BALL.includes("onDoubleClick={openMain}"), "不能依赖原生 dblclick：单击可能已先改窗口尺寸");
  assert.match(BALL, /e\.key === "Escape"/);
  assert.match(BALL, /await api\.setBallExpanded\(next\)/);
  assert.match(BALL, /api\.currentState\(\)/);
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