import { useState } from "react";
import { DownloadCloud, Plus, RotateCcw, Trash2 } from "lucide-react";
import type { DashboardPayload, SegmentStatus } from "../types";
import { api, fmtDateTime, fmtUsd, windowTitle } from "../api";

interface Props {
  data: DashboardPayload;
  onRefresh: () => Promise<void>;
}

const STATUS_BADGE: Record<SegmentStatus, string> = {
  valid: "bg-emerald-500/15 text-emerald-400 border-emerald-500/30",
  external_unattributed: "bg-amber-500/15 text-amber-400 border-amber-500/30",
  outlier: "bg-rose-500/15 text-rose-400 border-rose-500/30",
  low_delta_noise: "bg-slate-500/15 text-slate-400 border-slate-500/30",
  reset_boundary: "bg-sky-500/15 text-sky-400 border-sky-500/30",
  user_excluded: "bg-purple-500/15 text-purple-400 border-purple-500/30",
};

export function InspectorView({ data, onRefresh }: Props) {
  const [tab, setTab] = useState<"segments" | "pricing">("segments");
  const [statusFilter, setStatusFilter] = useState<string>("all");
  const [syncingPrices, setSyncingPrices] = useState(false);
  const [syncMsg, setSyncMsg] = useState<string | null>(null);

  // Override pricing form
  const [modelId, setModelId] = useState("");
  const [provider, setProvider] = useState("anthropic");
  const [inp, setInp] = useState("5.0");
  const [out, setOut] = useState("25.0");
  const [cr, setCr] = useState("0.5");
  const [cw5, setCw5] = useState("6.25");
  const [cw1, setCw1] = useState("10.0");

  const accountLabels = Object.fromEntries(
    data.accounts.map((a) => [a.account.account_id, a.account.display_label]),
  );

  const filteredSegments = [...data.segments]
    .reverse()
    .filter((s) => {
      if (statusFilter === "all") return true;
      return (s.user_override ?? s.status) === statusFilter;
    });

  const handleOverride = async (segId: string, status: SegmentStatus | null) => {
    await api.setSegmentOverride(segId, status);
    await onRefresh();
  };

  const handleSyncPrices = async () => {
    setSyncingPrices(true);
    setSyncMsg(null);
    try {
      const res = await api.syncPricing();
      setSyncMsg(`Imported ${res.imported} model prices from LiteLLM`);
      await onRefresh();
    } catch (e) {
      setSyncMsg(`Sync failed: ${String(e)}`);
    } finally {
      setSyncingPrices(false);
    }
  };

  const handleAddPricingOverride = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!modelId.trim()) return;
    await api.upsertPricingOverride({
      model_id: modelId.trim(),
      provider,
      input_per_mtok: Number(inp) || 0,
      output_per_mtok: Number(out) || 0,
      cache_read_per_mtok: Number(cr) || 0,
      cache_write_5m_per_mtok: Number(cw5) || 0,
      cache_write_1h_per_mtok: Number(cw1) || 0,
    });
    setModelId("");
    await onRefresh();
  };

  return (
    <div className="space-y-5">
      <div className="flex items-center justify-between gap-3 flex-wrap">
        <div className="inline-flex rounded-xl border border-slate-200 dark:border-[#1F2433] bg-white dark:bg-[#11131B] p-1">
          <button
            onClick={() => setTab("segments")}
            className={`rounded-lg px-3.5 py-1.5 text-xs font-medium transition ${
              tab === "segments" ? "bg-rose-600 text-white" : "text-slate-500 hover:text-slate-200"
            }`}
          >
            Calibration Segments ({data.segments.length})
          </button>
          <button
            onClick={() => setTab("pricing")}
            className={`rounded-lg px-3.5 py-1.5 text-xs font-medium transition ${
              tab === "pricing" ? "bg-rose-600 text-white" : "text-slate-500 hover:text-slate-200"
            }`}
          >
            Pricing Catalog ({data.pricing.length})
          </button>
        </div>

        {tab === "segments" ? (
          <select
            value={statusFilter}
            onChange={(e) => setStatusFilter(e.target.value)}
            className="rounded-lg border border-slate-200 dark:border-[#242938] bg-white dark:bg-[#11131B] px-3 py-1.5 text-xs"
          >
            <option value="all">All statuses</option>
            <option value="valid">Valid</option>
            <option value="external_unattributed">External / Unattributed</option>
            <option value="outlier">Outlier</option>
            <option value="user_excluded">User Excluded</option>
          </select>
        ) : (
          <div className="flex items-center gap-3">
            {syncMsg && <span className="text-xs text-slate-400">{syncMsg}</span>}
            <button
              disabled={syncingPrices}
              onClick={handleSyncPrices}
              className="inline-flex items-center gap-1.5 rounded-lg bg-rose-600 px-3 py-1.5 text-xs font-medium text-white hover:bg-rose-500 disabled:opacity-50"
            >
              <DownloadCloud className="h-3.5 w-3.5" />
              {syncingPrices ? "Syncing..." : "Sync LiteLLM Prices"}
            </button>
          </div>
        )}
      </div>

      {tab === "segments" ? (
        <div className="rounded-2xl border border-slate-200 dark:border-[#1F2433] bg-white dark:bg-[#11131B] overflow-hidden">
          <div className="overflow-x-auto">
            <table className="w-full text-left text-xs">
              <thead className="bg-slate-50 dark:bg-[#0D0F16] text-slate-500 uppercase tracking-wider text-[11px]">
                <tr>
                  <th className="px-4 py-2.5">Account / Window</th>
                  <th className="px-4 py-2.5">Interval</th>
                  <th className="px-4 py-2.5">Delta %</th>
                  <th className="px-4 py-2.5">Local USD</th>
                  <th className="px-4 py-2.5">$/1%</th>
                  <th className="px-4 py-2.5">Status &amp; Reason</th>
                  <th className="px-4 py-2.5 text-right">Override</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-slate-200/70 dark:divide-[#1C202E]">
                {filteredSegments.length === 0 ? (
                  <tr>
                    <td colSpan={7} className="px-4 py-10 text-center text-slate-500">
                      No calibration segments match this filter yet.
                    </td>
                  </tr>
                ) : (
                  filteredSegments.slice(0, 100).map((s) => {
                    const eff = s.user_override ?? s.status;
                    return (
                      <tr key={s.segment_id} className="hover:bg-slate-50 dark:hover:bg-[#151824]">
                        <td className="px-4 py-2.5">
                          <div className="font-medium">{accountLabels[s.account_id] ?? s.account_id}</div>
                          <div className="text-[11px] text-slate-500">{windowTitle(s.window_key)}</div>
                        </td>
                        <td className="px-4 py-2.5 font-mono-num whitespace-nowrap text-slate-400">
                          {fmtDateTime(s.start_ts)} → {fmtDateTime(s.end_ts)}
                        </td>
                        <td className="px-4 py-2.5 font-mono-num">
                          {s.start_percent.toFixed(1)}% → {s.end_percent.toFixed(1)}%{" "}
                          <span className="text-slate-400">({s.delta_percent >= 0 ? "+" : ""}{s.delta_percent.toFixed(1)}%)</span>
                        </td>
                        <td className="px-4 py-2.5 font-mono-num">{fmtUsd(s.observed_cost_usd)}</td>
                        <td className="px-4 py-2.5 font-mono-num font-semibold text-rose-400">
                          {fmtUsd(s.usd_per_pct)}
                        </td>
                        <td className="px-4 py-2.5">
                          <span
                            className={`inline-block rounded-full border px-2 py-0.5 text-[10px] font-semibold uppercase ${STATUS_BADGE[eff]}`}
                          >
                            {eff.replace("_", " ")}
                            {s.user_override ? " (manual)" : ""}
                          </span>
                          <div className="mt-1 text-[11px] text-slate-500 max-w-xs">{s.status_reason}</div>
                        </td>
                        <td className="px-4 py-2.5 text-right whitespace-nowrap space-x-1">
                          <button
                            onClick={() => handleOverride(s.segment_id, "valid")}
                            className="rounded border border-emerald-500/30 px-2 py-0.5 text-[11px] text-emerald-400 hover:bg-emerald-500/15"
                          >
                            Valid
                          </button>
                          <button
                            onClick={() => handleOverride(s.segment_id, "user_excluded")}
                            className="rounded border border-rose-500/30 px-2 py-0.5 text-[11px] text-rose-400 hover:bg-rose-500/15"
                          >
                            Exclude
                          </button>
                          {s.user_override && (
                            <button
                              onClick={() => handleOverride(s.segment_id, null)}
                              className="rounded border border-slate-500/30 p-1 text-slate-400 hover:text-slate-200"
                              title="Reset override"
                            >
                              <RotateCcw className="h-3 w-3 inline" />
                            </button>
                          )}
                        </td>
                      </tr>
                    );
                  })
                )}
              </tbody>
            </table>
          </div>
        </div>
      ) : (
        <div className="space-y-4">
          {/* Add Override Form */}
          <form
            onSubmit={handleAddPricingOverride}
            className="rounded-2xl border border-slate-200 dark:border-[#1F2433] bg-white dark:bg-[#11131B] p-4 grid grid-cols-2 sm:grid-cols-8 gap-2 items-end text-xs"
          >
            <div className="col-span-2">
              <label className="text-slate-500 block mb-1">Model ID</label>
              <input
                value={modelId}
                onChange={(e) => setModelId(e.target.value)}
                placeholder="e.g. claude-opus-5-5"
                className="w-full rounded-lg border border-slate-200 dark:border-[#262C3D] bg-slate-50 dark:bg-[#0D0F16] px-2.5 py-1.5 font-mono-num"
              />
            </div>
            <div>
              <label className="text-slate-500 block mb-1">Provider</label>
              <select
                value={provider}
                onChange={(e) => setProvider(e.target.value)}
                className="w-full rounded-lg border border-slate-200 dark:border-[#262C3D] bg-slate-50 dark:bg-[#0D0F16] px-2 py-1.5"
              >
                <option value="anthropic">anthropic</option>
                <option value="openai">openai</option>
                <option value="google">google</option>
              </select>
            </div>
            <div>
              <label className="text-slate-500 block mb-1">In $/1M</label>
              <input value={inp} onChange={(e) => setInp(e.target.value)} className="w-full rounded-lg border border-slate-200 dark:border-[#262C3D] bg-slate-50 dark:bg-[#0D0F16] px-2 py-1.5 font-mono-num" />
            </div>
            <div>
              <label className="text-slate-500 block mb-1">Out $/1M</label>
              <input value={out} onChange={(e) => setOut(e.target.value)} className="w-full rounded-lg border border-slate-200 dark:border-[#262C3D] bg-slate-50 dark:bg-[#0D0F16] px-2 py-1.5 font-mono-num" />
            </div>
            <div>
              <label className="text-slate-500 block mb-1">CacheR</label>
              <input value={cr} onChange={(e) => setCr(e.target.value)} className="w-full rounded-lg border border-slate-200 dark:border-[#262C3D] bg-slate-50 dark:bg-[#0D0F16] px-2 py-1.5 font-mono-num" />
            </div>
            <div>
              <label className="text-slate-500 block mb-1">CacheW5m</label>
              <input value={cw5} onChange={(e) => setCw5(e.target.value)} className="w-full rounded-lg border border-slate-200 dark:border-[#262C3D] bg-slate-50 dark:bg-[#0D0F16] px-2 py-1.5 font-mono-num" />
            </div>
            <button
              type="submit"
              className="inline-flex items-center justify-center gap-1 rounded-lg bg-rose-600 px-3 py-1.5 font-medium text-white hover:bg-rose-500"
            >
              <Plus className="h-3.5 w-3.5" /> Override
            </button>
          </form>

          <div className="rounded-2xl border border-slate-200 dark:border-[#1F2433] bg-white dark:bg-[#11131B] overflow-hidden">
            <div className="overflow-x-auto max-h-[480px]">
              <table className="w-full text-left text-xs">
                <thead className="sticky top-0 bg-slate-50 dark:bg-[#0D0F16] text-slate-500 uppercase tracking-wider text-[11px]">
                  <tr>
                    <th className="px-4 py-2.5">Model</th>
                    <th className="px-4 py-2.5">Provider</th>
                    <th className="px-4 py-2.5">Input $/1M</th>
                    <th className="px-4 py-2.5">Output $/1M</th>
                    <th className="px-4 py-2.5">Cache Read</th>
                    <th className="px-4 py-2.5">Cache W5m / W1h</th>
                    <th className="px-4 py-2.5">Source</th>
                    <th className="px-4 py-2.5"></th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-slate-200/70 dark:divide-[#1C202E] font-mono-num">
                  {data.pricing.map((p) => (
                    <tr key={`${p.provider}-${p.model_id}`} className="hover:bg-slate-50 dark:hover:bg-[#151824]">
                      <td className="px-4 py-2 font-medium">{p.model_id}</td>
                      <td className="px-4 py-2 font-sans text-slate-500">{p.provider}</td>
                      <td className="px-4 py-2">{fmtUsd(p.rates.input_per_mtok, 3)}</td>
                      <td className="px-4 py-2">{fmtUsd(p.rates.output_per_mtok, 3)}</td>
                      <td className="px-4 py-2">{fmtUsd(p.rates.cache_read_per_mtok, 3)}</td>
                      <td className="px-4 py-2">
                        {fmtUsd(p.rates.cache_write_5m_per_mtok, 3)} / {fmtUsd(p.rates.cache_write_1h_per_mtok, 3)}
                      </td>
                      <td className="px-4 py-2">
                        <span
                          className={`rounded px-1.5 py-0.5 text-[10px] uppercase ${
                            p.source === "override"
                              ? "bg-rose-500/20 text-rose-300"
                              : "bg-slate-200/60 dark:bg-[#1A1E2B] text-slate-400"
                          }`}
                        >
                          {p.source}
                        </span>
                      </td>
                      <td className="px-4 py-2 text-right">
                        {p.source === "override" && (
                          <button
                            onClick={async () => {
                              await api.deletePricingOverride(p.model_id);
                              await onRefresh();
                            }}
                            className="text-slate-400 hover:text-rose-400"
                            title="Delete override"
                          >
                            <Trash2 className="h-3.5 w-3.5 inline" />
                          </button>
                        )}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
