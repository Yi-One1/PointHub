/**
 * WorkBuddy 能量盲盒：总览账号行的「开盲盒」入口。
 *
 * 约束（用户验收口径）：
 * 1. 只有 WorkBuddy 本地账号有入口；远程模式不显示。
 * 2. 能量来自服务端额度（当前 10 一次），不够就置灰——不能拿「未知」当 0 或当够。
 * 3. 开盒走独立命令，成功后刷新视图与能量；结果文案由后端拼好。
 */
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const UI_DIR = path.resolve(HERE, "..");
const APP = readFileSync(path.join(UI_DIR, "src", "App.tsx"), "utf8");
const API = readFileSync(path.join(UI_DIR, "src", "api.ts"), "utf8");
const TYPES = readFileSync(path.join(UI_DIR, "src", "types.ts"), "utf8");
const CSS = readFileSync(path.join(UI_DIR, "src", "styles.css"), "utf8");
const COMMANDS = readFileSync(
  path.join(UI_DIR, "..", "src-tauri", "src", "commands.rs"),
  "utf8",
);
const TAURI_LIB = readFileSync(
  path.join(UI_DIR, "..", "src-tauri", "src", "lib.rs"),
  "utf8",
);

test("能量盲盒有独立的查询与开启命令，并在 Tauri 注册", () => {
  assert.ok(API.includes('invoke<BuddyQuota>("blindbox_quota", { id })'));
  assert.ok(API.includes('invoke<string>("blindbox_open", { id })'));
  assert.ok(TYPES.includes("export interface BuddyQuota"));
  assert.match(TYPES, /energy: number \| null;/);
  assert.match(TYPES, /cost: number \| null;/);
  assert.match(TYPES, /affordable: number;/);
  assert.ok(COMMANDS.includes("pub async fn blindbox_quota"));
  assert.ok(COMMANDS.includes("pub async fn blindbox_open"));
  assert.ok(TAURI_LIB.includes("commands::blindbox_quota"));
  assert.ok(TAURI_LIB.includes("commands::blindbox_open"));
});

test("开盲盒入口只给 WorkBuddy 本地账号，与派猫猫同区", () => {
  const row = APP.slice(APP.indexOf('className="tf"'), APP.indexOf("className={`go ${a.can_checkin"));
  assert.ok(row.includes('a.vendor === "workbuddy"'));
  assert.ok(row.includes("a.has_credential"));
  assert.ok(row.includes('view.mode !== "remote"'));
  assert.ok(row.includes("开盲盒"));
  // 旅行按钮仍在；盲盒是额外入口，不替换派猫猫。
  assert.ok(row.includes("派猫猫"));
  assert.ok(row.indexOf("开盲盒") < row.indexOf("派猫猫"), "盲盒排在派猫猫前面");
});

test("能量不足或还没查到时按钮置灰，标题说明原因", () => {
  assert.ok(APP.includes("const quota = quotas[a.id];"));
  assert.ok(APP.includes("const cost = quota?.cost ?? 10;"));
  assert.match(
    APP,
    /const boxReady =\s*!!quota &&\s*\(quota\.affordable > 0 \|\|\s*\(quota\.energy !== null && quota\.energy >= cost\)\)/,
  );
  assert.ok(APP.includes("disabled={working || busy !== null || !boxReady}"));
  assert.ok(APP.includes('"正在读取能量"'));
  assert.ok(APP.includes("`能量 ${quota.energy} / 每次 ${cost} · 可开 ${quota.affordable} 次`"));
  // 查询失败不能伪装成「0 能量」：保留 unknown 并提示重试。
  assert.ok(APP.includes("energy: null, cost: 10, affordable: 0, max_open: 1"));
  // 能量与阈值在账号副标题里直接可见（如「能量 0/10」），不用悬停也知道为什么置灰。
  assert.ok(
    APP.includes("` · 能量 ${quota.energy}${quota.cost != null ? `/${quota.cost}` : \"\"}`"),
  );
});

test("点击开盲盒走独立忙碌键，成功后刷新视图与能量", () => {
  assert.ok(APP.includes("onBlindbox={blindbox}"));
  assert.match(APP, /const blindbox = \(a: AccountView\) =>\s*run\(`blindbox-\$\{a\.id\}`/);
  assert.ok(APP.includes("await api.blindboxOpen(a.id)"));
  assert.ok(APP.includes('busy === `blindbox-${a.id}`'));
  assert.ok(APP.includes("setView(await api.bootstrap())"));
  // 能量按账号懒查，且只在本地模式发请求。
  assert.match(APP, /api\s*\n?\s*\.blindboxQuota\(a\.id\)/);
  assert.ok(APP.includes('if (view.mode === "remote") return;'));
});

test("账号行容得下四个操作，窄窗允许换行", () => {
  assert.match(CSS, /grid-template-columns: minmax\(0, 1fr\) 104px 96px 208px;/);
  assert.match(CSS, /\.tf \{[\s\S]*?flex-wrap: wrap;/);
});
