/**
 * 统计页纯函数的行为级验证（不是 grep 源码）。
 *
 * 这一层的四条口径都是用户能直接看见的承诺，任何一条写错都会让图上出现
 * 「真数字」，所以按数值断言：
 * 1. `null` 一路留到读数（显示 `—`），不许在映射阶段变 0；
 * 2. 倒推值加 `≈`，但官方明细加出来的新增/消耗不加；
 * 3. 只覆盖部分账号的点要说出来，全覆盖不说；
 * 4. 隐藏某条线后，它不再参与左/右轴的取值域。
 *
 * 取函数体的方式与 smooth.test.mjs 一致：从 `src/stats.ts` 里按括号配对取出
 * 函数体、剥掉 TS 注解后编译成可执行函数；取不到就 fail，绝不静默跳过。
 */
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const UI_DIR = path.resolve(HERE, "..");
const SRC = readFileSync(path.join(UI_DIR, "src", "stats.ts"), "utf8");

// ---------------------------------------------------------------- 源码提取

function matchBrace(src, openAt) {
  let depth = 0;
  for (let i = openAt; i < src.length; i++) {
    const ch = src[i];
    if (ch === "/" && src[i + 1] === "/") {
      const nl = src.indexOf("\n", i);
      if (nl < 0) return -1;
      i = nl;
      continue;
    }
    if (ch === "/" && src[i + 1] === "*") {
      const end = src.indexOf("*/", i + 2);
      if (end < 0) return -1;
      i = end + 1;
      continue;
    }
    if (ch === '"' || ch === "'" || ch === "`") {
      const quote = ch;
      for (i++; i < src.length; i++) {
        if (src[i] === "\\") {
          i++;
          continue;
        }
        if (src[i] === quote) break;
      }
      continue;
    }
    if (ch === "{") depth++;
    else if (ch === "}") {
      depth--;
      if (depth === 0) return i;
    }
  }
  return -1;
}

/// 剥掉本项目用得到的几种 TS 注解。
function stripTypes(code) {
  return code.replace(
    /(\b(?:const|let|var)\s+[A-Za-z_$][\w$]*)\s*:\s*[A-Za-z_$][\w$]*(?:\[\])*/g,
    "$1",
  );
}

/// 取出 `export function name(...)` 的函数体并编译；任何一步失败都抛错。
function compile(name, params) {
  const sig = `export function ${name}(`;
  let i = SRC.indexOf(sig);
  assert.ok(i >= 0, `src/stats.ts 里找不到 ${name}：函数被改名了，请更新本测试`);
  i += sig.length - 1;
  let paren = 0;
  for (; i < SRC.length; i++) {
    if (SRC[i] === "(") paren++;
    else if (SRC[i] === ")") {
      paren--;
      if (paren === 0) {
        i++;
        break;
      }
    }
  }
  for (; i < SRC.length; i++) {
    if (SRC[i] === "{") break;
    assert.notEqual(SRC[i], ";", `${name} 不是带函数体的声明，取不出行为`);
  }
  const end = matchBrace(SRC, i);
  assert.ok(end > i, `取不到 ${name} 的函数体`);
  const body = stripTypes(SRC.slice(i + 1, end));
  try {
    return new Function(...params, body);
  } catch (e) {
    assert.fail(`提取出的 ${name} 不是合法 JS（${e.message}）：\n${body.slice(0, 300)}`);
  }
}

const toStatsPoints = compile("toStatsPoints", ["points", "yearly", "today"]);
const readout = compile("readout", ["v", "sampled", "exact", "fmt"]);
const axisTick = compile("axisTick", ["n"]);
const pointNote = compile("pointNote", [
  "accounts",
  "accountsTotal",
  "hasTotal",
  "hasFlow",
  "compact",
  "future",
]);
const tipLayout = compile("tipLayout", ["cursor", "innerW", "textW", "pad"]);
const presenceOf = compile("presenceOf", ["points"]);
const visibilityOf = compile("visibilityOf", ["presence", "visible"]);
const coverageLine = compile("coverageLine", ["periodStart", "periodEnd", "firstFlow"]);
const fitNote = compile("fitNote", ["long", "short", "availPx", "measure"]);
const stackLabels = compile("stackLabels", ["labels", "gap", "top", "bottom"]);
const valueLabelAnchor = compile("valueLabelAnchor", ["cx", "textWidth", "padL", "gap"]);
const domainOf = compile("domainOf", ["points", "visible"]);
const seriesKey = compile("seriesKey", ["scope", "year", "month", "pad2"]);
const labelStride = compile("labelStride", ["count", "innerWidth", "allowAll"]);
const yearOptions = compile("yearOptions", ["current", "min"]);

const fmt = (n) => String(n);
/// stats.ts 里的 `pad2` 是同模块私有函数，编译时按参数注入。
const pad2 = (n) => String(n).padStart(2, "0");
const key = (scope, year, month) => seriesKey(scope, year, month, pad2);
/// 固定的「今天」：`toStatsPoints` 的第三个参数。写死是为了让「未来月」判定可复现，
/// 用真实当前时间会让断言在跨月那天变红。
const TODAY = "2027-01-01";

// ---------------------------------------------------------------- 映射

test("后端点 → 画图点：null 原样保留，不补 0", () => {
  const rows = [
    { date: "2026-11-01", total: 1000, accounts: 3, up: 50, down: null, sampled: true },
    { date: "2026-11-02", total: null, accounts: 0, up: null, down: null, sampled: false },
    { date: "2026-11-03", total: 900, accounts: 2, up: null, down: 40, sampled: false },
  ];
  const got = toStatsPoints(rows, false, TODAY);
  assert.deepEqual(
    got.map((p) => [p.total, p.up, p.down]),
    [
      [1000, 50, null],
      [null, null, null],
      [900, null, 40],
    ],
    "映射阶段不许把 null 变成 0，否则「没有数据」会被画成「积分归零」",
  );
  assert.deepEqual(
    got.map((p) => p.label),
    ["11-01", "11-02", "11-03"],
    "月度图横轴只要「月-日」，年份在上方切换器里",
  );
  assert.deepEqual(
    got.map((p) => p.title),
    ["2026-11-01", "2026-11-02", "2026-11-03"],
    "悬停标题要完整日期，年度图跨月时不会认错",
  );
  assert.deepEqual(got.map((p) => p.accounts), [3, 0, 2]);
  assert.deepEqual(got.map((p) => p.sampled), [true, false, false]);
});

test("年度图横轴用「11月」，跨年也不会歧义", () => {
  const got = toStatsPoints(
    [
      { date: "2025-01-31", total: 10, accounts: 1, up: 1, down: 0, sampled: true },
      { date: "2025-11-30", total: 20, accounts: 1, up: 2, down: 0, sampled: false },
      { date: "2025-12-31", total: null, accounts: 0, up: null, down: null, sampled: false },
    ],
    true,
    TODAY,
  );
  assert.deepEqual(got.map((p) => p.label), ["1月", "11月", "12月"]);
  // 月号不带前导 0：`01月` 看起来像日期而不是月份
  assert.ok(!got.some((p) => /^0\d月$/.test(p.label)));
});

// ---------------------------------------------------------------- 读数

test("读数：null 是破折号，不是 0", () => {
  assert.equal(readout(null, true, false, fmt), "—");
  assert.equal(readout(null, false, true, fmt), "—");
  assert.equal(readout(0, true, false, fmt), "0", "真的 0 要显示成 0，不能和「没有数据」混淆");
});

test("读数：倒推的总额加 ≈，官方明细加出来的新增/消耗不加", () => {
  assert.equal(readout(1200, true, false, fmt), "1200", "真实快照不加标记");
  assert.equal(readout(1200, false, false, fmt), "≈1200", "倒推值必须标出来");
  // 新增/消耗是官方明细求和，同一天即使 sampled=false 也是确切值
  assert.equal(readout(30, false, true, fmt), "30");
  assert.equal(readout(0, false, true, fmt), "0");
});

// ---------------------------------------------------------------- 刻度与说明

test("轴刻度：过万折成「万」，万以下用整数", () => {
  assert.equal(axisTick(0), "0");
  assert.equal(axisTick(860), "860");
  assert.equal(axisTick(12345), "1.2万");
  assert.equal(axisTick(123456), "12万");
  assert.equal(axisTick(9999), "9,999");
});

test("悬停副行：total 有值时只说覆盖不全（含 N/M）", () => {
  assert.equal(pointNote(2, 3, true, true), "含 2/3 个账号");
  assert.equal(pointNote(1, 2, true, true), "含 1/2 个账号");
  assert.equal(pointNote(3, 3, true, true), "", "全覆盖不该加说明");
  assert.equal(pointNote(5, 3, true, true), "", "数据异常时也不该拼出「含 5/3」");
  assert.equal(pointNote(0, 3, true, true), "", "有总额却说 0 个账号是脏数据，不显示");
  assert.equal(pointNote(1, 0, true, true), "", "没有账号的作用域不加说明");
});

test("悬停副行：total 为 null 的三种成因文案各不相同，不合并成「暂无数据」", () => {
  // 成因一：没有账号锚点、也没有明细 → 用户该去刷新补拉
  assert.equal(pointNote(0, 3, false, false), "该范围还没有官方明细");
  assert.equal(pointNote(0, 0, false, false), "该范围还没有官方明细");
  // 成因二：有账号锚点但没覆盖到这一段 → 覆盖不足，补拉也补不回来
  assert.equal(pointNote(1, 3, false, false), "只含 1/3 个账号");
  // accounts 已经等于总数时不可能「只含 2/2 个账号」这种病句，落到成因一/三里去说
  assert.equal(pointNote(2, 2, false, false), "该范围还没有官方明细");
  assert.equal(pointNote(2, 2, false, true), "这段只有流水，无余额快照");
  // 成因三：只有官方流水、没有余额快照（契约 §8 允许更早年份就是这样）
  // 这一格最容易被写错成「还没有官方明细」——那是对着真流水说假话
  assert.equal(pointNote(0, 3, false, true), "这段只有流水，无余额快照");
  // 窄屏退成四个字（架构师定稿，不出现第三种变体）
  assert.equal(pointNote(0, 3, false, true, true), "只有流水");
  assert.equal(pointNote(0, 3, false, false, true), "该范围还没有官方明细", "短版只影响流水那一句");
  // 覆盖不足优先说人数：流水有没有值不该盖掉「只含 N/M」
  assert.equal(pointNote(1, 3, false, true), "只含 1/3 个账号");

  const all = new Set([
    pointNote(0, 3, false, false),
    pointNote(0, 3, false, true),
    pointNote(1, 3, false, false),
  ]);
  assert.equal(all.size, 3, "三种成因必须说成三句不同的话");

  // 数据层不变式（后端单测固化）：`total` 为 None ⟺ `accounts === 0`。
  // 所以「total 为 null 且 accounts > 0」是防御分支；这里顺带钉住：即便走到，
  // 也绝不出现「只含 0/M」「只含 M/M」这种不含信息的句子。
  for (const accounts of [0, 1, 2, 3]) {
    for (const flow of [false, true]) {
      const note = pointNote(accounts, 3, false, flow);
      assert.ok(!/只含 0\//.test(note), `accounts=0 时不该出现「只含 0/M」，实际「${note}」`);
      assert.ok(!/只含 3\/3/.test(note), `全覆盖时不该出现「只含 3/3」，实际「${note}」`);
      assert.ok(note.length > 0, "total 为 null 时必须给出原因，不能是一片空白");
    }
  }
});

// ---------------------------------------------------------------- 显隐

test("presenceOf：三条线各算各的，不被别人的数据带出来", () => {
  assert.deepEqual(presenceOf([P(100, 5, 2)]), { total: true, up: true, down: true });
  // 只有新增有值：消耗与总额都不算「有数据」
  assert.deepEqual(presenceOf([P(null, 5, null), P(null, 0, null)]), {
    total: false,
    up: true,
    down: false,
  });
  // 全空白（未来月 / 首笔明细之前）
  assert.deepEqual(presenceOf([P(null, null, null)]), { total: false, up: false, down: false });
  assert.deepEqual(presenceOf([]), { total: false, up: false, down: false });
});

test("visibilityOf：图例开着但该线没数据时，轴与线都不出现", () => {
  const all = { total: true, up: true, down: true };
  assert.deepEqual(visibilityOf(all, ["total", "up", "down"]), {
    total: true,
    flow: true,
    lines: ["total", "up", "down"],
  });
  // 老年份：total 整段 null，左轴必须整组消失（别留 1/0.5/0 假刻度）
  const flowOnly = { total: false, up: true, down: true };
  const a = visibilityOf(flowOnly, ["total", "up", "down"]);
  assert.equal(a.total, false, "total 没数据时左轴不该出现");
  assert.equal(a.flow, true, "两条流量线仍要正常画");
  assert.deepEqual(a.lines, ["up", "down"]);
  // 另一格：up 全 null、down 有值，用户关掉「消耗」→ 右轴也必须消失
  const downOnly = { total: false, up: false, down: true };
  const b = visibilityOf(downOnly, ["up"]);
  assert.deepEqual(b, { total: false, flow: false, lines: [] }, "只剩一条没数据的线时不许留右轴");
  const c = visibilityOf(downOnly, ["down"]);
  assert.equal(c.flow, true, "消耗自己开着且有数据时要正常画");
  // 图例全关（理论上 useTrendVisible 不允许，兜底也不能崩）
  assert.deepEqual(visibilityOf(all, []), { total: false, flow: false, lines: [] });
});

// ---------------------------------------------------------------- 取值域

const P = (total, up, down) => ({ label: "", title: "", total, up, down, accounts: 1, sampled: true });

test("取值域：总额留余量，增减从 0 起", () => {
  const pts = [P(1000, 10, 5), P(2000, 200, 60), P(1500, 0, 0)];
  const d = domainOf(pts, ["total", "up", "down"]);
  // 1000–2000，跨 1000 → 上下各留 18%
  assert.equal(d.tLo, 820);
  assert.equal(d.tHi, 2180);
  assert.ok(Math.abs(d.fHi - 200 * 1.15) < 1e-9, `右轴应按 200 撑高，实际 ${d.fHi}`);
});

test("取值域：某条线被隐藏后不再参与计算", () => {
  const pts = [P(1000, 10, 5), P(2000, 200, 60)];
  const onlyTotal = domainOf(pts, ["total"]);
  assert.equal(onlyTotal.fHi, 1.15, "三条线只剩总额时右轴不该还按 200 撑高");
  const onlyDown = domainOf(pts, ["down"]);
  assert.equal(onlyDown.tLo, 0, "总额隐藏后左轴回到默认区间");
  assert.equal(onlyDown.tHi, 1);
  assert.ok(Math.abs(onlyDown.fHi - 60 * 1.15) < 1e-9);
  // 全新月/未来月：所有点都是 null，也不能算出 NaN
  const empty = domainOf([P(null, null, null)], ["total", "up", "down"]);
  assert.ok(Number.isFinite(empty.tLo) && Number.isFinite(empty.tHi));
  assert.ok(Number.isFinite(empty.fHi) && empty.fHi > 0, "右轴上限必须为正，否则坐标算出 Infinity");
});

test("取值域：只有一条水平线时也要有可见高度", () => {
  const d = domainOf([P(1000, null, null), P(1000, null, null)], ["total"]);
  assert.ok(d.tHi - d.tLo >= 1, `水平线的取值域塌成 ${d.tLo}–${d.tHi}`);
});

test("取值域：单点/几乎同值从 0 起，不把 476 的量程放大成整屏", () => {
  // 真机形态：2026 年度图只有 11 月有数据 → totals 只有一个值
  const one = domainOf([P(6191, 0, 0)], ["total", "up", "down"]);
  assert.equal(one.tLo, 0, "单点必须从 0 起，否则三个孤点悬在半空");
  assert.ok(Math.abs(one.tHi - 6191 * 1.1) < 1e-6);
  // 两个几乎相等的点（跨度 < 峰值的 5%）同理，避免把轴拉成一条陡线
  const near = domainOf([P(6191, null, null), P(6180, null, null)], ["total"]);
  assert.equal(near.tLo, 0);
  assert.ok(Math.abs(near.tHi - 6191 * 1.1) < 1e-6);
  // 有真实跨度时仍留 18% 余量：曲线起伏才看得出
  const wide = domainOf([P(1000, null, null), P(2000, null, null)], ["total"]);
  assert.equal(wide.tLo, 820);
  assert.equal(wide.tHi, 2180);
  // 全 0 的余额也不能算出 0 高度
  const zero = domainOf([P(0, null, null)], ["total"]);
  assert.deepEqual([zero.tLo, zero.tHi], [0, 1]);
});

test("口径对齐后端：留白 / 含 N/M / ≈ 三种点的完整读数", () => {
  // 后端 §9.5 的口径：`accounts < accounts_total` 只会由**锚点差异**产生
  // （某账号今天没刷新/已停用），不是「明细没覆盖到」。
  const [blank, partial, full, older] = toStatsPoints(
    [
      // 首笔明细之前 / 未来月：三线全 null，accounts 为 0 → 留白，不许说「含 0/3」
      { date: "2026-11-01", total: null, accounts: 0, up: null, down: null, sampled: false },
      // 只有一个账号有锚点 → 含 1/3，且该点不是快照 → 总额带 ≈
      { date: "2026-11-02", total: 800, accounts: 1, up: 30, down: null, sampled: false },
      // 三个账号都有锚点、当天落了快照 → 不用说明、总额不加 ≈
      { date: "2026-11-03", total: 900, accounts: 3, up: 100, down: 0, sampled: true },
      // 更早的年份：只有官方明细、没有余额快照 → 总额 null（留白），新增/消耗照画
      { date: "2024-05-31", total: null, accounts: 0, up: 12, down: 4, sampled: false },
    ],
    false,
    TODAY,
  );
  assert.equal(readout(blank.total, blank.sampled, false, fmt), "—");
  assert.equal(pointNote(blank.accounts, 3, blank.total !== null, false), "该范围还没有官方明细");

  assert.equal(readout(partial.total, partial.sampled, false, fmt), "≈800");
  assert.equal(pointNote(partial.accounts, 3, partial.total !== null, true), "含 1/3 个账号");
  assert.equal(readout(partial.up, partial.sampled, true, fmt), "30", "新增是官方明细，不加 ≈");

  assert.equal(readout(full.total, full.sampled, false, fmt), "900");
  assert.equal(pointNote(full.accounts, 3, full.total !== null, true), "", "全覆盖不加说明");

  assert.equal(readout(older.total, older.sampled, false, fmt), "—");
  assert.equal(readout(older.up, older.sampled, true, fmt), "12", "没有余额快照的年份仍要画新增");
});

// ---------------------------------------------------------------- 缓存键与年份表

test("缓存键把作用域算进去：换账号/换月都不能拿到上一份结果", () => {
  const all = { vendor: null, account_id: null };
  const acc = { vendor: "qoder", account_id: "acc-1" };
  const keys = [
    key(all, 2026, 11),
    key({ vendor: "qoder", account_id: null }, 2026, 11),
    key(acc, 2026, 11),
    key(acc, 2026, 12),
    key(acc, 2025, 11),
    key(acc, 2026, null),
  ];
  assert.equal(new Set(keys).size, keys.length, `缓存键撞了：${keys.join(" / ")}`);
  assert.ok(key(acc, 2026, null).endsWith("|y"), "年度与月度必须落在不同的键上");
});

test("年份表：从今年往前排到 2000，不出现未来年", () => {
  const years = yearOptions(2026, 2000);
  assert.equal(years[0], 2026);
  assert.equal(years[years.length - 1], 2000);
  assert.equal(years.length, 27);
  assert.ok(years.every((y, i) => i === 0 || years[i - 1] - y === 1), "必须连续且降序");
  assert.deepEqual(yearOptions(2000, 2000), [2000]);
});

// ---------------------------------------------------------------- 覆盖说明

test("覆盖说明：时段起点早于/晚于/完全早于 first_flow 各一句", () => {
  assert.equal(
    coverageLine("2026-01-01", "2026-12-31", "2026-11-01"),
    "数据自 2026-11-01 起，此前无官方明细",
    "年度图左侧十个月的空白必须有交代",
  );
  assert.equal(
    coverageLine("2026-11-01", "2026-11-30", "2026-11-01"),
    "",
    "整段都在起点之后时不用解释",
  );
  assert.equal(
    coverageLine("2026-01-01", "2026-01-31", "2026-11-01"),
    "该时段还没有官方明细",
    "整段早于起点时说清楚是「没有」，不是「坏了」",
  );
  assert.equal(coverageLine("2026-01-01", "2026-12-31", null), "该时段还没有官方明细");
  // 起点正好落在月末/年末这种边界，不能判成「整段在起点之前」
  assert.equal(coverageLine("2026-11-30", "2026-11-30", "2026-11-30"), "");
});

test("长/短副行按实测字宽选，不按像素阈值猜", () => {
  const long = "这段只有流水，无余额快照";
  const short = "只有流水";
  // 量字宽 = 每字 12px → 长版 12*12 = 144
  const measure = (t) => t.length * 12;
  assert.equal(fitNote(long, short, 200, measure), long, "排得下就用长版（信息全）");
  assert.equal(fitNote(long, short, 144, measure), long, "刚好排下也算排得下（<= 而不是 <）");
  assert.equal(fitNote(long, short, 143, measure), short, "排不下退短版");
  // 量不出来（canvas 不可用）时退短版：量不准还硬放长版 = 卡片换行顶高，
  // 而换行是看不见的（不报错），比少说半句严重。
  assert.equal(fitNote(long, short, 10, () => 0), short);
  // 只有一版文案（短版与长版相同）时原样返回
  assert.equal(fitNote("含 2/3 个账号", "含 2/3 个账号", 10, measure), "含 2/3 个账号");
});

test("单点标签排布：同 x 至少隔 gap，不越出绘图区", () => {
  const gap = 13;
  const top = 10;
  const bottom = 200;
  // 三条线在同一个 x 上都是单点，y 几乎一样 → 依次往下排开
  const same = stackLabels(
    [
      { i: 5, y: 100 },
      { i: 5, y: 104 },
      { i: 5, y: 108 },
    ],
    gap,
    top,
    bottom,
  );
  assert.deepEqual(same.map((l) => l.y), [100, 113, 126], "标签必须一个一个往下让，不能叠");
  // 不同的 x 互不影响
  const apart = stackLabels(
    [
      { i: 2, y: 100 },
      { i: 9, y: 101 },
    ],
    gap,
    top,
    bottom,
  );
  assert.deepEqual(apart.map((l) => l.y), [100, 101]);
  // 让到画布外要被夹回来（真机上贴着底部的那条线就会遇到）
  const clamped = stackLabels(
    [
      { i: 5, y: 195 },
      { i: 5, y: 196 },
    ],
    gap,
    top,
    bottom,
  );
  assert.deepEqual(clamped.map((l) => l.y), [195, 200]);
  // 顶部也不能越界
  assert.equal(stackLabels([{ i: 1, y: -5 }], gap, top, bottom)[0].y, top);
  // 输入顺序无关：乱序进来也按 x、y 排好
  const shuffled = stackLabels(
    [
      { i: 9, y: 50 },
      { i: 1, y: 80 },
    ],
    gap,
    top,
    bottom,
  );
  assert.deepEqual(shuffled.map((l) => l.i), [1, 9]);
});

test("单点数值标签不站在点那一列：默认贴点左侧，左边放不下才翻到右侧", () => {
  // 真机形态：年度图只有 11 月有数据，三条线在同一点上各一个圆点。
  // 标签原来居中对齐在同一个 x 上，`14,325` 被两个点盖住，读出来是 `14◉◉25`。
  const padL = 40;
  const cx = 300;
  const w = 52;
  // gap 的默认值写在签名里，提取函数体时拿不到，所以这里显式传 7（与签名一致）。
  const a = valueLabelAnchor(cx, w, padL, 7);
  assert.equal(a.anchor, "end", "默认右对齐贴在点左侧");
  assert.ok(a.x + 0 < cx, "锚点要在点的左边");
  assert.ok(
    a.x - w >= padL,
    `文字左沿 ${a.x - w} 不能越过绘图区左沿 ${padL}`,
  );
  assert.equal(a.x, cx - 7, "与点留 7px，点半径 3px 仍然露得出来");

  // 第一个横轴位置：左边放不下整段文字 → 翻到右侧，宁可右边宽松也不能被轴切掉
  const first = valueLabelAnchor(padL + 2, w, padL, 7);
  assert.equal(first.anchor, "start");
  assert.equal(first.x, padL + 9);

  // 边界：刚好放得下算放得下（>= 而不是 >）
  assert.equal(valueLabelAnchor(padL + w + 7, w, padL, 7).anchor, "end");
  assert.equal(valueLabelAnchor(padL + w + 6, w, padL, 7).anchor, "start");
});

test("不变量：单点标签的矩形与所有圆点在 2D 上都不相交", () => {
  // 真机形态（年度图只有 11 月有数据）：三条线在**同一个 x** 上各一个点，
  // y 只差 7px，圆点 r=3。只断「选了哪个锚点」挡不住这类回归——锚点选对了、
  // 垂直方向仍可能压在一起（第一版就是这么把绿字压成 `14◉◉25` 的）。
  // 所以这里判的是几何结果：标签矩形 × 每个圆点矩形，两两不相交。
  const CX = 300; // 三条线共用的横坐标
  const R = 3; // 圆点半径
  const padL = 40;
  const dots = [737, 744, 791]; // 三个圆点的圆心 y
  const widths = [52, 40, 56]; // 三段数值文案的实测宽（5,952.65 / 14,325 / 10,385.27）
  // 候选落点就是画线那一步算的：点上方 8px。y 已按升序，stackLabels 输出同序，
  // 所以 placed[n] 就是 dots[n] 那条线的标签。
  const raw = dots.map((dy, n) => ({ i: 5, y: dy - 8, w: widths[n] }));
  const placed = stackLabels(
    raw.map(({ i, y }) => ({ i, y })),
    13,
    700,
    900,
  );
  placed.forEach((l, n) => {
    const at = valueLabelAnchor(CX, raw[n].w, padL, 7);
    // end 锚点：文字在锚点左侧；start 锚点：在右侧。11px 字身取 [y-9, y+2]。
    const box =
      at.anchor === "end"
        ? { l: at.x - raw[n].w, r: at.x, t: l.y - 9, b: l.y + 2 }
        : { l: at.x, r: at.x + raw[n].w, t: l.y - 9, b: l.y + 2 };
    for (const dy of dots) {
      const hit = box.r > CX - R && box.l < CX + R && box.b > dy - R && box.t < dy + R;
      assert.ok(!hit, `标签(y=${l.y}) 压到了 y=${dy} 的圆点：${JSON.stringify(box)}`);
    }
  });
});

test("不变量（start 分支）：翻到点右侧时矩形朝右，方向反了会误判", () => {
  // 第一个横轴位置左边放不下整段文字，valueLabelAnchor 会翻到右侧。
  // 此时文字矩形是 [x, x+w]，不是 [x-w, x]——方向写反，判定结果就会反过来。
  const padL = 40;
  const CX = padL + 2; // 第一个横轴位置
  const R = 3;
  const w = 52;
  const dy = 737;
  const at = valueLabelAnchor(CX, w, padL, 7);
  assert.equal(at.anchor, "start");

  const box = { l: at.x, r: at.x + w, t: dy - 9, b: dy + 2 };
  const hit = (l, r) => r > CX - R && l < CX + R && box.b > dy - R && box.t < dy + R;
  assert.ok(!hit(box.l, box.r), `start 标签压到了本列圆点：${JSON.stringify(box)}`);

  // 反证：仍按 end 的方向建矩形就会相交——方向不是可选项。
  assert.ok(hit(at.x - w, at.x), "方向反了会误判，说明这条断言真的在管方向");
});

test("悬停卡几何：贴左 / 居中 / 贴右都不出绘图区，且卡宽不超可用宽度", () => {
  // 真机形态：11 月的点贴着右边，悬停卡如果还按「游标 + 12」往右铺就直接出界。
  const pad = 18;
  const innerW = 1000;

  // 贴左边缘：光标在最左边，卡片不能被推到负坐标
  const leftEdge = tipLayout(0, innerW, 200, pad);
  assert.ok(leftEdge.left >= 0, "左沿不能为负");
  assert.equal(leftEdge.left, 0);
  assert.equal(leftEdge.avail, innerW - pad, "可用宽度 = 绘图区宽 - 留白");

  // 居中：卡片骑在光标上，两边都还有空间
  const mid = tipLayout(innerW / 2, innerW, 200, pad);
  assert.equal(mid.left, innerW / 2 - 100, "以光标为中心摆放");
  assert.equal(mid.avail, innerW - mid.left - pad, "可用宽度 = 从卡左沿到绘图区右沿");

  // 贴右边缘：夹回来，卡片右沿不能越界
  const rightEdge = tipLayout(innerW, innerW, 200, pad);
  assert.equal(rightEdge.left, innerW - 200 - pad);
  assert.ok(rightEdge.left + 200 <= innerW, "右沿不能出绘图区");
  assert.equal(rightEdge.avail, 200, "夹到右边缘后，可用宽度正好是卡宽");

  // 文案比绘图区还宽：卡宽封顶到可用宽度，不能溢出
  const huge = tipLayout(10, 400, 5000, pad);
  assert.ok(huge.left >= 0);
  assert.ok(huge.avail <= 400 - pad, "再长的文案也只能用绘图区的宽度");
});

test("未来点：第四态优先于「还没有官方明细」，但不抢「含 N/M 个账号」", () => {
  // 年度图**永远**含未来月；本月也补齐到月末，今天之后同样是未来点。
  // 那些点三线全空，按老三态会说「该范围还没有官方明细」——
  // 还没到，不是缺明细，还会暗示去补拉（悬停卡是 pointer-events:none 的）。
  assert.equal(
    pointNote(0, 3, false, false, false, true),
    "还没到，暂无数据",
    "未来点不能退成「该范围还没有官方明细」",
  );
  assert.equal(pointNote(0, 3, false, false, true, true), "还没到", "窄屏走同一套长短版机制");
  // 防御分支：理论上未来点不会有流水，真出现了也不能说成「没有明细」
  assert.equal(pointNote(0, 3, false, true, false, true), "还没到，暂无数据");
  // 四态互不相同——否则会有两种成因被说成一句话，用户分不出该不该去补拉
  const four = new Set([
    pointNote(2, 3, false, false, false, false), // 只含 2/3 个账号
    pointNote(0, 3, false, true, false, false), // 这段只有流水，无余额快照
    pointNote(0, 3, false, false, false, false), // 该范围还没有官方明细
    pointNote(0, 3, false, false, false, true), // 还没到，暂无数据
  ]);
  assert.equal(four.size, 4, "四种成因必须是四句不同的话");
});

test("future 只由 toStatsPoints 按本地日期标，且今天不算未来", () => {
  const rows = [
    { date: "2026-11-30", total: 10, accounts: 1, up: 1, down: 0, sampled: true },
    { date: "2026-12-01", total: null, accounts: 0, up: null, down: null, sampled: false },
    { date: "2026-12-31", total: null, accounts: 0, up: null, down: null, sampled: false },
  ];
  const got = toStatsPoints(rows, true, "2026-11-30");
  assert.deepEqual(
    got.map((p) => p.future),
    [false, true, true],
    "date > today 才算未来；date === today 是本月的取值日，不能标成未来",
  );
  // 换一个「今天」，同一个 11-30 就变成过去了——判定必须看 today，不是写死
  assert.deepEqual(toStatsPoints(rows, true, "2027-06-01").map((p) => p.future), [false, false, false]);
});

// ---------------------------------------------------------------- 横轴抽稀

/// 组件实际会画几个标签：`i % step === 0` 再加上最后一个点。
function labelsDrawn(count, step) {
  let n = 0;
  for (let i = 0; i < count; i++) if (i % step === 0 || i === count - 1) n += 1;
  return n;
}

test("横轴抽稀：宽屏月度 6 档、年度逐月（12 个点全部标出）", () => {
  const wide = 960; // 1180 窗口下的内部绘图宽度
  const monthStep = labelStride(31, wide, false);
  assert.equal(monthStep, 6, `宽屏 31 天应是 6 档抽稀，实际 ${monthStep}`);
  assert.equal(labelsDrawn(31, monthStep), 6);
  const yearStep = labelStride(12, wide, true);
  assert.equal(yearStep, 1, "年度图 12 个月必须逐点标，缺哪个月一眼看得出");
  assert.equal(labelsDrawn(12, yearStep), 12);
});

test("横轴抽稀：≤760px 时任何一张图的标签都不超过 6 个", () => {
  // 390 宽的手机：main 左右各 28、卡片左右各 20、左侧轴 46、右侧轴 42
  const narrow = 390 - 28 * 2 - 20 * 2 - 46 - 42;
  for (const [count, allowAll] of [
    [31, false],
    [30, false],
    [28, false],
    [12, true],
  ]) {
    const step = labelStride(count, narrow, allowAll);
    const drawn = labelsDrawn(count, step);
    assert.ok(
      step >= 1 && drawn <= 6,
      `${count} 个点在窄屏画了 ${drawn} 个标签（step=${step}），会叠在一起`,
    );
  }
  // 年度图在窄屏不再逐点标，但仍能看出月份是连续的
  assert.ok(labelStride(12, narrow, true) > 1);
});

test("横轴抽稀：单点/两点不除出 0 步长，宽度极小时也有下界", () => {
  assert.equal(labelStride(1, 960, false), 1);
  assert.equal(labelStride(2, 960, true), 1);
  assert.ok(labelStride(31, 40, false) >= 1);
  assert.ok(Number.isFinite(labelStride(31, 0, false)));
});
