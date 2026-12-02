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

import { WEB_SESSION_STALE_HOURS, loginRowText, webSessionHint } from "../src/webSession.ts";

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

// ---------------------------------------------- 旧版本登录（有 Cookie 无时间）

test("旧版本登录：有 Cookie 但没记时间，也要说明", () => {
  // 0.22.1 之前登录的账号只存了 Cookie。当成「没登录」会让用户以为提示坏了。
  const h = webSessionHint(null, NOW - H, NOW, true);
  assert.equal(h?.tone, "ok");
  assert.match(h.text, /网页登录时间未记录/);
  assert.match(h.text, /最近读取/);
  assert.doesNotMatch(h.text, /网页登录于/, "不知道时间就不能编一个");
});

test("旧版本登录：连成功读取都没有 → 提醒可能过期", () => {
  const h = webSessionHint(null, null, NOW, true);
  assert.equal(h?.tone, "warn");
  assert.match(h.text, /网页登录时间未记录/);
});

test("既没 Cookie 也没时间 → 交给登录入口，不另开口", () => {
  assert.equal(webSessionHint(null, NOW - H, NOW, false), null);
});

// ---------------------------------------------- 登录行的取舍（v2 修的 bug）

test("数据正常时也必须显示登录时间", () => {
  // v1 的 bug：只有「没数据」或「可能过期」才显示，正常拉到明细反而一行都没有。
  const session = webSessionHint(NOW - 30 * H, NOW - H, NOW);
  const row = loginRowText({
    session,
    needButton: false, // 官方数据读得到，不需要登录按钮
    dailyAggregate: false,
    busy: false,
  });
  assert.equal(row?.text, session?.text, "数据正常不等于不需要交代登录时间");
  assert.equal(row?.warn, false, "正常状态用灰色说明色，不用警示色");
});

test("失败原因压过登录时间，且用警示色", () => {
  const row = loginRowText({
    note: "网页账号与导入账号不一致",
    session: webSessionHint(NOW - 30 * H, NOW - H, NOW),
    needButton: true,
    dailyAggregate: false,
    busy: false,
  });
  assert.equal(row?.text, "网页账号与导入账号不一致");
  assert.equal(row?.warn, true);
});

test("登录进行中显示进度，不显示旧时间", () => {
  const row = loginRowText({
    session: webSessionHint(NOW - 30 * H, NOW - H, NOW),
    needButton: true,
    dailyAggregate: false,
    busy: true,
    message: "已打开登录窗口，请在窗口中完成登录；成功后会自动刷新明细",
  });
  assert.match(row?.text ?? "", /已打开登录窗口/);
});

test("什么都没有时整行不占位", () => {
  assert.equal(
    loginRowText({ session: null, needButton: false, dailyAggregate: false, busy: false }),
    null,
  );
});
