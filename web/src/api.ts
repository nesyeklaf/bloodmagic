import type { AuthKind, DashboardPayload, SegmentStatus } from "./types";

async function jsonFetch<T>(url: string, init?: RequestInit): Promise<T> {
  const res = await fetch(url, {
    headers: { "content-type": "application/json", ...(init?.headers ?? {}) },
    ...init,
  });
  if (!res.ok) {
    const text = await res.text().catch(() => "");
    throw new Error(text || `HTTP ${res.status}`);
  }
  return res.json() as Promise<T>;
}

export const api = {
  getDashboard: () => jsonFetch<DashboardPayload>("/api/dashboard"),

  updateAccount: (
    accountId: string,
    body: {
      display_label?: string;
      plan_tier?: string;
      monthly_price_usd?: number | null;
      auth_kind?: AuthKind;
    },
  ) =>
    jsonFetch<{ ok: boolean }>(`/api/accounts/${encodeURIComponent(accountId)}`, {
      method: "PATCH",
      body: JSON.stringify(body),
    }),

  setSegmentOverride: (segmentId: string, status: SegmentStatus | null) =>
    jsonFetch<{ ok: boolean }>(`/api/segments/${encodeURIComponent(segmentId)}/override`, {
      method: "POST",
      body: JSON.stringify({ status }),
    }),

  addManualSnapshot: (body: {
    account_id: string;
    window_key: string;
    window_minutes?: number | null;
    used_percent: number;
    resets_at?: number | null;
    credits_balance?: number | null;
  }) =>
    jsonFetch<{ ok: boolean; snapshot_id: string }>("/api/snapshots/manual", {
      method: "POST",
      body: JSON.stringify(body),
    }),

  upsertPricingOverride: (body: {
    model_id: string;
    provider: string;
    input_per_mtok: number;
    output_per_mtok: number;
    cache_read_per_mtok: number;
    cache_write_5m_per_mtok: number;
    cache_write_1h_per_mtok: number;
  }) =>
    jsonFetch<{ ok: boolean }>("/api/pricing/override", {
      method: "POST",
      body: JSON.stringify(body),
    }),

  deletePricingOverride: (modelId: string) =>
    jsonFetch<{ ok: boolean }>(`/api/pricing/override/${encodeURIComponent(modelId)}`, {
      method: "DELETE",
    }),

  syncPricing: () =>
    jsonFetch<{ ok: boolean; imported: number }>("/api/pricing/sync", { method: "POST" }),

  triggerScan: () => jsonFetch<Record<string, unknown>>("/api/actions/scan", { method: "POST" }),

  triggerPoll: () => jsonFetch<Record<string, unknown>>("/api/actions/poll", { method: "POST" }),
};

export function fmtUsd(v: number | null | undefined, digits = 2): string {
  if (v === null || v === undefined || Number.isNaN(v)) return "—";
  return `$${v.toLocaleString("en-US", { minimumFractionDigits: digits, maximumFractionDigits: digits })}`;
}

export function fmtTokens(v: number | null | undefined): string {
  if (v === null || v === undefined || Number.isNaN(v)) return "—";
  if (v >= 1_000_000_000) return `${(v / 1_000_000_000).toFixed(2)}B`;
  if (v >= 1_000_000) return `${(v / 1_000_000).toFixed(2)}M`;
  if (v >= 1_000) return `${(v / 1_000).toFixed(1)}k`;
  return Math.round(v).toString();
}

export function fmtDuration(ms: number | null | undefined): string {
  if (ms === null || ms === undefined || ms <= 0) return "now";
  const mins = Math.floor(ms / 60_000);
  const days = Math.floor(mins / 1440);
  const hours = Math.floor((mins % 1440) / 60);
  const remMins = mins % 60;
  if (days > 0) return `${days}d ${hours}h`;
  if (hours > 0) return `${hours}h ${remMins}m`;
  return `${remMins}m`;
}

export function fmtShortDate(ts: number): string {
  return new Date(ts).toLocaleDateString("en-US", { month: "short", day: "numeric" });
}

export function fmtDateTime(ts: number): string {
  return new Date(ts).toLocaleString("en-US", {
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });
}

export function providerBadgeStyle(provider: string): string {
  switch (provider) {
    case "anthropic":
      return "bg-amber-500/15 text-amber-400 border-amber-500/30";
    case "openai":
      return "bg-emerald-500/15 text-emerald-400 border-emerald-500/30";
    case "google":
      return "bg-sky-500/15 text-sky-400 border-sky-500/30";
    default:
      return "bg-slate-500/15 text-slate-400 border-slate-500/30";
  }
}

export function windowTitle(key: string): string {
  const map: Record<string, string> = {
    session_5h: "5h Session",
    weekly_7d: "Weekly (7d)",
    weekly_sonnet: "Weekly Sonnet",
    weekly_opus: "Weekly Opus",
    codex_weekly_7d: "Codex Weekly (7d)",
    codex_session_5h: "Codex 5h Session",
    ag_gemini_weekly: "Gemini Weekly (7d)",
    ag_gemini_5h: "Gemini 5h Session",
    ag_3p_weekly: "Claude/GPT (3P) Weekly (7d)",
    ag_3p_5h: "Claude/GPT (3P) 5h Session",
  };
  return map[key] ?? key.replace(/_/g, " ");
}
