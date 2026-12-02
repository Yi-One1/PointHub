/**
 * 首帧：不闪加载页、不闪白底。
 *
 * 背景：`bootstrap` 已经是本地读（D47），但仍然是一次 IPC 往返，React 第一帧
 * 必然 `view === null`，于是「正在读取账号数据…」会闪一下。这里守的是：
 * - 首帧先用上一屏的缓存画出来，`bootstrap` 回来再覆盖；
 * - 缓存只做结构 + 版本校验，不猜字段（升级后宁可回到 boot 帧）；
 * - WebView 的默认白底要按主题先刷上，否则深色主题先闪一帧白。
 */
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const UI_DIR = path.resolve(HERE, "..");
const APP = readFileSync(path.join(UI_DIR, "src", "App.tsx"), "utf8");
const THEME = readFileSync(path.join(UI_DIR, "src", "theme.ts"), "utf8");
const HTML = readFileSync(path.join(UI_DIR, "index.html"), "utf8");
const BOOT_THEME = readFileSync(path.join(UI_DIR, "public", "boot-theme.js"), "utf8");

test("首帧用上一次的视图，不再先渲染「正在读取账号数据」", () => {
  assert.ok(APP.includes('const LAST_VIEW_KEY = "ph.last-view"'), "缓存键应集中定义");
  assert.match(
    APP,
    /useState<StateView \| null>\(\(\) => readCachedView\(\)\)/,
    "首帧必须从缓存初始化，不能用 null",
  );
  // 缓存是过渡帧：视图一变就刷新，bootstrap 回来立刻覆盖。
  assert.ok(APP.includes("JSON.stringify({ v: VIEW_CACHE_VERSION, view })"));
  assert.ok(APP.includes("const VIEW_CACHE_VERSION = 1"), "缓存结构要有版本号");
  assert.ok(APP.includes("api") && APP.includes(".bootstrap()"), "仍然要拉真实状态");
});

test("缓存只做结构与版本校验，不猜字段", () => {
  const start = APP.indexOf("function readCachedView");
  const body = APP.slice(start, APP.indexOf("export default function App"));
  for (const guard of ["cached?.v !== VIEW_CACHE_VERSION", "v.version", "Array.isArray(v.accounts)", "Array.isArray(v.platforms)", "v.settings", "v.aggregate"]) {
    assert.ok(body.includes(guard), `缓存校验缺少 ${guard}`);
  }
  // 结构不对就返回 null，让 boot 帧兜底，而不是画半截界面。
  assert.match(body, /return ok \? v : null;/);
  assert.ok(body.includes("catch"), "JSON.parse 失败要兜底");
});

test("WebView 首帧底色跟随主题，避免白闪", () => {
  // CSP 是 script-src 'self'：只能外链，不能内联脚本。
  assert.ok(HTML.includes('<script src="/boot-theme.js"></script>'), "需要外链的首帧主题脚本");
  assert.ok(!/<script(?![^>]*src=)/.test(HTML), "CSP 不允许内联脚本");
  assert.ok(HTML.includes('html[data-theme="dark"]'), "首帧底色要认 data-theme");
  assert.ok(HTML.includes("#0b111c") && HTML.includes("#f5f6f8"), "亮/暗底色与 meta 主题色一致");
  // 脚本只读用户设置，不在这里做别的判断。
  assert.ok(BOOT_THEME.includes('localStorage.getItem("ph.theme")'));
  assert.ok(!BOOT_THEME.includes("eval("), "首帧脚本保持最小");
});

test("主题选择写回缓存供下一次首帧使用", () => {
  assert.ok(THEME.includes('localStorage.setItem("ph.theme", m)'), "显式主题要落盘");
  assert.ok(THEME.includes('localStorage.removeItem("ph.theme")'), "跟随系统时清掉，交给媒体查询");
});
