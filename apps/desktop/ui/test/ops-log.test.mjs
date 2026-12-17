/**
 * 操作日志与预览终端展示：关键操作写 ops.log，终端用 [操作] 标签突出显示。
 */
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const REPO = path.resolve(HERE, "../../../..");
const OPS_RS = readFileSync(path.join(REPO, "apps/desktop/src-tauri/src/ops.rs"), "utf8");
const COMMANDS = readFileSync(path.join(REPO, "apps/desktop/src-tauri/src/commands.rs"), "utf8");
const LIB = readFileSync(path.join(REPO, "apps/desktop/src-tauri/src/lib.rs"), "utf8");
const SCRIPT = readFileSync(path.join(REPO, "1. 一键启动预览.ps1"), "utf8");

test("操作日志写入 logs/ops.log，带 HH:MM:SS 时间戳", () => {
  assert.match(OPS_RS, /dir\.join\("ops\.log"\)/);
  assert.match(OPS_RS, /%H:%M:%S/);
  assert.match(OPS_RS, /pub fn log\(app: &tauri::AppHandle/);
  assert.match(LIB, /pub mod ops;/);
});

test("关键用户操作都有摘要日志", () => {
  for (const text of [
    "手动刷新：开始更新全部余额与明细",
    "手动刷新：完成",
    "手动一键签到",
    "手动签到：",
    "签到完成：新领",
    "删除账号：",
    "重命名账号：",
    "启用",
    "停用",
    "保存设置：",
    "登录：开始",
    "本机导入：",
    "网页登录导入：",
    "派猫猫",
    "悬浮胶囊：打开软件界面",
    "悬浮胶囊：切换显示为",
    "悬浮卡片：展开账户列表",
    "悬浮卡片：收起账户列表",
    "悬浮球：已开启",
    "打开数据目录",
    "退出软件",
  ]) {
    assert.ok(COMMANDS.includes(text), `commands.rs 缺少操作日志：${text}`);
  }
  for (const text of [
    "软件已启动",
    "软件已退出",
    "关闭窗口：隐藏到托盘",
    "关闭窗口：退出程序",
    "托盘菜单：打开软件界面",
    "托盘菜单：一键签到",
    "托盘菜单：退出软件",
    "托盘左键单击：打开软件界面",
    "托盘左键双击：打开软件界面",
  ]) {
    assert.ok(LIB.includes(text), `lib.rs 缺少操作日志：${text}`);
  }
});

test("预览终端突出显示 [操作]、运行日志改名为 [运行] 并抑制重复刷屏", () => {
  assert.ok(SCRIPT.includes("'^ops\\.log$' { '操作' }"), "ops.log 应显示为 [操作]");
  assert.ok(SCRIPT.includes("'^ops\\.log$' { 'Green' }"), "操作消息用绿色突出显示");
  assert.ok(SCRIPT.includes("'^\\d{4}-\\d{2}-\\d{2}\\.log$' { '运行' }"), "每日详细日志应显示为 [运行]");
  assert.ok(SCRIPT.includes("'^\\d{4}-\\d{2}-\\d{2}\\.log$' { 'DarkGray' }"), "详细日志用暗灰色，不抢操作摘要");
  assert.ok(SCRIPT.includes("失败|错误|异常"), "失败的操作消息应变成警示色");
  assert.ok(SCRIPT.includes("$isOps = $name -eq 'ops.log'"), "操作日志不能被重复抑制");
  assert.ok(SCRIPT.includes("TotalSeconds -lt 3"), "详细日志 3 秒内重复同一行只显示一次");
  assert.ok(SCRIPT.includes("标签：[操作] 你在软件里的操作"), "启动时应说明标签含义");
});