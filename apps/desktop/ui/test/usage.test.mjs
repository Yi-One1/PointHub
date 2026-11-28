/**
 * G1：官方积分明细（WorkBuddy 先行）。
 *
 * 断言的是「数据链路与入口」，不测像素：
 * - 后端有统一的明细模型与命令，WorkBuddy 走官方消耗接口；
 * - 统计消耗优先用官方每日汇总，缺失时才退回余额反推；
 * - 软件里有两个入口：账号卡片弹窗 + 左侧「明细」独立页；
 * - 官方与本机记录必须逐条标注来源，不能混在一起冒充官方数据。
 */
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const UI_DIR = path.resolve(HERE, "..");
const ROOT = path.resolve(UI_DIR, "..", "..", "..");
const read = (...p) => readFileSync(path.join(...p), "utf8");

const APP = read(UI_DIR, "src", "App.tsx");
const TYPES = read(UI_DIR, "src", "types.ts");
const API = read(UI_DIR, "src", "api.ts");
const CSS = read(UI_DIR, "src", "styles.css");
const USAGE_LIST = read(UI_DIR, "src", "UsageList.tsx");
const USAGE_MODAL = read(UI_DIR, "src", "UsageModal.tsx");
const USAGE_SCREEN = read(UI_DIR, "src", "UsageScreen.tsx");
const COMMANDS = read(ROOT, "apps", "desktop", "src-tauri", "src", "commands.rs");
const ENGINE = read(ROOT, "crates", "ph-engine", "src", "lib.rs");
const WORKBUDDY = read(ROOT, "crates", "ph-providers", "src", "workbuddy.rs");

test("统一明细模型：正负号表示获得/消耗，来源可区分官方与本机", () => {
  assert.match(TYPES, /export interface UsageItem \{[\s\S]*delta: number;[\s\S]*source: string;/);
  assert.match(TYPES, /export interface UsagePage \{[\s\S]*official: boolean;/);
  assert.match(TYPES, /interface PlatformCap \{[\s\S]*usage: boolean;/);
  assert.ok(USAGE_LIST.includes('it.source === "official" ? "官方" : "本机"'));
});

test("WorkBuddy 使用官方消耗明细接口，并带平台头", () => {
  assert.ok(WORKBUDDY.includes('const USAGE_PATH: &str = "/billing/meter/get-user-request-usage";'));
  assert.ok(WORKBUDDY.includes('.header("X-Client-Platform", "workbuddy")'));
  assert.ok(WORKBUDDY.includes("async fn usage_page("));
  assert.ok(WORKBUDDY.includes('"startTime"'));
  assert.ok(WORKBUDDY.includes('"pageNum"'));
  assert.match(WORKBUDDY, /has_more: \(page as u64\) \* \(page_size as u64\) < total as u64/);
});

test("后端命令：明细按日期区间与分页读取，远程模式拒绝", () => {
  assert.match(COMMANDS, /pub async fn usage_detail\(/);
  assert.match(COMMANDS, /account_id: String,[\s\S]*from: String,[\s\S]*to: String,/);
  assert.ok(COMMANDS.includes("engine\n        .usage_detail("));
  assert.match(COMMANDS, /remote_guard\(state\.inner\(\)\)\.await\?;[\s\S]*parse_from_str/);
  assert.ok(COMMANDS.includes("page.unwrap_or(1)"));
  assert.ok(COMMANDS.includes("page_size.unwrap_or(50)"));
});

test("刷新积分时顺带刷新官方明细缓存，统计消耗优先采信官方", () => {
  assert.match(
    COMMANDS,
    /refresh_usage_all\(30, if force_usage \{ 0 \} else \{ 600 \}\)/,
  );
  assert.ok(COMMANDS.includes("run_refresh_impl(state.inner(), true)"), "手动刷新要强制更新");
  // 已覆盖到昨天时只补两天，首次才回填 30 天
  assert.match(ENGINE, /let span = if covered \{ 2 \} else \{ days\.clamp\(1, 60\) \};/);
  assert.ok(ENGINE.includes(".usage_page(&account, &cred, from, today, page, 200)"));
  assert.match(ENGINE, /let usage = self\.store\.load_usage_cache\(\)\.unwrap_or_default\(\);/);
  assert.match(
    ENGINE,
    /if let Some\(spent\) = usage\.spent_on\(id, &date_key\) \{[\s\S]*down_sum \+= spent\.max\(0\.0\);/,
  );
  // 官方缺失才退回原来的余额反推公式
  assert.match(ENGINE, /\(claim - \(tb - pb\)\)\.max\(0\.0\)/);
});

test("明细两个入口：账号卡片弹窗 + 左侧独立页", () => {
  assert.match(APP, /type Tab = "overview" \| "accounts" \| "trends" \| "usage";/);
  assert.ok(APP.includes('label="积分明细"'), "左侧菜单要叫「积分明细」");
  assert.ok(!APP.includes('label="明细"'), "不能再显示旧名称「明细」");
  assert.ok(APP.includes("<UsageScreen view={view} initialAccountId={usageAccount} />"));
  assert.ok(APP.includes("<UsageModal"));
  // 总览账号行整块可点开弹窗
  assert.ok(APP.includes('className="acell acell-btn"'));
  assert.ok(APP.includes("onClick={() => onOpenUsage(a.id)}"));
  // 账号页每行也有一个明细按钮
  assert.ok(APP.includes('title="积分明细"'));
  // 弹窗能跳到独立页
  assert.ok(USAGE_MODAL.includes("查看完整明细"));
  assert.ok(APP.includes("openUsage(usageAccountView.id)"));
});

test("默认看近 7 天，7 天在 30 天前面", () => {
  assert.ok(USAGE_MODAL.includes("useState<UsageRangeDays>(7)"));
  assert.ok(USAGE_SCREEN.includes("useState<Range>(7)"));
  for (const src of [USAGE_MODAL, USAGE_SCREEN]) {
    const seven = src.indexOf("最近 7 天");
    const thirty = src.indexOf("最近 30 天");
    assert.ok(seven >= 0 && thirty > seven, "7 天按钮必须排在 30 天前面");
  }
});

test("明细列表有表头：时间 / 模型或奖励 / 来源 / 积分", () => {
  assert.ok(USAGE_LIST.includes('className="usage-head"'));
  assert.ok(USAGE_LIST.includes("<span>时间</span>"));
  assert.ok(USAGE_LIST.includes("<span>模型 / 奖励</span>"));
  assert.ok(USAGE_LIST.includes("<span>来源</span>"));
  assert.ok(USAGE_LIST.includes("<span>积分</span>"));
  assert.match(
    CSS,
    /\.usage-head \{[\s\S]*grid-template-columns: 86px minmax\(0, 1fr\) 38px 96px;/,
  );
});

test("明细页按需取数，不进 bootstrap；分页只追加不覆盖", () => {
  assert.ok(API.includes("usageDetail: (accountId: string"));
  assert.ok(API.includes('invoke<UsagePage>("usage_detail"'));
  assert.ok(USAGE_LIST.includes("setItems((prev) => [...prev, ...res.items]);"));
  assert.ok(USAGE_SCREEN.includes("最近 30 天"));
  assert.ok(USAGE_SCREEN.includes("加载更多"));
  // 开关只看后端给的口径，不在前端自己判平台
  assert.ok(USAGE_SCREEN.includes("data.official"));
  assert.ok(!USAGE_SCREEN.includes("vendor === \"workbuddy\""));
});

test("明细列表在窄窗口也能读：来源列与金额列固定宽", () => {
  assert.match(CSS, /\.usage-row \{[\s\S]*grid-template-columns: 86px minmax\(0, 1fr\) 38px 96px;/);
  assert.match(CSS, /\.usage-delta\.spend \{\s*color: var\(--danger\);/);
  assert.match(CSS, /\.usage-delta\.gain \{\s*color: var\(--accent\);/);
  assert.match(CSS, /\.usage-modal \{[\s\S]*max-height: min\(780px, 88vh\);/);
});
