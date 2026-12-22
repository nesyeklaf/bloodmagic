import { useState } from "react";
import { Check, CheckCircle2, Edit3, RefreshCw, Terminal, XCircle } from "lucide-react";
import type { AuthKind, DashboardPayload } from "../types";
import { api, fmtDateTime, providerBadgeStyle } from "../api";

interface Props {
  data: DashboardPayload;
  onRefresh: () => Promise<void>;
  onScan: () => Promise<void>;
  onPoll: () => Promise<void>;
  busy: boolean;
}

export function AccountsView({ data, onRefresh, onScan, onPoll, busy }: Props) {
  const [editingId, setEditingId] = useState<string | null>(null);
  const [label, setLabel] = useState("");
  const [tier, setTier] = useState("");
  const [authKind, setAuthKind] = useState<AuthKind>("subscription");

  const startEdit = (acc: DashboardPayload["accounts"][number]["account"]) => {
    setEditingId(acc.account_id);
    setLabel(acc.display_label);
    setTier(acc.plan_tier ?? "");
    setAuthKind(acc.auth_kind);
  };

  const saveEdit = async (accountId: string) => {
    await api.updateAccount(accountId, {
      display_label: label.trim() || undefined,
      plan_tier: tier.trim() || undefined,
      auth_kind: authKind,
    });
    setEditingId(null);
    await onRefresh();
  };

  return (
    <div className="space-y-6">
      {/* Actions Bar */}
      <div className="flex flex-wrap items-center justify-between gap-3 rounded-2xl border border-slate-200 dark:border-[#1F2433] bg-white dark:bg-[#11131B] p-4">
        <div>
          <h3 className="text-sm font-semibold">Local Sources &amp; Live Quota Pollers</h3>
          <p className="text-xs text-slate-500">
            Strictly read-only credential discovery. Raw tokens never leave memory or touch SQLite.
          </p>
        </div>
        <div className="flex items-center gap-2">
          <button
            disabled={busy}
            onClick={onScan}
            className="inline-flex items-center gap-1.5 rounded-lg border border-slate-200 dark:border-[#252B3C] px-3 py-1.5 text-xs font-medium hover:border-rose-500/50 transition disabled:opacity-50"
          >
            <RefreshCw className={`h-3.5 w-3.5 ${busy ? "animate-spin" : ""}`} />
            Scan Logs Now
          </button>
          <button
            disabled={busy}
            onClick={onPoll}
            className="inline-flex items-center gap-1.5 rounded-lg bg-rose-600 px-3 py-1.5 text-xs font-medium text-white hover:bg-rose-500 transition disabled:opacity-50"
          >
            <RefreshCw className={`h-3.5 w-3.5 ${busy ? "animate-spin" : ""}`} />
            Poll Quotas Now
          </button>
        </div>
      </div>

      {/* Provider Poller Health */}
      <div className="grid grid-cols-1 md:grid-cols-3 gap-4">
        {data.poller_health.map((h) => (
          <div
            key={h.provider}
            className="rounded-2xl border border-slate-200 dark:border-[#1F2433] bg-white dark:bg-[#11131B] p-4 space-y-2"
          >
            <div className="flex items-center justify-between">
              <span
                className={`rounded-full border px-2 py-0.5 text-[11px] font-semibold uppercase ${providerBadgeStyle(
                  h.provider,
                )}`}
              >
                {h.provider}
              </span>
              <span
                className={`text-xs font-mono-num font-medium ${
                  h.status === "ok"
                    ? "text-emerald-400"
                    : h.status === "no_credentials"
                      ? "text-slate-400"
                      : "text-amber-400"
                }`}
              >
                {h.status}
              </span>
            </div>
            <p className="text-xs text-slate-600 dark:text-slate-300">{h.message}</p>
            <div className="text-[11px] text-slate-500 font-mono-num">
              {h.last_attempt_at ? `Last check: ${fmtDateTime(h.last_attempt_at)}` : "Not polled yet"}
            </div>
          </div>
        ))}
      </div>

      {/* Local Log Sources + Pi Extension Install Hint */}
      <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
        {data.sources.map((src) => (
          <div
            key={src.name}
            className="rounded-xl border border-slate-200 dark:border-[#1F2433] bg-white dark:bg-[#11131B] p-4 flex items-start gap-3"
          >
            {src.detected ? (
              <CheckCircle2 className="h-4 w-4 text-emerald-400 shrink-0 mt-0.5" />
            ) : (
              <XCircle className="h-4 w-4 text-slate-500 shrink-0 mt-0.5" />
            )}
            <div className="min-w-0">
              <div className="text-sm font-medium">{src.name}</div>
              <div className="text-xs text-slate-500 truncate font-mono-num">{src.path}</div>
              <div className="mt-1 text-xs text-slate-400">{src.detail}</div>
            </div>
          </div>
        ))}
      </div>

      {/* Pi Extension Quick-Install Banner */}
      <div className="rounded-xl border border-slate-200 dark:border-[#232838] bg-slate-50 dark:bg-[#0D0F16] p-4 flex flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-2.5 text-xs">
          <Terminal className="h-4 w-4 text-rose-400 shrink-0" />
          <span>
            Install or update the non-blocking Pi Coding Agent extension for exact subscription/API-key attribution:
          </span>
        </div>
        <code className="rounded-md bg-slate-900 text-rose-300 px-3 py-1 text-xs font-mono-num">
          bloodmagic install-pi
        </code>
      </div>

      {/* Multi-Account Attribution Table */}
      <div className="rounded-2xl border border-slate-200 dark:border-[#1F2433] bg-white dark:bg-[#11131B] overflow-hidden">
        <div className="px-5 py-3.5 border-b border-slate-200 dark:border-[#1F2433]">
          <h3 className="text-sm font-semibold">Discovered Accounts &amp; Subscription Attribution</h3>
        </div>
        <div className="divide-y divide-slate-200/70 dark:divide-[#1C202E]">
          {data.accounts.map(({ account }) => {
            const isEd = editingId === account.account_id;
            return (
              <div key={account.account_id} className="p-4 flex flex-wrap items-center justify-between gap-4">
                <div className="space-y-1">
                  {isEd ? (
                    <div className="flex flex-wrap items-center gap-2">
                      <input
                        value={label}
                        onChange={(e) => setLabel(e.target.value)}
                        placeholder="Display label"
                        className="rounded-lg border border-rose-500 bg-slate-50 dark:bg-[#0D0F16] px-2.5 py-1 text-xs"
                      />
                      <input
                        value={tier}
                        onChange={(e) => setTier(e.target.value)}
                        placeholder="Plan tier (e.g. max_20x)"
                        className="rounded-lg border border-slate-300 dark:border-[#262C3D] bg-slate-50 dark:bg-[#0D0F16] px-2.5 py-1 text-xs font-mono-num"
                      />
                      <select
                        value={authKind}
                        onChange={(e) => setAuthKind(e.target.value as AuthKind)}
                        className="rounded-lg border border-slate-300 dark:border-[#262C3D] bg-slate-50 dark:bg-[#0D0F16] px-2.5 py-1 text-xs"
                      >
                        <option value="subscription">Subscription</option>
                        <option value="api_key">API Key</option>
                        <option value="enterprise">Enterprise</option>
                        <option value="unknown">Unknown</option>
                      </select>
                      <button
                        onClick={() => saveEdit(account.account_id)}
                        className="inline-flex items-center gap-1 rounded-lg bg-rose-600 px-2.5 py-1 text-xs text-white hover:bg-rose-500"
                      >
                        <Check className="h-3.5 w-3.5" /> Save
                      </button>
                    </div>
                  ) : (
                    <div className="flex items-center gap-2 flex-wrap">
                      <span className="font-semibold text-sm">{account.display_label}</span>
                      <span
                        className={`rounded-full border px-2 py-0.5 text-[10px] font-semibold uppercase ${providerBadgeStyle(
                          account.provider,
                        )}`}
                      >
                        {account.provider}
                      </span>
                      <span className="rounded-md bg-slate-100 dark:bg-[#1A1E2B] px-2 py-0.5 text-[11px] font-mono-num text-slate-500">
                        {account.auth_kind}
                      </span>
                      {account.plan_tier && (
                        <span className="text-xs font-mono-num text-slate-400">{account.plan_tier}</span>
                      )}
                    </div>
                  )}
                  <div className="text-[11px] text-slate-500 font-mono-num">
                    ID: {account.account_id} · Source: {account.source_hint} · Last seen:{" "}
                    {fmtDateTime(account.last_seen_at)}
                  </div>
                </div>

                {!isEd && (
                  <button
                    onClick={() => startEdit(account)}
                    className="inline-flex items-center gap-1 rounded-lg border border-slate-200 dark:border-[#242938] px-2.5 py-1 text-xs hover:border-rose-500/50"
                  >
                    <Edit3 className="h-3.5 w-3.5" /> Edit
                  </button>
                )}
              </div>
            );
          })}
        </div>
      </div>
    </div>
  );
}
