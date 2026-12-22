import { useState } from "react";
import { Check, DollarSign, Edit3 } from "lucide-react";
import type { DashboardPayload } from "../types";
import { api, fmtTokens, fmtUsd, providerBadgeStyle } from "../api";

interface Props {
  data: DashboardPayload;
  onRefresh: () => Promise<void>;
}

export function RoiView({ data, onRefresh }: Props) {
  const [editingId, setEditingId] = useState<string | null>(null);
  const [priceDraft, setPriceDraft] = useState("");
  const [saving, setSaving] = useState(false);

  const totalCost = data.accounts.reduce((s, a) => s + (a.account.monthly_price_usd ?? 0), 0);
  const totalValue = data.accounts.reduce((s, a) => s + a.roi_30d.observed_api_value_usd, 0);
  const netSavings = totalValue - totalCost;
  const totalRoi = totalCost > 0 ? totalValue / totalCost : null;

  const savePrice = async (accountId: string) => {
    setSaving(true);
    try {
      const parsed = priceDraft.trim() === "" ? null : Number(priceDraft);
      await api.updateAccount(accountId, {
        monthly_price_usd: parsed !== null && !Number.isNaN(parsed) ? parsed : null,
      });
      setEditingId(null);
      await onRefresh();
    } finally {
      setSaving(false);
    }
  };

  return (
    <div className="space-y-6">
      {/* Portfolio ROI Summary */}
      <div className="grid grid-cols-1 sm:grid-cols-3 gap-4">
        <div className="rounded-2xl border border-slate-200 dark:border-[#1F2433] bg-white dark:bg-[#11131B] p-5">
          <div className="text-xs text-slate-500">Total Monthly Subscription Spend</div>
          <div className="mt-2 font-mono-num text-2xl font-bold">{fmtUsd(totalCost)}</div>
          <div className="mt-1 text-xs text-slate-500">Across {data.accounts.length} tracked account(s)</div>
        </div>
        <div className="rounded-2xl border border-slate-200 dark:border-[#1F2433] bg-white dark:bg-[#11131B] p-5">
          <div className="text-xs text-slate-500">30-Day API Equivalent Value</div>
          <div className="mt-2 font-mono-num text-2xl font-bold text-emerald-500 dark:text-emerald-400">
            {fmtUsd(totalValue)}
          </div>
          <div className="mt-1 text-xs text-slate-500">
            Net value vs API PAYG:{" "}
            <span className={`font-mono-num font-medium ${netSavings >= 0 ? "text-emerald-400" : "text-rose-400"}`}>
              {netSavings >= 0 ? "+" : ""}
              {fmtUsd(netSavings)}
            </span>
          </div>
        </div>
        <div className="rounded-2xl border border-rose-500/30 bg-white dark:bg-[#11131B] p-5 bm-glow">
          <div className="text-xs text-slate-500">Effective Portfolio Multiplier</div>
          <div className="mt-2 font-mono-num text-2xl font-bold text-rose-500 dark:text-rose-400">
            {totalRoi !== null ? `${totalRoi.toFixed(2)}x` : "—"}
          </div>
          <div className="mt-1 text-xs text-slate-500">
            {totalRoi !== null
              ? `You pay ${fmtUsd(1 / totalRoi, 2)} per $1.00 of API compute`
              : "Configure monthly prices below"}
          </div>
        </div>
      </div>

      {/* Per-Account ROI Breakdown */}
      <div className="space-y-4">
        {data.accounts.map(({ account, roi_30d }) => {
          const price = account.monthly_price_usd;
          const breakEven = roi_30d.break_even_progress_pct ?? 0;
          const isEditing = editingId === account.account_id;

          return (
            <div
              key={account.account_id}
              className="rounded-2xl border border-slate-200 dark:border-[#1F2433] bg-white dark:bg-[#11131B] p-5"
            >
              <div className="flex flex-wrap items-center justify-between gap-4">
                <div>
                  <div className="flex items-center gap-2">
                    <h3 className="text-base font-semibold">{account.display_label}</h3>
                    <span
                      className={`rounded-full border px-2 py-0.5 text-[10px] font-medium uppercase ${providerBadgeStyle(
                        account.provider,
                      )}`}
                    >
                      {account.provider}
                    </span>
                  </div>
                  <div className="mt-1 text-xs text-slate-500 font-mono-num">
                    {roi_30d.event_count.toLocaleString()} events · {fmtTokens(roi_30d.total_tokens)} tokens (last 30d)
                  </div>
                </div>

                <div className="flex items-center gap-4">
                  {isEditing ? (
                    <div className="flex items-center gap-2">
                      <div className="relative">
                        <DollarSign className="h-3.5 w-3.5 text-slate-400 absolute left-2.5 top-2" />
                        <input
                          type="number"
                          step="1"
                          value={priceDraft}
                          onChange={(e) => setPriceDraft(e.target.value)}
                          placeholder="200"
                          className="w-28 rounded-lg border border-rose-500 bg-slate-50 dark:bg-[#0D0F16] pl-7 pr-2 py-1 text-sm font-mono-num focus:outline-none"
                        />
                      </div>
                      <button
                        disabled={saving}
                        onClick={() => savePrice(account.account_id)}
                        className="inline-flex items-center gap-1 rounded-lg bg-rose-600 px-3 py-1 text-xs font-medium text-white hover:bg-rose-500"
                      >
                        <Check className="h-3.5 w-3.5" />
                        Save
                      </button>
                    </div>
                  ) : (
                    <button
                      onClick={() => {
                        setEditingId(account.account_id);
                        setPriceDraft(price !== null ? String(price) : "");
                      }}
                      className="inline-flex items-center gap-1.5 rounded-lg border border-slate-200 dark:border-[#242938] px-3 py-1.5 text-xs font-mono-num hover:border-rose-500/50 transition"
                    >
                      <Edit3 className="h-3.5 w-3.5 text-slate-400" />
                      {price !== null ? `${fmtUsd(price)}/mo` : "Set Plan Price"}
                    </button>
                  )}

                  <div className="text-right">
                    <div className="font-mono-num text-xl font-bold text-emerald-500 dark:text-emerald-400">
                      {roi_30d.roi_multiplier !== null ? `${roi_30d.roi_multiplier.toFixed(2)}x` : "—"}
                    </div>
                    <div className="text-[11px] text-slate-500">30d ROI</div>
                  </div>
                </div>
              </div>

              {/* Value vs Subscription bar */}
              <div className="mt-4 space-y-2">
                <div className="flex items-center justify-between text-xs font-mono-num">
                  <span>
                    API Value: <strong className="text-slate-900 dark:text-slate-100">{fmtUsd(roi_30d.observed_api_value_usd)}</strong>
                  </span>
                  <span className="text-slate-500">
                    Break-even: {price ? `${Math.min(999, breakEven).toFixed(0)}%` : "N/A"}
                  </span>
                </div>
                <div className="h-2.5 w-full rounded-full bg-slate-200 dark:bg-[#1B2030] overflow-hidden">
                  <div
                    className={`h-full rounded-full transition-all ${
                      breakEven >= 100 ? "bg-emerald-500" : "bg-rose-500"
                    }`}
                    style={{ width: `${Math.min(100, breakEven)}%` }}
                  />
                </div>
              </div>
            </div>
          );
        })}
      </div>
    </div>
  );
}
