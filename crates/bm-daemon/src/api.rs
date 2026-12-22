use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Path as AxumPath, State};
use axum::http::{header, StatusCode, Uri};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post};
use axum::{Json, Router};
use bm_core::{
    deterministic_snapshot_id, AuthKind, ModelPricing, PricingRates, Provider, QuotaSnapshot,
    QuotaSource, SegmentStatus,
};
use bm_ingest::account_resolver::discover_local_accounts;
use bm_ingest::pi_spool::{ingest_pi_event_payload, PiSpoolEvent};
use rust_embed::Embed;
use serde::Deserialize;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::StreamExt;
use tower_http::cors::{Any, CorsLayer};

use crate::state::AppState;

#[derive(Embed)]
#[folder = "../../web/dist"]
struct WebAssets;

pub fn build_router(state: Arc<AppState>) -> Router {
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    Router::new()
        .route("/api/health", get(health))
        .route("/api/dashboard", get(get_dashboard))
        .route("/api/events/stream", get(sse_stream))
        .route("/api/ingest/pi", post(ingest_pi))
        .route("/api/accounts/{id}", patch(update_account))
        .route("/api/segments/{id}/override", post(set_segment_override))
        .route("/api/snapshots/manual", post(add_manual_snapshot))
        .route("/api/pricing/override", post(upsert_pricing_override))
        .route("/api/pricing/override/{model_id}", delete(delete_pricing_override))
        .route("/api/pricing/sync", post(sync_pricing))
        .route("/api/actions/scan", post(trigger_scan))
        .route("/api/actions/poll", post(trigger_poll))
        .fallback(serve_embedded_ui)
        .layer(cors)
        .with_state(state)
}

async fn health(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let (events, snaps, accounts) = state.storage.stats_summary().unwrap_or((0, 0, 0));
    Json(serde_json::json!({
        "ok": true,
        "device_id": state.device_id,
        "events": events,
        "snapshots": snaps,
        "accounts": accounts
    }))
}

async fn get_dashboard(State(state): State<Arc<AppState>>) -> Response {
    match state.build_dashboard() {
        Ok(payload) => Json(payload).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn sse_stream(
    State(state): State<Arc<AppState>>,
) -> Sse<impl tokio_stream::Stream<Item = Result<Event, Infallible>>> {
    let rx = state.updates_tx.subscribe();
    let stream = BroadcastStream::new(rx).filter_map(|msg| match msg {
        Ok(kind) => Some(Ok(Event::default().data(kind))),
        Err(_) => None,
    });
    Sse::new(stream).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(20))
            .text("ping"),
    )
}

async fn ingest_pi(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<PiSpoolEvent>,
) -> Response {
    let accounts = discover_local_accounts(&state.paths);
    let pricing = state.pricing.read().unwrap().clone();
    match ingest_pi_event_payload(&state.storage, &pricing, &state.device_id, &accounts, &payload) {
        Ok((ev, snap)) => {
            if ev + snap > 0 {
                state.notify_update("pi_live");
            }
            Json(serde_json::json!({ "ok": true, "events": ev, "snapshots": snap })).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct UpdateAccountBody {
    display_label: Option<String>,
    plan_tier: Option<String>,
    monthly_price_usd: Option<f64>,
    auth_kind: Option<AuthKind>,
}

async fn update_account(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<UpdateAccountBody>,
) -> Response {
    match state.storage.update_account_user_fields(
        &id,
        body.display_label.as_deref(),
        body.plan_tier.as_deref(),
        body.monthly_price_usd,
        body.auth_kind,
    ) {
        Ok(updated) => {
            state.notify_update("account");
            Json(serde_json::json!({ "ok": updated })).into_response()
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct SegmentOverrideBody {
    status: Option<SegmentStatus>,
}

async fn set_segment_override(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<SegmentOverrideBody>,
) -> Response {
    match state.storage.set_segment_override(&id, body.status) {
        Ok(()) => {
            state.notify_update("override");
            Json(serde_json::json!({ "ok": true })).into_response()
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct ManualSnapshotBody {
    account_id: String,
    window_key: String,
    window_minutes: Option<i64>,
    used_percent: f64,
    resets_at: Option<i64>,
    credits_balance: Option<f64>,
}

async fn add_manual_snapshot(
    State(state): State<Arc<AppState>>,
    Json(body): Json<ManualSnapshotBody>,
) -> Response {
    let accounts = state.storage.list_accounts().unwrap_or_default();
    let provider = accounts
        .iter()
        .find(|a| a.account_id == body.account_id)
        .map(|a| a.provider)
        .unwrap_or(Provider::Other);
    let now = chrono::Utc::now().timestamp_millis();
    let snap_id = deterministic_snapshot_id(&body.account_id, &body.window_key, QuotaSource::Manual, now);

    let snap = QuotaSnapshot {
        snapshot_id: snap_id.clone(),
        account_id: body.account_id,
        device_id: state.device_id.clone(),
        provider,
        window_key: body.window_key,
        window_minutes: body.window_minutes,
        used_percent: body.used_percent.clamp(0.0, 100.0),
        credits_balance: body.credits_balance,
        resets_at: body.resets_at,
        source: QuotaSource::Manual,
        captured_at: now,
    };

    match state.storage.insert_quota_snapshots(&[snap]) {
        Ok(_) => {
            state.notify_update("manual_snapshot");
            Json(serde_json::json!({ "ok": true, "snapshot_id": snap_id })).into_response()
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct PricingOverrideBody {
    model_id: String,
    provider: String,
    input_per_mtok: f64,
    output_per_mtok: f64,
    cache_read_per_mtok: f64,
    cache_write_5m_per_mtok: f64,
    cache_write_1h_per_mtok: f64,
}

async fn upsert_pricing_override(
    State(state): State<Arc<AppState>>,
    Json(body): Json<PricingOverrideBody>,
) -> Response {
    let entry = ModelPricing {
        model_id: body.model_id,
        provider: body.provider,
        rates: PricingRates {
            input_per_mtok: body.input_per_mtok,
            output_per_mtok: body.output_per_mtok,
            cache_read_per_mtok: body.cache_read_per_mtok,
            cache_write_5m_per_mtok: body.cache_write_5m_per_mtok,
            cache_write_1h_per_mtok: body.cache_write_1h_per_mtok,
        },
        source: "override".to_string(),
        updated_at: chrono::Utc::now().timestamp_millis(),
    };
    if let Err(e) = state.storage.upsert_pricing_override(&entry) {
        return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response();
    }
    let _ = state.reload_pricing();
    state.notify_update("pricing");
    Json(serde_json::json!({ "ok": true })).into_response()
}

async fn delete_pricing_override(
    State(state): State<Arc<AppState>>,
    AxumPath(model_id): AxumPath<String>,
) -> Response {
    if let Err(e) = state.storage.delete_pricing_override(&model_id) {
        return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response();
    }
    let _ = state.reload_pricing();
    state.notify_update("pricing");
    Json(serde_json::json!({ "ok": true })).into_response()
}

async fn sync_pricing(State(state): State<Arc<AppState>>) -> Response {
    match state.poller.refresh_pricing_catalog(&state.storage).await {
        Ok(imported) => {
            let _ = state.reload_pricing();
            state.notify_update("pricing");
            Json(serde_json::json!({ "ok": true, "imported": imported })).into_response()
        }
        Err(e) => (StatusCode::BAD_GATEWAY, e.to_string()).into_response(),
    }
}

async fn trigger_scan(State(state): State<Arc<AppState>>) -> Response {
    match state.scan_local_logs() {
        Ok(report) => Json(report).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn trigger_poll(State(state): State<Arc<AppState>>) -> Response {
    let summary = state.poll_quotas().await;
    Json(summary).into_response()
}

async fn serve_embedded_ui(uri: Uri) -> Response {
    let raw_path = uri.path().trim_start_matches('/');
    let path = if raw_path.is_empty() {
        "index.html"
    } else {
        raw_path
    };

    if let Some(file) = WebAssets::get(path) {
        let mime = mime_guess::from_path(path).first_or_octet_stream();
        return ([(header::CONTENT_TYPE, mime.as_ref())], file.data).into_response();
    }

    // SPA fallback to index.html
    if let Some(index) = WebAssets::get("index.html") {
        return ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], index.data).into_response();
    }

    (StatusCode::NOT_FOUND, "UI assets not built").into_response()
}
