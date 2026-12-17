/**
 * 积分单位校验：「分」字必须彻底退场，所有数值后面都跟着积分图标。
 *
 * 覆盖三处界面：主窗口（App.tsx）、悬浮球（Ball.tsx）、手机页（lan.html）。
 * 不校验观感，只保证「位置齐全、色调齐全、没有漏网的文字单位」。
 */
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const UI_DIR = path.resolve(HERE, "..");
const ROOT = path.resolve(HERE, "../../../..");
const APP = readFileSync(path.join(UI_DIR, "src", "App.tsx"), "utf8");
const BALL = readFileSync(path.join(UI_DIR, "src", "Ball.tsx"), "utf8");
const CSS = readFileSync(path.join(UI_DIR, "src", "styles.css"), "utf8");
const LAN = readFileSync(
  path.join(ROOT, "apps", "desktop", "src-tauri", "assets", "lan.html"),
  "utf8"
);

test("主窗口不再出现「分」这个单位", () => {
  assert.doesNotMatch(APP, /<small>分<\/small>/, "账号行还在写「分」");
  assert.doesNotMatch(APP, />\s*分\s*</, "App.tsx 里还有把「分」当单位显示的片段");
});

test("积分图标覆盖主窗口所有数值位置（合计/新增/小计/余额/活动/趋势）", () => {
  const count = (APP.match(/<PointsIcon\b/g) ?? []).length;
  assert.ok(count >= 7, `App.tsx 中 PointsIcon 只有 ${count} 处，至少应有 7 处`);

  for (const tone of ["bronze", "jade", "ink"]) {
    assert.match(APP, new RegExp(`tone="${tone}"`), `App.tsx 缺少 ${tone} 色调的积分图标`);
  }
  assert.match(CSS, /\.pts\b/, "styles.css 缺少 .pts 基础样式");
});

test("悬浮胶囊主数值不再叠加积分图标，改用左侧金币嫩叶与玉色环心", () => {
  // 展开面板里的合计/平台小计/账号余额仍保留积分图标。
  assert.ok((BALL.match(/<PointsIcon\b/g) ?? []).length >= 3, "展开面板的小计和余额应保留积分图标");
  const valueStart = BALL.indexOf('<span className="ball-value">');
  const valueEnd = BALL.indexOf("</span>", valueStart);
  assert.ok(valueStart >= 0 && valueEnd > valueStart);
  assert.ok(!BALL.slice(valueStart, valueEnd).includes("PointsIcon"), "胶囊主数字旁不应再叠加小图标");
  assert.match(BALL, /id="ball-coin-a"/, "胶囊左侧应有金币徽章");
  assert.match(BALL, /id="ball-leaf"/, "胶囊左侧应有嫩叶");
  assert.match(BALL, /className="ball-ring-core"/, "右侧环心应为玉色圆形徽标");
  assert.doesNotMatch(BALL, />\s*分\s*</, "悬浮球仍在显示「分」");
});

test("手机页 lan.html 内联积分图标，不依赖额外请求", () => {
  assert.doesNotMatch(LAN, /__PT_/, "lan.html 还有未替换的图标占位符");
  const uris = LAN.match(/data:image\/png;base64,/g) ?? [];
  assert.ok(uris.length >= 3, `lan.html 只内联了 ${uris.length} 个积分图标，应为 3 个色调`);
  assert.match(LAN, /\.pt\.b\s*\{/, "lan.html 缺少青铜色调类");
  assert.match(LAN, /\.pt\.i\s*\{/, "lan.html 缺少墨色色调类");
  assert.match(LAN, /\.pt\.j\s*\{/, "lan.html 缺少玉色色调类");
  assert.match(LAN, /PT\.bronze/, "手机页合计未使用积分图标");
  assert.match(LAN, /PT\.jade/, "手机页余额未使用积分图标");
  assert.doesNotMatch(LAN, />\s*分\s*</, "手机页仍在显示「分」");
});

test("积分图标以基线对齐，视觉中心与数字一致", () => {
  // 底边贴基线时图标中心≈数字中心；再用负 em/px 下移就会变成「底部对齐」。
  // 只看行首的 `.pts {` 基础规则：像 `.kval.down .pts { ... }` 这种修饰规则也会命中
  // 松散匹配，但它不负责对齐。
  const block = CSS.match(/^\.pts\s*\{[^}]*\}/m)?.[0] ?? "";
  assert.ok(block, "styles.css 里找不到 .pts 规则");
  assert.match(block, /vertical-align:\s*baseline/);
  assert.doesNotMatch(block, /vertical-align:\s*-/, ".pts 仍在用负偏移，图标会偏下");
  assert.doesNotMatch(
    LAN,
    /\.pt(?:\.[a-z]+)?\s*\{[^}]*vertical-align:\s*-/,
    "手机页的积分图标仍在用负偏移"
  );
});
