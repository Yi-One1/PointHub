/**
 * 统计页的曲线图：三条平滑曲线（积分 / 新增 / 消耗）+ 双轴 + 悬停读数。
 *
 * 为什么不是直接用 `TrendChart`：那一张是为「近 7 日 / 单平台」设计的紧凑卡片，
 * 点数少、没有账号覆盖信息、也没有倒推值（`sampled`）的概念。统计页要多说两件事：
 * 这一点**含几个账号**、总额是不是**倒推**出来的。把这两件事塞进卡片组件会连带
 * 改变总览的版式——总览与平台弹窗这次一行都不动。
 *
 * 复用的是真正值钱的那部分：`smoothPath`（Fritsch–Carlson 单调插值，免过冲）、
 * `segmentsOf`（按连续非空区间切段）、`labelStep`（横轴抽稀）、图例与可见性 state。
 * 曲线公式**不在这里重写**，抄一份就等于给自己留一个「两张图不一样」的坑。
 *
 * 两条量纲差 10~20 倍（余额两三千，日增减几十上百），所以总额走左轴、新增与消耗
 * 共用右轴；某条线被隐藏时对应的轴跟着消失，不留没有意义的刻度。
 */
import { useEffect, useRef, useState } from "react";
import { credits } from "./format";
import {
  axisTick,
  domainOf,
  fitNote,
  labelStride,
  pointNote,
  presenceOf,
  readout,
  stackLabels,
  tipLayout,
  valueLabelAnchor,
  visibilityOf,
  type StatsPoint,
} from "./stats";
import { segmentsOf, smoothPath, type TrendKey } from "./TrendChart";

/** 与总览卡片同一套 token：积分=图表主色，新增=强调色，消耗=危险色。 */
export const STATS_COLOR: Record<TrendKey, string> = {
  total: "var(--chart-total)",
  up: "var(--accent)",
  down: "var(--danger)",
};

/**
 * 三条线的名字。统计页叫「积分 / 新增 / 消耗」（用户原话），总览卡片里那个
 * 「积分总额」是另一套说法，`TREND_LABEL` 被总览与平台弹窗共用，不能改那个文件。
 */
export const STATS_LABEL: Record<TrendKey, string> = {
  total: "积分",
  up: "新增",
  down: "消耗",
};

const KEYS: TrendKey[] = ["total", "up", "down"];

/** 悬停副行与正文同一套字体（见 styles.css 的 body 声明）。 */
const NOTE_FONT = '11px "Segoe UI", system-ui, -apple-system, "Microsoft YaHei", "PingFang SC", sans-serif';

let measureCtx: CanvasRenderingContext2D | null | undefined;

/// 量 11px 下的真实文字宽度；环境不支持就返回 0，由 `fitNote` 退回长版。
function measureText11(text: string): number {
  if (measureCtx === undefined) {
    try {
      measureCtx = document.createElement("canvas").getContext("2d");
    } catch {
      measureCtx = null;
    }
  }
  if (!measureCtx) return 0;
  measureCtx.font = NOTE_FONT;
  return measureCtx.measureText(text).width;
}

/**
 * 图例即开关：点一下隐藏/显示对应曲线，至少留一条。
 *
 * 与 `TrendChart.TrendLegend` 同一套类名与 aria，只是标签用统计页自己的叫法。
 */
export function StatsLegend({
  visible,
  onToggle,
}: {
  visible: TrendKey[];
  onToggle: (key: TrendKey) => void;
}) {
  return (
    <div className="tlegend stats-legend">
      {KEYS.map((k) => {
        const on = visible.includes(k);
        return (
          <button
            key={k}
            type="button"
            className={`tlegend-item stats-legend-item ${on ? "on" : "off"}`}
            onClick={() => onToggle(k)}
            aria-pressed={on}
            title={on ? `隐藏「${STATS_LABEL[k]}」曲线` : `显示「${STATS_LABEL[k]}」曲线`}
          >
            <span className="stats-legend-check" aria-hidden="true">
              {on && (
                <svg viewBox="0 0 10 10">
                  <path d="M2 5.2l2 2 4-4.4" />
                </svg>
              )}
            </span>
            <i style={{ background: on ? STATS_COLOR[k] : "var(--faint)" }} />
            {STATS_LABEL[k]}
          </button>
        );
      })}
    </div>
  );
}

export function StatsChart({
  points,
  visible,
  height = 240,
  accountsTotal,
  labelAll = false,
}: {
  points: StatsPoint[];
  /** 当前显示的线；由调用方各自持有一份 state，两张图不联动 */
  visible: TrendKey[];
  height?: number;
  /** 作用域内账号总数，「含 2/3 个账号」的分母 */
  accountsTotal: number;
  /** 横轴逐点都标（年度图 12 个月用）；默认按 6 档抽稀 */
  labelAll?: boolean;
}) {
  const box = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(0);
  const [hover, setHover] = useState<number | null>(null);

  // 宽度靠 ResizeObserver 拿真实像素：viewBox 缩放会把字号一起拉变形。
  useEffect(() => {
    const el = box.current;
    if (!el) return;
    setWidth(el.clientWidth);
    const ro = new ResizeObserver(([entry]) => setWidth(entry.contentRect.width));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  // 该画哪几条线、开哪几条轴：规则在 stats.visibilityOf 里（图例开着 且 线真有点，
  // 且三条线各算各的），组件只负责按结果画，不在这里做布尔判断。
  const { total: showTotal, flow: showFlow, lines: shown } = visibilityOf(
    presenceOf(points),
    visible,
  );
  const padL = showTotal ? 46 : 10;
  const padR = showFlow ? 42 : 10;
  const padT = 12;
  const padB = 22;
  const innerW = Math.max(8, width - padL - padR);
  const innerH = Math.max(8, height - padT - padB);

  const dom = domainOf(points, visible);

  const x = (i: number) =>
    points.length <= 1 ? padL + innerW / 2 : padL + (i / (points.length - 1)) * innerW;
  const yTotal = (v: number) => padT + (1 - (v - dom.tLo) / (dom.tHi - dom.tLo)) * innerH;
  const yFlow = (v: number) => padT + (1 - Math.min(v, dom.fHi) / dom.fHi) * innerH;
  const yOf = (key: TrendKey) => (key === "total" ? yTotal : yFlow);

  /// 全应用唯一一处「把 null 当 0」——只服务于画线的坐标，不参与任何读数。
  const plot = (v: number | null): number => v ?? 0;

  // 一条曲线可能被 null 切成若干连续段，每段单独平滑：跨着空档去平滑会把
  // 「这个月还没有数据」画成一条凭空出现的斜线。
  //
  // 段长 1 时**不给路径**：`smoothPath` 对单点返回的是一段 9px 短横线（总览卡片上
  // 够用），到了整月/整年的坐标系里就变成一个悬在半空的记号。这种段改画实心点 +
  // 数值，见下面的渲染分支。
  const segmentsOfKey = (key: TrendKey) => {
    const raw = points.map((p) => p[key]);
    return segmentsOf(raw).map((idx) => ({
      idx,
      raw,
      d:
        idx.length === 1
          ? ""
          : smoothPath(idx.map((i) => ({ x: x(i), y: yOf(key)(plot(raw[i])) }))),
    }));
  };

  /// 单点段：这些点已经由「实心点 + 数值」画过，不用再画小圈。
  /// 同时算出数值标签的落点——同一个 x 上可能三条线都是单点（真机上「只有一个
  /// 月有数据」就是这样），所以按 y 排一遍、每个至少隔 13px，并夹在绘图区内；
  /// 横向另由 valueLabelAnchor 挪到点旁边，避免标签被别的线的圆点盖住。
  const singles: Record<string, Set<number>> = {};
  const rawLabels: { i: number; y: number; key: TrendKey; v: number }[] = [];
  for (const k of shown) {
    const raw = points.map((p) => p[k]);
    singles[k] = new Set<number>();
    for (const idx of segmentsOf(raw)) {
      if (idx.length !== 1) continue;
      const i = idx[0];
      const v = plot(raw[i]);
      singles[k].add(i);
      rawLabels.push({ i, y: yOf(k)(v) - 8, key: k, v });
    }
  }
  // 落点规则在 stats.stackLabels（同一 x 上至少隔 13px、夹在绘图区内）。
  // 先按同一个比较器排好再交给它，输出与输入同序，按下标就能把 key/数值对回去。
  const byPos = (a: { i: number; y: number }, b: { i: number; y: number }) => a.i - b.i || a.y - b.y;
  const ordered = rawLabels.slice().sort(byPos);
  const placed = stackLabels(ordered, 13, padT + 10, padT + innerH - 2);
  // 单点这一拨的几何只算一次：圆点的 cx/cy 与标签的 x/text-anchor 都从这里取。
  // 标签再单独用点中心当文字起点，就会回到真机上「14◉◉25」那种接线错。
  const singleMarks = ordered.map((l, n) => {
    const cx = x(l.i);
    return {
      ...l,
      cx,
      cy: yOf(l.key)(l.v),
      at: valueLabelAnchor(cx, measureText11(credits(l.v)), padL),
      ly: placed[n].y,
    };
  });
  const markOf = new Map(singleMarks.map((m) => [`${m.key}:${m.i}`, m]));

  // 横轴到底标几个：既守「最多 6 档」，也按可用宽度收（每个标签约 46px）。
  // 契约要求 ≤760px 时标签不超过 6 个：31 天那档会被进一步压到 4–5 个，
  // 年度图 12 个月在窄屏也不再逐点标。
  const step = labelStride(points.length, innerW, labelAll);
  const cur = hover === null ? null : (points[hover] ?? null);
  // 副行解释「为什么没有总额 / 为什么不全 / 为什么是空的」，成因不同文案不同。
  // 长版排不下时退短版——判据是**实测字宽**（见 fitNote / tipLayout），不是像素阈值。
  // 位置与可用宽度都由 tipLayout 一处算：量的位置和画的位置分开算就会漂移。
  const noteArgs = cur
    ? ([
        cur.accounts,
        accountsTotal,
        cur.total !== null,
        cur.up !== null || cur.down !== null,
        cur.future,
      ] as const)
    : null;
  // 两个候选各按**自己的宽度**算一次可用宽度，再挑放得下的那版。
  // 先定位置再量宽会成环：宽度看文案 → 文案看可用宽度 → 可用宽度看位置。
  const cursorX = hover === null ? 0 : x(hover) + 12;
  const noteText = noteArgs
    ? (() => {
        const long = pointNote(noteArgs[0], noteArgs[1], noteArgs[2], noteArgs[3], false, noteArgs[4]);
        const short = pointNote(noteArgs[0], noteArgs[1], noteArgs[2], noteArgs[3], true, noteArgs[4]);
        const avail = tipLayout(cursorX, innerW, measureText11(long)).avail;
        return fitNote(long, short, avail, measureText11);
      })()
    : "";
  // 最终位置用**选中文案**的宽度算，同一个 tipLayout——量的位置和画的位置必须一致。
  const tipLeft = hover === null ? 0 : tipLayout(cursorX, innerW, measureText11(noteText)).left;
  const first = points[0]?.title ?? "";
  const last = points[points.length - 1]?.title ?? "";

  const move = (delta: number) =>
    setHover((prev) => {
      const base = prev === null ? 0 : prev;
      return Math.min(points.length - 1, Math.max(0, base + delta));
    });

  return (
    <div className="tchart stats-chart" ref={box} style={{ height }}>
      {width > 0 && (
        <svg
          width={width}
          height={height}
          role="img"
          tabIndex={0}
          aria-label={`积分曲线：${first} 至 ${last}，用左右方向键逐点读数`}
          // 鼠标点击不要抢焦点：点一下图只为了看读数，不该在整张图外面出现
          // 一圈焦点框（Tab 进来时仍然有，键盘可达性不受影响）。
          onMouseDown={(e) => e.preventDefault()}
          onKeyDown={(e) => {
            if (e.key === "ArrowRight") {
              e.preventDefault();
              move(1);
            } else if (e.key === "ArrowLeft") {
              e.preventDefault();
              move(-1);
            } else if (e.key === "Home") {
              e.preventDefault();
              setHover(0);
            } else if (e.key === "End") {
              e.preventDefault();
              setHover(points.length - 1);
            } else if (e.key === "Escape") {
              setHover(null);
            }
          }}
          onBlur={() => setHover(null)}
        >
          {/* 横向参考线：上 / 中 / 下三档，够读数值又不喧宾夺主 */}
          {[0, 0.5, 1].map((r) => (
            <line
              key={r}
              x1={padL}
              x2={padL + innerW}
              y1={padT + innerH * r}
              y2={padT + innerH * r}
              stroke="var(--line-soft)"
              strokeDasharray="3 3"
            />
          ))}

          {showTotal && (
            <g className="taxis">
              <text x={padL - 8} y={padT + 4} textAnchor="end">
                {axisTick(dom.tHi)}
              </text>
              <text x={padL - 8} y={padT + innerH / 2 + 4} textAnchor="end">
                {axisTick((dom.tHi + dom.tLo) / 2)}
              </text>
              <text x={padL - 8} y={padT + innerH + 4} textAnchor="end">
                {axisTick(dom.tLo)}
              </text>
            </g>
          )}
          {showFlow && (
            <g className="taxis taxis-right">
              <text x={padL + innerW + 8} y={padT + 4}>
                {axisTick(dom.fHi)}
              </text>
              <text x={padL + innerW + 8} y={padT + innerH + 4}>
                0
              </text>
            </g>
          )}

          {shown.map((k) =>
            segmentsOfKey(k).map(({ idx, d }) => {
              if (d === "") {
                // 只有一个点：画实心点。位置取自 singleMarks，与数值标签同一份布局。
                const m = markOf.get(`${k}:${idx[0]}`);
                if (!m) return null;
                return (
                  <circle
                    key={`${k}-one-${idx[0]}`}
                    cx={m.cx}
                    cy={m.cy}
                    r={3}
                    fill={STATS_COLOR[m.key]}
                  />
                );
              }
              return (
                <path
                  key={`${k}-seg-${idx[0]}`}
                  d={d}
                  fill="none"
                  stroke={STATS_COLOR[k]}
                  strokeWidth={k === "total" ? 1.8 : 1.5}
                  strokeLinejoin="round"
                  strokeLinecap="round"
                />
              );
            }),
          )}

          {singleMarks.map((m) => (
            // 标签不站在点那一列：真机上三条线的单点挤在同一个 x，
            // `14,325` 会被两个圆点盖住，读出来是 `14◉◉25`。
            // x / text-anchor 直接取 singleMarks 里算好的 at，与圆点 cx 同源。
            <text
              key={`${m.key}-val-${m.i}`}
              className="stats-val"
              x={m.at.x}
              y={m.ly}
              textAnchor={m.at.anchor}
              fill={STATS_COLOR[m.key]}
            >
              {credits(m.v)}
            </text>
          ))}

          {shown.map((k) =>
            points.map((p, i) => {
              const v = p[k];
              if (v === null) return null;
              // 单点段已经画了实心点，这里不再叠一个小圈
              if (singles[k]?.has(i)) return null;
              return (
                <circle
                  key={`${k}-${i}`}
                  cx={x(i)}
                  cy={yOf(k)(plot(v))}
                  r={hover === i ? 3.2 : 2}
                  fill="var(--surface)"
                  stroke={STATS_COLOR[k]}
                  strokeWidth={1.6}
                />
              );
            }),
          )}

          {points.map((p, i) =>
            i % step === 0 || i === points.length - 1 ? (
              <text key={`x-${i}`} className="taxis" x={x(i)} y={height - 5} textAnchor="middle">
                {p.label}
              </text>
            ) : null,
          )}

          {hover !== null && points[hover] && (
            <line
              x1={x(hover)}
              x2={x(hover)}
              y1={padT}
              y2={padT + innerH}
              stroke="var(--line)"
              strokeDasharray="3 3"
            />
          )}

          {/* 透明层负责命中：不用逐个点绑事件，滑到哪列显示哪列 */}
          <rect
            x={padL}
            y={padT}
            width={innerW}
            height={innerH}
            fill="transparent"
            onMouseLeave={() => setHover(null)}
            onMouseMove={(e) => {
              const left = e.currentTarget.getBoundingClientRect().left;
              const ratio = (e.clientX - left) / Math.max(1, innerW);
              const i = Math.round(ratio * Math.max(1, points.length - 1));
              setHover(Math.min(points.length - 1, Math.max(0, i)));
            }}
          />
        </svg>
      )}

      {cur && (
        <div className="ttip stats-tip" style={{ left: tipLeft, top: 2 }}>
          <b>{cur.title}</b>
          {visible.map((k) => (
            <span key={k}>
              <i style={{ background: STATS_COLOR[k] }} />
              {STATS_LABEL[k]} {readout(cur[k], cur.sampled, k !== "total", credits)}
            </span>
          ))}
          {noteText && <em>{noteText}</em>}
        </div>
      )}
    </div>
  );
}
