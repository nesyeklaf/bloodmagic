import { useMemo, useState } from "react";
import { AlertTriangle, CheckCircle2, Info } from "lucide-react";
import type { DashboardPayload } from "../types";
import { fmtShortDate, fmtTokens, fmtUsd, windowTitle } from "../api";
import { TrendChart } from "./TrendChart";

interface Props {
  data: DashboardPayload;
  initialAccountId: string | null;
  initialWindowKey: string | null;
}

export function AnalyticsView({ data, initialAccountId, initialWindowKey }: Props) {
  const options = useMemo(() => {
    const list: { accountId: string; label: string; windowKey: string }[] = [];
    for (const a of data.accounts) {
      for (const w of a.windows) {
        list.push({
          accountId: a.account.account_id,
          label: `${a.account.display_label} · ${windowTitle(w.window_key)}`,
          windowKey: w.window_key,
        });
      }
    }
    return list;
  }, [data]);

  const defaultKey =
    initialAccountId && initialWindowKey
      ? `${initialAccountId}::${initialWindowKey}`
      : options[0]
        ? `${options[0].accountId}::${options[0].windowKey}`
        : "";

  const [selected, setSelected] = useState(defaultKey);
  const [showRaw, setShowRaw] = useState(true);

  const activeSelection = selected || defaultKey;
  const [accId, winKey] = activeSelection.split("::");
  const activeAccount = data.accounts.find((a) => a.account.account_id === accId);
  const activeWindow = activeAccount?.windows.find((w) => w.window_key === winKey);

  if (!activeWindow || !activeAccount) {
    return (
      <div className="rounded-2xl border border-dashed border-slate-300 dark:border-[#242938] p-12 text-center text-sm text-slate-500">
        No calibrated quota windows available yet. Capture at least two snapshots to unlock historical trends and Nerf detection.
      </div>
    );
  }

  const cal = activeWindow.calibration;
  const nerf = activeWindow.nerf;

  return (
    <div className="space-y-6">
      {/* Selector & Toggle Bar */}
      <div className="flex flex-wrap items-center justify-between gap-3 rounded-2xl border border-slate-200 dark:border-[#1F2433] bg-white dark:bg-[#11131B] p-4">
        <div className="flex items-center gap-3 flex-wrap">
          <label className="text-xs font-medium text-slate-500">Account &amp; Quota Window</label>
          <select
            value={activeSelection}
            onChange={(e) => setSelected(e.target.value)}
            className="rounded-lg border border-slate-200 dark:border-[#262C3D] bg-slate-50 dark:bg-[#0D0F16] px-3 py-1.5 text-sm font-medium focus:border-rose-500 focus:outline-none"
          >
            {options.map((o) => (
              <option key={`${o.accountId}::${o.windowKey}`} value={`${o.accountId}::${o.windowKey}`}>
                {o.label}
              </option>
            ))}
          </select>
        </div>

        <label className="inline-flex items-center gap-2 text-xs text-slate-500 cursor-pointer select-none">
          <input
            type="checkbox"
            checked={showRaw}
            onChange={(e) => setShowRaw(e.target.checked)}
            className="accent-rose-500 rounded"
          />
          Show Raw Window $/1% comparison
        </label>
      </div>

      {/* Nerf Detection Verdict Card */}
      <div
        className={`rounded-2xl border p-4 flex flex-col gap-2 ${
          nerf?.severity === "nerf_detected"
            ? "border-rose-500/40 bg-rose-950/20"
            : nerf?.severity === "watch"
              ? "border-amber-500/40 bg-amber-950/20"
              : "border-slate-200 dark:border-[#1F2433] bg-white dark:bg-[#11131B]"
        }`}
      >
        <div className="flex items-center justify-between gap-2 flex-wrap">
          <div className="flex items-center gap-2 font-semibold text-sm">
            {nerf?.severity === "nerf_detected" || nerf?.severity === "watch" ? (
              <AlertTriangle className="h-4 w-4 text-rose-400" />
            ) : (
              <CheckCircle2 className="h-4 w-4 text-emerald-400" />
            )}
            Nerf Detection Verdict:{" "}
            <span className="uppercase tracking-wider text-xs font-mono-num">
              {nerf ? nerf.severity.replace("_", " ") : "Collecting Baseline (need >=2 cycles)"}
            </span>
          </div>
          {nerf && (
            <span className="font-mono-num text-xs text-slate-400">
              Baseline {fmtUsd(nerf.baseline_usd_per_pct)} → Current {fmtUsd(nerf.current_usd_per_pct)} (
              {nerf.change_pct >= 0 ? "+" : ""}
              {nerf.change_pct.toFixed(1)}%)
            </span>
          )}
        </div>
        <p className="text-xs text-slate-600 dark:text-slate-300">
          {nerf
            ? nerf.summary
            : "Bloodmagic compares each cycle's calibrated 90% CI against the rolling 4-cycle baseline using frozen per-event API prices."}
        </p>
        {nerf?.mix_shift_note && (
          <div className="flex items-center gap-1.5 text-xs text-amber-400">
            <Info className="h-3.5 w-3.5 shrink-0" />
            Confounder check: {nerf.mix_shift_note}
          </div>
        )}
      </div>

      {/* Main Value Trend Chart */}
      <div className="rounded-2xl border border-slate-200 dark:border-[#1F2433] bg-white dark:bg-[#11131B] p-5">
        <div className="flex flex-wrap items-center justify-between gap-2 mb-4">
          <div>
            <h3 className="text-sm font-semibold">API Equivalent Value per 1% Quota (Cycle-over-Cycle)</h3>
            <p className="text-xs text-slate-500">
              Crimson line = calibrated $/1% with shaded 90% bootstrap confidence interval · Dashed slate = raw window total
            </p>
          </div>
          <div className="flex items-center gap-4 text-xs font-mono-num">
            <span>
              Calibrated: <strong className="text-rose-400">{fmtUsd(cal.calibrated_usd_per_pct)}</strong>
            </span>
            <span>
              Raw: <strong>{fmtUsd(cal.raw_usd_per_pct)}</strong>
            </span>
            <span>
              Cache Read: <strong>{(cal.avg_cache_read_ratio * 100).toFixed(0)}%</strong>
            </span>
          </div>
        </div>
        <TrendChart cycles={activeWindow.cycles} showRaw={showRaw} />
      </div>

      {/* Cycle Breakdown Table */}
      <div className="rounded-2xl border border-slate-200 dark:border-[#1F2433] bg-white dark:bg-[#11131B] overflow-hidden">
        <div className="px-5 py-3.5 border-b border-slate-200 dark:border-[#1F2433] flex items-center justify-between">
          <h3 className="text-sm font-semibold">Cycle History Breakdown</h3>
          <span className="text-xs text-slate-500 font-mono-num">{activeWindow.cycles.length} cycle(s)</span>
        </div>
        <div className="overflow-x-auto">
          <table className="w-full text-left text-xs">
            <thead className="bg-slate-50 dark:bg-[#0D0F16] text-slate-500 uppercase tracking-wider text-[11px]">
              <tr>
                <th className="px-4 py-2.5">Cycle</th>
                <th className="px-4 py-2.5">Calibrated $/1%</th>
                <th className="px-4 py-2.5">90% CI</th>
                <th className="px-4 py-2.5">Raw $/1%</th>
                <th className="px-4 py-2.5">Tokens / 1%</th>
                <th className="px-4 py-2.5">Out Tok / 1%</th>
                <th className="px-4 py-2.5">Local / Ext %</th>
                <th className="px-4 py-2.5">Cache %</th>
                <th className="px-4 py-2.5">Dominant Model</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-slate-200/70 dark:divide-[#1C202E] font-mono-num">
              {[...activeWindow.cycles].reverse().map((c) => (
                <tr key={c.reset_epoch} className="hover:bg-slate-50 dark:hover:bg-[#151824]">
                  <td className="px-4 py-2.5 whitespace-nowrap">
                    {fmtShortDate(c.start_ts)} – {fmtShortDate(c.end_ts)}
                  </td>
                  <td className="px-4 py-2.5 font-semibold text-rose-400">
                    {fmtUsd(c.calibrated_usd_per_pct)}
                  </td>
                  <td className="px-4 py-2.5 text-slate-400">
                    {c.ci90_low !== null && c.ci90_high !== null
                      ? `${fmtUsd(c.ci90_low)} – ${fmtUsd(c.ci90_high)}`
                      : "—"}
                  </td>
                  <td className="px-4 py-2.5">{fmtUsd(c.raw_usd_per_pct)}</td>
                  <td className="px-4 py-2.5">{fmtTokens(c.tokens_per_pct)}</td>
                  <td className="px-4 py-2.5">{fmtTokens(c.output_tokens_per_pct)}</td>
                  <td className="px-4 py-2.5">
                    <span className="text-emerald-400">{c.observed_local_pct.toFixed(1)}%</span>
                    {" / "}
                    <span className="text-amber-400">{c.external_unattributed_pct.toFixed(1)}%</span>
                  </td>
                  <td className="px-4 py-2.5">{(c.cache_read_ratio * 100).toFixed(0)}%</td>
                  <td className="px-4 py-2.5 font-sans text-slate-500 dark:text-slate-300">
                    {c.dominant_model ?? "—"}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </div>
    </div>
  );
}
