/**
 * 统计页的纯函数：后端 `CreditPoint` → 画图用的点，以及读数、刻度、取值域的规则。
 *
 * 单独一层的理由：这几条口径（`null` 不许变 0、倒推值加 ≈、只覆盖部分账号要
 * 说出来）都是**用户能看见的承诺**，放在组件里就没法在 Node 里跑断言了。
 * 组件只负责画，不再各自决定「null 显示成什么」。
 */
import type { CreditScope, CreditPoint } from "./types";
import type { TrendKey } from "./TrendChart";

/** 画图用的一个点：带横轴标签与悬停标题，数值保持 `null`（不在这里补 0）。 */
export interface StatsPoint {
  /** 横轴标签：`11-28` 或 `11月` */
  label: string;
  /** 悬停标题：完整日期 `2026-11-28` */
  title: string;
  total: number | null;
  up: number | null;
  down: number | null;
  /** 参与 total 的账号数 */
  accounts: number;
  /** 该点的展示值是不是实测值（不是就说明是倒推的，读数加 ≈） */
  sampled: boolean;
  /**
   * 这个横轴位置还没到（`date > today`）。
   *
   * 年度图**永远**含未来月；本月也补齐到月末（横轴要显示整月），今天之后同样是
   * 未来点。不单独标出来就会落进「该范围还没有官方明细」——那天/那个月还没到，
   * 不是缺明细，还会暗示去补拉。
   */
  future: boolean;
}

const pad2 = (n: number): string => String(n).padStart(2, "0");

/**
 * 本地今天的 `YYYY-MM-DD`。
 *
 * **不能用 `toISOString().slice(0,10)`**：那是 UTC 日期，在 UTC+8 的凌晨
 * 0:00–8:00 会落在前一天，于是「本月」那个点（date = 本地今天）被判成未来月，
 * 默认视图直接冒出「未来月份」。这种 bug 只在早上出现，最难复现。
 */
export function localToday(now = new Date()): string {
  return `${now.getFullYear()}-${pad2(now.getMonth() + 1)}-${pad2(now.getDate())}`;
}

/**
 * 后端点 → 画图点。**这里不动数值**：`null` 原样传下去，补 0 只发生在画线那一步。
 *
 * `yearly` 只影响横轴标签：年度图要「11月」，月度图要「11-28」（月份已在上方
 * 切换器里，逐点再带年份会把 30 个刻度撑爆）。
 *
 * `today` 由调用方传入（本地日期串），用来标出未来的横轴位置。按 `date > today`
 * 判而不是「月份 > 当月」：后者在「2 月只有 28 天」这类边界会算错；`=== today`
 * 不算未来——本月的取值日就是今天。
 */
export function toStatsPoints(
  points: CreditPoint[],
  yearly = false,
  today = localToday(),
): StatsPoint[] {
  return points.map((p) => ({
    label: yearly ? `${Number(p.date.slice(5, 7))}月` : p.date.slice(5, 10),
    title: p.date,
    total: p.total,
    up: p.up,
    down: p.down,
    accounts: p.accounts,
    sampled: p.sampled,
    future: p.date > today,
  }));
}

/**
 * 悬停读数。三件事按顺序：没有值 → 破折号（不是 0）；倒推值 → 加 ≈；
 * 官方明细加出来的值（新增/消耗）即使 `sampled === false` 也不加 ≈。
 *
 * 为什么把 `exact` 单独拎出来：`sampled` 描述的是**总额**那条线有没有真实快照。
 * 同一天的新增/消耗是官方明细直接求和，是确切值；给它加 ≈ 等于把真数据说成估算。
 */
export function readout(
  v: number | null,
  sampled: boolean,
  exact: boolean,
  fmt: (n: number) => string,
): string {
  if (v === null) return "—";
  if (exact || sampled) return fmt(v);
  return `≈${fmt(v)}`;
}

/** 轴刻度：过万折成「x.x万」，否则整数。与总览卡片同一套写法。 */
export function axisTick(n: number): string {
  const abs = Math.abs(n);
  if (abs >= 10000) {
    return `${(n / 10000).toFixed(abs >= 100000 ? 0 : 1)}万`;
  }
  return Math.round(n).toLocaleString("zh-CN");
}

/**
 * 悬停卡的第二行：这一点**为什么**没有总额 / **为什么**不全。
 *
 * `total === null` 的成因不止一种，文案必须分开——合并成「暂无数据」等于把几件
 * 不同的事实说成一件（判据是 `accounts` 与 `up/down`，见契约 §4/§6/§8）：
 * - 有账号锚点但没覆盖到这一段（`accounts > 0`）→ 「只含 N/M 个账号」，
 *   这是覆盖不足，补拉也补不回来；
 * - 一个账号都没有（`accounts === 0`）且连明细也没有 → 「该范围还没有官方明细」，
 *   该做的是刷新补拉；
 * - 一个账号都没有，但明细有值 → 「这段只有流水，无余额快照」（窄屏退成「只有流水」）。
 *   最容易被写错的一格：契约 §8 允许「更早年份只有新增/消耗、没有积分线」，
 *   此时对着两行真流水说「还没有官方明细」就是假话。
 *
 * 数据层的不变式（后端单测 `credit_accounts_is_zero_whenever_total_is_none` 固化）：
 * `total.is_none() ⟺ accounts == 0`。所以上面第一条在真实数据里走不到——留着是因为
 * 前端不该依赖一条自己无法校验的远端不变量；一旦后端破了它，这里会显示
 * 「只含 N/M」而不是谎报「没有数据」。同理 `accounts <= accounts_total` 恒成立，
 * 「含 5/3」这类分支也只是防御。
 *
 * 总额有值时只说覆盖不全（「含 N/M」）；全覆盖返回空串，不占一行位置。
 * 这是这套文案唯一一处拼装：月度图与年度图共用，分别拼就会出现两种说法。
 */
export function pointNote(
  accounts: number,
  accountsTotal: number,
  hasTotal: boolean,
  hasFlow: boolean,
  compact = false,
  future = false,
): string {
  if (!hasTotal) {
    // 未来（含未来月与本月今天之后的日期）先于「没有明细」判：还没到，不是缺数据。
    // 它不抢「含 N/M 个账号」——那句话在 hasTotal 为真时才出现，未来点没有
    // 账号覆盖，说「含 0/6 个账号」是病句。
    // 文案不带「补拉/刷新」：悬停卡是 pointer-events:none 的，放动作暗示等于骗点击。
    if (future) return compact ? "还没到" : "还没到，暂无数据";
    // `accounts === accountsTotal` 时不可能是「只含 2/2 个账号」这种病句，
    // 落到下面两句里去说清楚「是没有快照，还是没有数据」。
    if (accounts > 0 && accountsTotal > 0 && accounts < accountsTotal) {
      return `只含 ${accounts}/${accountsTotal} 个账号`;
    }
    // 措辞由架构师定稿：主用长句，窄屏退成四个字，不出现第三种变体。
    if (hasFlow) return compact ? "只有流水" : "这段只有流水，无余额快照";
    return "该范围还没有官方明细";
  }
  if (accountsTotal <= 0) return "";
  if (accounts <= 0) return "";
  if (accounts >= accountsTotal) return "";
  return `含 ${accounts}/${accountsTotal} 个账号`;
}

/** 每条线在这批点里到底有没有数据。 */
export function presenceOf(points: StatsPoint[]): Record<TrendKey, boolean> {
  let total = false;
  let up = false;
  let down = false;
  for (const p of points) {
    if (p.total !== null) total = true;
    if (p.up !== null) up = true;
    if (p.down !== null) down = true;
  }
  return { total, up, down };
}

/** 这次到底该画哪几条线、开哪几条轴。 */
export interface StatsVisible {
  /** 左轴（积分总额） */
  total: boolean;
  /** 右轴（新增/消耗） */
  flow: boolean;
  /** 真正要画的线 */
  lines: TrendKey[];
}

/**
 * 显隐规则：**图例开着** 且 **该线真有点**，两条都满足才画。
 *
 * 只看图例会画出不存在的量：老年份 `total` 整段 null（被回看窗口截断）时，
 * 左轴仍挂着 `1 / 0.5 / 0`；而三条线必须**各算各的**——某段时间 `up` 全 null
 * 而 `down` 有值，用户把「消耗」一关，只按「有没有流量」一个开关判断就会留下
 * 一条 `1.15 / 0` 的右轴配一条不存在的线。所以右轴由「开着的流量线里至少
 * 有一条真有点」决定。
 */
export function visibilityOf(
  presence: Record<TrendKey, boolean>,
  visible: TrendKey[],
): StatsVisible {
  const all: TrendKey[] = ["total", "up", "down"];
  const lines = all.filter((k) => visible.includes(k) && presence[k]);
  return {
    total: lines.includes("total"),
    flow: lines.includes("up") || lines.includes("down"),
    lines,
  };
}

/** 两条轴的取值域。 */export interface StatsDomain {
  /** 左轴（积分总额）下限 */
  tLo: number;
  /** 左轴上限 */
  tHi: number;
  /** 右轴（新增/消耗）上限，下限恒为 0 */
  fHi: number;
}

/**
 * 各轴取值域。**只拿当前可见的线算**：藏掉消耗后右轴不该还按消耗的最大值撑高，
 * 否则图上只剩一条被压扁的曲线，看着像没数据。
 */
export function domainOf(points: StatsPoint[], visible: TrendKey[]): StatsDomain {
  const totals: number[] = [];
  const flows: number[] = [];
  const showTotal = visible.includes("total");
  const showUp = visible.includes("up");
  const showDown = visible.includes("down");
  for (const p of points) {
    if (showTotal && p.total !== null) totals.push(p.total);
    if (showUp && p.up !== null) flows.push(p.up);
    if (showDown && p.down !== null) flows.push(p.down);
  }

  // 总额的取值域分两种情形，判据是「有没有真正的跨度」：
  // - 有跨度（≥ 峰值的 5%）：上下各留 18% 余量，让曲线有起伏可看；
  // - 没跨度（只有一个点，或几个点几乎相等）：**必须从 0 起**。
  //   按 18%/4% 给余量会把 476 的量程放大成整屏——年度图只有一个月有数据时，
  //   三个孤点悬在右上角、刻度写着 6,191 / 5,953 / 5,715，用户第一眼判定「图坏了」。
  let tLo = 0;
  let tHi = 1;
  if (totals.length > 0) {
    const min = Math.min(...totals);
    const max = Math.max(...totals);
    const span = max - min;
    if (max <= 0) {
      tLo = 0;
      tHi = 1;
    } else if (span <= max * 0.05) {
      tLo = 0;
      tHi = max * 1.1;
    } else {
      const pad = span * 0.18;
      tLo = Math.max(0, min - pad);
      tHi = max + pad;
    }
    if (tHi - tLo < 1) tHi = tLo + 1;
  }
  // 增减从 0 起，保持「高度 = 数量」的直觉。
  const fHi = Math.max(...flows, 1) * 1.15;
  return { tLo, tHi, fHi };
}

/**
 * 缓存键：`(vendor, account_id, year, month)` 四元组。
 *
 * 契约 §8 要求「切回来不重新 invoke」，所以键必须把作用域算进去——少了
 * `account_id`，从「全部账号」切到某个账号会拿到上一份缓存，图不动但数字全错。
 */
export function seriesKey(scope: CreditScope, year: number, month: number | null): string {
  const vendor = scope.vendor ?? "*";
  const account = scope.account_id ?? "*";
  const part = month === null ? "y" : `m${pad2(month)}`;
  return `${vendor}|${account}|${year}|${part}`;
}

/**
 * 横轴标签的步长：既受「每张图最多 6 档」的传统约束，也受**实际可用宽度**约束
 * （每个标签约 46px 宽，含左右留白）。
 *
 * 为什么不用现成的 `labelStep`：它只看点数，不看宽度。1180 的窗口能放下 12 个月，
 * 390 的手机上 12 个「11月」会叠在一起；而 31 天那档在手机上必须从 6 个再降到
 * 4–5 个。这里把宽度纳入，年/月两张图共用同一条规则。
 *
 * `allowAll` 是「允许逐点标」的意图（年度图 12 个月缺一个月都要看得见），
 * 只有在宽度允许时才真的逐点标。
 */
export function labelStride(count: number, innerWidth: number, allowAll: boolean): number {
  const maxLabels = Math.max(2, Math.min(12, Math.floor(innerWidth / 46)));
  const all = allowAll && maxLabels >= count;
  const base = all ? 1 : Math.max(1, Math.ceil(count / 6));
  return Math.max(base, Math.ceil(count / maxLabels));
}

/** 年份选择器的候选项：从今年往前排到 `min`（未来年不出现）。 */
export function yearOptions(current: number, min: number): number[] {
  const out: number[] = [];
  for (let y = current; y >= min; y -= 1) out.push(y);
  return out;
}

/**
 * 单点数值标签的落点：同一个 x 上有多个标签时，按 y 从上到下排开，至少隔 `gap`，
 * 并夹在 `[top, bottom]` 内。
 *
 * 为什么单独一个函数：真实数据的常态就是「年度图只有一个月有数据」，那一刻
 * 三条线在同一个 x 上都是单点，标签会叠成一团黑。这条规则写死在组件里就只能
 * 靠 grep 守，抽出来才能喂输入矩阵断言。
 */
export interface LabelPos {
  /** 点在第几个横轴位置 */
  i: number;
  /** 文字基线的 y */
  y: number;
}

export function stackLabels(
  labels: LabelPos[],
  gap: number,
  top: number,
  bottom: number,
): LabelPos[] {
  const out = labels.map((l) => ({ ...l }));
  out.sort((a, b) => a.i - b.i || a.y - b.y);
  for (let n = 0; n < out.length; n += 1) {
    if (n > 0 && out[n].i === out[n - 1].i) {
      const min = out[n - 1].y + gap;
      if (out[n].y < min) out[n].y = min;
    }
    if (out[n].y > bottom) out[n].y = bottom;
    if (out[n].y < top) out[n].y = top;
  }
  return out;
}

/**
 * 单点数值标签贴在点的哪一侧。
 *
 * `stackLabels` 只保证标签之间不叠，管不了标签压在**别的线的点**上——
 * 真机上「年度图只有 11 月有数据」就是这样：三条线在同一个 x 上各一个点，
 * `14,325` 被积分线和新增线的两个圆点盖住，读出来是 `14◉◉25`。
 *
 * 所以标签不进点所在的那一列：默认右对齐贴在点的左侧，左边放不下（第一个
 * 横轴位置）才翻到右侧。这样点永远露得出来，标签也永远读得全。
 */
/** 数值标签的横向落点：`anchor` 直接喂给 SVG 的 text-anchor。 */export interface ValueLabelAnchor {
  x: number;
  anchor: "end" | "start";
}

export function valueLabelAnchor(
  cx: number,
  textWidth: number,
  padL: number,
  gap = 7,
): ValueLabelAnchor {
  const left = cx - gap;
  if (left - textWidth >= padL) return { x: left, anchor: "end" };
  return { x: cx + gap, anchor: "start" };
}

/** 悬停卡的横向几何：卡片左沿 + 卡片内容可用宽度。 */
export interface TipLayout {
  left: number;
  avail: number;
}

/**
 * 悬停卡的横向位置与可用宽度。**几何真值只此一处**——量宽度用的位置和最终
 * 渲染的位置必须是同一个函数算的，各写一遍就会慢慢漂移。
 *
 * 破的是这个环：卡片宽度取决于文案 → 文案取决于可用宽度 → 可用宽度取决于
 * 夹取位置 → 夹取位置又取决于卡片宽度。做法是**先各自量宽度**：长版和短版
 * 各按自己的宽度算一次 `avail`，再由调用方挑能放下的那版。
 *
 * @param cursor 悬停点相对绘图区的 x
 * @param innerW 绘图区宽度
 * @param textW  这次要放的文案的实测宽度
 * @param pad    卡片与绘图区边沿、文字与卡片边沿的总留白
 */
export function tipLayout(cursor: number, innerW: number, textW: number, pad = 18): TipLayout {
  const maxW = Math.max(0, innerW - pad);
  const w = Math.min(Math.max(0, textW), maxW);
  const left = Math.min(Math.max(0, cursor - w / 2), Math.max(0, innerW - w - pad));
  return { left, avail: Math.max(0, innerW - left - pad) };
}

/**
 * 长版副行排得下就用长版，排不下退短版。
 *
 * 判据是**实测文字宽度**，不是像素阈值：同样 13 个字，在 125% 缩放、不同
 * 系统字体、不同 DPI 下宽度都不一样，写死 `width < 520` 这类阈值必然在别的
 * 机器上错——换行了才发现太长，或者明明排得下却退成了短版。
 *
 * `measure` 由组件注入（WebView 里用 canvas 量真实字宽）。量不出来（返回 0）
 * 时**用短版**：短版是「只有流水」这种少半句，长版是「整句排不下 → 卡片换行
 * 顶高」。量不准的时候宁可少说半句，也不想让悬停卡变高。这条是取舍，不是
 * 笔误——下一个人别「顺手」改回长版。
 */
export function fitNote(
  long: string,
  short: string,
  availPx: number,
  measure: (s: string) => number,
): string {
  if (long === short) return long;
  const w = measure(long);
  // 量不出来（没有 canvas / 字体还没就绪）按「放不下」处理：见上面的取舍说明。
  if (w <= 0) return short;
  return w <= availPx ? long : short;
}

/**
 * 该时段与官方明细起点的关系说明。
 *
 * 年度图只有一个月有数据时，左边十几格空白必须**有交代**——否则用户会把它
 * 当成「图画坏了」，而它其实是「这段本来就没有官方明细」。三种情形：
 * - `first_flow` 落在时段内 → 「数据自 … 起，此前无官方明细」；
 * - 时段整体在起点之后 → 空串（不用解释）；
 * - 时段整体在起点之前 → 「该时段还没有官方明细」。
 *
 * 日期都是 `YYYY-MM-DD`，直接按字符串比大小即可（定长、字典序 = 时间序）。
 */
export function coverageLine(periodStart: string, periodEnd: string, firstFlow: string | null): string {
  if (firstFlow === null) return "该时段还没有官方明细";
  if (firstFlow > periodEnd) return "该时段还没有官方明细";
  if (firstFlow > periodStart) return `数据自 ${firstFlow} 起，此前无官方明细`;
  return "";
}
