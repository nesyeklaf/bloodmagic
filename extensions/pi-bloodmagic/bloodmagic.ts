// @bloodmagic-managed-pi-extension
// Non-blocking Pi / OMP extension for exact account & usage attribution in Bloodmagic.
// No package-specific type imports so it works identically in Pi and OMP runtimes.
// Strictly metadata-only: never logs prompts, responses, or raw auth tokens.

import { appendFileSync, existsSync, mkdirSync, readFileSync } from "node:fs";
import { createHash } from "node:crypto";
import { homedir } from "node:os";
import { join } from "node:path";

const BLOODMAGIC_PORT = Number(process.env.BLOODMAGIC_PORT || "47821");
const BLOODMAGIC_URL = `http://127.0.0.1:${BLOODMAGIC_PORT}/api/ingest/pi`;
const SPOOL_DIR = join(homedir(), ".bloodmagic", "spool");
const SPOOL_FILE = join(SPOOL_DIR, "pi-events.jsonl");
const PI_AUTH_FILE = join(homedir(), ".pi", "agent", "auth.json");
const CLAUDE_CREDS_FILE = join(homedir(), ".claude", ".credentials.json");
const POST_TIMEOUT_MS = 400;

interface AuthResolution {
  auth_kind: "subscription" | "api_key" | "unknown";
  account_seed: string | null;
}

function sha256Short(input: string): string {
  return createHash("sha256").update(input).digest("hex").slice(0, 20);
}

function readJsonSafe(path: string): Record<string, unknown> | null {
  try {
    if (!existsSync(path)) return null;
    return JSON.parse(readFileSync(path, "utf8")) as Record<string, unknown>;
  } catch {
    return null;
  }
}

function resolveActiveAuth(providerKey: string): AuthResolution {
  const auth = readJsonSafe(PI_AUTH_FILE);
  const entry = (auth?.[providerKey] as Record<string, unknown> | undefined) ?? null;

  if (entry) {
    const rawType = String(entry.type ?? "unknown").toLowerCase();
    if (rawType === "oauth") {
      // Exact account IDs where available (e.g. openai-codex.accountId matches ~/.codex/auth.json!)
      if (typeof entry.accountId === "string" && entry.accountId.length > 0) {
        return { auth_kind: "subscription", account_seed: entry.accountId };
      }
      if (typeof entry.projectId === "string" && entry.projectId.length > 0) {
        return { auth_kind: "subscription", account_seed: entry.projectId };
      }
      // For Anthropic OAuth, correlate with ~/.claude/.credentials.json if present
      if (providerKey.toLowerCase().includes("anthropic")) {
        const claudeCreds = readJsonSafe(CLAUDE_CREDS_FILE);
        const oauth = claudeCreds?.claudeAiOauth as Record<string, unknown> | undefined;
        if (typeof oauth?.accountUuid === "string" && oauth.accountUuid.length > 0) {
          const org = typeof oauth.organizationUuid === "string" ? oauth.organizationUuid : "";
          return {
            auth_kind: "subscription",
            account_seed: org ? `${oauth.accountUuid}:${org}` : oauth.accountUuid,
          };
        }
      }
      // Fallback: privacy-preserving hash of refresh token (never leaves raw token)
      const refresh = typeof entry.refresh === "string" ? entry.refresh : providerKey;
      return {
        auth_kind: "subscription",
        account_seed: `fp_${sha256Short(`bloodmagic:secret_fp:v1:${refresh}`)}`,
      };
    }

    if (rawType === "api_key" || rawType === "apikey" || rawType === "api-key") {
      const key = typeof entry.key === "string" ? entry.key : typeof entry.apiKey === "string" ? entry.apiKey : providerKey;
      return {
        auth_kind: "api_key",
        account_seed: `fp_${sha256Short(`bloodmagic:secret_fp:v1:${key}`)}`,
      };
    }
  }

  return { auth_kind: "unknown", account_seed: null };
}

function appendToSpool(record: Record<string, unknown>): void {
  try {
    mkdirSync(SPOOL_DIR, { recursive: true });
    appendFileSync(SPOOL_FILE, `${JSON.stringify(record)}\n`, "utf8");
  } catch {
    // Never disturb the active Pi session
  }
}

function postNonBlocking(record: Record<string, unknown>): void {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), POST_TIMEOUT_MS);
  fetch(BLOODMAGIC_URL, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(record),
    signal: controller.signal,
  })
    .catch(() => {
      // Daemon offline: spool file already guarantees durability
    })
    .finally(() => clearTimeout(timer));
}

export default function bloodmagicExtension(pi: any): void {
  let currentSessionId = `pi_${Date.now()}`;

  const syncSession = (ctx: any) => {
    try {
      const id = ctx?.sessionManager?.getSessionId?.();
      if (typeof id === "string" && id.length > 0) {
        currentSessionId = id;
      }
    } catch {
      // ignore
    }
  };

  const emitUsage = (msg: any, ctx: any) => {
    try {
      syncSession(ctx);
      if (!msg || typeof msg !== "object") return;
      const usage = msg.usage;
      if (!usage || typeof usage !== "object") return;

      const input = Number(usage.input ?? usage.input_tokens ?? 0);
      const output = Number(usage.output ?? usage.output_tokens ?? 0);
      const cacheRead = Number(usage.cacheRead ?? usage.cache_read_input_tokens ?? 0);
      const cacheWrite5m = Number(usage.cacheWrite ?? usage.cache_creation_input_tokens ?? 0);
      const cacheWrite1h = Number(usage.cacheWrite1h ?? 0);
      const reasoning = Number(usage.reasoning ?? usage.reasoning_output_tokens ?? 0);

      if (input + output + cacheRead + cacheWrite5m + cacheWrite1h <= 0) return;

      const provider = String(msg.provider ?? ctx?.model?.provider ?? "unknown");
      const model = String(msg.model ?? ctx?.model?.id ?? "unknown");
      const ts = typeof msg.timestamp === "number" ? msg.timestamp : Date.now();
      const auth = resolveActiveAuth(provider);

      const dedupBasis = `${currentSessionId}:${msg.id ?? ts}:${model}:${input}:${output}`;
      const record: Record<string, unknown> = {
        event_id: `evt_pi_${sha256Short(dedupBasis)}`,
        ts,
        session_id: currentSessionId,
        provider,
        auth_kind: auth.auth_kind,
        account_seed: auth.account_seed,
        model,
        input_tokens: input,
        output_tokens: output,
        cache_read_tokens: cacheRead,
        cache_write_5m_tokens: cacheWrite5m,
        cache_write_1h_tokens: cacheWrite1h,
        reasoning_tokens: reasoning,
      };

      appendToSpool(record);
      postNonBlocking(record);
    } catch {
      // Never block or crash Pi
    }
  };

  if (typeof pi?.on === "function") {
    pi.on("session_start", (_ev: any, ctx: any) => syncSession(ctx));
    pi.on("message_end", (ev: any, ctx: any) => emitUsage(ev?.message ?? ev, ctx));
    pi.on("turn_end", (ev: any, ctx: any) => {
      if (ev?.message) emitUsage(ev.message, ctx);
    });
  }
}
