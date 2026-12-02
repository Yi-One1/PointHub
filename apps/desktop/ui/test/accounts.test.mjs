/**
 * G3：账号身份与分组。
 *
 * 守的是三件事：
 * - 账号页按平台分组，顺序跟能力表，而不是按导入先后；
 * - 账号名可以点开就地改，改过之后重导不被平台昵称覆盖（后端另有用例）；
 * - 令牌指纹不再摆在账号名下面，只留在悬停提示里。
 */
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const UI_DIR = path.resolve(HERE, "..");
const ROOT = path.resolve(UI_DIR, "..", "..", "..");
const APP = readFileSync(path.join(UI_DIR, "src", "App.tsx"), "utf8");
const TYPES = readFileSync(path.join(UI_DIR, "src", "types.ts"), "utf8");
const API = readFileSync(path.join(UI_DIR, "src", "api.ts"), "utf8");
const CSS = readFileSync(path.join(UI_DIR, "src", "styles.css"), "utf8");
const SETTINGS_RS = readFileSync(
  path.join(ROOT, "crates", "ph-core", "src", "settings.rs"),
  "utf8",
);
const COMMANDS_RS = readFileSync(
  path.join(ROOT, "apps", "desktop", "src-tauri", "src", "commands.rs"),
  "utf8",
);
const LIB_RS = readFileSync(
  path.join(ROOT, "apps", "desktop", "src-tauri", "src", "lib.rs"),
  "utf8",
);

test("账号页每个平台一张卡，与总览页同构", () => {
  // 账号页 groups.map 现在用函数体形式 + className 是模板字符串
  assert.match(
    APP,
    /groups\.map\(\(g\) => \{[\s\S]*?key=\{g\.vendor\}[\s\S]*?className=\{`panel/,
    "每个平台应各自是一张卡",
  );
  assert.ok(!APP.includes('className="acct-group"'), "平台不该再挤在同一张卡里分组");
  assert.ok(APP.includes('{g.accounts.length} 账号'), "平台卡头应显示该平台账号数");
  assert.match(APP, /const order = view\.platforms\.map\(\(p\) => p\.vendor\);/);
});

test("「已纳管」标题与数量下移到页面标题右侧", () => {
  assert.ok(!APP.includes("已纳管"), "「已纳管」已按反馈删除");
  assert.ok(APP.includes('<span className="head-count">{view.accounts.length} 个</span>'));
  assert.match(CSS, /\.head-count \{[^}]*font-variant-numeric: tabular-nums;/);
});

test("账号名可点开就地改名，Enter 提交、Esc 取消", () => {
  assert.ok(APP.includes('className="acct-name"'), "名字应渲染成可点按钮");
  assert.ok(APP.includes('className="acct-name-input"'), "缺少就地编辑输入框");
  assert.ok(APP.includes("api.renameAccount(a.id, next)"));
  assert.ok(APP.includes("cancelRename.current = true"), "Esc 应能取消提交");
  assert.ok(API.includes('invoke<string>("rename_account", { id, label })'));
  assert.match(CSS, /\.acct-name-input \{/);
});

test("总览账号小字只留签到时间与连签，不再挂指纹提示与导入来源", () => {
  const start = APP.indexOf('<div className="rhint"');
  assert.ok(start > 0, "总览账号行应使用 .rhint");
  const rhint = APP.slice(start, APP.indexOf("</div>", start));
  assert.ok(!rhint.includes("title="), "总览小字不应再有悬停提示");
  assert.ok(!rhint.includes("importSourceText"), "总览小字不应再显示导入来源");
  assert.ok(rhint.includes("a.schedule_text"), "签到时间仍需保留");
  assert.ok(rhint.includes("连签 ${a.streak_days} 天"), "连签后缀仍需保留");
  assert.ok(!/^\s*\{a\.hint\}\s*$/m.test(APP), "仍有地方把令牌指纹当成正文渲染");
});

test("账号页副标题显示来源、状态与采样时间，签到时间退到悬停", () => {
  const start = APP.indexOf('<div\n                          className="acct-sub"');
  assert.ok(start > 0, "账号页副标题应使用 .acct-sub");
  const sub = APP.slice(start, APP.indexOf("</div>", start));
  assert.ok(sub.includes("importSourceText(a.source)"), "副标题仍要显示导入来源");
  assert.ok(sub.includes("acctStatus.text"), "副标题应显示账号状态（已签到 / 签到失败 / 待签到…）");
  assert.ok(sub.includes("clock(a.captured_at)"), "副标题应显示最近采样时间");
  assert.ok(!sub.includes("a.schedule_text"), "调度时间已从行内移到悬停提示");
  assert.ok(
    APP.includes("const acctStatus = statusOf(a)"),
    "状态必须复用 statusOf，不能另写一套口径",
  );
  assert.equal(
    (APP.match(/title=\{accountMetaTitle\(a\)\}/g) ?? []).length,
    1,
    "账号页应保留同一份悬停文案",
  );
  const title = APP.slice(APP.indexOf("function accountMetaTitle"), APP.indexOf("function importSourceText"));
  assert.ok(title.includes("签到时间：${a.schedule_text}"), "调度时间应保留在悬停提示里");
  assert.ok(title.includes("${st.text}：${st.hint}"), "悬停提示应解释当前状态");
  assert.ok(title.includes("令牌指纹 ${a.hint}"), "悬停提示应说明指纹是什么、干什么用");
});

test("导入来源有中文文案", () => {
  assert.ok(APP.includes('return "本机导入";'));
  assert.ok(APP.includes('return "浏览器授权";'));
  assert.ok(!APP.includes("手动令牌"), "手动令牌导入已删除，不应再有来源文案");
});

test("账号视图带上昵称、自定义标记与来源", () => {
  assert.match(TYPES, /nickname: string \| null;/);
  assert.match(TYPES, /label_custom: boolean;/);
  assert.match(TYPES, /source: "local" \| "browser" \| null;/);
});

test("账号副标题与页面其他小字同一字体，不再单独用等宽字体", () => {
  const rule = CSS.match(/\.rhint\s*\{([\s\S]*?)\}/);
  assert.ok(rule, "缺少 .rhint 规则");
  assert.doesNotMatch(
    rule[1],
    /font-family/,
    "副标题不应再单独指定等宽字体：中文会回退到另一套字体，11px 下显糊",
  );
  assert.match(rule[1], /font-variant-numeric: tabular-nums;/, "时间数字仍需等宽对齐");
});

// ========== G2 新增 ==========

test("G2 排序持久化：Settings 增加平台 / 账号顺序且老配置可读", () => {
  assert.match(SETTINGS_RS, /pub platform_order: Vec<String>/);
  assert.match(SETTINGS_RS, /pub account_order: BTreeMap<String, Vec<String>>/);
  assert.match(SETTINGS_RS, /#\[serde\(default\)\]\s*pub platform_order/);
  // 用户顺序优先，缺项按 Vendor::ALL 补齐；非法 / 重复项丢弃
  assert.match(SETTINGS_RS, /pub fn ordered_vendors\(&self\) -> Vec<Vendor>/);
  assert.match(SETTINGS_RS, /pub fn account_rank\(&self, vendor: Vendor, account_id: &str\) -> usize/);
  assert.ok(SETTINGS_RS.includes("Vendor::parse(raw)"), "非法平台 id 要过滤");
  // 老 settings.json 没有这两个字段也能反序列化
  assert.ok(SETTINGS_RS.includes("old_settings_without_order_fields_still_load"));
});

test("G2 后端统一排序：StateView 的账号与平台按用户顺序输出", () => {
  assert.match(COMMANDS_RS, /pub\(crate\) fn order_account_views/);
  assert.match(COMMANDS_RS, /pub\(crate\) fn order_platform_views/);
  // 本地视图与远程视图都必须调用，避免两种模式顺序不同
  // 本地视图与远程视图都必须调用，避免两种模式顺序不同（测试用例里也会出现一次）
  assert.ok(
    (COMMANDS_RS.match(/order_account_views\(&mut accounts/g) || []).length >= 2,
    "本地和远程两处 build 都要排序账号",
  );
  assert.ok(
    (COMMANDS_RS.match(/order_platform_views\(&mut platforms/g) || []).length >= 2,
    "本地和远程两处 build 都要排序平台",
  );
  assert.match(COMMANDS_RS, /settings\.account_rank\(v, &a\.id\)/);
  assert.match(COMMANDS_RS, /settings\.ordered_vendors\(\)/);
});

test("G2 新增两个排序命令并已注册", () => {
  assert.match(COMMANDS_RS, /pub async fn set_platform_order\(/);
  assert.match(COMMANDS_RS, /pub async fn set_account_order\(/);
  assert.ok(COMMANDS_RS.includes("未知平台"), "非法平台要拒绝而不是静默写入");
  assert.ok(LIB_RS.includes("commands::set_platform_order"));
  assert.ok(LIB_RS.includes("commands::set_account_order"));
  // 前端 api 同步
  assert.match(API, /setPlatformOrder: \(platforms: string\[\]\)/);
  assert.match(API, /setAccountOrder: \(vendor: string, accounts: string\[\]\)/);
  assert.match(TYPES, /platform_order: string\[\]/);
  assert.match(TYPES, /account_order: Record<string, string\[\]>/);
});

test("G2 前端所有平台 / 账号列表都从 StateView 的顺序渲染", () => {
  // 总览、账号、明细、球面、统计页都按 view.platforms / view.accounts 的顺序，
  // 不再手写 Vendor 常量排序。
  assert.ok(!/Vendor::ALL|\["workbuddy", "trae-cn"/.test(APP), "前端不应硬编码平台顺序");
  assert.match(APP, /const order = view\.platforms\.map\(\(p\) => p\.vendor\);/);
  assert.match(APP, /for \(const a of view\.accounts\)/);
  assert.ok(
    !APP.includes("sort((a, b) => a.created_at - b.created_at)"),
    "前端不能再用创建时间覆盖用户顺序",
  );
});

test("安卓端不提供华为云码道的新增账号入口", () => {
  // 手机没有 CodeArts 登录态，也没有网页登录；先电脑导入，再走「连接电脑」。
  assert.match(APP, /const phoneHuaweiUnsupported = isPhone && vendor === "huawei-codedao"/);
  assert.ok(APP.includes("手机端暂不支持添加华为云码道账号"));
  assert.ok(APP.includes("disabled={opening || phoneHuaweiUnsupported}"));
});

test("G3 排序用手柄 + Pointer Events，不再用 HTML5 drag", () => {
  // HTML5 drag 在 WebView2 里不可靠，改成 pointerdown / move / up 手工实现。
  assert.ok(!/\bdraggable\b/.test(APP), "不再给元素加 draggable");
  assert.ok(!APP.includes("dataTransfer"), "不再用 dataTransfer 传递拖拽数据");
  assert.match(APP, /function useReorderDrag\(/);
  assert.match(APP, /onPointerDown=/);
  assert.match(APP, /elementFromPoint/, "用命中测试找出指针下的目标项");
  // 手柄必须留在正常流里，绝对定位会压住右侧按钮造成重叠。
  assert.ok(
    !/\.drag-handle\s*\{[^}]*position:\s*absolute/.test(CSS),
    "拖拽手柄不能绝对定位，避免与内容重叠",
  );
  assert.match(CSS, /\.drag-handle[\s\S]{0,500}?touch-action:\s*none/);
});
