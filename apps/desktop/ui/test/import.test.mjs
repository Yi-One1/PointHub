/**
 * G1：WorkBuddy 5.6+ 本机导入与设置页深链。
 *
 * 这些断言防的是“界面看起来改了、后端却没接上”：
 * - 扫描结果必须带 needs_key，界面才会把 allowKeyFetch 传到后端；
 * - 三个平台的本机导入面板共用同一份步骤说明与按钮，不会各写一套；
 * - 凭据说明链接必须落到 data 分区并定位数据目录。
 */
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { loginHost, loginName } from "../src/loginEntry.ts";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const UI_DIR = path.resolve(HERE, "..");
const APP = readFileSync(path.join(UI_DIR, "src", "App.tsx"), "utf8");
const TYPES = readFileSync(path.join(UI_DIR, "src", "types.ts"), "utf8");
const API = readFileSync(path.join(UI_DIR, "src", "api.ts"), "utf8");
const SCREEN = readFileSync(path.join(UI_DIR, "src", "SettingsScreen.tsx"), "utf8");
const COMMANDS = readFileSync(
  path.resolve(UI_DIR, "..", "src-tauri", "src", "commands.rs"),
  "utf8",
);
const LOCAL_IMPORT = readFileSync(
  path.resolve(UI_DIR, "..", "..", "..", "crates", "ph-providers", "src", "local_import.rs"),
  "utf8",
);
const CLI = readFileSync(
  path.resolve(UI_DIR, "..", "..", "..", "crates", "ph-cli", "src", "main.rs"),
  "utf8",
);
const TAURI_LIB = readFileSync(
  path.resolve(UI_DIR, "..", "src-tauri", "src", "lib.rs"),
  "utf8",
);

test("本机导入状态包含 needs_key 字段", () => {
  assert.match(TYPES, /interface LocalImportStatus \{[\s\S]*needs_key: boolean;/);
});

test("扫描与导入命令都把 needs_key / allow_key_fetch 接上", () => {
  assert.match(COMMANDS, /pub needs_key: bool/);
  assert.match(COMMANDS, /needs_key: s\.needs_key/);
  assert.match(COMMANDS, /allow_key_fetch: Option<bool>/);
  assert.match(COMMANDS, /local_import::import\(v, allow_key_fetch\.unwrap_or\(false\)\)/);
});

test("WorkBuddy 5.x 登录态优先走共享 auth 文件", () => {
  assert.match(LOCAL_IMPORT, /wb_auth::auth_file_path\(\)/);
  assert.match(LOCAL_IMPORT, /workbuddy_v5_credential/);
  assert.match(LOCAL_IMPORT, /Error::NeedsKey/);
});

test("需要读取密钥时仍显示同样的步骤与导入按钮", () => {
  // 共用同一份步骤说明：可用与“需授权”走同一条渲染路径，面板结构不会各写一套。
  const shared = APP.match(/function LocalImportSteps\(\)[\s\S]*?\n}\n/);
  assert.ok(shared, "应存在共用的 LocalImportSteps 组件");
  assert.equal((shared[0].match(/<li>/g) ?? []).length, 4, "步骤说明应有 4 条");
  assert.equal(
    (APP.match(/<LocalImportSteps \/>/g) ?? []).length,
    1,
    "步骤说明只渲染一处，三个平台结构一致",
  );

  assert.match(APP, /localStatus\.available \|\| localStatus\.needs_key/);
  assert.match(APP, /startLocalImport\(Boolean\(localStatus\.needs_key\)\)/);
  assert.equal(
    (APP.match(/从本机导入 \$\{cap\?\.display \?\? vendor\}/g) ?? []).length,
    1,
    "可用与需授权共用同一个导入按钮",
  );
  assert.doesNotMatch(APP, /允许一次并导入/);
});

test("需要读取密钥时用普通提示，不再降级成警告块", () => {
  assert.match(APP, /\?\s*"hint"\s*:\s*"hint warn"/);
  // 导入方式只剩两种，面板里不再出现「改用手动令牌」的兜底链接。
  assert.doesNotMatch(APP, /改用手动令牌/);
  assert.match(API, /allowKeyFetch = false/);
  assert.match(API, /invoke<string>\("local_import", \{ vendor, allowKeyFetch \}\)/);
});

test("本机导入面板不再解释「启动客户端读密钥」", () => {
  // 用户确认整段删除：面板只留步骤、按钮与统一失效提示。
  assert.doesNotMatch(APP, /无窗口、不联网/);
  assert.doesNotMatch(APP, /读取本地密钥/);
  assert.doesNotMatch(APP, /读完立即退出/);
});

test("手动令牌导入已从界面、命令、CLI 全部移除", () => {
  assert.doesNotMatch(APP, /手动令牌/);
  assert.doesNotMatch(APP, /mode === "token"/);
  assert.doesNotMatch(API, /addAccount|add_account/);
  assert.doesNotMatch(COMMANDS, /AddAccountPayload|pub async fn add_account/);
  assert.doesNotMatch(TAURI_LIB, /commands::add_account/);
  assert.doesNotMatch(CLI, /cmd_account_add|--refresh-token|--access-token/);
});

test("本机导入的失效提示按平台给出可执行说明", () => {
  const hint = "账号在本机客户端退出登录后，令牌可能会同步失效";
  assert.equal((APP.match(new RegExp(hint, "g")) ?? []).length, 1, "提示只写一处");
  assert.match(APP, /推荐优先使用网页登录/);
  // 豆包工作的 Cookie 库被客户端独占，提示换成「先退出客户端」这句可执行的话。
  assert.match(APP, /Cookie 数据库被客户端独占/);
  assert.match(APP, /webLoginInApp/);
  // 浏览器授权入口对所有平台都在：不再按平台把「浏览器授权」藏起来。
  assert.doesNotMatch(APP, /noBrowserAuth/);
  assert.match(APP, /<button[\s\S]{0,300}网页登录（推荐）/);
  // 不再是 Trae 专属提示，也不再绑定某个平台。
  assert.doesNotMatch(APP, /Trae 本机导入绑定的是/);
  assert.doesNotMatch(APP, /vendor === "trae-cn" && \(\s*<p className="hint">/);
  // 提示紧跟本机导入状态，同一个渲染位置。
  assert.match(APP, /\{localStatus\.detail\}/);
});

test("凭据说明链接落到数据与安全并定位数据目录", () => {
  assert.match(APP, /onOpenSettings\("data"\)/);
  assert.match(APP, /凭据存在哪？去「设置 → 数据与安全 → 数据位置」查看/);
  assert.match(SCREEN, /initialAnchor\?: "data-location"/);
  assert.match(SCREEN, /id="settings-data-location"/);
  assert.match(SCREEN, /scrollIntoView/);
});

test("导入入口的文案对五个平台一致：网页登录 + 登录并添加账号", () => {
  // 「浏览器授权」这个名字承诺了浏览器，但豆包工作没有 OAuth，打开的是应用内窗口。
  // 统一成中性说法后，五个平台在界面上完全一致，窗口位置只写在步骤里。
  assert.ok(APP.includes("网页登录（推荐）"));
  assert.ok(APP.includes("登录并添加账号"));
  assert.doesNotMatch(APP, /浏览器授权/, "界面不应再出现「浏览器授权」");
  // 按钮文案不能按平台分叉：分叉就说明又有平台被特殊对待了。
  assert.doesNotMatch(APP, /webLoginInApp\s*\?\s*`登录/);
});

// ---------------------------------------------------------------- 一次登录（G1）

test("登录窗口位置按事实判定，不按平台写分支", () => {
  // 四个有官方授权的平台：窗口开在应用内，一次登录把令牌与需要的会话一起拿。
  assert.equal(loginHost("trae-cn"), "in-app-auth");
  assert.equal(loginHost("qoder-cn"), "in-app-auth");
  assert.equal(loginHost("huawei-codedao"), "in-app-auth");
  assert.equal(loginHost("workbuddy"), "in-app-auth");
  // 应用内授权的平台不再显示登录方式的小字说明。
  assert.ok(!APP.includes("只保存这一次的网页会话"), "豆包不应再有网页登录小字");
  assert.ok(!APP.includes("走的是平台官方授权"), "授权平台不应再有令牌小字");
  // 步骤文案里的平台短名跟着平台走，不能再把 Trae 写死给别的平台。
  assert.equal(loginName("trae-cn"), "Trae");
  assert.equal(loginName("qoder-cn"), "Qoder");
  assert.equal(loginName("huawei-codedao"), "华为云码道");
  assert.equal(loginName("workbuddy"), "WorkBuddy");
  // 豆包工作：没有 OAuth，只是应用内登录网页拿会话。
  assert.equal(loginHost("doubao-work"), "in-app-web");
});

test("导入界面只认窗口位置，不再按平台名分叉", () => {
  // 登录面板按 loginHost 的返回值渲染步骤，不再写 vendor === "xxx"。
  // 总览的「客户端签到」按平台能力分流，属于签到入口，不在本用例范围内。
  const start = APP.indexOf("function AccountsPage(");
  const end = APP.indexOf("function LocalImportSteps(");
  assert.ok(start > 0 && end > start, "应能定位账号页");
  const panel = APP.slice(start, end);
  assert.match(panel, /loginHost\(vendor\)/);
  assert.doesNotMatch(panel, /vendor === "trae-cn"/);
  assert.doesNotMatch(panel, /vendor === "doubao-work"/);
});

test("不另造换号入口：换账号用网页自己的切换", () => {
  // 登录窗口留住登录态后，换号交给平台页面自带的「切换账号」，
  // 软件里不再多一个清理按钮（多一个入口就多一处误解）。
  assert.doesNotMatch(APP, /换一个账号登录/);
  assert.doesNotMatch(APP, /startBrowserLogin\(true\)/);
  assert.doesNotMatch(API, /switchAccount/);
  assert.doesNotMatch(COMMANDS, /switch_account/);
});

test("豆包网页登录的步骤结构与其它平台一致", () => {
  // 豆包没有 OAuth 授权确认页，中间一句保留准确的「完成登录」；
  // 第一句与确认结果句必须与其它平台一致，不再承诺额外的「读出余额」效果。
  const start = APP.indexOf("webLoginInApp ? (");
  const end = APP.indexOf(") : inAppAuthorize ? (");
  assert.ok(start >= 0 && end > start, "应能定位豆包步骤块");
  const doubaoBlock = APP.slice(start, end);
  assert.match(
    doubaoBlock,
    /<strong>完成登录<\/strong>：在窗口里登录豆包账号，看到已登录的对话页即可。/,
  );
  assert.match(doubaoBlock, /<strong>确认结果<\/strong>：登录完成后窗口会自动关闭。/);
  assert.doesNotMatch(doubaoBlock, /账号自动添加并读出余额与签到状态/);
});

test("应用内授权的步骤说明只说事实，不承诺额外效果", () => {
  // 「不占用你的浏览器」是多余的保证；「一次就位」是承诺，不是步骤。
  assert.match(APP, /打开登录窗口<\/strong>：点击下方按钮，会在本应用内打开登录窗口。/);
  assert.match(APP, /loginName\(vendor\)/);
  assert.match(APP, /按页面提示确认授权。/);
  // 文案里的平台名来自 loginName，不是写死的 Trae。
  assert.match(APP, /确认结果<\/strong>：登录完成后窗口会自动关闭。/);
  assert.doesNotMatch(APP, /在窗口里登录 Trae/);
  assert.doesNotMatch(APP, /不占用你的浏览器/);
  // 应用内授权区域下方不再挂说明小字。
  assert.doesNotMatch(APP, /重登一般不用再输密码/);
});

test("四个授权平台不退回系统浏览器：窗口起不来就报错", () => {
  // 退回浏览器等于又变成「导入一次、明细再登一次」，用户明确不要这条降级路。
  assert.match(
    COMMANDS,
    /Vendor::TraeCn\s*\|\s*Vendor::QoderCn\s*\|\s*Vendor::HuaweiCodeArts\s*\|\s*Vendor::WorkBuddy/,
    "四个有官方授权的平台都必须直接走应用内窗口",
  );
  assert.match(COMMANDS, /return crate::auth_window::start\(app, v\);/);
  const BROWSER_LOGIN = readFileSync(
    path.join(UI_DIR, "..", "src-tauri", "src", "browser_login.rs"),
    "utf8",
  );
  assert.doesNotMatch(BROWSER_LOGIN, /fn start_trae/, "系统浏览器的 Trae 流程应已移除");
  assert.doesNotMatch(BROWSER_LOGIN, /fn start_qoder/, "系统浏览器的 Qoder 流程应已移除");
  assert.doesNotMatch(BROWSER_LOGIN, /fn start_codearts/, "系统浏览器的华为流程应已移除");
  assert.doesNotMatch(BROWSER_LOGIN, /fn start_workbuddy/, "系统浏览器的 WorkBuddy 流程应已移除");
  assert.match(BROWSER_LOGIN, /Vendor::TraeCn => Err\(/);
  assert.match(BROWSER_LOGIN, /Vendor::QoderCn => Err\(/);
  assert.match(BROWSER_LOGIN, /Vendor::HuaweiCodeArts => Err\(/);
  assert.match(BROWSER_LOGIN, /Vendor::WorkBuddy => Err\(/);
});

test("应用内授权窗口一次登录同时落令牌与网页会话", () => {
  const AUTH_WINDOW = readFileSync(
    path.join(UI_DIR, "..", "src-tauri", "src", "auth_window.rs"),
    "utf8",
  );
  // 令牌先落库（否则没有账号可写 Cookie），Cookie 后落库。
  assert.ok(
    AUTH_WINDOW.indexOf("import_credential(") < AUTH_WINDOW.indexOf("set_web_cookie("),
    "必须先导入令牌，再写网页会话",
  );
  // 登录态要留住：窗口用平台自己的数据目录，且不无条件清空浏览数据（注释里提到不算）。
  assert.match(AUTH_WINDOW, /data_directory\(/);
  assert.doesNotMatch(AUTH_WINDOW, /\.clear_all_browsing_data\(/);
  // 窗口标题只写平台名，不再挂「一次登录，账号与明细一起就位」这类宣传语。
  assert.match(AUTH_WINDOW, /\.title\("登录 Trae"\)/);
  assert.match(AUTH_WINDOW, /\.title\("登录 Qoder"\)/);
  assert.match(AUTH_WINDOW, /\.title\("登录华为云码道"\)/);
  assert.match(AUTH_WINDOW, /\.title\("登录 WorkBuddy"\)/);
  assert.doesNotMatch(AUTH_WINDOW, /一次登录，账号与明细一起就位/);
});
