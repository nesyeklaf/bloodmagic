import { useState } from "react";
import type { CycleMetric } from "../types";
import { fmtShortDate, fmtTokens, fmtUsd } from "../api";

interface Props {
  cycles: CycleMetric[];
  showRaw: boolean;
}

export function TrendChart({ cycles, showRaw }: Props) {
  const [hoverIdx, setHoverIdx] = useState<number | null>(null);

  if (cycles.length === 0) {
    return (
      <div className="flex h-64 items-center justify-center rounded-xl border border-dashed border-slate-300/60 dark:border-[#242938] text-sm text-slate-500">
        Waiting for at least 2 quota snapshots to plot calibration history.
      </div>
    );
  }

  const width = 760;
  const height = 270;
  const pad = { top: 20, right: 24, bottom: 38, left: 56 };
  const plotW = width - pad.left - pad.right;
  const plotH = height - pad.top - pad.bottom;

  const allY: number[] = [];
  for (const c of cycles) {
    if (c.calibrated_usd_per_pct !== null) allY.push(c.calibrated_usd_per_pct);
    if (c.ci90_high !== null) allY.push(c.ci90_high);
    if (c.ci90_low !== null) allY.push(c.ci90_low);
    if (showRaw && c.raw_usd_per_pct !== null) allY.push(c.raw_usd_per_pct);
  }
  const maxY = Math.max(1.0, ...(allY.length ? allY : [1.0])) * 1.15;

  const xAt = (i: number) =>
    cycles.length === 1 ? pad.left + plotW / 2 : pad.left + (i / (cycles.length - 1)) * plotW;
  const yAt = (v: number) => pad.top + plotH - (Math.max(0, v) / maxY) * plotH;

  // Build CI90 polygon path
  const ciPoints = cycles
    .map((c, i) => ({
      i,
      lo: c.ci90_low ?? c.calibrated_usd_per_pct,
      hi: c.ci90_high ?? c.calibrated_usd_per_pct,
    }))
    .filter((p) => p.lo !== null && p.hi !== null);

  let ciAreaPath = "";
  if (ciPoints.length >= 2) {
    const upper = ciPoints.map((p, idx) => `${idx === 0 ? "M" : "L"}${xAt(p.i)},${yAt(p.hi!)}`).join(" ");
    const lower = [...ciPoints]
      .reverse()
      .map((p) => `L${xAt(p.i)},${yAt(p.lo!)}`)
      .join(" ");
    ciAreaPath = `${upper} ${lower} Z`;
  }

  const calLine = cycles
    .map((c, i) => (c.calibrated_usd_per_pct !== null ? { x: xAt(i), y: yAt(c.calibrated_usd_per_pct) } : null))
    .filter(Boolean) as { x: number; y: number }[];

  const rawLine = cycles
    .map((c, i) => (c.raw_usd_per_pct !== null ? { x: xAt(i), y: yAt(c.raw_usd_per_pct) } : null))
    .filter(Boolean) as { x: number; y: number }[];

  const toPath = (pts: { x: number; y: number }[]) =>
    pts.map((p, i) => `${i === 0 ? "M" : "L"}${p.x},${p.y}`).join(" ");

  const yTicks = [0, 0.25, 0.5, 0.75, 1].map((t) => maxY * t);
  const hovered = hoverIdx !== null ? cycles[hoverIdx] : null;

  return (
    <div className="relative w-full">
      <svg viewBox={`0 0 ${width} ${height}`} className="w-full h-auto overflow-visible">
        <defs>
          <linearGradient id="bmCiGrad" x1="0" y1="0" x2="0" y2="1">
            <stop offset="0%" stopColor="#E11D48" stopOpacity="0.24" />
            <stop offset="100%" stopColor="#E11D48" stopOpacity="0.04" />
          </linearGradient>
        </defs>

        {/* Horizontal grid lines */}
        {yTicks.map((val, idx) => {
          const y = yAt(val);
          return (
            <g key={idx}>
              <line
                x1={pad.left}
                x2={width - pad.right}
                y1={y}
                y2={y}
                className="stroke-slate-200 dark:stroke-[#1E2331]"
                strokeDasharray="3 4"
              />
              <text
                x={pad.left - 10}
                y={y + 4}
                textAnchor="end"
                className="fill-slate-500 text-[11px] font-mono-num"
              >
                {fmtUsd(val, 2)}
              </text>
            </g>
          );
        })}

        {/* CI90 shaded band */}
        {ciAreaPath && <path d={ciAreaPath} fill="url(#bmCiGrad)" />}

        {/* Single-point CI whisker */}
        {ciPoints.length === 1 && (
          <line
            x1={xAt(ciPoints[0].i)}
            x2={xAt(ciPoints[0].i)}
            y1={yAt(ciPoints[0].lo!)}
            y2={yAt(ciPoints[0].hi!)}
            stroke="#E11D48"
            strokeWidth="3"
            strokeOpacity="0.45"
            strokeLinecap="round"
          />
        )}

        {/* Raw comparison line */}
        {showRaw && rawLine.length >= 2 && (
          <path
            d={toPath(rawLine)}
            fill="none"
            stroke="#94A3B8"
            strokeWidth="1.75"
            strokeDasharray="5 5"
          />
        )}

        {/* Calibrated primary line */}
        {calLine.length >= 2 && (
          <path d={toPath(calLine)} fill="none" stroke="#F43F5E" strokeWidth="2.5" strokeLinecap="round" />
        )}

        {/* Points + X labels + hover targets */}
        {cycles.map((c, i) => {
          const x = xAt(i);
          const cy = c.calibrated_usd_per_pct !== null ? yAt(c.calibrated_usd_per_pct) : null;
          const ry = showRaw && c.raw_usd_per_pct !== null ? yAt(c.raw_usd_per_pct) : null;
          const isHover = hoverIdx === i;
          return (
            <g key={c.reset_epoch}>
              {isHover && (
                <line
                  x1={x}
                  x2={x}
                  y1={pad.top}
                  y2={height - pad.bottom}
                  stroke="#F43F5E"
                  strokeOpacity="0.35"
                />
              )}
              {ry !== null && <circle cx={x} cy={ry} r={3.5} fill="#94A3B8" />}
              {cy !== null && (
                <circle
                  cx={x}
                  cy={cy}
                  r={isHover ? 6 : 4.5}
                  fill="#F43F5E"
                  stroke="#090A0E"
                  strokeWidth="2"
                />
              )}
              <text
                x={x}
                y={height - 12}
                textAnchor="middle"
                className="fill-slate-500 text-[11px] font-mono-num"
              >
                {fmtShortDate(c.start_ts)}
              </text>
              <rect
                x={x - Math.max(20, plotW / Math.max(cycles.length * 2, 2))}
                y={pad.top}
                width={Math.max(40, plotW / Math.max(cycles.length, 1))}
                height={plotH}
                fill="transparent"
                onMouseEnter={() => setHoverIdx(i)}
                onMouseLeave={() => setHoverIdx(null)}
              />
            </g>
          );
        })}
      </svg>

      {hovered && (
        <div className="mt-3 grid grid-cols-2 sm:grid-cols-5 gap-3 rounded-lg border border-slate-200 dark:border-[#232838] bg-slate-50 dark:bg-[#0D0F16] p-3 text-xs">
          <div>
            <div className="text-slate-500">Cycle</div>
            <div className="font-mono-num font-medium">{fmtShortDate(hovered.start_ts)} – {fmtShortDate(hovered.end_ts)}</div>
          </div>
          <div>
            <div className="text-slate-500">Calibrated $/1%</div>
            <div className="font-mono-num font-semibold text-rose-400">
              {fmtUsd(hovered.calibrated_usd_per_pct)}
              {hovered.ci90_low !== null && hovered.ci90_high !== null && (
                <span className="ml-1 text-[11px] text-slate-400">
                  ({fmtUsd(hovered.ci90_low)}–{fmtUsd(hovered.ci90_high)})
                </span>
              )}
            </div>
          </div>
          <div>
            <div className="text-slate-500">Raw Window $/1%</div>
            <div className="font-mono-num">{fmtUsd(hovered.raw_usd_per_pct)}</div>
          </div>
          <div>
            <div className="text-slate-500">Tokens / 1%</div>
            <div className="font-mono-num">{fmtTokens(hovered.tokens_per_pct)}</div>
          </div>
          <div>
            <div className="text-slate-500">Local vs External</div>
            <div className="font-mono-num">
              <span className="text-emerald-400">{hovered.observed_local_pct.toFixed(1)}%</span>
              {" / "}
              <span className="text-amber-400">{hovered.external_unattributed_pct.toFixed(1)}% ext</span>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
