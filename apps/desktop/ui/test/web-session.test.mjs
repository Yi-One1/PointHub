/**
 * 网页登录态的时间说明（D49）。
 *
 * 这组用例是**真跑逻辑**，不是读源码找字符串：Node 22 默认支持类型擦除，
 * 可以直接 import 那个 .ts 纯函数模块。
 *
 * 守的是三件事：
 * - 没登录过就不说话（交给「网页登录」入口）；
 * - 登录后一直没成功 → 怀疑过期；
 * - 上一次会话的成功读取不能算到这次头上。
 */
import assert from "node:assert/strict";
import { test } from "node:test";

import { WEB_SESSION_STALE_HOURS, webSessionHint } from "../src/webSession.ts";

const H = 3600;
const NOW = 1_800_000_000; // 固定「现在」，避免测试随时间漂移

test("没有网页登录态时不生成说明", () => {
  assert.equal(webSessionHint(null, null, NOW), null);
  assert.equal(webSessionHint(undefined, NOW - H, NOW), null);
});

test("登录后一直没成功读取 → 提示可能已过期", () => {
  const h = webSessionHint(NOW - 3 * H, null, NOW);
  assert.equal(h?.tone, "warn");
  assert.match(h.text, /网页登录于/);
  assert.match(h.text, /还没有成功读到官方明细/);
});

test("上一次会话的成功读取不算数", () => {
  // 登录发生在上次成功之后：那次成功属于旧的登录态
  const login = NOW - 5 * H;
  const oldOk = NOW - 9 * H;
  const h = webSessionHint(login, oldOk, NOW);
  assert.equal(h?.tone, "warn", "早于登录时间的成功读取不能证明这次有效");
});

test("最近成功读取很新 → 只是告知，不报警", () => {
  const h = webSessionHint(NOW - 30 * H, NOW - 1 * H, NOW);
  assert.equal(h?.tone, "ok");
  assert.match(h.text, /网页登录于/);
  assert.match(h.text, /最近读取/);
});

test("超过阈值没有成功读取 → 转为提醒", () => {
  const stale = NOW - (WEB_SESSION_STALE_HOURS + 1) * H;
  const h = webSessionHint(stale - H, stale, NOW);
  assert.equal(h?.tone, "warn");
  assert.match(h.text, new RegExp(`超过 ${WEB_SESSION_STALE_HOURS} 小时`));
});

test("时间戳带日期，跨天不会被读成今天", () => {
  const h = webSessionHint(NOW - 30 * H, NOW - 1 * H, NOW);
  assert.match(h.text, /\d{2}-\d{2} \d{2}:\d{2}/);
});
