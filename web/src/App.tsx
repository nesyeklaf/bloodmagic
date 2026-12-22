import { useCallback, useEffect, useState } from "react";
import {
  Activity,
  BarChart3,
  Coins,
  Droplet,
  Moon,
  Radio,
  RefreshCw,
  SlidersHorizontal,
  Sun,
  Users,
  X,
} from "lucide-react";
import type { DashboardPayload } from "./types";
import { api } from "./api";
import { OverviewView } from "./components/OverviewView";
import { AnalyticsView } from "./components/AnalyticsView";
import { RoiView } from "./components/RoiView";
import { AccountsView } from "./components/AccountsView";
import { InspectorView } from "./components/InspectorView";

type ViewId = "overview" | "analytics" | "roi" | "accounts" | "inspector";

export function App() {
  const [view, setView] = useState<ViewId>("overview");
  const [data, setData] = useState<DashboardPayload | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [sseLive, setSseLive] = useState(false);
  const [dark, setDark] = useState(true);

  const [focusAccount, setFocusAccount] = useState<string | null>(null);
  const [focusWindow, setFocusWindow] = useState<string | null>(null);

  // Manual Snapshot Modal state
  const [modalAccountId, setModalAccountId] = useState<string | null>(null);
  const [snapWindowKey, setSnapWindowKey] = useState("weekly_7d");
  const [snapUsedPct, setSnapUsedPct] = useState("");
  const [snapResetHours, setSnapResetHours] = useState("");

  useEffect(() => {
    document.documentElement.classList.toggle("dark", dark);
  }, [dark]);

  const loadDashboard = useCallback(async () => {
    try {
      const payload = await api.getDashboard();
      setData(payload);
      setError(null);
    } catch (e) {
      setError(String(e));
    }
  }, []);

  useEffect(() => {
    loadDashboard();
    const es = new EventSource("/api/events/stream");
    es.onopen = () => setSseLive(true);
    es.onerror = () => setSseLive(false);
    es.onmessage = () => {
      loadDashboard();
    };
    const interval = setInterval(loadDashboard, 30_000);
    return () => {
      es.close();
      clearInterval(interval);
    };
  }, [loadDashboard]);

  const handleScanAndPoll = async () => {
    setBusy(true);
    try {
      await api.triggerScan();
      await api.triggerPoll();
      await loadDashboard();
    } finally {
      setBusy(false);
    }
  };

  const handleManualSnapshotSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!modalAccountId) return;
    const pct = Number(snapUsedPct);
    if (Number.isNaN(pct) || pct < 0 || pct > 100) return;
    const hrs = snapResetHours.trim() ? Number(snapResetHours) : null;
    await api.addManualSnapshot({
      account_id: modalAccountId,
      window_key: snapWindowKey.trim() || "weekly_7d",
      window_minutes: snapWindowKey.includes("5h") ? 300 : snapWindowKey.includes("24h") ? 1440 : 10080,
      used_percent: pct,
      resets_at: hrs !== null && !Number.isNaN(hrs) ? Date.now() + hrs * 3600_000 : null,
    });
    setModalAccountId(null);
    setSnapUsedPct("");
    setSnapResetHours("");
    await loadDashboard();
  };

  const navItems: { id: ViewId; label: string; icon: React.ReactNode }[] = [
    { id: "overview", label: "Command Overview", icon: <Activity className="h-4 w-4" /> },
    { id: "analytics", label: "Value & Nerf Analytics", icon: <BarChart3 className="h-4 w-4" /> },
    { id: "roi", label: "Subscription ROI", icon: <Coins className="h-4 w-4" /> },
    { id: "accounts", label: "Accounts & Sources", icon: <Users className="h-4 w-4" /> },
    { id: "inspector", label: "Inspector & Pricing", icon: <SlidersHorizontal className="h-4 w-4" /> },
  ];

  return (
    <div className="min-h-screen bg-slate-50 text-slate-900 dark:bg-[#090A0E] dark:text-[#E6E9F0] flex flex-col">
      {/* Top Header */}
      <header className="sticky top-0 z-30 border-b border-slate-200 dark:border-[#1B1F2C] bg-white/85 dark:bg-[#0B0D13]/90 backdrop-blur-md">
        <div className="mx-auto max-w-7xl px-4 sm:px-6 h-14 flex items-center justify-between gap-4">
          <div className="flex items-center gap-2.5">
            <div className="h-8 w-8 rounded-xl bg-gradient-to-br from-rose-600 to-rose-900 flex items-center justify-center shadow-lg shadow-rose-900/40">
              <Droplet className="h-4 w-4 text-white fill-white/30" />
            </div>
            <div>
              <div className="text-sm font-bold tracking-tight flex items-center gap-2">
                BLOODMAGIC
                <span className="rounded bg-rose-500/15 border border-rose-500/30 px-1.5 py-0.5 text-[10px] font-mono-num text-rose-400">
                  v0.1
                </span>
              </div>
              <div className="text-[11px] text-slate-500 hidden sm:block">
                Subscription Quota Value &amp; Nerf Observatory
              </div>
            </div>
          </div>

          <div className="flex items-center gap-2.5">
            <span
              className={`hidden md:inline-flex items-center gap-1.5 rounded-full border px-2.5 py-1 text-[11px] font-mono-num ${
                sseLive
                  ? "border-emerald-500/30 bg-emerald-500/10 text-emerald-400"
                  : "border-slate-300 dark:border-[#242938] text-slate-500"
              }`}
            >
              <Radio className={`h-3 w-3 ${sseLive ? "animate-pulse" : ""}`} />
              {sseLive ? "LIVE" : "POLLING"}
            </span>

            <button
              disabled={busy}
              onClick={handleScanAndPoll}
              className="inline-flex items-center gap-1.5 rounded-lg bg-rose-600 px-3 py-1.5 text-xs font-medium text-white hover:bg-rose-500 transition disabled:opacity-50"
            >
              <RefreshCw className={`h-3.5 w-3.5 ${busy ? "animate-spin" : ""}`} />
              Scan &amp; Poll
            </button>

            <button
              onClick={() => setDark((d) => !d)}
              className="rounded-lg border border-slate-200 dark:border-[#242938] p-2 text-slate-500 hover:text-rose-400 transition"
              title="Toggle Dark / Light Mode"
            >
              {dark ? <Sun className="h-4 w-4" /> : <Moon className="h-4 w-4" />}
            </button>
          </div>
        </div>

        {/* Navigation Tabs */}
        <div className="mx-auto max-w-7xl px-4 sm:px-6 flex items-center gap-1 overflow-x-auto">
          {navItems.map((item) => {
            const active = view === item.id;
            return (
              <button
                key={item.id}
                onClick={() => setView(item.id)}
                className={`inline-flex items-center gap-2 border-b-2 px-3.5 py-2.5 text-xs font-medium whitespace-nowrap transition ${
                  active
                    ? "border-rose-500 text-rose-500 dark:text-rose-400"
                    : "border-transparent text-slate-500 hover:text-slate-900 dark:hover:text-slate-200"
                }`}
              >
                {item.icon}
                {item.label}
              </button>
            );
          })}
        </div>
      </header>

      {/* Main Content */}
      <main className="mx-auto w-full max-w-7xl flex-1 px-4 sm:px-6 py-6">
        {error && (
          <div className="mb-4 rounded-xl border border-rose-500/40 bg-rose-950/30 p-3 text-xs text-rose-300">
            Daemon connection error: {error}
          </div>
        )}

        {!data ? (
          <div className="py-24 text-center text-sm text-slate-500 font-mono-num">
            Connecting to local Bloodmagic daemon...
          </div>
        ) : (
          <>
            {view === "overview" && (
              <OverviewView
                data={data}
                onOpenManualSnapshot={(accId, winKey) => {
                  setModalAccountId(accId);
                  if (winKey) setSnapWindowKey(winKey);
                }}
                onInspectWindow={(accId, winKey) => {
                  setFocusAccount(accId);
                  setFocusWindow(winKey);
                  setView("analytics");
                }}
              />
            )}
            {view === "analytics" && (
              <AnalyticsView
                data={data}
                initialAccountId={focusAccount}
                initialWindowKey={focusWindow}
              />
            )}
            {view === "roi" && <RoiView data={data} onRefresh={loadDashboard} />}
            {view === "accounts" && (
              <AccountsView
                data={data}
                onRefresh={loadDashboard}
                onScan={async () => {
                  setBusy(true);
                  try {
                    await api.triggerScan();
                    await loadDashboard();
                  } finally {
                    setBusy(false);
                  }
                }}
                onPoll={async () => {
                  setBusy(true);
                  try {
                    await api.triggerPoll();
                    await loadDashboard();
                  } finally {
                    setBusy(false);
                  }
                }}
                busy={busy}
              />
            )}
            {view === "inspector" && <InspectorView data={data} onRefresh={loadDashboard} />}
          </>
        )}
      </main>

      {/* Manual Quota Snapshot Modal */}
      {modalAccountId && (
        <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/65 backdrop-blur-sm p-4">
          <form
            onSubmit={handleManualSnapshotSubmit}
            className="w-full max-w-md rounded-2xl border border-slate-200 dark:border-[#242938] bg-white dark:bg-[#11131B] p-5 space-y-4 shadow-2xl"
          >
            <div className="flex items-center justify-between">
              <h3 className="text-sm font-semibold">Record Manual Quota Snapshot</h3>
              <button type="button" onClick={() => setModalAccountId(null)} className="text-slate-400 hover:text-slate-200">
                <X className="h-4 w-4" />
              </button>
            </div>
            <div className="space-y-3 text-xs">
              <div>
                <label className="text-slate-500 block mb-1">Quota Window Key</label>
                <input
                  value={snapWindowKey}
                  onChange={(e) => setSnapWindowKey(e.target.value)}
                  placeholder="weekly_7d / session_5h / google_gemini_3_pro"
                  className="w-full rounded-lg border border-slate-200 dark:border-[#262C3D] bg-slate-50 dark:bg-[#0D0F16] px-3 py-2 font-mono-num"
                />
              </div>
              <div>
                <label className="text-slate-500 block mb-1">Used Percent (0 – 100)</label>
                <input
                  type="number"
                  step="0.1"
                  min="0"
                  max="100"
                  required
                  value={snapUsedPct}
                  onChange={(e) => setSnapUsedPct(e.target.value)}
                  placeholder="e.g. 42.5"
                  className="w-full rounded-lg border border-slate-200 dark:border-[#262C3D] bg-slate-50 dark:bg-[#0D0F16] px-3 py-2 font-mono-num"
                />
              </div>
              <div>
                <label className="text-slate-500 block mb-1">Resets in (hours, optional)</label>
                <input
                  type="number"
                  step="0.5"
                  value={snapResetHours}
                  onChange={(e) => setSnapResetHours(e.target.value)}
                  placeholder="e.g. 96"
                  className="w-full rounded-lg border border-slate-200 dark:border-[#262C3D] bg-slate-50 dark:bg-[#0D0F16] px-3 py-2 font-mono-num"
                />
              </div>
            </div>
            <div className="flex justify-end gap-2">
              <button
                type="button"
                onClick={() => setModalAccountId(null)}
                className="rounded-lg border border-slate-200 dark:border-[#242938] px-3 py-1.5 text-xs"
              >
                Cancel
              </button>
              <button
                type="submit"
                className="rounded-lg bg-rose-600 px-4 py-1.5 text-xs font-medium text-white hover:bg-rose-500"
              >
                Save Snapshot
              </button>
            </div>
          </form>
        </div>
      )}
    </div>
  );
}
