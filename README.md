# Bloodmagic

**Cross-agent AI subscription value & nerf observatory** — built for **Windows & Linux**, **Single-Device-first** with a **Sync-ready SQLite core**, native **Multi-Account** separation, and first-class support for **Pi Coding Agent**, **Claude Code**, **Codex CLI**, and **Gemini CLI / Antigravity**.

## What Bloodmagic Measures

- **Real API value per 1% quota (`$/1%`)**: Calibrated via macro-segmenting + MAD outlier rejection + deterministic **90% bootstrap confidence interval**, shown side-by-side with the raw window total.
- **External / Unattributed Isolation**: Usage from web, mobile, or another machine is visibly split out (`external_unattributed`) and excluded from your `$/1%` calibration.
- **Nerf Detection**: Compares each cycle's calibrated 90% CI against your rolling 4-cycle baseline using **frozen per-event API price snapshots** (so provider API price cuts never trigger false nerfs) and flags model-mix / cache-ratio confounders.
- **Subscription ROI**: Compares monthly subscription spend against 30-day API-equivalent compute value (`7.1x ROI`, break-even progress).
- **Exact Pi Attribution**: Ships with a non-blocking, zero-dependency Pi/OMP extension (`bloodmagic install-pi`) that separates subscriptions from API keys and tracks account switches deterministically without ever logging prompts or raw tokens.

## Quick Start

### 1. Build the Frontend & Single Rust Binary

```bash
cd web && pnpm install && pnpm build
cd .. && cargo build --release
```

The resulting single binary is at `target/release/bloodmagic` (or `bloodmagic.exe` on Windows) with the entire React dashboard embedded inside.

### 2. Install the Pi Coding Agent Extension (Optional, Recommended)

```bash
./target/release/bloodmagic install-pi
```

Installs `~/.pi/agent/extensions/bloodmagic.ts`. It writes metadata-only events to `~/.bloodmagic/spool/pi-events.jsonl` and pushes live pings to the local daemon without blocking Pi turns.

### 3. Run Bloodmagic

```bash
# Headless daemon + Web Dashboard (opens browser)
./target/release/bloodmagic serve --open

# Or with native Windows / Linux system tray icon
./target/release/bloodmagic tray

# One-shot CLI status report
./target/release/bloodmagic status

# Install background autostart (systemd user unit on Linux / Startup launcher on Windows)
./target/release/bloodmagic install-service
```

## Workspace Layout

- `crates/bm-core` — Sync-ready domain model, pricing catalog with event-freeze, calibration & 90% CI bootstrap, nerf detection, ROI math
- `crates/bm-storage` — Embedded SQLite (WAL) schema, migrations, deduplicating inserts, incremental file cursors
- `crates/bm-ingest` — Local read-only account resolver + incremental parsers for Pi spool/sessions, Claude Code, Codex CLI (with embedded `rate_limits`), and Gemini/Antigravity
- `crates/bm-quota` — Read-only OAuth quota pollers for Anthropic, OpenAI/Codex, and Google Cloud Code/Antigravity + LiteLLM pricing sync
- `crates/bm-daemon` — Single `bloodmagic` binary (Axum HTTP+SSE API, embedded React UI, Windows/Linux system tray, CLI)
- `web/` — Dark-first Obsidian/Crimson Observability Dashboard (React 19 + TypeScript + Vite + Tailwind CSS v4)
- `extensions/pi-bloodmagic/` — Non-blocking Pi / OMP extension
