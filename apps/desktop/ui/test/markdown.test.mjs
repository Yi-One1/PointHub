import assert from "node:assert/strict";
import test from "node:test";
import { parseInline, parseMarkdown } from "../src/markdownParse.ts";

function inlineText(nodes) {
  return nodes
    .map((node) => {
      if (node.kind === "text" || node.kind === "code") return node.text;
      return inlineText(node.children);
    })
    .join("");
}

test("标题、粗体、斜体、行内代码和链接解析为节点", () => {
  const blocks = parseMarkdown(
    "## 积分枢纽 v0.30.0\n\n**MINOR**：新增 *Markdown* 预览与 `update` 命令，详情见 [更新日志](https://example.com/a_(b))。\n",
  );
  assert.equal(blocks.length, 2);
  assert.equal(blocks[0].kind, "heading");
  assert.equal(blocks[0].level, 2);
  assert.equal(inlineText(blocks[0].children), "积分枢纽 v0.30.0");

  assert.equal(blocks[1].kind, "paragraph");
  const kinds = blocks[1].children.map((n) => n.kind);
  assert.deepEqual(kinds, [
    "strong",
    "text",
    "em",
    "text",
    "code",
    "text",
    "link",
    "text",
  ]);
  assert.equal(inlineText(blocks[1].children), "MINOR：新增 Markdown 预览与 update 命令，详情见 更新日志。");
  const link = blocks[1].children.find((n) => n.kind === "link");
  assert.equal(link.href, "https://example.com/a_(b)");
  assert.equal(inlineText(link.children), "更新日志");
});

test("无序列表、有序列表与中文折行合并", () => {
  const blocks = parseMarkdown(
    [
      "- 悬浮胶囊改为 B 方案「能量胶囊」：完整千分位",
      "  数值与玉色环心进度环。",
      "- 设置项 `左键单击` 默认展开卡片。",
      "",
      "3. 第一步",
      "4. 第二步",
    ].join("\n"),
  );
  assert.equal(blocks.length, 2);
  const ul = blocks[0];
  assert.equal(ul.kind, "list");
  assert.equal(ul.ordered, false);
  assert.equal(ul.items.length, 2);
  assert.equal(
    inlineText(ul.items[0]),
    "悬浮胶囊改为 B 方案「能量胶囊」：完整千分位数值与玉色环心进度环。",
  );
  assert.ok(
    ul.items[1].some((n) => n.kind === "code" && n.text === "左键单击"),
    "列表项里的行内代码应保留为 code 节点",
  );

  const ol = blocks[1];
  assert.equal(ol.kind, "list");
  assert.equal(ol.ordered, true);
  assert.equal(ol.start, 3);
  assert.deepEqual(ol.items.map(inlineText), ["第一步", "第二步"]);
});

test("引用内继续解析 Markdown，代码块保持原文", () => {
  const blocks = parseMarkdown(
    [
      "> **MINOR**：修复更新说明显示。",
      "> 仅 Windows 发布。",
      "",
      "```text",
      "## 不是标题",
      "**不是粗体**",
      "```",
      "",
      "---",
    ].join("\n"),
  );
  assert.equal(blocks.length, 3);
  const quote = blocks[0];
  assert.equal(quote.kind, "quote");
  assert.equal(quote.blocks.length, 1);
  assert.equal(quote.blocks[0].kind, "paragraph");
  assert.equal(inlineText(quote.blocks[0].children), "MINOR：修复更新说明显示。仅 Windows 发布。");
  assert.equal(quote.blocks[0].children[0].kind, "strong");

  const code = blocks[1];
  assert.equal(code.kind, "code");
  assert.equal(code.lang, "text");
  assert.equal(code.text, "## 不是标题\n**不是粗体**");
  assert.equal(blocks[2].kind, "hr");
});

test("行内解析：删除线、转义、行内代码不被二次解析", () => {
  const nodes = parseInline(
    "~~旧版~~，`**保持原样**`，\\*不斜体\\*，*斜体* 与 **粗体**",
  );
  assert.deepEqual(nodes.map((n) => n.kind), [
    "del",
    "text",
    "code",
    "text",
    "em",
    "text",
    "strong",
  ]);
  assert.equal(inlineText(nodes), "旧版，**保持原样**，*不斜体*，斜体 与 粗体");
  const code = nodes.find((n) => n.kind === "code");
  assert.equal(code.text, "**保持原样**");
});

test("完整 Release notes 样例：无残余 Markdown 标记", () => {
  const sample = [
    "## 积分枢纽 PointHub v0.29.0",
    "",
    "> **MINOR**：新增悬浮胶囊与自动刷新拆分。",
    "",
    "**新增**",
    "",
    "- 悬浮胶囊改为 B 方案「能量胶囊」，展开为平台/账号卡片。",
    "- 设置 → 通用 → 启动与关闭 新增 `左键单击胶囊` 与 `左键双击胶囊`。",
    "",
    "**修复**",
    "",
    "- 修复更新说明包含 `###` 等 Markdown 源码的问题。",
  ].join("\n");
  const blocks = parseMarkdown(sample);
  const text = JSON.stringify(blocks);
  assert.ok(blocks.some((b) => b.kind === "heading" && b.level === 2));
  assert.ok(blocks.some((b) => b.kind === "quote"));
  const lists = blocks.filter((b) => b.kind === "list");
  assert.equal(lists.length, 2);
  assert.equal(lists[0].items.length, 2);
  assert.equal(lists[1].items.length, 1);
  assert.ok(blocks.some((b) => b.kind === "paragraph" && b.children[0].kind === "strong"));
  assert.ok(!text.includes("**新增**"), "粗体源码不应原样出现");
  assert.ok(!text.includes("`左键单击胶囊`"), "行内代码反引号不应原样出现");
  assert.ok(text.includes("###"), "行内代码里的 ### 应作为普通文本保留");
});