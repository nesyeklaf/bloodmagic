import { AlertTriangle, Flame, Plus, ShieldAlert, TrendingUp, Zap } from "lucide-react";
import type { AccountDashboard, DashboardPayload, WindowDashboard } from "../types";
import { fmtDuration, fmtTokens, fmtUsd, providerBadgeStyle, windowTitle } from "../api";

interface Props {
  data: DashboardPayload;
  onOpenManualSnapshot: (accountId: string, windowKey?: string) => void;
  onInspectWindow: (accountId: string, windowKey: string) => void;
}

export function OverviewView({ data, onOpenManualSnapshot, onInspectWindow }: Props) {
  const total30dUsd = data.accounts.reduce((s, a) => s + a.roi_30d.observed_api_value_usd, 0);
  const totalMonthlySub = data.accounts.reduce((s, a) => s + (a.account.monthly_price_usd ?? 0), 0);
  const portfolioRoi = totalMonthlySub > 0 ? total30dUsd / totalMonthlySub : null;

  const activeNerfs = data.accounts.flatMap((a) =>
    a.windows
      .filter((w) => w.nerf && (w.nerf.severity === "nerf_detected" || w.nerf.severity === "watch"))
      .map((w) => ({ account: a.account, window: w })),
  );

  const totalExternalPct = data.accounts.reduce(
    (s, a) => s + a.windows.reduce((ws, w) => ws + w.calibration.external_delta_pct, 0),
    0,
  );

  return (
    <div className="space-y-6">
      {/* Top KPI Strip */}
      <div className="grid grid-cols-1 sm:grid-cols-2 xl:grid-cols-4 gap-4">
        <KpiCard
          label="30d API Equivalent Value"
          value={fmtUsd(total30dUsd)}
          sub={`${data.total_events.toLocaleString()} deduplicated events`}
          icon={<TrendingUp className="h-4 w-4 text-rose-400" />}
        />
        <KpiCard
          label="Portfolio Subscription ROI"
          value={portfolioRoi ? `${portfolioRoi.toFixed(2)}x` : "—"}
          sub={totalMonthlySub > 0 ? `vs ${fmtUsd(totalMonthlySub)}/mo plans` : "Set plan prices in ROI tab"}
          accent="emerald"
          icon={<Zap className="h-4 w-4 text-emerald-400" />}
        />
        <KpiCard
          label="Tracked Accounts"
          value={String(data.accounts.length)}
          sub={`${data.total_snapshots.toLocaleString()} quota snapshots captured`}
          icon={<Flame className="h-4 w-4 text-amber-400" />}
        />
        <KpiCard
          label="Nerf Signals & External"
          value={activeNerfs.length > 0 ? `${activeNerfs.length} Alert(s)` : "Stable"}
          sub={
            totalExternalPct > 0
              ? `${totalExternalPct.toFixed(1)}% external quota isolated`
              : "No external quota drift"
          }
          accent={activeNerfs.length > 0 ? "rose" : "neutral"}
          icon={<ShieldAlert className={`h-4 w-4 ${activeNerfs.length > 0 ? "text-rose-400" : "text-slate-400"}`} />}
        />
      </div>

      {/* Active Nerf Banner */}
      {activeNerfs.length > 0 && (
        <div className="rounded-xl border border-rose-500/40 bg-rose-950/25 p-4 flex flex-col gap-2">
          <div className="flex items-center gap-2 text-rose-300 font-semibold text-sm">
            <AlertTriangle className="h-4 w-4 text-rose-400" />
            Quota Value Drift / Nerf Signal Detected
          </div>
          {activeNerfs.map(({ account, window }) => (
            <div
              key={`${account.account_id}-${window.window_key}`}
              className="flex flex-wrap items-center justify-between gap-2 text-xs text-rose-200/90"
            >
              <span>
                <strong>{account.display_label}</strong> · {windowTitle(window.window_key)} —{" "}
                {window.nerf?.summary}
                {window.nerf?.mix_shift_note ? ` (${window.nerf.mix_shift_note})` : ""}
              </span>
              <button
                onClick={() => onInspectWindow(account.account_id, window.window_key)}
                className="rounded-md bg-rose-500/20 px-2.5 py-1 text-rose-200 hover:bg-rose-500/30 transition"
              >
                Inspect Evidence →
              </button>
            </div>
          ))}
        </div>
      )}

      {/* Account Live Cards */}
      {data.accounts.length === 0 ? (
        <div className="rounded-2xl border border-dashed border-slate-300 dark:border-[#242938] p-12 text-center">
          <h3 className="text-base font-semibold">No accounts discovered yet</h3>
          <p className="mt-1 text-sm text-slate-500">
            Click <strong>Scan &amp; Poll</strong> in the top bar or install the Pi extension via{" "}
            <code className="font-mono-num text-rose-400">bloodmagic install-pi</code>.
          </p>
        </div>
      ) : (
        <div className="grid grid-cols-1 lg:grid-cols-2 gap-5">
          {data.accounts.map((accDash) => (
            <AccountCard
              key={accDash.account.account_id}
              accDash={accDash}
              onOpenManualSnapshot={onOpenManualSnapshot}
              onInspectWindow={onInspectWindow}
            />
          ))}
        </div>
      )}
    </div>
  );
}

function AccountCard({
  accDash,
  onOpenManualSnapshot,
  onInspectWindow,
}: {
  accDash: AccountDashboard;
  onOpenManualSnapshot: (accountId: string, windowKey?: string) => void;
  onInspectWindow: (accountId: string, windowKey: string) => void;
}) {
  const { account, roi_30d, windows, agents_seen, recent_cost_24h } = accDash;

  return (
    <div className="rounded-2xl border border-slate-200 dark:border-[#1F2433] bg-white dark:bg-[#11131B] p-5 flex flex-col gap-4 transition hover:border-rose-500/30">
      <div className="flex items-start justify-between gap-3">
        <div>
          <div className="flex items-center gap-2 flex-wrap">
            <h3 className="text-base font-semibold tracking-tight">{account.display_label}</h3>
            <span
              className={`rounded-full border px-2 py-0.5 text-[11px] font-medium uppercase tracking-wider ${providerBadgeStyle(
                account.provider,
              )}`}
            >
              {account.provider}
            </span>
            <span className="rounded-full bg-slate-100 dark:bg-[#1A1E2B] px-2 py-0.5 text-[11px] text-slate-600 dark:text-slate-400">
              {account.auth_kind === "api_key" ? "API Key" : account.plan_tier ?? account.auth_kind}
            </span>
          </div>
          <div className="mt-1 flex items-center gap-3 text-xs text-slate-500">
            <span>24h API eq: <strong className="font-mono-num text-slate-700 dark:text-slate-300">{fmtUsd(recent_cost_24h)}</strong></span>
            <span>·</span>
            <span>30d: <strong className="font-mono-num text-slate-700 dark:text-slate-300">{fmtUsd(roi_30d.observed_api_value_usd)}</strong></span>
            {roi_30d.roi_multiplier !== null && (
              <>
                <span>·</span>
                <span className="font-mono-num text-emerald-500 dark:text-emerald-400 font-medium">
                  {roi_30d.roi_multiplier.toFixed(1)}x ROI
                </span>
              </>
            )}
          </div>
        </div>
        <button
          onClick={() => onOpenManualSnapshot(account.account_id)}
          className="inline-flex items-center gap-1 rounded-lg border border-slate-200 dark:border-[#242938] bg-slate-50 dark:bg-[#161925] px-2.5 py-1.5 text-xs font-medium text-slate-700 dark:text-slate-300 hover:border-rose-500/50 hover:text-rose-400 transition"
          title="Record a manual quota snapshot"
        >
          <Plus className="h-3.5 w-3.5" />
          Snapshot
        </button>
      </div>

      {agents_seen.length > 0 && (
        <div className="flex items-center gap-1.5 flex-wrap">
          <span className="text-[11px] text-slate-500 mr-1">Agents:</span>
          {agents_seen.map((ag) => (
            <span
              key={ag}
              className="rounded-md bg-slate-100 dark:bg-[#181C28] px-2 py-0.5 text-[11px] font-mono-num text-slate-600 dark:text-slate-300"
            >
              {ag}
            </span>
          ))}
        </div>
      )}

      {windows.length === 0 ? (
        <div className="rounded-xl border border-dashed border-slate-200 dark:border-[#232838] p-4 text-xs text-slate-500 flex items-center justify-between">
          <span>No quota snapshots yet for this account. Poll quotas or add a manual snapshot.</span>
        </div>
      ) : (
        <div className="space-y-3">
          {windows.map((win) => (
            <WindowMeter
              key={win.window_key}
              win={win}
              onClick={() => onInspectWindow(account.account_id, win.window_key)}
            />
          ))}
        </div>
      )}
    </div>
  );
}

function WindowMeter({ win, onClick }: { win: WindowDashboard; onClick: () => void }) {
  const used = Math.min(100, Math.max(0, win.latest_snapshot.used_percent));
  const remaining = Math.max(0, 100 - used);
  const now = Date.now();
  const resetIn = win.latest_snapshot.resets_at ? win.latest_snapshot.resets_at - now : null;
  const cal = win.calibration;
  const extPct = Math.min(used, cal.external_delta_pct);
  const localPct = Math.max(0, used - extPct);

  const barColor =
    used >= 90 ? "bg-rose-500" : used >= 70 ? "bg-amber-500" : "bg-emerald-500";

  return (
    <div
      onClick={onClick}
      className="cursor-pointer rounded-xl border border-slate-200/80 dark:border-[#1E2332] bg-slate-50/70 dark:bg-[#0C0E14] p-3.5 hover:border-rose-500/40 transition"
    >
      <div className="flex items-center justify-between gap-2 text-xs">
        <div className="flex items-center gap-2">
          <span className="font-semibold text-slate-800 dark:text-slate-100">
            {windowTitle(win.window_key)}
          </span>
          {win.nerf && win.nerf.severity === "nerf_detected" && (
            <span className="rounded-full bg-rose-500/20 border border-rose-500/40 px-2 py-0.5 text-[10px] font-semibold text-rose-300">
              NERF {win.nerf.change_pct.toFixed(0)}%
            </span>
          )}
          {win.nerf && win.nerf.severity === "watch" && (
            <span className="rounded-full bg-amber-500/15 border border-amber-500/35 px-2 py-0.5 text-[10px] font-semibold text-amber-300">
              DRIFT {win.nerf.change_pct.toFixed(0)}%
            </span>
          )}
        </div>
        <div className="font-mono-num text-slate-600 dark:text-slate-300">
          <strong>{used.toFixed(1)}%</strong> used · <span className="text-slate-500">{remaining.toFixed(1)}% left</span>
        </div>
      </div>

      {/* Progress Bar with Observed vs External split */}
      <div className="mt-2 h-2 w-full rounded-full bg-slate-200 dark:bg-[#1B2030] overflow-hidden flex">
        <div className={`h-full ${barColor} transition-all`} style={{ width: `${localPct}%` }} />
        {extPct > 0 && (
          <div
            className="h-full bg-amber-400/70"
            style={{
              width: `${extPct}%`,
              backgroundImage:
                "repeating-linear-gradient(45deg, transparent, transparent 3px, rgba(0,0,0,0.35) 3px, rgba(0,0,0,0.35) 6px)",
            }}
            title={`External / unattributed quota: ${extPct.toFixed(1)}%`}
          />
        )}
      </div>

      {/* Primary Value Metric Row */}
      <div className="mt-3 flex flex-wrap items-baseline justify-between gap-2">
        <div className="flex items-baseline gap-2 flex-wrap">
          <span className="text-[11px] uppercase tracking-wider text-slate-500">1% Worth</span>
          <span className="font-mono-num text-lg font-bold text-rose-500 dark:text-rose-400">
            {fmtUsd(cal.calibrated_usd_per_pct)}
          </span>
          {cal.ci90_low_usd_per_pct !== null && cal.ci90_high_usd_per_pct !== null && (
            <span className="rounded-md bg-slate-200/70 dark:bg-[#181C29] px-1.5 py-0.5 font-mono-num text-[11px] text-slate-600 dark:text-slate-400">
              90% CI {fmtUsd(cal.ci90_low_usd_per_pct)}–{fmtUsd(cal.ci90_high_usd_per_pct)}
            </span>
          )}
          {cal.raw_usd_per_pct !== null && (
            <span className="font-mono-num text-[11px] text-slate-500">
              (raw {fmtUsd(cal.raw_usd_per_pct)})
            </span>
          )}
        </div>
        <div className="flex items-center gap-3 font-mono-num text-[11px] text-slate-500">
          {cal.calibrated_tokens_per_pct !== null && (
            <span>{fmtTokens(cal.calibrated_tokens_per_pct)} tok/1%</span>
          )}
          {resetIn !== null && <span>Resets in {fmtDuration(resetIn)}</span>}
          {win.eta_to_full_ms !== null && (
            <span className="text-amber-400">100% in ~{fmtDuration(win.eta_to_full_ms)}</span>
          )}
        </div>
      </div>
    </div>
  );
}

function KpiCard({
  label,
  value,
  sub,
  icon,
  accent = "neutral",
}: {
  label: string;
  value: string;
  sub: string;
  icon: React.ReactNode;
  accent?: "neutral" | "emerald" | "rose";
}) {
  const valColor =
    accent === "emerald"
      ? "text-emerald-500 dark:text-emerald-400"
      : accent === "rose"
        ? "text-rose-500 dark:text-rose-400"
        : "text-slate-900 dark:text-slate-50";

  return (
    <div className="rounded-2xl border border-slate-200 dark:border-[#1F2433] bg-white dark:bg-[#11131B] p-4">
      <div className="flex items-center justify-between text-xs text-slate-500">
        <span>{label}</span>
        {icon}
      </div>
      <div className={`mt-2 font-mono-num text-2xl font-bold tracking-tight ${valColor}`}>{value}</div>
      <div className="mt-1 text-xs text-slate-500">{sub}</div>
    </div>
  );
}
