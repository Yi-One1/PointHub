/**
 * 对比度：浅色 / 深色两套主题的文字与图形是否达标。
 *
 * 为什么要有这条：统计页的坐标轴刻度一度用 `--faint`——浅色主题只有 2.58:1、
 * 深色 4.05:1，低于无障碍要求的 4.5:1（普通文字）。这类问题**肉眼看截图看不出来**，
 * 屏幕好、字小、对比低，只有把颜色算出来才知道。
 *
 * 所以这里不测「长什么样」，只测「算出来的比值够不够」，并从 `styles.css` 里
 * 现读变量与规则——改了配色忘了改这里，这条会红。
 *
 * 判定口径用 WCAG 2.1：
 * - 普通文字（< 18pt / < 14pt 粗体）≥ 4.5:1；
 * - 图形对象（曲线、焦点环）≥ 3:1；
 * - 禁用态（`.tlegend-item.off`）豁免，不查。
 */
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const CSS = readFileSync(path.join(HERE, "..", "src", "styles.css"), "utf8");

/** 取出某个顶层规则块里的自定义属性（只认十六进制颜色，url() 之类跳过） */
function blockVars(selector) {
  const at = CSS.indexOf(selector);
  assert.ok(at >= 0, `styles.css 里找不到 ${selector}`);
  const start = CSS.indexOf("{", at) + 1;
  const end = CSS.indexOf("\n}", start);
  assert.ok(end > start, `${selector} 的规则块没闭合`);
  const out = {};
  for (const m of CSS.slice(start, end).matchAll(/--([\w-]+)\s*:\s*(#[0-9a-fA-F]{3,8})\s*;/g)) {
    out[m[1]] = m[2];
  }
  return out;
}

/** 取出某个选择器的规则体 */
function rule(selector) {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  return CSS.match(new RegExp(escaped + "\\s*\\{[^}]*\\}"))?.[0] ?? "";
}

/** WCAG 相对亮度 */
function luminance(hex) {
  const h = hex.replace("#", "");
  const full = h.length === 3 ? h.split("").map((c) => c + c).join("") : h;
  const [r, g, b] = [0, 2, 4].map((i) => parseInt(full.slice(i, i + 2), 16) / 255);
  const lin = (c) => (c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
  return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
}

/** 对比度比值 */
function contrast(a, b) {
  const la = luminance(a);
  const lb = luminance(b);
  return (Math.max(la, lb) + 0.05) / (Math.min(la, lb) + 0.05);
}

/** 把 `var(--x)` 解析成变量名；不是 var() 就原样返回（视作字面颜色） */
function varName(fill) {
  const m = fill.match(/var\(\s*--([\w-]+)\s*\)/);
  return m ? m[1] : null;
}

const THEMES = [
  ["浅色", blockVars(":root")],
  ["深色", blockVars('html[data-theme="dark"]')],
];

/** 需要 ≥ 4.5:1 的文字 */
const TEXT_CASES = [
  ["正文", "text", "surface"],
  ["副行 / 右轴", "muted", "surface"],
  ["警告文字", "warn", "surface"],
  ["危险文字", "danger", "surface"],
  ["正文在页面底色上", "text", "bg"],
];

/** 需要 ≥ 3:1 的图形对象 */
const GRAPHIC_CASES = [
  ["新增曲线", "accent", "surface"],
  ["消耗曲线", "danger", "surface"],
  ["积分曲线", "chart-total", "surface"],
  ["焦点环", "accent", "surface"],
];

test("两套主题的文字颜色都达到 4.5:1", () => {
  for (const [theme, vars] of THEMES) {
    for (const [label, fg, bg] of TEXT_CASES) {
      const ratio = contrast(vars[fg], vars[bg]);
      assert.ok(
        ratio >= 4.5,
        `${theme}主题的${label}对比度只有 ${ratio.toFixed(2)}:1（${vars[fg]} on ${vars[bg]}），低于 4.5:1`,
      );
    }
  }
});

test("两套主题的曲线与焦点环达到 3:1", () => {
  for (const [theme, vars] of THEMES) {
    for (const [label, fg, bg] of GRAPHIC_CASES) {
      const ratio = contrast(vars[fg], vars[bg]);
      assert.ok(
        ratio >= 3,
        `${theme}主题的${label}对比度只有 ${ratio.toFixed(2)}:1（${vars[fg]} on ${vars[bg]}），低于 3:1`,
      );
    }
  }
});

test("坐标轴刻度不再是 --faint（它在浅色只有 2.58:1）", () => {
  const body = rule(".taxis");
  assert.match(body, /fill:\s*var\(--([\w-]+)\)\s*;/, ".taxis 必须用变量填色");
  const name = varName(body.match(/fill:\s*var\(\s*--([\w-]+)\s*\)\s*;/)[0]);
  assert.notEqual(name, "faint", ".taxis 刻度不能用 --faint：小字号下对比不够");
});

test("坐标轴刻度在两套主题下都达到 4.5:1", () => {
  const name = varName(rule(".taxis").match(/fill:\s*var\(\s*--([\w-]+)\s*\)\s*;/)[0]);
  for (const [theme, vars] of THEMES) {
    const ratio = contrast(vars[name], vars.surface);
    assert.ok(
      ratio >= 4.5,
      `${theme}主题的坐标轴刻度（--${name}）对比度只有 ${ratio.toFixed(2)}:1，低于 4.5:1`,
    );
  }
});

test("悬停卡副行与图例文字达到 4.5:1", () => {
  for (const [selector, label] of [
    [".stats-tip em", "悬停卡副行"],
    [".tlegend-item", "图例文字"],
  ]) {
    const body = rule(selector);
    const m = body.match(/color:\s*var\(\s*--([\w-]+)\s*\)\s*;/);
    assert.ok(m, `${selector} 必须用变量着色`);
    for (const [theme, vars] of THEMES) {
      const ratio = contrast(vars[m[1]], vars.surface);
      assert.ok(
        ratio >= 4.5,
        `${theme}主题的${label}（--${m[1]}）对比度只有 ${ratio.toFixed(2)}:1，低于 4.5:1`,
      );
    }
  }
});
