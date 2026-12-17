/**
 * G4：账号页细节（删除图标居中、授权步骤、平台选择器、滚动条抖动）。
 *
 * 这几项都是「看得见的 1px / 一次换行」问题，靠肉眼验收容易反复，
 * 所以把几何口径固化成断言：
 * - 图标容器必须清零内边距，否则 UA 的 6px 会把 15px 图标挤偏 1.5px；
 * - 平台选择器必须是等宽换行网格，不能再是固定 3 格的滑轨；
 * - main 必须为滚动条留位，否则切换导入方式时两栏宽度会跳 10px。
 */
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const UI_DIR = path.resolve(HERE, "..");
const SRC = path.join(UI_DIR, "src");
const TAURI_DIR = path.resolve(UI_DIR, "..", "src-tauri");
const APP = readFileSync(path.join(SRC, "App.tsx"), "utf8");
const CSS = readFileSync(path.join(SRC, "styles.css"), "utf8");
const TITLEBAR = readFileSync(path.join(SRC, "TitleBar.tsx"), "utf8");
const CONF = JSON.parse(readFileSync(path.join(TAURI_DIR, "tauri.conf.json"), "utf8"));
const CAPS = readFileSync(path.join(TAURI_DIR, "capabilities", "default.json"), "utf8");

/// 取出某个选择器的规则体（第一个匹配）
function rule(selector) {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  return CSS.match(new RegExp(escaped + "\\s*\\{[^}]*\\}"))?.[0] ?? "";
}

test("删除图标在悬停方框正中：容器清零内边距并居中", () => {
  const btn = rule(".icon-btn");
  assert.match(btn, /place-items:\s*center;/, "删除按钮应网格居中");
  // UA 默认 padding 是 6px，26px 按钮的内容盒只剩 12px，15px 图标会被挤偏。
  assert.match(btn, /padding:\s*0;/, "必须清零 UA 默认内边距，否则图标偏右 1.5px");
  assert.match(btn, /line-height:\s*0;/, "行高会带来基线偏移，需归零");
});

test("平台选择器等宽换行，不再靠固定 3 格滑轨", () => {
  assert.ok(APP.includes('className="seg seg-platforms"'), "平台选择器应使用 seg-platforms");
  const grid = rule(".seg-platforms");
  assert.match(grid, /display:\s*grid;/, "应为网格布局，平台变多时整行换行");
  assert.match(grid, /repeat\(auto-fit,\s*minmax\(\d+px,\s*1fr\)\)/, "每行放几个由可用宽度决定");
  // 平台名过长时截断而不是撑破单元格，且能通过 title 看全名。
  assert.ok(APP.includes('<span className="seg-label">{p.display}</span>'));
  assert.ok(APP.includes("title={p.display}"));
  assert.match(rule(".seg-label"), /text-overflow:\s*ellipsis;/);
});

test("网页登录步骤写成正式的三步", () => {
  assert.ok(APP.includes("<strong>打开授权页</strong>"));
  assert.ok(APP.includes("<strong>完成授权</strong>"));
  assert.ok(APP.includes("<strong>确认结果</strong>"));
  // 旧的随意口吻不应残留
  assert.ok(!APP.includes("你<strong>平时用的浏览器</strong>里新开一个标签页"));
});

test("主内容区为滚动条留位，切换导入方式时宽度不跳", () => {
  assert.match(rule("main"), /scrollbar-gutter:\s*stable;/, "缺 scrollbar-gutter: stable 会抖 10px");
});

test("启动加载页只显示一个品牌图标：亮/暗两版按主题互斥", () => {
  assert.ok(APP.includes('className="boot-mark mark-light"'));
  assert.ok(APP.includes('className="boot-mark mark-dark"'));
  // .boot-mark 写在文件末尾，display:block 会盖掉前面 .mark-dark 的隐藏规则，
  // 必须在这里按主题再声明一次，否则亮色主题下两个图标会同时出现。
  assert.match(CSS, /\.boot-mark\.mark-dark\s*\{\s*display:\s*none;/);
  assert.match(CSS, /html\[data-theme="dark"\]\s*\.boot-mark\.mark-light\s*\{\s*display:\s*none;/);
  assert.match(CSS, /html\[data-theme="dark"\]\s*\.boot-mark\.mark-dark\s*\{\s*display:\s*block;/);
});

test("自绘标题栏：主窗口去掉系统边框，按钮齐全", () => {
  const main = CONF.app.windows.find((w) => w.label === "main");
  assert.ok(main, "缺少 main 窗口");
  assert.equal(main.decorations, false, "主窗口应关闭系统边框");
  assert.ok(!("titleBarStyle" in main), "titleBarStyle 只对 macOS 生效，已由自绘标题栏取代");

  assert.equal(
    (APP.match(/<TitleBar\b/g) ?? []).length,
    2,
    "加载页与主界面都要有标题栏，否则启动阶段窗口无法拖动",
  );
  assert.ok(
    APP.includes("version={view.version}"),
    "主界面标题栏应在名称右侧显示版本号",
  );
  assert.ok(APP.includes('className="shell"'), "标题栏与内容应包在 .shell 里");
  assert.ok(TITLEBAR.includes("data-tauri-drag-region"), "拖拽区缺少 data-tauri-drag-region");
  for (const api of ["minimize", "toggleMaximize", "close"]) {
    assert.ok(TITLEBAR.includes(`"${api}"`), `标题栏缺少 ${api}`);
  }
  assert.ok(TITLEBAR.includes("@tauri-apps/api/window"));
  // 纯浏览器预览没有窗口 API：按钮必须隐藏，不能留死按钮。
  assert.ok(TITLEBAR.includes("__TAURI_INTERNALS__"));
  // 还原图标是「后框 + 前框」两条独立描边；旧版共用边线看起来像缺口。
  assert.ok(TITLEBAR.includes('d="M3.4 3.4V1.8h4.4v4.4H6.2"'), "还原图标缺少后框");
  assert.ok(TITLEBAR.includes('d="M1.8 3.4h4.4v4.4H1.8z"'), "还原图标缺少前框");
});

test("标题栏软件名左侧有完整的品牌图标，小尺寸下清晰可辨", () => {
  assert.ok(
    TITLEBAR.includes('import { BRAND_ICON } from "./assets"'),
    "标题栏应复用完整彩色品牌图标",
  );
  const logo = TITLEBAR.indexOf('<img className="tb-logo" src={BRAND_ICON}');
  const title = TITLEBAR.indexOf('<span className="tb-title">');
  assert.ok(logo >= 0, "缺少标题栏品牌图标");
  assert.ok(title > logo, "图标必须在软件名左侧");
  assert.ok(!TITLEBAR.includes("BRAND_MARK"), "不应再用线条偏细的透明标记");
  assert.match(CSS, /\.tb-logo\s*\{[^}]*width:\s*20px;[^}]*height:\s*20px;/);
  assert.ok(!CSS.includes(".tb-logo-dark"), "单图标不再需要亮暗两套切换");
  assert.match(rule(".tb-drag"), /gap:\s*7px;/);
});

test("标题栏颜色取自主题变量，窄屏隐藏", () => {
  assert.match(rule(".titlebar"), /background:\s*var\(--surface\);/);
  assert.match(rule(".titlebar"), /border-bottom:\s*1px solid var\(--line\);/);
  assert.match(rule(".tb-btn.close:hover"), /background:\s*#e81123;/);
  assert.match(CSS, /@media \(max-width: 760px\)[\s\S]*?\.titlebar \{\s*display: none;/);
  // 内容区只吃标题栏剩下的高度；height:100% 会按整个 shell 计算，底部被顶出窗口。
  assert.match(rule(".app"), /flex:\s*1;/);
  assert.match(rule(".app"), /min-height:\s*0;/);
  assert.ok(!/height:\s*100%;/.test(rule(".app")), "内容区不要再按整个 shell 算高度");
});

test("标题栏图标尺寸与设置页让位", () => {
  assert.match(rule(".tb-btn svg"), /width:\s*14px;/);
  assert.match(rule(".tb-btn svg"), /height:\s*14px;/);
  // 版本号跟在名称右侧，用更淡的一档颜色。
  assert.ok(TITLEBAR.includes("tb-ver"));
  assert.match(rule(".tb-ver"), /color:\s*var\(--faint\);/);
  // 设置页是固定定位的全屏层，不跳过标题栏就会把窗口按钮盖住。
  assert.match(rule(".settings-screen"), /top:\s*38px;/);
  assert.match(CSS, /@media \(max-width: 760px\)[\s\S]*?\.settings-screen \{\s*top: 0;/);
});

test("检查到新版本时标题栏显示提示胶囊与更新按钮", () => {
  assert.ok(TITLEBAR.includes("tb-update-pill"), "标题栏缺少新版本胶囊");
  assert.ok(TITLEBAR.includes("tb-update-btn"), "标题栏缺少更新按钮");
  assert.ok(TITLEBAR.includes("新版本 v{updateVersion}"), "胶囊应显示新版本号");
  assert.ok(TITLEBAR.includes("onClick={onOpenUpdate}"), "点击胶囊应打开设置→更新");
  assert.ok(TITLEBAR.includes("onClick={onApplyUpdate}"), "更新按钮应直接执行更新");
  assert.ok(TITLEBAR.includes("更新中"), "更新中应显示进度状态");
  assert.match(CSS, /\.tb-update\s*\{[^}]*flex:\s*none;/);
  assert.match(CSS, /\.tb-update-pill,\s*\.tb-update-btn\s*\{[^}]*border-radius:\s*999px;/);
  assert.match(CSS, /\.tb-update-btn\s*\{[^}]*background:\s*var\(--accent\);/);
  // 更新入口放在标题栏左侧，紧接软件名与版本号右侧；剩余空白仍可拖动窗口。
  const title = TITLEBAR.indexOf('<span className="tb-title">');
  const update = TITLEBAR.indexOf("{updateVersion && (");
  const filler = TITLEBAR.indexOf('className="tb-drag tb-drag-fill"');
  assert.ok(update > title, "更新胶囊应位于左侧现有内容右侧");
  assert.ok(filler > update, "空白拖拽区应在更新入口右侧");
  assert.match(rule(".tb-drag-fill"), /flex:\s*1 1 0;/);
  // 旧的总览「有新版本」按钮已移到标题栏，不再重复出现。
  assert.ok(!APP.includes("update-hint"), "总览不应保留旧的新版本提示按钮");
  assert.ok(!CSS.includes(".btn.update-hint"), "旧顶部按钮样式应删除");
});

test("窗口按钮的权限已声明", () => {
  assert.ok(CAPS.includes("core:window:allow-toggle-maximize"));
  assert.ok(CAPS.includes("core:window:allow-is-maximized"));
  assert.ok(CAPS.includes("core:window:allow-minimize"));
  assert.ok(CAPS.includes("core:window:allow-close"));
});
