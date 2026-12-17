/**
 * 设置页：分类固定、字段归属唯一、入口在左下角齿轮。
 *
 * 这些是「以后新增设置项也不跑偏」的合同：新增字段时 TS 会强制补归属，
 * 这里再验证至少 7 个分类、字段无遗漏、侧栏不再有「设置」导航项。
 */
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const UI_DIR = path.resolve(HERE, "..");
const SETTINGS = readFileSync(path.join(UI_DIR, "src", "settings.ts"), "utf8");
const TYPES = readFileSync(path.join(UI_DIR, "src", "types.ts"), "utf8");
const APP = readFileSync(path.join(UI_DIR, "src", "App.tsx"), "utf8");
const TITLEBAR = readFileSync(path.join(UI_DIR, "src", "TitleBar.tsx"), "utf8");
const SCREEN = readFileSync(path.join(UI_DIR, "src", "SettingsScreen.tsx"), "utf8");
const ICONS = readFileSync(path.join(UI_DIR, "src", "icons.tsx"), "utf8");
const CSS = readFileSync(path.join(UI_DIR, "src", "styles.css"), "utf8");
const API = readFileSync(path.join(UI_DIR, "src", "api.ts"), "utf8");
const COMMANDS = readFileSync(
  path.resolve(UI_DIR, "..", "src-tauri", "src", "commands.rs"),
  "utf8",
);
const LIB = readFileSync(
  path.resolve(UI_DIR, "..", "src-tauri", "src", "lib.rs"),
  "utf8",
);
const LAN = readFileSync(path.resolve(UI_DIR, "..", "src-tauri", "src", "lan.rs"), "utf8");
const PREVIEW = readFileSync(
  path.resolve(UI_DIR, "..", "..", "..", "scripts", "preview.ps1"),
  "utf8",
);
const RUST_SETTINGS = readFileSync(
  path.resolve(UI_DIR, "..", "..", "..", "crates", "ph-core", "src", "settings.rs"),
  "utf8",
);
const TAURI_CONF = readFileSync(
  path.resolve(UI_DIR, "..", "src-tauri", "tauri.conf.json"),
  "utf8",
);
const STORE = readFileSync(
  path.resolve(UI_DIR, "..", "..", "..", "crates", "ph-store", "src", "lib.rs"),
  "utf8",
);

function sectionIds() {
  return [...SETTINGS.matchAll(/\{ id: "([^"]+)", label: "([^"]+)"/g)].map((m) => m[1]);
}

test("设置分类固定为 7 类且顺序稳定", () => {
  assert.deepEqual(sectionIds(), [
    "general",
    "appearance",
    "checkin",
    "phone",
    "update",
    "data",
    "about",
  ]);
});

test("每个可保存设置字段都有且只有一个分类归属", () => {
  const settingsBlock = TYPES.match(/export interface Settings \{([\s\S]*?)\}/);
  assert.ok(settingsBlock, "types.ts 里应当有 Settings 接口");
  const fieldKeys = [...settingsBlock[1].matchAll(/^\s{2}(\w+):/gm)].map((m) => m[1]);
  assert.ok(fieldKeys.length >= 10, "Settings 字段数量异常");

  const mapBlock = SETTINGS.match(/SETTINGS_FIELD_SECTIONS[^{]*\{([\s\S]*?)\n\};/);
  assert.ok(mapBlock, "settings.ts 里应当有字段归属表");
  const entries = [...mapBlock[1].matchAll(/^\s{2}(\w+): "([^"]+)"/gm)];
  const mapped = entries.map((m) => m[1]);

  assert.deepEqual(
    [...mapped].sort(),
    [...fieldKeys].sort(),
    "字段归属表必须与 Settings 字段一一对应，不能漏也不能多",
  );
  assert.equal(new Set(mapped).size, mapped.length, "同一个字段不能归属两个分类");

  const ids = new Set(sectionIds());
  for (const [, key, section] of entries) {
    assert.ok(ids.has(section), `${key} 归属到了不存在的分类 ${section}`);
  }
});

test("设置入口改为左下角齿轮，左侧导航不再有「设置」项", () => {
  assert.doesNotMatch(APP, /tab === "settings"/, "不应再保留「设置」标签页");
  assert.doesNotMatch(APP, /setTab\("settings"\)/, "不应再通过标签页切换打开设置");
  assert.match(APP, /rail-settings/, "侧栏底部应有设置齿轮");
  assert.match(APP, /aria-label="设置"/, "齿轮需要有可访问名称");
  assert.match(APP, /<SettingsScreen/, "点击齿轮应打开独立设置页");
});

test("设置页是独立页面：返回应用 + 左侧分类 + 右侧内容", () => {
  assert.match(SCREEN, /settings-screen/);
  assert.match(SCREEN, /返回应用/);
  assert.match(SCREEN, /settings-nav/);
  assert.match(SCREEN, /settings-body/);
});

test("设置页与主页面共用同一个侧栏宽度", () => {
  assert.match(CSS, /--rail-w:\s*212px/);
  assert.match(CSS, /\.app\s*\{[\s\S]*?grid-template-columns:\s*var\(--rail-w\)/);
  assert.match(CSS, /\.settings-main\s*\{[\s\S]*?grid-template-columns:\s*var\(--rail-w\)/);
});

test("菜单悬停有阴影反馈，齿轮上方有分隔线", () => {
  assert.match(CSS, /\.nav:hover\s*\{[\s\S]*?box-shadow:\s*var\(--shadow-hover\)/);
  assert.match(
    CSS,
    /\.settings-nav-item:hover\s*\{[\s\S]*?box-shadow:\s*var\(--shadow-hover\)/,
  );
  assert.match(CSS, /\.rail-settings\s*\{[\s\S]*?border-top-color:\s*var\(--line\)/);
});

test("所有菜单项都有图标", () => {
  for (const name of [
    "IconOverview",
    "IconAccounts",
    "IconGear",
    "IconGeneral",
    "IconAppearance",
    "IconCheckin",
    "IconPhone",
    "IconUpdate",
    "IconData",
    "IconAbout",
  ]) {
    assert.match(ICONS, new RegExp(`export function ${name}\\(`), `缺少 ${name}`);
  }
  assert.match(APP, /<IconOverview \/>/);
  assert.match(APP, /<IconAccounts \/>/);
  assert.match(APP, /<IconGear \/>/);
  assert.match(SCREEN, /SECTION_ICONS/);
});

test("设置页顶部有搜索框，且按关键词筛选分类", () => {
  assert.match(SCREEN, /placeholder="搜索设置…"/);
  assert.match(SCREEN, /settings-search/);
  assert.match(SCREEN, /visibleSections/);
  assert.match(SETTINGS, /keywords:/);
});

test("分区标题在卡片外，主页面左下角信息已移除", () => {
  assert.match(SCREEN, /className="settings-group"/);
  assert.doesNotMatch(SCREEN, /className="phead"/);
  assert.match(
    CSS,
    /\.settings-group\s*\{[\s\S]*?padding:\s*0 17px;[\s\S]*?color:\s*var\(--text\)/,
    "分区标题应与卡片内文字左对齐，并使用正文黑色",
  );
  assert.doesNotMatch(APP, /className="afoot"/);
  assert.match(APP, /className="bver"/);
  assert.match(SCREEN, /数据只在本机/);
});

test("设置改动即时保存，不再有全局保存按钮或状态文字", () => {
  assert.match(SCREEN, /const apply = async/);
  assert.match(SCREEN, /onSave\(next, true\)/, "即时保存应静默，避免每次改动都弹通知");
  assert.doesNotMatch(SCREEN, /改动立即生效|已自动保存|settings-save-state/);
  assert.doesNotMatch(SCREEN, /先保存|再点检查|保存后/);
});

test("镜像地址并入来源小字，不新增行", () => {
  assert.doesNotMatch(SCREEN, /镜像前缀/);
  assert.match(SCREEN, /addr-link/);
  assert.match(SCREEN, /https:\/\/github\.com\/Yi-One1\/PointHub\/releases\/latest/);
  assert.match(SCREEN, /patchMirror/);
});

test("系统通知合并为一个开关", () => {
  assert.match(SCREEN, /notify_on_checkin: v, notify_on_failure: v/);
  assert.doesNotMatch(SCREEN, /成功 \{draft\.notify_on_checkin/);
  assert.doesNotMatch(SCREEN, /失败 \{draft\.notify_on_failure/);
});

test("检测到新版本时展示 Release 更新内容并渲染 Markdown 预览", () => {
  assert.match(SCREEN, /function ReleaseNotes/);
  assert.match(SCREEN, /<Markdown source=\{notes\}/);
  assert.ok(SCREEN.includes("update.latest.notes"), "应读取 Release notes");
  assert.ok(SCREEN.includes("更新内容"));
  assert.doesNotMatch(SCREEN, /line\.startsWith\("## "\)/, "不应再用手写分行渲染");
  assert.match(CSS, /\.update-notes \{[\s\S]*?max-height: 240px;[\s\S]*?overflow-y: auto;/);
  assert.match(CSS, /\.row-block \{\s*display: block;/);
  assert.match(CSS, /\.update-notes \.md-h \{/);
  assert.match(CSS, /\.update-notes \.md-list \{/);
  assert.match(CSS, /\.update-notes \.md-code \{/);
  assert.doesNotMatch(CSS, /\.un-(h|li|note|gap)\b/, "旧版纯文本样式应清理");
});

test("关于页有作者、仓库、反馈入口与许可，不再放退出按钮", () => {
  const about = SCREEN.slice(SCREEN.indexOf('settings-group">关于</h2>'));
  assert.ok(about.includes("毅One"), "关于页缺少作者名");
  assert.ok(about.includes("GitHub 仓库") && about.includes("Yi-One1/PointHub"));
  assert.ok(about.includes("问题反馈") && about.includes('openProjectLink("issues")'));
  assert.ok(about.includes('openProjectLink("repo")'), "仓库入口应可打开");
  assert.ok(about.includes("MIT License"), "关于页缺少许可说明");
  assert.ok(!about.includes("退出程序"), "关于页不应再有「退出程序」按钮");
  assert.ok(!SCREEN.includes("api.quit"), "设置页不应再调用 quit");
  // 后端只放行仓库与 Issues 两个固定地址，不接受任意 URL。
  assert.match(API, /openProjectLink: \(link: "repo" \| "issues"\)/);
  assert.match(COMMANDS, /pub async fn open_project_link/);
  assert.match(COMMANDS, /"repo" => "https:\/\/github\.com\/Yi-One1\/PointHub"/);
  assert.match(COMMANDS, /"issues" => "https:\/\/github\.com\/Yi-One1\/PointHub\/issues"/);
  assert.match(LIB, /commands::open_project_link/);
});

test("数据目录合并为一行，用系统选择文件夹", () => {
  assert.doesNotMatch(SCREEN, /row-title">更换数据目录</);
  assert.match(SCREEN, /pickDataDir/);
  assert.match(SCREEN, /dir-picker/);
  assert.match(SCREEN, /清理旧目录/);
  assert.match(API, /pickDataDir/);
  assert.match(COMMANDS, /pub async fn pick_data_dir/);
  assert.match(COMMANDS, /write_cleanup_marker/);
});

test("预览版数据目录在软件路径而非 C 盘，且与正式版位置记录隔离", () => {
  assert.match(PREVIEW, /POINTHUB_DEFAULT_DATA_DIR/);
  assert.match(PREVIEW, /dist\\data/);
  assert.match(PREVIEW, /POINTHUB_POINTER_DIR/);
  assert.match(STORE, /POINTHUB_POINTER_DIR/);
});

test("镜像有默认地址", () => {
  assert.match(SCREEN, /https:\/\/ghfast\.top\//);
});

test("检查到新版本时原地变「更新」，标题栏与设置页共用更新入口", () => {
  // 设置页：查到新版本后同一个按钮变成「更新」，不再单开一行「下载并安装」。
  assert.match(SCREEN, /update\?\.latest \? \(/);
  assert.match(SCREEN, /updateApplying \? "更新中…" : "更新"/);
  assert.doesNotMatch(SCREEN, /下载并安装/);
  // 检查结果与下载状态提升到 App 层，标题栏和设置页共用。
  assert.match(APP, /updateVersion=\{update\?\.latest\?\.version \?\? null\}/);
  assert.match(APP, /openUpdateSettings/);
  assert.match(APP, /setSettingsSection\("update"\)/);
  assert.match(APP, /sectionRequestTick=\{settingsSectionTick\}/);
  assert.match(SCREEN, /sectionRequestTick/);
  assert.match(APP, /initialSection/);
  assert.match(APP, /api\.updateCheck\(\)/);
  assert.match(APP, /settings\.update\.enabled/);
  assert.ok(!APP.includes("有新版本 v{updateVersion} 可更新"), "总览旧提示已移到标题栏");
  assert.match(TITLEBAR, /新版本 v\{updateVersion\}/);
  assert.match(TITLEBAR, /tb-update-pill/);
  assert.match(TITLEBAR, /tb-update-btn/);
});

test("安装版更新：静默安装、自动重启，不再让人点向导", () => {
  // installing = 进程马上会被安装器结束，不能立刻把按钮恢复成可点。
  assert.match(APP, /r\.action === "installing"/);
  assert.match(SCREEN, /自动下载、静默安装并重新打开/);
  assert.match(TYPES, /latest \| installing \| installer \| downloaded \| permission/);
  // 后端只对 -setup.exe 走静默安装；便携包是 zip，仍提示手动解压替换。
  assert.match(COMMANDS, /windows_update_plan/);
  assert.match(COMMANDS, /spawn_silent_install/);
  assert.match(COMMANDS, /raw_arg/);
  assert.match(COMMANDS, /\/D=/);
});

test("预览版/便携版更新：先说明形态，再给「运行安装包」出口", () => {
  // 后端把运行形态传给界面；预览版与便携版不再只丢一行灰色小字。
  assert.match(TYPES, /install_form: "preview" \| "installed" \| "portable"/);
  assert.match(SCREEN, /installForm === "preview"/);
  assert.match(SCREEN, /当前是预览版/);
  assert.match(SCREEN, /当前是便携版/);
  assert.match(SCREEN, /installForm === "installed"/);
  assert.match(SCREEN, /运行安装包/);
  // 只认新命名 …-setup.exe；旧名 _Setup.exe 不参与「运行安装包」。
  assert.match(SCREEN, /toLowerCase\(\)\.endsWith\("-setup\.exe"\)/);
  assert.doesNotMatch(SCREEN, /endsWith\("_setup\.exe"\)/);
  // 「运行安装包」只调专用命令，不从前端传任意程序路径给系统。
  assert.match(API, /updateRunInstaller/);
  assert.match(COMMANDS, /pub async fn update_run_installer/);
  assert.match(LIB, /commands::update_run_installer/);
});

test("更新下载有进度条、百分比和开始/成功/失败提示", () => {
  assert.match(TYPES, /interface UpdateProgress/);
  assert.match(APP, /ph:\/\/update-progress/);
  assert.match(SCREEN, /update-progress-fill/);
  assert.match(SCREEN, /formatBytes/);
  assert.match(APP, /开始下载更新/);
  assert.match(APP, /更新失败/);
  assert.match(APP, /api\.updateApply\(\)/);
  assert.match(SCREEN, /安装包已下载/);
  assert.match(CSS, /\.update-progress-fill/);
});

test("设置页去掉重复解释，只保留必要状态", () => {
  for (const text of [
    "写入当前用户启动项",
    "常驻桌面；单击",
    "按每个账号的平台刷新时间",
    "签到结束弹一条",
    "关掉后手机只能看账本",
    "发现新版本只弹通知",
    "在电脑端「设置 → 手机访问」里能看到地址",
  ]) {
    assert.doesNotMatch(SCREEN, new RegExp(text), `过期说明仍在：${text}`);
  }
});

test("每个分区可恢复默认，默认值来自后端", () => {
  assert.match(SCREEN, /恢复默认设置/);
  assert.match(SCREEN, /SETTINGS_FIELD_SECTIONS/);
  assert.match(API, /defaultSettings/);
  assert.match(COMMANDS, /pub fn default_settings\(\)/);
});

test("恢复默认只在当前分区与默认值不同时可用", () => {
  // 与默认值一致时按钮灰色不可点，有改动才可用。
  assert.match(SCREEN, /deepEqual/);
  assert.match(SCREEN, /sectionDiffers/);
  assert.match(SCREEN, /disabled=\{!canReset\}/);
  assert.match(SCREEN, /当前已是默认设置/);
  // 数据与安全页把数据目录也纳入「恢复默认」。
  assert.match(SCREEN, /dirDiffers/);
  assert.match(SCREEN, /恢复默认数据目录/);
  assert.match(API, /defaultDataDir/);
  assert.match(API, /resetDataDir/);
  assert.match(COMMANDS, /pub async fn reset_data_dir/);
  assert.match(COMMANDS, /pub fn default_data_dir/);
});

test("重要设置修改前有二次确认", () => {
  assert.match(SCREEN, /<Modal/);
  for (const text of [
    "关闭窗口时改为「退出程序」",
    "关闭定时自动签到",
    "关闭错过补签",
    "关闭局域网访问",
    "关闭手机签到",
    "更换数据目录",
  ]) {
    assert.match(SCREEN, new RegExp(text), `缺少「${text}」的确认文案`);
  }
});

test("局域网开关即时生效，不再提示重启", () => {
  assert.match(SCREEN, /打开开关后立即生效/);
  assert.doesNotMatch(SCREEN, /局域网访问已关闭，打开开关并重启应用后生效/);
  assert.match(COMMANDS, /ctx\.stop\(\)/);
  assert.match(LAN, /shutdown/);
});

test("积分余额与积分明细自动刷新拆成两项、后台运行且各自可开关", () => {
  assert.ok(!SCREEN.includes("积分与明细自动刷新"), "旧的合并设置项应删除");
  assert.ok(!SCREEN.includes("auto_refresh_minutes"), "不能再引用旧字段");

  const balanceStart = SCREEN.indexOf("积分余额自动刷新");
  const usageStart = SCREEN.indexOf("积分明细自动刷新");
  assert.ok(balanceStart >= 0, "缺少「积分余额自动刷新」");
  assert.ok(usageStart > balanceStart, "缺少「积分明细自动刷新」");
  const balanceRow = SCREEN.slice(balanceStart, usageStart);
  const usageRow = SCREEN.slice(usageStart, SCREEN.indexOf("系统通知", usageStart));

  // 余额：开关 + 30 秒 / 1 分钟 / 5 分钟 / 10 分钟，关闭时档位仍显示但禁用。
  assert.ok(!balanceRow.includes("draft.auto_balance_refresh_enabled && ("), "档位不能隐藏");
  assert.match(balanceRow, /disabled=\{!draft\.auto_balance_refresh_enabled\}/);
  assert.match(balanceRow, /is-disabled/);
  assert.ok(balanceRow.includes('{ v: 30, label: "30 秒" }'));
  assert.ok(balanceRow.includes('{ v: 60, label: "1 分钟" }'));
  assert.ok(balanceRow.includes('{ v: 300, label: "5 分钟" }'));
  assert.ok(balanceRow.includes('{ v: 600, label: "10 分钟" }'));
  assert.match(balanceRow, /draft\.auto_balance_refresh_secs === o\.v/);
  assert.match(balanceRow, /checked=\{draft\.auto_balance_refresh_enabled\}/);

  // 明细：开关 + 10 分钟 / 30 分钟 / 1 小时 / 2 小时，关闭时档位仍显示但禁用。
  assert.ok(!usageRow.includes("draft.auto_usage_refresh_enabled && ("), "档位不能隐藏");
  assert.match(usageRow, /disabled=\{!draft\.auto_usage_refresh_enabled\}/);
  assert.match(usageRow, /is-disabled/);
  assert.ok(usageRow.includes('{ v: 600, label: "10 分钟" }'));
  assert.ok(usageRow.includes('{ v: 1800, label: "30 分钟" }'));
  assert.ok(usageRow.includes('{ v: 3600, label: "1 小时" }'));
  assert.ok(usageRow.includes('{ v: 7200, label: "2 小时" }'));
  assert.ok(!usageRow.includes('"30 秒"'), "明细不应出现余额专属档位");
  assert.match(usageRow, /draft\.auto_usage_refresh_secs === o\.v/);
  assert.match(usageRow, /checked=\{draft\.auto_usage_refresh_enabled\}/);

  // 后端：两条后台刷新路径独立，且不再检查主窗口可见性。
  assert.ok(COMMANDS.includes("pub async fn run_balance_refresh_inner"));
  assert.ok(COMMANDS.includes("pub async fn run_usage_refresh_inner"));
  const balanceFn = COMMANDS.slice(
    COMMANDS.indexOf("pub async fn run_balance_refresh_inner"),
    COMMANDS.indexOf("pub async fn run_usage_refresh_inner"),
  );
  assert.ok(balanceFn.includes("snapshot_all"), "余额刷新要重采余额");
  assert.ok(!balanceFn.includes("clear_usage_rows"), "余额刷新不应清明细行缓存");
  assert.ok(!balanceFn.includes("plan_refresh_usage_all"), "余额刷新不应拉明细");
  const usageFn = COMMANDS.slice(
    COMMANDS.indexOf("pub async fn run_usage_refresh_inner"),
    COMMANDS.indexOf("async fn run_refresh_impl"),
  );
  assert.ok(usageFn.includes("plan_refresh_usage_all"), "明细刷新要拉官方明细");
  assert.ok(!usageFn.includes("snapshot_all"), "明细刷新不应重采余额");

  const scheduler = LIB.slice(
    LIB.indexOf("fn spawn_auto_refresh"),
    LIB.indexOf("const WEB_KEEPALIVE_SECS"),
  );
  assert.ok(!scheduler.includes("is_visible"), "后台刷新不能受主窗口可见性限制");
  assert.ok(!scheduler.includes("is_minimized"), "最小化时也要继续刷新");
  assert.ok(scheduler.includes("auto_balance_refresh_enabled"));
  assert.ok(scheduler.includes("auto_usage_refresh_enabled"));
  assert.ok(scheduler.includes("run_balance_refresh_inner"));
  assert.ok(scheduler.includes("run_usage_refresh_inner"));

  // 事件重拉只读状态，避免每 1 分钟一次的余额刷新把明细也顺手补拉。
  assert.ok(API.includes('invoke<StateView>("current_state")'));
  assert.ok(APP.includes("api.currentState()"));
  assert.ok(LIB.includes("commands::current_state"));
  const BALL = readFileSync(path.join(UI_DIR, "src", "Ball.tsx"), "utf8");
  assert.ok(BALL.includes("api.currentState()"), "悬浮球轮询不应触发 bootstrap 补明细");
  assert.ok(!BALL.includes("api.bootstrap()"));
  // 手动刷新仍然两者一起刷。
  assert.ok(COMMANDS.includes("run_refresh_impl(Some(&app), state.inner(), true)"));
});

test("启动时最小化：只在开机自启时生效，未开自启时开关禁用", () => {
  // 两行都在「通用」分组里，顺序是 开机自启 → 启动时最小化 → 托盘左键动作。
  assert.ok(SCREEN.includes("启动时最小化"), "缺少「启动时最小化」这一行");
  assert.ok(
    SCREEN.includes("只在开机自启时生效"),
    "说明文字要写清生效范围，否则用户会以为手动打开也不弹窗",
  );
  // 没开开机自启时这一项不可能生效，直接禁用，而不是让人开了却没反应。
  assert.match(
    SCREEN,
    /label="启动时最小化"\s+disabled=\{!draft\.autostart\}/,
    "「启动时最小化」应绑定 disabled={!draft.autostart}",
  );
  // 后端判定必须是「自启启动 && 开关」，不能只看开关。
  assert.match(
    RUST_SETTINGS,
    /fn launch_without_window\(&self, autostart_launch: bool\) -> bool \{\s*autostart_launch && self\.startup_minimized/,
    "launch_without_window 必须同时要求 autostart_launch",
  );
});

test("托盘左键：单击 / 双击各一项，用分段控件且无小字提示", () => {
  assert.ok(SCREEN.includes("左键单击托盘图标"), "缺少「左键单击托盘图标」这一行");
  assert.ok(SCREEN.includes("左键双击托盘图标"), "缺少「左键双击托盘图标」这一行");
  assert.ok(!SCREEN.includes("托盘左键动作"), "旧的「托盘左键动作」应删除");
  assert.ok(!SCREEN.includes("tray_click") || !SCREEN.includes("draft.tray_click"), "不能再引用旧字段");
  assert.ok(SCREEN.includes('"none", "无操作"'), "缺少「无操作」选项");
  assert.ok(SCREEN.includes('"open", "打开软件界面"'), "缺少「打开软件界面」选项");
  // 两项都必须用分段控件，并且分别绑定两个独立字段。
  assert.match(SCREEN, /draft\.tray_single_click === v/);
  assert.match(SCREEN, /draft\.tray_double_click === v/);
  assert.match(SCREEN, /change\(\{ \.\.\.draft, tray_single_click: v \}\)/);
  assert.match(SCREEN, /change\(\{ \.\.\.draft, tray_double_click: v \}\)/);

  // 这两项都不加小字提示：标题与分段控件之间不能出现 row-desc。
  const singleRow = SCREEN.slice(
    SCREEN.indexOf("左键单击托盘图标"),
    SCREEN.indexOf("左键双击托盘图标"),
  );
  assert.ok(!singleRow.includes("row-desc"), "左键单击不应带小字提示");
  const doubleRow = SCREEN.slice(
    SCREEN.indexOf("左键双击托盘图标"),
    SCREEN.indexOf("关闭窗口时"),
  );
  assert.ok(!doubleRow.includes("row-desc"), "左键双击不应带小字提示");

  // 托盘事件必须两种都处理，并各自按自己的开关分派。
  assert.ok(LIB.includes("TrayIconEvent::DoubleClick"), "要处理托盘双击事件");
  assert.ok(LIB.includes("state.tray_single_open.load"), "单击要读 tray_single_open");
  assert.ok(LIB.includes("state.tray_double_open.load"), "双击要读 tray_double_open");
  // 改设置立刻生效：保存时写回原子量，不需要重启。
  assert.ok(COMMANDS.includes("tray_single_open"));
  assert.ok(COMMANDS.includes("tray_double_open"));
});

test("悬浮胶囊左键：单击 / 双击各一项，用分段控件且无小字提示", () => {
  assert.ok(SCREEN.includes("左键单击悬浮胶囊"), "缺少「左键单击悬浮胶囊」这一行");
  assert.ok(SCREEN.includes("左键双击悬浮胶囊"), "缺少「左键双击悬浮胶囊」这一行");
  assert.ok(SCREEN.includes('"toggle", "展开/收起卡片"'), "缺少「展开/收起卡片」选项");
  assert.match(SCREEN, /draft\.ball\.single_click === v/);
  assert.match(SCREEN, /draft\.ball\.double_click === v/);
  assert.match(SCREEN, /change\(\{ \.\.\.draft, ball: \{ \.\.\.draft\.ball, single_click: v \} \}\)/);
  assert.match(SCREEN, /change\(\{ \.\.\.draft, ball: \{ \.\.\.draft\.ball, double_click: v \} \}\)/);
  const clickStart = SCREEN.indexOf("左键单击悬浮胶囊");
  const clickEnd = SCREEN.indexOf("</>", clickStart);
  const clickRows = SCREEN.slice(clickStart, clickEnd);
  assert.ok(!clickRows.includes("row-desc"), "悬浮胶囊点击动作不应带小字提示");

  // 后端默认值只定义在 Rust：单击展开/收起、双击打开软件界面。
  assert.match(RUST_SETTINGS, /pub enum BallAction\s*\{[\s\S]*?None,[\s\S]*?Toggle,[\s\S]*?Open,/);
  assert.match(RUST_SETTINGS, /fn default_ball_single_click\(\) -> BallAction \{\s*BallAction::Toggle\s*\}/);
  assert.match(RUST_SETTINGS, /fn default_ball_double_click\(\) -> BallAction \{\s*BallAction::Open\s*\}/);
  assert.match(RUST_SETTINGS, /pub single_click: BallAction/);
  assert.match(RUST_SETTINGS, /pub double_click: BallAction/);
  assert.match(TYPES, /export type BallAction = "none" \| "toggle" \| "open";/);
  assert.ok(COMMANDS.includes("prev_ball != saved.ball"), "设置里改了悬浮球字段要通知悬浮窗重读");
});

test("关闭窗口时：分段控件两项，切到退出程序有二次确认", () => {
  assert.ok(SCREEN.includes(">关闭窗口时<"), "标题应为「关闭窗口时」");
  assert.ok(!SCREEN.includes("关闭窗口时最小化到托盘"), "旧标题应删除");
  assert.ok(SCREEN.includes("隐藏到托盘"), "缺少「隐藏到托盘」选项");
  assert.ok(SCREEN.includes("退出程序"), "缺少「退出程序」选项");
  // 用分段控件而不是 Switch。
  assert.match(SCREEN, /className=\{`seg-item \$\{draft\.minimize_to_tray \? "active" : ""\}`\}/);
  assert.match(SCREEN, /className=\{`seg-item \$\{!draft\.minimize_to_tray \? "active" : ""\}`\}/);
  // 切到退出程序必须弹二次确认（与原来关闭「最小化到托盘」时一样的 Modal 流程）。
  assert.ok(SCREEN.includes("关闭窗口时改为「退出程序」？"), "缺少二次确认标题");
  assert.ok(SCREEN.includes("自动签到也会停止"), "二次确认要说明后果");
  assert.match(SCREEN, /minimize_to_tray: false \},\s*\{\s*title: "关闭窗口时改为「退出程序」？"/);
});

test("右键菜单：一键签到、打开软件界面、灰显版本号、退出", () => {
  assert.ok(LIB.includes('"一键签到"'), "缺少「一键签到」");
  assert.ok(LIB.includes('"打开软件界面"'), "缺少「打开软件界面」");
  assert.ok(
    LIB.includes('format!("版本 v{}", env!("CARGO_PKG_VERSION"))'),
    "版本号菜单项应显示当前版本",
  );
  assert.ok(LIB.includes('"version"'), "版本号项应有独立 id");
  assert.ok(
    LIB.includes("&[&checkin, &show, &version, &sep, &quit]"),
    "菜单顺序应为 一键签到 → 打开软件界面 → 版本号 → 分隔线 → 退出",
  );
  // 版本号必须禁用（灰显不可点）。
  assert.match(
    LIB,
    /let version = MenuItem::with_id\(\s*app,\s*"version",\s*format!\("版本 v\{\}", env!\("CARGO_PKG_VERSION"\)\),\s*false,/,
    "版本号菜单项应灰显不可点击",
  );
  assert.ok(!LIB.includes('"一键全部签到"'), "旧的托盘菜单文案应替换");
  assert.ok(!LIB.includes('"显示/隐藏悬浮球"'), "悬浮球开关应从托盘菜单移除");
});

test("关闭到托盘销毁 WebView2，重新打开时重建主窗口并恢复上次页面", () => {
  const closeAt = LIB.indexOf("tauri::WindowEvent::CloseRequested");
  assert.ok(closeAt >= 0, "应保留关闭窗口事件处理");
  const closeBlock = LIB.slice(closeAt, closeAt + 900);
  assert.ok(closeBlock.includes("if window.label() == \"main\""), "只对主窗口做关闭拦截");
  assert.ok(
    closeBlock.includes("if state.minimize_to_tray.load(Ordering::Relaxed)"),
    "按设置决定隐藏到托盘还是退出程序",
  );
  assert.ok(closeBlock.includes("api.prevent_close()"));
  assert.ok(closeBlock.includes("window.destroy()"), "隐藏到托盘时必须销毁窗口释放 WebView2");
  assert.ok(!closeBlock.includes("window.hide()"), "不能只 hide 留着 WebView 占内存");

  assert.ok(LIB.includes("fn build_main_window"), "要能按需重建主窗口");
  assert.ok(LIB.includes('WebviewWindowBuilder::new(app, "main", url)'), "重建的必须是 main 窗口");
  assert.ok(LIB.includes("WebviewUrl::App(main_view_path(&view).into())"), "重建窗口要把上次页面带进 URL");
  assert.ok(LIB.includes("fn main_view_path"), "要生成带页面参数的入口 URL");
  assert.ok(APP.includes("readLaunchView"), "前端要从 URL 同步取回上次页面，避免先闪总览");
  assert.ok(APP.includes('new URLSearchParams(window.location.search)'));
  assert.ok(APP.includes("launchView?.tab ?? \"overview\""), "首帧直接初始化到上次页面");
  assert.ok(LIB.includes("match build_main_window(app)"), "主窗口不存在时要重建");
  // 销毁最后一个窗口会触发 Tauri 的退出请求，必须用标记拦下，保留托盘与后台任务。
  assert.ok(LIB.includes("tray_destroying_main"), "要有区分「隐藏到托盘」与「退出程序」的标记");
  assert.ok(LIB.includes("api.prevent_exit()"), "隐藏到托盘销毁窗口后要拦下退出");
  assert.ok(LIB.includes("tauri::RunEvent::ExitRequested"), "要监听退出请求");

  // 记住隐藏前所在页面：命令 + 前端读写 + 进程重启默认总览。
  assert.ok(LIB.includes("pub enum MainPage"), "要有顶层页面枚举");
  assert.ok(LIB.includes("pub struct MainViewState"), "要有页面 + 设置开关状态");
  assert.match(LIB, /last_view: std::sync::Mutex::new\(MainViewState::default\(\)\)/);
  assert.ok(COMMANDS.includes("pub fn set_main_view"));
  assert.ok(COMMANDS.includes("pub fn resume_main_view"));
  assert.ok(API.includes("setMainView"));
  assert.ok(API.includes("resumeMainView"));
  assert.match(APP, /api\s*\.\s*resumeMainView\(\)/);
  assert.match(APP, /api\.setMainView\(\{ page: tab, settings_open: settingsOpen \}\)/);
  assert.ok(APP.includes("viewRestored"), "要等恢复完再开始记录，避免首帧覆盖");
});

test("主窗口默认不显示，由启动逻辑决定是否弹出", () => {
  // visible 为 true 的话，静默启动必然先闪一帧窗口，再怎么 hide 都晚了。
  assert.match(TAURI_CONF, /"visible": false/, "主窗口应声明为默认不显示");
  assert.ok(LIB.includes("launch_hidden"), "启动逻辑要读 launch_hidden");
  assert.ok(
    LIB.includes("} else if let Some(window) = app.get_webview_window(\"main\") {"),
    "非静默启动要显式 show 主窗口",
  );
});

test("悬浮窗打开主窗口经异步命令投递到主线程，不在 WebView2 回调里同步重建", () => {
  assert.match(COMMANDS, /pub async fn show_main\(app: AppHandle\)/);
  const start = COMMANDS.indexOf("pub async fn show_main(");
  const end = COMMANDS.indexOf("/// 记住关闭到托盘时所在的页面", start);
  assert.ok(start >= 0 && end > start);
  const body = COMMANDS.slice(start, end);
  assert.ok(body.includes("run_on_main_thread"), "重建主窗口必须投递到主线程事件循环");
  assert.ok(!body.includes("crate::bring_main_window(&app);"), "不能在命令里直接同步重建窗口");
});

test("默认值锁在 Rust 侧：自启开、最小化开、托盘单击无操作 / 双击打开", () => {
  // 前端不做默认值兜底：它拿到的就是 settings.json / Settings::default()。
  // 默认值只能在 Rust 里定义一次，两处各写一份必然漂移。
  const block = RUST_SETTINGS.slice(
    RUST_SETTINGS.indexOf("pub struct Settings {"),
    RUST_SETTINGS.indexOf("impl Default for Settings"),
  );
  assert.match(
    block,
    /\#\[serde\(default = "default_true"\)\]\s*pub autostart: bool/,
    "autostart 缺字段时应补 true（老配置读出来也默认开启）",
  );
  assert.match(
    block,
    /\#\[serde\(default = "default_true"\)\]\s*pub startup_minimized: bool/,
    "startup_minimized 缺字段时应补 true",
  );
  assert.match(
    block,
    /\#\[serde\(default\)\]\s*pub tray_single_click: TrayAction/,
    "tray_single_click 缺字段时默认 TrayAction::None",
  );
  assert.match(
    block,
    /\#\[serde\(default = "default_tray_double_click"\)\]\s*pub tray_double_click: TrayAction/,
    "tray_double_click 缺字段时默认 TrayAction::Open",
  );
  assert.match(
    RUST_SETTINGS,
    /fn default_tray_double_click\(\) -> TrayAction \{\s*TrayAction::Open\s*\}/,
    "默认双击动作应为打开软件界面",
  );
  // 分段控件必须由后端值驱动，不能写死默认项（否则后端改默认，界面不动）。
  assert.match(SCREEN, /draft\.tray_single_click === v/, "分段控件应绑定 draft.tray_single_click");
  assert.match(SCREEN, /draft\.tray_double_click === v/, "分段控件应绑定 draft.tray_double_click");
  assert.doesNotMatch(SCREEN, /defaultValue=\{?"?(none|open)"?\}?/, "不要写死分段默认值");
});
