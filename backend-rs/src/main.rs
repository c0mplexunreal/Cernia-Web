mod accounts;
mod auth;
mod config;
mod downloader;
mod extractors;
mod fetcher;
mod media;
mod ops;
mod plans;
mod pinterest;
mod quota;
mod report;
mod requests;
mod store;
mod url_resolver;

use axum::{
    body::{to_bytes, Body},
    extract::{
        multipart::MultipartError, ConnectInfo, DefaultBodyLimit, FromRequest, Multipart,
        Path as RoutePath, Query, Request, State,
    },
    http::{header, HeaderMap, HeaderValue, Method, StatusCode},
    middleware,
    response::{
        sse::{Event, KeepAlive, Sse},
        IntoResponse, Response,
    },
    routing::{delete, get, post, put},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::SeekFrom;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use tokio::io::{AsyncSeekExt, AsyncWriteExt};
use tokio::sync::{mpsc, watch, Notify, Semaphore};
use tower_http::{
    cors::{AllowOrigin, CorsLayer},
    services::{ServeDir, ServeFile},
};
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};
use uuid::Uuid;

const CHUNKED_UPLOAD_CHUNK_BYTES: usize = 4 * 1024 * 1024;
const CHUNKED_UPLOAD_MAX_BYTES: usize = CHUNKED_UPLOAD_CHUNK_BYTES * 4;
const TMP_HARD_CAP_BYTES: u64 = 6144 * 1024 * 1024;
const SAFE_INLINE_MIMES: &[&str] = &[
    "video/mp4",
    "video/webm",
    "audio/mpeg",
    "audio/mp4",
    "audio/ogg",
    "audio/wav",
    "image/png",
    "image/jpeg",
    "image/webp",
    "image/gif",
];

#[derive(Serialize)]
struct FeatureFlagsResponse {
    pinterest: bool,
    reddit: bool,
    pixiv: bool,
    spotify: bool,
    soundcloud: bool,
    gifsicle: bool,
    gallery_dl: bool,
    cookies_configured: bool,
    bug_report: bool,
}

#[derive(Serialize)]
struct ConfigResponse {
    max_upload_mb: u64,
    max_download_mb: u64,
    max_concurrent_jobs: usize,
    daily_free_jobs: Option<u32>,
    require_ad_after_limit: bool,
    features: FeatureFlagsResponse,
    allowed_exts: Vec<String>,
}

#[derive(Serialize)]
struct StatsResponse {
    uptime_sec: u64,
    total_completed: u64,
    active_jobs: u64,
    queued_jobs: u64,
    max_upload_mb: u64,
    max_download_mb: u64,
}

#[derive(Serialize)]
struct HealthResponse {
    status: &'static str,
    uptime_sec: u64,
    active_jobs: u64,
    queued_jobs: u64,
    max_concurrent_jobs: usize,
    ffmpeg_ready: bool,
    ytdlp_ready: bool,
}

#[derive(Deserialize)]
struct ChunkedUploadInitRequest {
    filename: String,
    total_bytes: u64,
}

#[derive(Deserialize)]
struct ChunkParams {
    offset: Option<u64>,
}

#[derive(Deserialize)]
struct WebDownloadRequest {
    url: String,
    platform: Option<String>,
    format: Option<String>,
    selected_indices: Option<Vec<usize>>,
    all_slides: Option<bool>,
    thumbnail_only: Option<bool>,
}

#[derive(Serialize)]
struct JobResponse {
    token: String,
    status: String,
}

#[derive(Serialize)]
struct StatusResponse {
    token: String,
    status: String,
    progress: u8,
    message: String,
    file_id: Option<String>,
    download_url: Option<String>,
    filename: Option<String>,
    original_bytes: Option<u64>,
    output_bytes: Option<u64>,
    duration_sec: Option<f64>,
    note: Option<String>,
    files: Option<Value>,
}

#[derive(Deserialize)]
struct PreviewParams {
    url: String,
}

#[derive(Deserialize)]
struct DownloadParams {
    inline: Option<String>,
}

struct AppState {
    store: Arc<store::MemoryStore>,
    media_sem: Arc<Semaphore>,
    heavy_dl_sem: Arc<Semaphore>,
    tmp_dir: PathBuf,
    limits: config::PlanLimits,
    features: config::FeatureFlags,
    job_timeout_sec: u64,
    ffmpeg_ready: bool,
    ytdlp_ready: bool,
    gifsicle_ready: bool,
    gallery_dl_ready: bool,
    tool_paths: ops::OpsToolPaths,
    bug_report_webhook_url: Option<String>,
    plan_webhook_url: Option<String>,
    payment_webhook_secret: Option<String>,
    donation_min_vnd: u64,
    pro_min_vnd: u64,
    ops_token: Option<String>,
    report_limiter: Arc<report::RateLimiter>,
    plan_req_limiter: Arc<report::RateLimiter>,
    plans: plans::PlansStore,
    accounts: accounts::AccountsStore,
    requests: requests::RequestsStore,
    processed_payments: requests::ProcessedPaymentsStore,
    plan_catalog: requests::PlanCatalogStore,
    quota: quota::QuotaTracker,
    auth_cfg: auth::AuthConfig,
    session_secret: Vec<u8>,
    trust_proxy_headers: bool,
    cookie_secure: bool,
    shutdown_tx: watch::Sender<bool>,
    running_tasks: Arc<AtomicUsize>,
    tasks_idle: Arc<Notify>,
    active_users: Arc<std::sync::Mutex<std::collections::HashSet<String>>>,
}

fn parse_bool_flag(raw: Option<&str>) -> bool {
    matches!(
        raw.map(|s| s.trim().to_ascii_lowercase()).as_deref(),
        Some("1" | "true" | "yes" | "on")
    )
}

fn err_json(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(json!({ "detail": msg.into() }))).into_response()
}

struct TaskTracker {
    count: Arc<AtomicUsize>,
    idle: Arc<Notify>,
}

impl TaskTracker {
    fn enter(state: &AppState) -> Self {
        state.running_tasks.fetch_add(1, Ordering::SeqCst);
        Self {
            count: state.running_tasks.clone(),
            idle: state.tasks_idle.clone(),
        }
    }
}

impl Drop for TaskTracker {
    fn drop(&mut self) {
        if self.count.fetch_sub(1, Ordering::SeqCst) == 1 {
            self.idle.notify_waiters();
        }
    }
}

struct ActiveUserGuard {
    key: String,
    active: Arc<std::sync::Mutex<std::collections::HashSet<String>>>,
}

impl ActiveUserGuard {
    fn try_acquire(
        active: &Arc<std::sync::Mutex<std::collections::HashSet<String>>>,
        key: String,
    ) -> Option<Self> {
        let mut set = active.lock().unwrap_or_else(|e| e.into_inner());
        if !set.insert(key.clone()) {
            return None;
        }
        Some(Self {
            key,
            active: Arc::clone(active),
        })
    }
}

impl Drop for ActiveUserGuard {
    fn drop(&mut self) {
        let mut set = self.active.lock().unwrap_or_else(|e| e.into_inner());
        set.remove(&self.key);
    }
}

fn requester_concurrency_key(
    account: Option<&accounts::AccountRecord>,
    guest: Option<&GuestContext>,
) -> String {
    match account {
        Some(acc) => format!("u:{}", acc.account_id),
        None => format!(
            "d:{}",
            guest.expect("guest context exists without session").did
        ),
    }
}

fn spawn_progress_forwarder(
    store: Arc<store::MemoryStore>,
    token: String,
) -> (mpsc::UnboundedSender<(u8, Option<String>)>, tokio::task::JoinHandle<()>) {
    let (tx, mut rx) = mpsc::unbounded_channel::<(u8, Option<String>)>();
    let handle = tokio::spawn(async move {
        while let Some((pct, msg)) = rx.recv().await {
            store
                .update_job(&token, |j| {
                    j.progress = pct.min(100);
                    if let Some(m) = msg {
                        j.message = m;
                    }
                })
                .await;
        }
    });
    (tx, handle)
}

async fn get_health(State(state): State<Arc<AppState>>) -> Json<HealthResponse> {
    let (active_jobs, queued_jobs) = state.store.job_counts().await;
    Json(HealthResponse {
        status: "ok",
        uptime_sec: state.store.uptime_seconds(),
        active_jobs,
        queued_jobs,
        max_concurrent_jobs: state.limits.max_concurrent_jobs,
        ffmpeg_ready: state.ffmpeg_ready,
        ytdlp_ready: state.ytdlp_ready,
    })
}

async fn get_config(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Json<ConfigResponse> {
    let mut allowed_exts: Vec<String> = fetcher::ALLOWED_EXTS.iter().map(|e| format!(".{e}")).collect();
    allowed_exts.sort();
    let (_, tier) = resolve_session(&state, &headers).await;
    let max_upload_mb = tier_upload_limit_mb(&state, tier);
    Json(ConfigResponse {
        max_upload_mb,
        max_download_mb: tier_download_limit_mb(&state, tier),
        max_concurrent_jobs: state.limits.max_concurrent_jobs,
        daily_free_jobs: state.limits.daily_free_jobs,
        require_ad_after_limit: state.limits.require_ad_after_limit,
        features: FeatureFlagsResponse {
            pinterest: state.features.enable_pinterest,
            reddit: state.features.enable_reddit,
            pixiv: state.features.enable_pixiv,
            spotify: state.features.enable_spotify,
            soundcloud: state.features.enable_soundcloud,
            gifsicle: state.gifsicle_ready,
            gallery_dl: state.gallery_dl_ready,
            cookies_configured: downloader::is_cookies_configured(),
            bug_report: state.bug_report_webhook_url.is_some(),
        },
        allowed_exts,
    })
}

fn tier_upload_limit_mb(_state: &AppState, tier: plans::PlanTier) -> u64 {
    tier.limits().max_upload_mb
}

fn tier_download_limit_mb(state: &AppState, tier: plans::PlanTier) -> u64 {
    match tier {
        plans::PlanTier::Premium | plans::PlanTier::Developer => {
            state.limits.max_pro_download_mb.max(state.limits.max_download_mb)
        }
        _ => state.limits.max_download_mb,
    }
}

async fn resolve_session_account(
    state: &AppState,
    claims: &auth::SessionClaims,
) -> Option<accounts::AccountRecord> {
    if let Some(acc) = state.accounts.get(&claims.uid).await {
        return Some(acc);
    }
    if let Some((p, raw_id)) = claims.uid.split_once(':') {
        let prov = match p {
            "discord" => Some(accounts::OAuthProvider::Discord),
            "google" => Some(accounts::OAuthProvider::Google),
            _ => None,
        }?;
        return state.accounts.find_by_provider(prov, raw_id).await;
    }
    None
}

async fn resolve_account_tier(state: &AppState, acc: &accounts::AccountRecord) -> plans::PlanTier {
    let tier = state.plans.resolve_tier(&acc.account_id).await;
    if tier != plans::PlanTier::Free {
        return tier;
    }
    if let Some(d) = acc.discord.as_deref() {
        let t = state.plans.resolve_tier(&format!("discord:{d}")).await;
        if t != plans::PlanTier::Free {
            return t;
        }
    }
    if let Some(g) = acc.google.as_deref() {
        let t = state.plans.resolve_tier(&format!("google:{g}")).await;
        if t != plans::PlanTier::Free {
            return t;
        }
    }
    plans::PlanTier::Free
}

async fn resolve_session(
    state: &AppState,
    headers: &HeaderMap,
) -> (Option<accounts::AccountRecord>, plans::PlanTier) {
    let Some(claims) = auth::extract_session(&state.session_secret, headers) else {
        return (None, plans::PlanTier::Free);
    };
    match resolve_session_account(state, &claims).await {
        Some(acc) => {
            let tier = resolve_account_tier(state, &acc).await;
            (Some(acc), tier)
        }
        None => (None, plans::PlanTier::Free),
    }
}

fn request_peer(peer: &Option<ConnectInfo<SocketAddr>>) -> Option<SocketAddr> {
    peer.as_ref().map(|ConnectInfo(addr)| *addr)
}

fn extract_client_ip(
    headers: &axum::http::HeaderMap,
    peer: Option<SocketAddr>,
    trust_proxy: bool,
) -> String {
    if trust_proxy {
        if let Some(cf) = headers.get("cf-connecting-ip").and_then(|v| v.to_str().ok()) {
            let trimmed = cf.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
        if let Some(xff) = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
            if let Some(first) = xff.split(',').next().map(str::trim).filter(|s| !s.is_empty()) {
                return first.to_string();
            }
        }
        if let Some(xri) = headers.get("x-real-ip").and_then(|v| v.to_str().ok()) {
            let trimmed = xri.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
    }
    peer.map(|a| a.ip().to_string())
        .unwrap_or_else(|| "unknown".to_string())
}

struct GuestContext {
    did: String,
    ip_bucket: String,
    set_cookie: Option<HeaderValue>,
}

fn guest_context(
    state: &AppState,
    headers: &HeaderMap,
    peer: &Option<ConnectInfo<SocketAddr>>,
) -> GuestContext {
    let (did, set_cookie) =
        quota::extract_or_mint_device_id(headers, &state.session_secret, state.cookie_secure);
    let ip = extract_client_ip(
        headers,
        request_peer(peer),
        state.trust_proxy_headers,
    );
    GuestContext {
        did,
        ip_bucket: quota::normalize_ip_bucket(&ip),
        set_cookie,
    }
}

fn attach_set_cookie(mut res: Response, ctx: &GuestContext) -> Response {
    if let Some(cookie) = ctx.set_cookie.clone() {
        res.headers_mut().insert(header::SET_COOKIE, cookie);
    }
    res
}

fn attach_optional_guest_cookie(res: Response, ctx: &Option<GuestContext>) -> Response {
    match ctx {
        Some(ctx) => attach_set_cookie(res, ctx),
        None => res,
    }
}

fn report_multipart_error(err: MultipartError) -> Response {
    if err.status() == StatusCode::PAYLOAD_TOO_LARGE {
        err_json(
            StatusCode::PAYLOAD_TOO_LARGE,
            "Report upload exceeds the 12 MB request limit or the 10 MB image limit.",
        )
    } else {
        err_json(StatusCode::BAD_REQUEST, "Invalid multipart form data.")
    }
}

async fn submit_bug_report(
    State(state): State<Arc<AppState>>,
    headers: axum::http::HeaderMap,
    peer: Option<ConnectInfo<SocketAddr>>,
    req: Request,
) -> Response {
    let Some(webhook_url) = state.bug_report_webhook_url.clone() else {
        return err_json(
            StatusCode::SERVICE_UNAVAILABLE,
            "Bug reporting is not configured on this server yet.",
        );
    };
    let ip = extract_client_ip(&headers, request_peer(&peer), state.trust_proxy_headers);
    if let Err(msg) = state.report_limiter.check_only(&ip, std::time::Instant::now()) {
        return err_json(StatusCode::TOO_MANY_REQUESTS, msg);
    }

    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let mut payload = report::BugReportRequest {
        category: String::new(),
        message: String::new(),
        target_url: None,
        page_path: None,
        error_detail: None,
        contact: None,
        website: None,
    };
    let mut attachment: Option<report::ReportAttachment> = None;

    if content_type.starts_with("multipart/form-data") {
        let mut multipart = match Multipart::from_request(req, &state).await {
            Ok(m) => m,
            Err(_) => return err_json(StatusCode::BAD_REQUEST, "Invalid multipart form data."),
        };
        loop {
            let field = match multipart.next_field().await {
                Ok(Some(field)) => field,
                Ok(None) => break,
                Err(e) => return report_multipart_error(e),
            };
            let name = field.name().unwrap_or("").to_string();
            if name == "image" {
                if attachment.is_some() {
                    return err_json(
                        StatusCode::BAD_REQUEST,
                        "Only one image attachment is allowed.",
                    );
                }
                let original_name = field.file_name().unwrap_or("image").to_string();
                let mut field = field;
                let mut buf: Vec<u8> = Vec::new();
                loop {
                    match field.chunk().await {
                        Ok(Some(chunk)) => {
                            if buf.len() + chunk.len() > report::MAX_REPORT_IMAGE_BYTES {
                                return err_json(
                                    StatusCode::PAYLOAD_TOO_LARGE,
                                    "Image exceeds the 10 MB limit.",
                                );
                            }
                            buf.extend_from_slice(&chunk);
                        }
                        Ok(None) => break,
                        Err(e) => return report_multipart_error(e),
                    }
                }
                let Some((mime, _)) = report::detect_safe_image_mime(&buf) else {
                    return err_json(
                        StatusCode::BAD_REQUEST,
                        "Unsupported image format. Only PNG, JPEG, WebP and GIF are allowed.",
                    );
                };
                attachment = Some(report::ReportAttachment {
                    filename: original_name,
                    mime,
                    bytes: buf,
                });
            } else {
                let text = match field.text().await {
                    Ok(text) => text,
                    Err(e) => return report_multipart_error(e),
                };
                match name.as_str() {
                    "category" => payload.category = text,
                    "message" => payload.message = text,
                    "target_url" => payload.target_url = Some(text),
                    "page_path" => payload.page_path = Some(text),
                    "error_detail" => payload.error_detail = Some(text),
                    "contact" => payload.contact = Some(text),
                    "website" => payload.website = Some(text),
                    _ => {}
                }
            }
        }
    } else {
        let body = match to_bytes(req.into_body(), 32 * 1024).await {
            Ok(body) => body,
            Err(_) => {
                return err_json(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "Report payload is too large.",
                )
            }
        };
        match serde_json::from_slice::<report::BugReportRequest>(&body) {
            Ok(parsed) => payload = parsed,
            Err(_) => return err_json(StatusCode::BAD_REQUEST, "Invalid report payload."),
        }
    }

    if report::is_honeypot_triggered(&payload) {
        return Json(json!({ "ok": true, "message": "Report received." })).into_response();
    }
    if let Err(msg) = report::validate_report(&payload) {
        return err_json(StatusCode::BAD_REQUEST, msg);
    }
    if let Err(msg) = state.report_limiter.check_and_record(&ip, std::time::Instant::now()) {
        return err_json(StatusCode::TOO_MANY_REQUESTS, msg);
    }
    let ua = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    match report::send_report_webhook(&webhook_url, &payload, ua, attachment.as_ref()).await {
        Ok(()) => Json(json!({ "ok": true, "message": "Report sent. Thank you!" })).into_response(),
        Err(report::WebhookError::PayloadTooLarge) => err_json(
            StatusCode::PAYLOAD_TOO_LARGE,
            "Image is too large for the Discord webhook limit. Please use a smaller image or remove the attachment.",
        ),
        Err(report::WebhookError::Other(e)) => {
            tracing::warn!("Bug report webhook failed: {e}");
            err_json(StatusCode::BAD_GATEWAY, "Could not send bug report right now.")
        }
    }
}

async fn get_stats(State(state): State<Arc<AppState>>) -> Json<StatsResponse> {
    let (active_jobs, queued_jobs) = state.store.job_counts().await;
    Json(StatsResponse {
        uptime_sec: state.store.uptime_seconds(),
        total_completed: state.store.total_completed(),
        active_jobs,
        queued_jobs,
        max_upload_mb: state.limits.max_upload_mb,
        max_download_mb: state.limits.max_download_mb,
    })
}

async fn init_chunked_upload(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: Option<ConnectInfo<SocketAddr>>,
    Json(payload): Json<ChunkedUploadInitRequest>,
) -> Response {
    let orig = store::sanitize_download_name(&payload.filename, "");
    let Ok(ext) = fetcher::validate_ext(&orig) else {
        return err_json(StatusCode::BAD_REQUEST, "Unsupported file format.");
    };
    if payload.total_bytes == 0 {
        return err_json(StatusCode::BAD_REQUEST, "Uploaded file is empty.");
    }
    let (account, tier) = resolve_session(&state, &headers).await;
    let max_upload_mb = tier_upload_limit_mb(&state, tier);
    let guest_ctx = if account.is_some() {
        None
    } else {
        Some(guest_context(&state, &headers, &peer))
    };
    let quota_err = match &account {
        Some(acc) => {
            let snap = state.quota.snapshot_for_user(&acc.account_id, tier);
            (snap.process_used >= snap.process_limit).then(|| {
                format!(
                    "Daily limit reached ({}/{}). Sign in or upgrade plan for higher limits.",
                    snap.process_used, snap.process_limit
                )
            })
        }
        None => {
            let ctx = guest_ctx.as_ref().expect("guest context exists without session");
            state
                .quota
                .check_guest_available(&ctx.did, &ctx.ip_bucket, quota::QuotaKind::Process)
                .err()
        }
    };
    if let Some(msg) = quota_err {
        return err_json(StatusCode::TOO_MANY_REQUESTS, msg);
    }
    if payload.total_bytes > max_upload_mb.saturating_mul(1024 * 1024) {
        return err_json(
            StatusCode::PAYLOAD_TOO_LARGE,
            format!("File exceeds the maximum upload limit of {max_upload_mb} MB."),
        );
    }
    let uploads_dir = state.tmp_dir.join("uploads");
    if tokio::fs::create_dir_all(&uploads_dir).await.is_err() {
        return err_json(StatusCode::INTERNAL_SERVER_ERROR, "Failed to prepare upload directory.");
    }
    let dest = uploads_dir.join(format!("{}.{ext}", Uuid::new_v4()));
    if tokio::fs::File::create(&dest).await.is_err() {
        return err_json(StatusCode::INTERNAL_SERVER_ERROR, "Failed to allocate upload file.");
    }
    let upload_id = Uuid::new_v4().to_string();
    state.store.chunked_uploads.write().await.insert(
        upload_id.clone(),
        store::ChunkedUploadMeta {
            path: dest,
            filename: orig,
            total_bytes: payload.total_bytes,
            received_bytes: 0,
            expires_at: chrono::Utc::now() + chrono::Duration::seconds(store::CHUNKED_UPLOAD_TTL_SEC),
        },
    );
    let res = Json(json!({ "upload_id": upload_id, "chunk_size": CHUNKED_UPLOAD_CHUNK_BYTES }))
        .into_response();
    attach_optional_guest_cookie(res, &guest_ctx)
}

async fn append_chunk(
    State(state): State<Arc<AppState>>,
    RoutePath(upload_id): RoutePath<String>,
    Query(params): Query<ChunkParams>,
    req: Request,
) -> Response {
    let (path, prev_received, max_bytes) = {
        let map = state.store.chunked_uploads.read().await;
        match map.get(&upload_id) {
            Some(m) if chrono::Utc::now() < m.expires_at => {
                (m.path.clone(), m.received_bytes, m.total_bytes)
            }
            _ => return err_json(StatusCode::NOT_FOUND, "Upload session expired."),
        }
    };
    let Ok(body) = to_bytes(req.into_body(), CHUNKED_UPLOAD_MAX_BYTES).await else {
        return err_json(StatusCode::PAYLOAD_TOO_LARGE, "Chunk too large.");
    };
    if body.is_empty() {
        return err_json(StatusCode::BAD_REQUEST, "Empty upload chunk.");
    }
    let eff_offset = params.offset.unwrap_or(prev_received);
    if eff_offset.saturating_add(body.len() as u64) > max_bytes {
        if let Some(meta) = state.store.chunked_uploads.write().await.remove(&upload_id) {
            let _ = tokio::fs::remove_file(meta.path).await;
        }
        return err_json(
            StatusCode::PAYLOAD_TOO_LARGE,
            "Chunk exceeds declared upload size.",
        );
    }
    let mut file = match tokio::fs::OpenOptions::new().create(true).write(true).open(&path).await {
        Ok(f) => f,
        Err(_) => return err_json(StatusCode::INTERNAL_SERVER_ERROR, "Failed to open upload file."),
    };
    let seek = match params.offset {
        Some(off) => SeekFrom::Start(off),
        None => SeekFrom::End(0),
    };
    if file.seek(seek).await.is_err() || file.write_all(&body).await.is_err() || file.flush().await.is_err() {
        return err_json(StatusCode::INTERNAL_SERVER_ERROR, "Failed to write upload chunk.");
    }
    let written_end = file.stream_position().await.unwrap_or(eff_offset + body.len() as u64);
    let mut map = state.store.chunked_uploads.write().await;
    let Some(meta) = map.get_mut(&upload_id) else {
        return err_json(StatusCode::NOT_FOUND, "Upload session expired.");
    };
    meta.received_bytes = meta.received_bytes.max(written_end);
    meta.expires_at = chrono::Utc::now() + chrono::Duration::seconds(store::CHUNKED_UPLOAD_TTL_SEC);
    Json(json!({ "received_bytes": meta.received_bytes })).into_response()
}

async fn complete_chunked_upload(
    State(state): State<Arc<AppState>>,
    RoutePath(upload_id): RoutePath<String>,
) -> Response {
    let Some(meta) = state.store.chunked_uploads.write().await.remove(&upload_id) else {
        return err_json(StatusCode::NOT_FOUND, "Upload session expired.");
    };
    if !meta.path.is_file() || meta.received_bytes == 0 {
        let _ = tokio::fs::remove_file(meta.path).await;
        return err_json(StatusCode::BAD_REQUEST, "Uploaded file is empty.");
    }
    let file_id = state
        .store
        .register_file(meta.path, meta.filename.clone(), "application/octet-stream".into())
        .await;
    let size_bytes = state
        .store
        .get_file(&file_id)
        .await
        .map_or(meta.received_bytes, |f| f.size_bytes);
    Json(json!({ "file_id": file_id, "filename": meta.filename, "size_bytes": size_bytes })).into_response()
}

async fn abort_chunked_upload(
    State(state): State<Arc<AppState>>,
    RoutePath(upload_id): RoutePath<String>,
) -> impl IntoResponse {
    if let Some(meta) = state.store.chunked_uploads.write().await.remove(&upload_id) {
        let _ = tokio::fs::remove_file(meta.path).await;
    }
    Json(json!({ "ok": true }))
}

async fn get_file_meta(
    State(state): State<Arc<AppState>>,
    RoutePath(file_id): RoutePath<String>,
) -> Response {
    let Some(file) = state.store.get_file(&file_id).await else {
        return err_json(StatusCode::NOT_FOUND, "Source file not found or has expired (3 minutes).");
    };
    Json(json!({
        "file_id": file.file_id,
        "filename": file.download_name,
        "size_bytes": file.size_bytes,
        "media_type": file.media_type,
        "inline_url": format!("/d/{}?inline=1", file.file_id)
    }))
    .into_response()
}

fn wrap_thumb_proxy(raw: &str) -> String {
    if raw.starts_with("/api/thumb") {
        raw.to_string()
    } else {
        format!("/api/thumb?url={}", fetcher::percent_encode(raw))
    }
}

async fn preview_media(
    State(state): State<Arc<AppState>>,
    Query(params): Query<PreviewParams>,
) -> Response {
    match downloader::fetch_media_preview(&params.url, &state.features).await {
        Ok(mut val) => {
            if let Some(raw) = val["thumbnail"].as_str().map(str::to_string) {
                val["thumbnail"] = json!(wrap_thumb_proxy(&raw));
            }
            if let Some(arr) = val["items"].as_array_mut() {
                for item in arr {
                    if let Some(raw) = item["thumbnail"].as_str().map(str::to_string) {
                        item["thumbnail"] = json!(wrap_thumb_proxy(&raw));
                    }
                }
            }
            Json(val).into_response()
        }
        Err(e) => err_json(StatusCode::BAD_REQUEST, e),
    }
}

async fn proxy_thumbnail(Query(params): Query<PreviewParams>) -> Response {
    match fetcher::fetch_thumbnail_bytes(&params.url, 12 * 1024 * 1024).await {
        Ok((bytes, mime)) => {
            let mut res = Response::builder()
                .status(StatusCode::OK)
                .header(header::CACHE_CONTROL, "public, max-age=600")
                .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
                .body(Body::from(bytes))
                .unwrap();
            if let Ok(v) = header::HeaderValue::from_str(&mime) {
                res.headers_mut().insert(header::CONTENT_TYPE, v);
            }
            res
        }
        Err(e) => err_json(StatusCode::BAD_REQUEST, e),
    }
}

async fn start_download(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: Option<ConnectInfo<SocketAddr>>,
    Json(mut payload): Json<WebDownloadRequest>,
) -> Response {
    let Some(clean_url) = url_resolver::extract_first_http_url(&payload.url) else {
        return err_json(StatusCode::BAD_REQUEST, "Invalid URL.".to_string());
    };
    if let Err(e) = fetcher::validate_url_syntax(&clean_url) {
        return err_json(StatusCode::BAD_REQUEST, e);
    }
    payload.url = clean_url;
    let is_pin = pinterest::is_pinterest_url(&payload.url)
        || payload.platform.as_deref().is_some_and(|p| p.eq_ignore_ascii_case("pinterest"));
    if is_pin && !state.features.enable_pinterest {
        return err_json(StatusCode::BAD_REQUEST, "Pinterest downloads are currently disabled.");
    }
    let thumbnail_only = payload.thumbnail_only.unwrap_or(false);
    let is_yt_image_url = extractors::is_youtube_post_url(&payload.url)
        || extractors::is_youtube_channel_url(&payload.url);
    let fmt = if thumbnail_only {
        let raw = payload.format.as_deref().unwrap_or("jpg").trim().to_ascii_lowercase();
        match raw.as_str() {
            "" | "auto" | "jpeg" | "jpg" => "jpg".to_string(),
            "png" | "webp" => raw,
            _ => return err_json(StatusCode::BAD_REQUEST, "Thumbnail downloads support jpg, png or webp."),
        }
    } else if is_yt_image_url {
        let raw = payload.format.as_deref().unwrap_or("jpg").trim().to_ascii_lowercase();
        match raw.as_str() {
            "jpeg" => "jpg".to_string(),
            "jpg" | "png" | "webp" | "mp4" | "mp3" | "m4a" | "auto" => raw,
            _ => return err_json(StatusCode::BAD_REQUEST, "Unsupported download format for this YouTube post/channel."),
        }
    } else {
        match downloader::validate_pure_download_format(payload.platform.as_deref(), payload.format.as_deref()) {
            Ok(v) => v,
            Err(e) => return err_json(StatusCode::BAD_REQUEST, e),
        }
    };

    let (account, tier) = resolve_session(&state, &headers).await;
    let guest_ctx = if account.is_some() {
        None
    } else {
        Some(guest_context(&state, &headers, &peer))
    };
    let Some(active_guard) = ActiveUserGuard::try_acquire(
        &state.active_users,
        requester_concurrency_key(account.as_ref(), guest_ctx.as_ref()),
    ) else {
        return attach_optional_guest_cookie(
            err_json(
                StatusCode::TOO_MANY_REQUESTS,
                "You already have an active task running. Please wait until it finishes.",
            ),
            &guest_ctx,
        );
    };
    let max_download_mb = tier_download_limit_mb(&state, tier);
    let heavy_permit = if max_download_mb > state.limits.max_download_mb {
        let permit = match state.heavy_dl_sem.clone().try_acquire_owned() {
            Ok(permit) => permit,
            Err(_) => {
                return attach_optional_guest_cookie(
                    err_json(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "Too many large downloads running, please try again shortly.",
                    ),
                    &guest_ctx,
                );
            }
        };
        let tmp_dir = state.tmp_dir.clone();
        let tmp_bytes = match tokio::task::spawn_blocking(move || ops::scan_tmp_dir(&tmp_dir).0).await {
            Ok(bytes) => bytes,
            Err(e) => {
                tracing::warn!("TMP_DIR scan failed before download: {e}");
                return attach_optional_guest_cookie(
                    err_json(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "Could not check temporary storage right now, please try again shortly.",
                    ),
                    &guest_ctx,
                );
            }
        };
        if tmp_bytes > TMP_HARD_CAP_BYTES {
            return attach_optional_guest_cookie(
                err_json(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "Server temporary storage is busy, please try again shortly.",
                ),
                &guest_ctx,
            );
        }
        Some(permit)
    } else {
        None
    };
    let quota_err = match &account {
        Some(acc) => state
            .quota
            .check_and_consume_user(&acc.account_id, tier, quota::QuotaKind::Download)
            .err(),
        None => {
            let ctx = guest_ctx.as_ref().expect("guest context exists without session");
            state
                .quota
                .check_and_consume_guest(&ctx.did, &ctx.ip_bucket, quota::QuotaKind::Download)
                .err()
        }
    };
    if let Some(msg) = quota_err {
        return err_json(StatusCode::TOO_MANY_REQUESTS, msg);
    }

    let token = Uuid::new_v4().to_string();
    let queued_msg = if state.media_sem.available_permits() == 0 {
        format!("Queued - waiting for slot (max {} running)...", state.limits.max_concurrent_jobs)
    } else {
        "Download request queued...".to_string()
    };
    state.store.create_job(token.clone(), queued_msg).await;

    let bg_state = state.clone();
    let bg_token = token.clone();
    let url = payload.url;
    let platform = payload.platform;
    let selected_indices = payload.selected_indices;
    let all_slides = payload.all_slides.unwrap_or(false);
    let mut shutdown_rx = state.shutdown_tx.subscribe();
    let tracker = TaskTracker::enter(&state);
    tokio::spawn(async move {
        let _tracker = tracker;
        let _active_guard = active_guard;
        let _heavy_permit = heavy_permit;
        let _permit = tokio::select! {
            p = bg_state.media_sem.acquire() => match p {
                Ok(permit) => permit,
                Err(_) => return,
            },
            _ = shutdown_rx.changed() => {
                bg_state.store.update_job(&bg_token, |j| {
                    j.status = store::JobState::Failed;
                    j.message = "Server is shutting down.".into();
                }).await;
                return;
            }
        };

        bg_state
            .store
            .update_job(&bg_token, |j| {
                j.status = store::JobState::Processing;
                j.progress = 5;
                j.message = "Downloading media...".into();
            })
            .await;

        let (tx, prog_task) = spawn_progress_forwarder(bg_state.store.clone(), bg_token.clone());
        let outcome = if thumbnail_only {
            downloader::download_thumbnail_only(
                &url,
                platform.as_deref(),
                &fmt,
                &bg_state.tmp_dir,
                max_download_mb,
                bg_state.job_timeout_sec,
                &bg_state.features,
                Some(&tx),
                &mut shutdown_rx,
            )
            .await
            .map(|r| vec![r])
        } else {
            downloader::download_only_multi(
                &url,
                platform.as_deref(),
                &fmt,
                selected_indices.as_deref(),
                all_slides,
                &bg_state.tmp_dir,
                max_download_mb,
                bg_state.job_timeout_sec,
                &bg_state.features,
                Some(&tx),
                &mut shutdown_rx,
            )
            .await
        };
        drop(tx);
        let _ = prog_task.await;

        match outcome {
            Ok(results) if results.len() == 1 => {
                let out = results.into_iter().next().unwrap();
                let file_id = bg_state
                    .store
                    .register_file(out.output_path, out.display_name.clone(), out.mime.into())
                    .await;
                bg_state
                    .store
                    .update_job(&bg_token, |j| {
                        j.status = store::JobState::Done;
                        j.progress = 100;
                        j.message = "Done! Save your file below.".into();
                        j.file_id = Some(file_id);
                        j.filename = Some(out.display_name);
                        j.original_bytes = Some(out.original_bytes);
                        j.output_bytes = Some(out.output_bytes);
                        j.duration_sec = out.duration_sec;
                        j.note = out.note;
                        j.files = None;
                    })
                    .await;
            }
            Ok(results) if results.len() >= 2 => {
                let mut total_orig = 0u64;
                let mut total_out = 0u64;
                let mut last_dur = None;
                let mut first_id = None;
                let mut first_name = None;
                let mut file_entries = Vec::with_capacity(results.len());
                for out in results {
                    total_orig = total_orig.saturating_add(out.original_bytes);
                    total_out = total_out.saturating_add(out.output_bytes);
                    last_dur = out.duration_sec.or(last_dur);
                    let fid = bg_state
                        .store
                        .register_file(out.output_path, out.display_name.clone(), out.mime.into())
                        .await;
                    if first_id.is_none() {
                        first_id = Some(fid.clone());
                        first_name = Some(out.display_name.clone());
                    }
                    file_entries.push(json!({
                        "file_id": fid,
                        "download_url": format!("/d/{fid}"),
                        "filename": out.display_name,
                        "output_bytes": out.output_bytes,
                        "media_type": out.mime,
                    }));
                }
                let count = file_entries.len();
                bg_state
                    .store
                    .update_job(&bg_token, |j| {
                        j.status = store::JobState::Done;
                        j.progress = 100;
                        j.message = format!("Done! {count} files ready below.");
                        j.file_id = first_id;
                        j.filename = first_name;
                        j.original_bytes = Some(total_orig);
                        j.output_bytes = Some(total_out);
                        j.duration_sec = last_dur;
                        j.note = Some(format!("Downloaded {count} files."));
                        j.files = Some(Value::Array(file_entries));
                    })
                    .await;
            }
            Ok(_) => {
                bg_state
                    .store
                    .update_job(&bg_token, |j| {
                        j.status = store::JobState::Failed;
                        j.message = "No media files were downloaded.".into();
                    })
                    .await;
            }
            Err(e) => {
                bg_state
                    .store
                    .update_job(&bg_token, |j| {
                        j.status = store::JobState::Failed;
                        j.message = e;
                    })
                    .await;
            }
        }
    });
    let res = (StatusCode::ACCEPTED, Json(JobResponse { token, status: "queued".into() }))
        .into_response();
    attach_optional_guest_cookie(res, &guest_ctx)
}

struct ParsedUploadFields {
    uploaded: Option<(media::FileGuard, String)>,
    source_file_id: Option<String>,
    media_type: Option<String>,
    target_mb_raw: Option<String>,
    target_format: Option<String>,
    gif_size_mode: Option<String>,
    gif_size: Option<u32>,
    gif_width: Option<u32>,
    gif_crop_x: Option<u32>,
    gif_crop_y: Option<u32>,
    gif_crop_w: Option<u32>,
    gif_crop_h: Option<u32>,
    gif_aspect: Option<String>,
    gif_aspect_mode: Option<String>,
    gif_fps: Option<u32>,
    gif_method: Option<String>,
    gif_quality: Option<u32>,
    gif_colors: Option<u32>,
    gif_loop: Option<u32>,
    gif_target_mb: Option<String>,
}

async fn read_single_upload(
    state: &AppState,
    max_upload_mb: u64,
    multipart: &mut Multipart,
) -> Result<ParsedUploadFields, Response> {
    let uploads_dir = state.tmp_dir.join("uploads");
    if tokio::fs::create_dir_all(&uploads_dir).await.is_err() {
        return Err(err_json(StatusCode::INTERNAL_SERVER_ERROR, "Failed to create upload directory."));
    }
    let mut fields = ParsedUploadFields {
        uploaded: None,
        source_file_id: None,
        media_type: None,
        target_mb_raw: None,
        target_format: None,
        gif_size_mode: None,
        gif_size: None,
        gif_width: None,
        gif_crop_x: None,
        gif_crop_y: None,
        gif_crop_w: None,
        gif_crop_h: None,
        gif_aspect: None,
        gif_aspect_mode: None,
        gif_fps: None,
        gif_method: None,
        gif_quality: None,
        gif_colors: None,
        gif_loop: None,
        gif_target_mb: None,
    };

    while let Ok(Some(mut field)) = multipart.next_field().await {
        let name = field.name().unwrap_or("").to_string();
        if name == "file" {
            let raw_name = field.file_name().unwrap_or("").trim().to_string();
            if raw_name.is_empty() {
                continue;
            }
            let Ok(ext) = fetcher::validate_ext(&raw_name) else {
                return Err(err_json(StatusCode::BAD_REQUEST, "Unsupported file format."));
            };
            let dest = uploads_dir.join(format!("{}.{ext}", Uuid::new_v4()));
            let guard = media::FileGuard(dest.clone());
            let mut file = match tokio::fs::File::create(&dest).await {
                Ok(f) => f,
                Err(_) => return Err(err_json(StatusCode::INTERNAL_SERVER_ERROR, "Failed to save uploaded file.")),
            };
            let mut written = 0u64;
            while let Ok(Some(chunk)) = field.chunk().await {
                written = written.saturating_add(chunk.len() as u64);
                if written > max_upload_mb.saturating_mul(1024 * 1024) {
                    return Err(err_json(
                        StatusCode::PAYLOAD_TOO_LARGE,
                        format!("File exceeds the maximum upload limit of {max_upload_mb} MB."),
                    ));
                }
                if file.write_all(&chunk).await.is_err() {
                    return Err(err_json(StatusCode::INTERNAL_SERVER_ERROR, "Failed to write uploaded file."));
                }
            }
            if file.flush().await.is_err() {
                return Err(err_json(StatusCode::INTERNAL_SERVER_ERROR, "Failed to flush uploaded file."));
            }
            if written == 0 {
                return Err(err_json(StatusCode::BAD_REQUEST, "Uploaded file is empty."));
            }
            fields.uploaded = Some((guard, store::sanitize_download_name(&raw_name, &ext)));
            continue;
        }
        let txt = field.text().await.unwrap_or_default();
        let trimmed = txt.trim();
        if trimmed.is_empty() {
            continue;
        }
        match name.as_str() {
            "source_file_id" => fields.source_file_id = Some(trimmed.to_string()),
            "media_type" => fields.media_type = Some(trimmed.to_string()),
            "kind" => {
                if fields.media_type.is_none() {
                    fields.media_type = Some(trimmed.to_string());
                }
            }
            "target_mb" => fields.target_mb_raw = Some(trimmed.to_string()),
            "target_format" => fields.target_format = Some(trimmed.to_string()),
            "format" => {
                if fields.target_format.is_none() {
                    fields.target_format = Some(trimmed.to_string());
                }
            }
            "gif_size_mode" => fields.gif_size_mode = Some(trimmed.to_string()),
            "gif_size" => fields.gif_size = trimmed.parse::<u32>().ok(),
            "gif_width" => fields.gif_width = trimmed.parse::<u32>().ok(),
            "gif_crop_x" => fields.gif_crop_x = trimmed.parse::<u32>().ok(),
            "gif_crop_y" => fields.gif_crop_y = trimmed.parse::<u32>().ok(),
            "gif_crop_w" => fields.gif_crop_w = trimmed.parse::<u32>().ok(),
            "gif_crop_h" => fields.gif_crop_h = trimmed.parse::<u32>().ok(),
            "gif_aspect" => fields.gif_aspect = Some(trimmed.to_string()),
            "gif_aspect_mode" => fields.gif_aspect_mode = Some(trimmed.to_string()),
            "gif_fps" => fields.gif_fps = trimmed.parse::<u32>().ok(),
            "gif_method" => fields.gif_method = Some(trimmed.to_string()),
            "gif_quality" => fields.gif_quality = trimmed.parse::<u32>().ok(),
            "gif_colors" => fields.gif_colors = trimmed.parse::<u32>().ok(),
            "gif_loop" => fields.gif_loop = trimmed.parse::<u32>().ok(),
            "gif_target_mb" => fields.gif_target_mb = Some(trimmed.to_string()),
            _ => {}
        }
    }
    Ok(fields)
}

async fn resolve_input_file(
    state: &AppState,
    uploaded: Option<(media::FileGuard, String)>,
    source_file_id: Option<String>,
) -> Result<(PathBuf, Option<media::FileGuard>, String), Response> {
    if let Some((guard, name)) = uploaded {
        Ok((guard.0.clone(), Some(guard), name))
    } else if let Some(fid) = source_file_id {
        let Some(stored) = state.store.get_file(&fid).await else {
            return Err(err_json(StatusCode::NOT_FOUND, "Uploaded source expired (3 minutes). Please select the file again."));
        };
        if let Err(e) = fetcher::validate_ext(&stored.download_name) {
            return Err(err_json(StatusCode::BAD_REQUEST, e));
        }
        Ok((stored.path, None, stored.download_name))
    } else {
        Err(err_json(StatusCode::BAD_REQUEST, "Please select a file."))
    }
}

async fn start_compress(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: Option<ConnectInfo<SocketAddr>>,
    mut multipart: Multipart,
) -> Response {
    let (account, tier) = resolve_session(&state, &headers).await;
    let max_upload_mb = tier_upload_limit_mb(&state, tier);
    let guest_ctx = if account.is_some() {
        None
    } else {
        Some(guest_context(&state, &headers, &peer))
    };
    let Some(active_guard) = ActiveUserGuard::try_acquire(
        &state.active_users,
        requester_concurrency_key(account.as_ref(), guest_ctx.as_ref()),
    ) else {
        return attach_optional_guest_cookie(
            err_json(
                StatusCode::TOO_MANY_REQUESTS,
                "You already have an active task running. Please wait until it finishes.",
            ),
            &guest_ctx,
        );
    };
    let fields = match read_single_upload(&state, max_upload_mb, &mut multipart).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let Some(expected_kind) = fields.media_type.as_deref().and_then(media::MediaKind::parse) else {
        return err_json(StatusCode::BAD_REQUEST, "Invalid media_type (video, audio, image or gif).");
    };
    let Some(target_mb) = fields.target_mb_raw.as_deref().and_then(|s| s.parse::<f64>().ok()) else {
        return err_json(StatusCode::BAD_REQUEST, "Please enter a valid target size in MB.");
    };
    if !target_mb.is_finite() || target_mb <= 0.0 || target_mb > max_upload_mb as f64 {
        return err_json(
            StatusCode::BAD_REQUEST,
            format!("Target size must be between 0.1 and {max_upload_mb} MB."),
        );
    }
    let (input_path, input_guard, orig_name) = match resolve_input_file(&state, fields.uploaded, fields.source_file_id).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let path_guard = state.store.protect_file(input_path.clone());
    let quota_err = match &account {
        Some(acc) => state
            .quota
            .check_and_consume_user(&acc.account_id, tier, quota::QuotaKind::Process)
            .err(),
        None => {
            let ctx = guest_ctx.as_ref().expect("guest context exists without session");
            state
                .quota
                .check_and_consume_guest(&ctx.did, &ctx.ip_bucket, quota::QuotaKind::Process)
                .err()
        }
    };
    if let Some(msg) = quota_err {
        return err_json(StatusCode::TOO_MANY_REQUESTS, msg);
    }

    let token = Uuid::new_v4().to_string();
    let queued_msg = if state.media_sem.available_permits() == 0 {
        format!("Queued - waiting for slot (max {} running)...", state.limits.max_concurrent_jobs)
    } else {
        "Compression queued...".to_string()
    };
    state.store.create_job(token.clone(), queued_msg).await;

    let bg_state = state.clone();
    let bg_token = token.clone();
    let mut shutdown_rx = state.shutdown_tx.subscribe();
    let tracker = TaskTracker::enter(&state);
    tokio::spawn(async move {
        let _tracker = tracker;
        let _active_guard = active_guard;
        let _path_guard = path_guard;
        let _guard = input_guard;
        let _permit = tokio::select! {
            p = bg_state.media_sem.acquire() => match p {
                Ok(permit) => permit,
                Err(_) => return,
            },
            _ = shutdown_rx.changed() => {
                bg_state.store.update_job(&bg_token, |j| {
                    j.status = store::JobState::Failed;
                    j.message = "Server is shutting down.".into();
                }).await;
                return;
            }
        };

        bg_state.store.update_job(&bg_token, |j| {
            j.status = store::JobState::Processing;
            j.progress = 2;
            j.message = format!("Compressing {}...", expected_kind.as_str());
        }).await;

        let (tx, prog_task) = spawn_progress_forwarder(bg_state.store.clone(), bg_token.clone());
        let outcome = media::compress_media(
            &input_path,
            expected_kind,
            target_mb,
            &orig_name,
            &bg_state.tmp_dir,
            bg_state.job_timeout_sec,
            Some(&tx),
            &mut shutdown_rx,
        )
        .await;
        drop(tx);
        let _ = prog_task.await;

        finish_media_job(&bg_state.store, &bg_token, outcome, "Compression complete! Save your file below.").await;
    });

    let res = (StatusCode::ACCEPTED, Json(JobResponse { token, status: "queued".into() }))
        .into_response();
    attach_optional_guest_cookie(res, &guest_ctx)
}

async fn start_convert(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: Option<ConnectInfo<SocketAddr>>,
    mut multipart: Multipart,
) -> Response {
    let (account, tier) = resolve_session(&state, &headers).await;
    let max_upload_mb = tier_upload_limit_mb(&state, tier);
    let guest_ctx = if account.is_some() {
        None
    } else {
        Some(guest_context(&state, &headers, &peer))
    };
    let Some(active_guard) = ActiveUserGuard::try_acquire(
        &state.active_users,
        requester_concurrency_key(account.as_ref(), guest_ctx.as_ref()),
    ) else {
        return attach_optional_guest_cookie(
            err_json(
                StatusCode::TOO_MANY_REQUESTS,
                "You already have an active task running. Please wait until it finishes.",
            ),
            &guest_ctx,
        );
    };
    let fields = match read_single_upload(&state, max_upload_mb, &mut multipart).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let Some(expected_kind) = fields.media_type.as_deref().and_then(media::MediaKind::parse) else {
        return err_json(StatusCode::BAD_REQUEST, "Invalid media_type (video, audio, image or gif).");
    };
    let Some(target_format) = fields.target_format.filter(|s| !s.is_empty()) else {
        return err_json(StatusCode::BAD_REQUEST, "Please select a target format.");
    };
    if let Err(e) = media::validate_conversion(expected_kind, &target_format, true) {
        return err_json(StatusCode::BAD_REQUEST, e);
    }
    let gif_opts = if expected_kind == media::MediaKind::Video && target_format.eq_ignore_ascii_case("gif") {
        let base = media::GifOptions::default();
        let size_mode = fields
            .gif_size_mode
            .as_deref()
            .map(media::GifSizeMode::parse)
            .unwrap_or_else(|| {
                if fields.gif_width == Some(0) {
                    media::GifSizeMode::Original
                } else {
                    base.size_mode
                }
            });
        let size = fields.gif_size.or(fields.gif_width.filter(|&w| w > 0)).unwrap_or(base.size);
        let crop = match (fields.gif_crop_w, fields.gif_crop_h) {
            (Some(w), Some(h)) if w >= 16 && h >= 16 => Some(media::GifCrop {
                x: fields.gif_crop_x.unwrap_or(0),
                y: fields.gif_crop_y.unwrap_or(0),
                width: w,
                height: h,
            }),
            _ => None,
        };
        let quality = fields.gif_quality.unwrap_or_else(|| {
            fields
                .gif_colors
                .map(|c| (((c.clamp(32, 256) - 32) as f64) / 224.0 * 100.0).round() as u32)
                .unwrap_or(base.quality)
        });
        let target_mb = if let Some(raw_t) = fields.gif_target_mb.as_deref() {
            match raw_t.parse::<f64>() {
                Ok(v) if v.is_finite() && v >= 0.1 && v <= max_upload_mb as f64 => Some(v),
                _ => {
                    return err_json(
                        StatusCode::BAD_REQUEST,
                        format!("Target GIF size must be between 0.1 and {max_upload_mb} MB."),
                    );
                }
            }
        } else {
            None
        };
        Some(
            media::GifOptions {
                size_mode,
                size,
                crop,
                aspect_ratio: fields.gif_aspect.filter(|s| !s.eq_ignore_ascii_case("none")),
                aspect_mode: fields.gif_aspect_mode.unwrap_or(base.aspect_mode),
                fps: fields.gif_fps.unwrap_or(base.fps),
                method: fields
                    .gif_method
                    .as_deref()
                    .map(media::GifMethod::parse)
                    .unwrap_or(base.method),
                quality,
                loop_count: fields.gif_loop.unwrap_or(base.loop_count),
                target_mb,
            }
            .sanitized(),
        )
    } else {
        None
    };
    let (input_path, input_guard, orig_name) = match resolve_input_file(&state, fields.uploaded, fields.source_file_id).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let path_guard = state.store.protect_file(input_path.clone());
    let quota_err = match &account {
        Some(acc) => state
            .quota
            .check_and_consume_user(&acc.account_id, tier, quota::QuotaKind::Process)
            .err(),
        None => {
            let ctx = guest_ctx.as_ref().expect("guest context exists without session");
            state
                .quota
                .check_and_consume_guest(&ctx.did, &ctx.ip_bucket, quota::QuotaKind::Process)
                .err()
        }
    };
    if let Some(msg) = quota_err {
        return err_json(StatusCode::TOO_MANY_REQUESTS, msg);
    }

    let token = Uuid::new_v4().to_string();
    let queued_msg = if state.media_sem.available_permits() == 0 {
        format!("Queued - waiting for slot (max {} running)...", state.limits.max_concurrent_jobs)
    } else {
        "Conversion queued...".to_string()
    };
    state.store.create_job(token.clone(), queued_msg).await;

    let bg_state = state.clone();
    let bg_token = token.clone();
    let mut shutdown_rx = state.shutdown_tx.subscribe();
    let tracker = TaskTracker::enter(&state);
    tokio::spawn(async move {
        let _tracker = tracker;
        let _active_guard = active_guard;
        let _path_guard = path_guard;
        let _guard = input_guard;
        let _permit = tokio::select! {
            p = bg_state.media_sem.acquire() => match p {
                Ok(permit) => permit,
                Err(_) => return,
            },
            _ = shutdown_rx.changed() => {
                bg_state.store.update_job(&bg_token, |j| {
                    j.status = store::JobState::Failed;
                    j.message = "Server is shutting down.".into();
                }).await;
                return;
            }
        };

        bg_state.store.update_job(&bg_token, |j| {
            j.status = store::JobState::Processing;
            j.progress = 2;
            j.message = format!("Converting {} to {}...", expected_kind.as_str(), target_format.to_ascii_uppercase());
        }).await;

        let (tx, prog_task) = spawn_progress_forwarder(bg_state.store.clone(), bg_token.clone());
        let outcome = media::convert_media_with_options(
            &input_path,
            expected_kind,
            &target_format,
            &orig_name,
            &bg_state.tmp_dir,
            bg_state.job_timeout_sec,
            gif_opts,
            Some(&tx),
            &mut shutdown_rx,
        )
        .await;
        drop(tx);
        let _ = prog_task.await;

        finish_media_job(&bg_state.store, &bg_token, outcome, "Conversion complete! Save your file below.").await;
    });

    let res = (StatusCode::ACCEPTED, Json(JobResponse { token, status: "queued".into() }))
        .into_response();
    attach_optional_guest_cookie(res, &guest_ctx)
}

async fn finish_media_job(
    store: &store::MemoryStore,
    token: &str,
    outcome: Result<media::MediaResult, String>,
    ok_msg: &str,
) {
    match outcome {
        Ok(out) => {
            let file_id = store
                .register_file(out.output_path, out.display_name.clone(), out.media_type.into())
                .await;
            store
                .update_job(token, |j| {
                    j.status = store::JobState::Done;
                    j.progress = 100;
                    j.message = ok_msg.into();
                    j.file_id = Some(file_id);
                    j.filename = Some(out.display_name);
                    j.original_bytes = Some(out.original_bytes);
                    j.output_bytes = Some(out.output_bytes);
                    j.duration_sec = Some(out.elapsed_sec);
                    j.note = out.note;
                })
                .await;
        }
        Err(e) => {
            store
                .update_job(token, |j| {
                    j.status = store::JobState::Failed;
                    j.message = e;
                })
                .await;
        }
    }
}

async fn get_job_status(
    State(state): State<Arc<AppState>>,
    RoutePath(token): RoutePath<String>,
) -> Response {
    let Some(job) = state.store.get_job(&token).await else {
        return err_json(StatusCode::NOT_FOUND, "Processing status not found for this session.");
    };
    Json(StatusResponse {
        token: job.token,
        status: match job.status {
            store::JobState::Queued => "queued",
            store::JobState::Processing => "processing",
            store::JobState::Done => "done",
            store::JobState::Failed => "failed",
        }
        .to_string(),
        progress: job.progress,
        message: job.message,
        download_url: job.file_id.as_ref().map(|id| format!("/d/{id}")),
        file_id: job.file_id,
        filename: job.filename,
        original_bytes: job.original_bytes,
        output_bytes: job.output_bytes,
        duration_sec: job.duration_sec,
        note: job.note,
        files: job.files,
    })
    .into_response()
}

async fn download_result(
    State(state): State<Arc<AppState>>,
    RoutePath(file_id): RoutePath<String>,
    Query(params): Query<DownloadParams>,
    req: Request,
) -> Response {
    let Some(file) = state.store.get_file(&file_id).await else {
        return err_json(StatusCode::NOT_FOUND, "Download file not found or has expired (3 minutes).");
    };
    let base_mime = file.media_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let allow_inline = parse_bool_flag(params.inline.as_deref()) && SAFE_INLINE_MIMES.contains(&base_mime.as_str());
    match ServeFile::new(&file.path).try_call(req).await {
        Ok(res) => {
            let mut res = res.map(Body::new);
            if res.status().is_success() {
                let kind = if allow_inline { "inline" } else { "attachment" };
                let safe_name = store::sanitize_download_name(&file.download_name, "");
                let ascii_name = fetcher::ascii_header_filename(&safe_name);
                let utf8_name = fetcher::percent_encode(&safe_name);
                let disp = format!("{kind}; filename=\"{ascii_name}\"; filename*=UTF-8''{utf8_name}");
                if let Ok(v) = header::HeaderValue::from_str(&disp) {
                    res.headers_mut().insert(header::CONTENT_DISPOSITION, v);
                }
                if let Ok(v) = header::HeaderValue::from_str(&file.media_type) {
                    res.headers_mut().insert(header::CONTENT_TYPE, v);
                }
                res.headers_mut().insert(header::X_CONTENT_TYPE_OPTIONS, header::HeaderValue::from_static("nosniff"));
                res.headers_mut().insert(header::CACHE_CONTROL, header::HeaderValue::from_static("private, no-store"));
            }
            res
        }
        Err(_) => err_json(StatusCode::NOT_FOUND, "Download file not found or has expired (3 minutes)."),
    }
}

async fn spa_cache_middleware(req: Request, next: middleware::Next) -> Response {
    let path = req.uri().path().to_string();
    let mut res = next.run(req).await;
    if !path.starts_with("/api/") && !path.starts_with("/d/") && res.status().is_success() {
        let val = if path.starts_with("/assets/") {
            "public, max-age=31536000, immutable"
        } else if res
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|ct| ct.contains("text/html"))
        {
            "no-cache"
        } else {
            "public, max-age=86400"
        };
        res.headers_mut().insert(header::CACHE_CONTROL, header::HeaderValue::from_static(val));
    }
    res
}

fn build_cors_layer(allowed_origins: &[String]) -> CorsLayer {
    let values: Vec<HeaderValue> = allowed_origins
        .iter()
        .filter_map(|o| HeaderValue::from_str(o).ok())
        .collect();
    CorsLayer::new()
        .allow_origin(AllowOrigin::list(values))
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::DELETE,
            Method::OPTIONS,
        ])
        .allow_headers([
            header::CONTENT_TYPE,
            header::AUTHORIZATION,
        ])
}

#[derive(Deserialize)]
struct OpsLoginRequest {
    token: String,
}

async fn ops_login(
    State(state): State<Arc<AppState>>,
    Json(body): Json<OpsLoginRequest>,
) -> Response {
    let Some(expected) = state.ops_token.as_deref().filter(|s| !s.is_empty()) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if !ops::constant_time_eq(body.token.trim().as_bytes(), expected.as_bytes()) {
        return err_json(StatusCode::UNAUTHORIZED, "Invalid OPS_TOKEN.");
    }
    let mut res = (StatusCode::OK, Json(json!({ "ok": true }))).into_response();
    if let Some(cookie) = ops::build_session_cookie(expected) {
        res.headers_mut().insert(header::SET_COOKIE, cookie);
    }
    res
}

async fn ops_logout() -> Response {
    let mut res = (StatusCode::OK, Json(json!({ "ok": true }))).into_response();
    res.headers_mut().insert(header::SET_COOKIE, ops::build_clear_cookie());
    res
}

async fn ops_stream(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let status = ops::check_ops_auth(state.ops_token.as_deref(), &headers);
    if status != StatusCode::OK {
        return status.into_response();
    }
    let stream_state = state.clone();
    let stream = ops::TickStream::new(std::time::Duration::from_secs(2), move || {
        let st = stream_state.clone();
        async move {
            let (active_jobs, queued_jobs) = st.store.job_counts().await;
            let samples = st.store.record_ops_sample(active_jobs, queued_jobs).await;
            let (done_count, failed_count, fallback_count) = st.store.ops_counts();
            let events = st.store.recent_ops_events().await;
            let tmp_dir = st.tmp_dir.clone();
            let (tmp_bytes, artifacts) = tokio::task::spawn_blocking(move || ops::scan_tmp_dir(&tmp_dir))
                .await
                .unwrap_or((0, Vec::new()));
            let snap = ops::OpsSnapshot {
                ts_ms: chrono::Utc::now().timestamp_millis(),
                uptime_sec: st.store.uptime_seconds(),
                active_jobs,
                queued_jobs,
                done_count,
                failed_count,
                fallback_count,
                max_concurrent_jobs: st.limits.max_concurrent_jobs,
                job_timeout_sec: st.job_timeout_sec,
                rss_mb: ops::read_rss_mb(),
                tmp_bytes,
                cookies_enabled: downloader::is_cookies_configured(),
                tools: ops::OpsToolsStatus {
                    ffmpeg: st.ffmpeg_ready,
                    ytdlp: st.ytdlp_ready,
                    gallery_dl: st.gallery_dl_ready,
                    gifsicle: st.gifsicle_ready,
                },
                tool_paths: st.tool_paths.clone(),
                samples,
                artifacts,
                events,
            };
            let payload = serde_json::to_string(&snap).unwrap_or_else(|_| "{}".to_string());
            Event::default().data(payload)
        }
    });
    let mut res = Sse::new(stream)
        .keep_alive(KeepAlive::default())
        .into_response();
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    res
}

async fn ops_guard_middleware(
    State(state): State<Arc<AppState>>,
    req: Request,
    next: middleware::Next,
) -> Response {
    let p = req.uri().path();
    if (p == "/ops" || p.starts_with("/ops/") || p.starts_with("/api/ops/"))
        && state.ops_token.as_deref().is_none_or(|s| s.is_empty())
    {
        return StatusCode::NOT_FOUND.into_response();
    }
    next.run(req).await
}

async fn ops_plans_list(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let status = ops::check_ops_auth(state.ops_token.as_deref(), &headers);
    if status != StatusCode::OK {
        return status.into_response();
    }
    Json(json!({ "plans": state.plans.list().await })).into_response()
}

async fn ops_plans_put(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    RoutePath(id): RoutePath<String>,
    Json(req): Json<plans::UpsertPlanReq>,
) -> Response {
    let status = ops::check_ops_auth(state.ops_token.as_deref(), &headers);
    if status != StatusCode::OK {
        return status.into_response();
    }
    match state.plans.upsert(&id, req).await {
        Ok(view) => Json(json!({ "plan": view })).into_response(),
        Err(msg) => err_json(StatusCode::BAD_REQUEST, msg),
    }
}

async fn ops_plans_delete(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    RoutePath(id): RoutePath<String>,
) -> Response {
    let status = ops::check_ops_auth(state.ops_token.as_deref(), &headers);
    if status != StatusCode::OK {
        return status.into_response();
    }
    match state.plans.delete(&id).await {
        Ok(true) => Json(json!({ "ok": true })).into_response(),
        Ok(false) => err_json(StatusCode::NOT_FOUND, "Plan not found."),
        Err(msg) => err_json(StatusCode::BAD_REQUEST, msg),
    }
}

async fn ops_plans_reload(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let status = ops::check_ops_auth(state.ops_token.as_deref(), &headers);
    if status != StatusCode::OK {
        return status.into_response();
    }
    let plans_result = state.plans.reload().await;
    let accounts_result = state.accounts.reload().await;
    let requests_result = state.requests.reload().await;
    let catalog_result = state
        .plan_catalog
        .reload(
            state.limits.max_download_mb,
            state.limits.max_pro_download_mb,
        )
        .await;
    let mut errors = Vec::new();
    let plans_count = plans_result.unwrap_or_else(|e| {
        errors.push(e);
        0
    });
    let accounts_count = accounts_result.unwrap_or_else(|e| {
        errors.push(e);
        0
    });
    let requests_count = requests_result.unwrap_or_else(|e| {
        errors.push(e);
        0
    });
    let catalog_enabled = catalog_result.unwrap_or_else(|e| {
        errors.push(e);
        false
    });
    if !errors.is_empty() {
        return err_json(StatusCode::BAD_REQUEST, errors.join("; "));
    }
    Json(json!({
        "ok": true,
        "count": plans_count,
        "accounts": accounts_count,
        "requests": requests_count,
        "catalog": catalog_enabled
    }))
    .into_response()
}

#[derive(Deserialize)]
struct PlanRequestCreateBody {
    target_tier: String,
    #[serde(default)]
    amount_note: String,
    #[serde(default)]
    transfer_note: String,
}

#[derive(Deserialize, Default)]
struct PlanRequestApproveBody {
    #[serde(default)]
    days: Option<i64>,
    #[serde(default)]
    admin_note: Option<String>,
}

#[derive(Deserialize, Default)]
struct PlanRequestRejectBody {
    #[serde(default)]
    admin_note: Option<String>,
}

fn plan_request_tier(raw: &str) -> Option<plans::PlanTier> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "donation" => Some(plans::PlanTier::Donation),
        "premium" => Some(plans::PlanTier::Premium),
        _ => None,
    }
}

fn spawn_plan_request_webhook(state: &Arc<AppState>, rec: &requests::PlanRequestRecord) {
    let Some(url) = state.plan_webhook_url.clone() else {
        return;
    };
    if !report::is_valid_discord_webhook_url(&url) {
        return;
    }
    let payload = requests::build_request_webhook_payload(rec);
    tokio::spawn(async move {
        let client = match reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(10))
            .build()
        {
            Ok(client) => client,
            Err(e) => {
                tracing::warn!("Plan request webhook client error: {e}");
                return;
            }
        };
        let body = match serde_json::to_vec(&payload) {
            Ok(body) => body,
            Err(e) => {
                tracing::warn!("Plan request webhook serialize error: {e}");
                return;
            }
        };
        match client
            .post(url.trim())
            .header(header::CONTENT_TYPE, "application/json")
            .body(body)
            .send()
            .await
        {
            Ok(resp) if resp.status().is_success() => {}
            Ok(resp) => tracing::warn!(
                "Plan request webhook rejected (HTTP {})",
                resp.status().as_u16()
            ),
            Err(e) => tracing::warn!("Plan request webhook failed: {e}"),
        }
    });
}

async fn plans_catalog(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let (account, _) = resolve_session(&state, &headers).await;
    let catalog = state
        .plan_catalog
        .get()
        .await
        .with_transfer_code(account.as_ref().map(|a| a.account_id.as_str()));
    Json(catalog).into_response()
}

async fn payment_webhook(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    req: Request,
) -> Response {
    let Some(secret) = state
        .payment_webhook_secret
        .as_deref()
        .filter(|s| !s.is_empty())
    else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if !requests::verify_payment_webhook_auth(&headers, secret) {
        return err_json(StatusCode::UNAUTHORIZED, "Invalid payment webhook authorization.");
    }
    let payload = match to_bytes(req.into_body(), 64 * 1024).await {
        Ok(bytes) => match serde_json::from_slice::<requests::SepayWebhookPayload>(&bytes) {
            Ok(p) => p,
            Err(_) => return err_json(StatusCode::BAD_REQUEST, "Invalid webhook JSON payload."),
        },
        Err(_) => return err_json(StatusCode::PAYLOAD_TOO_LARGE, "Webhook payload is too large."),
    };
    if !payload.is_incoming() {
        return Json(json!({ "ok": true, "ignored": "not_incoming" })).into_response();
    }
    let Some(tx_id) = payload.tx_id() else {
        return err_json(StatusCode::BAD_REQUEST, "Missing transaction id.");
    };
    let Some(amount) = payload.amount_vnd() else {
        return err_json(StatusCode::BAD_REQUEST, "Missing or invalid transferAmount.");
    };
    let Some(tx_guard) = state.processed_payments.try_begin(&tx_id).await else {
        return Json(json!({ "ok": true, "duplicate": true })).into_response();
    };
    let incoming_tier = if amount >= state.pro_min_vnd {
        plans::PlanTier::Premium
    } else if amount >= state.donation_min_vnd {
        plans::PlanTier::Donation
    } else {
        tracing::info!(
            "SePay webhook ignored (below minimum): tx_id={tx_id} amount={amount} min={}",
            state.donation_min_vnd
        );
        return Json(json!({ "ok": true, "ignored": "below_min" })).into_response();
    };

    let catalog = state.plan_catalog.get().await;
    let text = payload.combined_text();
    let tails = requests::extract_transfer_tail_codes(&text, &catalog.payment.note_prefix);
    let accounts = state.accounts.list().await;
    let matches: Vec<accounts::AccountRecord> = accounts
        .into_iter()
        .filter(|acc| {
            let tail = requests::account_transfer_tail(&acc.account_id);
            if tail.len() == 6 && tail.bytes().all(|b| b.is_ascii_hexdigit()) {
                tails.contains(&tail)
            } else {
                requests::matches_non_hex_account_tail(
                    &text,
                    &catalog.payment.note_prefix,
                    &tail,
                )
            }
        })
        .collect();
    let matched_account = match matches.len() {
        0 => None,
        1 => Some(matches[0].clone()),
        _ => {
            let pending = state.requests.list_all().await;
            let tie_broken: Vec<&accounts::AccountRecord> = matches
                .iter()
                .filter(|acc| {
                    pending.iter().any(|r| {
                        r.status == requests::RequestStatus::Pending
                            && r.account_id == acc.account_id
                    })
                })
                .collect();
            if tie_broken.len() == 1 {
                Some(tie_broken[0].clone())
            } else {
                tracing::warn!(
                    "SePay webhook ignored (ambiguous code): tx_id={tx_id} matches={}",
                    matches.len()
                );
                None
            }
        }
    };
    let Some(acc) = matched_account else {
        tracing::info!("SePay webhook ignored (account not found): tx_id={tx_id} amount={amount}");
        return Json(json!({ "ok": true, "ignored": "unmatched" })).into_response();
    };

    let incoming_days = catalog.days_for(incoming_tier);
    let pro_duration_days = catalog.days_for(plans::PlanTier::Premium);
    let grant_input = plans::PaymentGrantInput {
        incoming_tier,
        incoming_days,
        transfer_amount_vnd: amount,
        pro_min_vnd: state.pro_min_vnd,
        pro_duration_days,
    };
    let (_plan_view, outcome) = match state
        .plans
        .apply_payment_grant(
            &acc.account_id,
            grant_input,
            format!("SePay tx {tx_id} ({amount} VND)"),
        )
        .await
    {
        Ok(res) => res,
        Err(msg) => {
            tracing::error!(
                "SePay webhook failed to update plan for {} (tx_id={tx_id}): {msg}",
                acc.account_id
            );
            return err_json(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Failed to apply plan upgrade.",
            );
        }
    };
    let applied_tier = outcome.final_tier;
    let days_added = outcome.added_seconds / 86_400;
    let rec = requests::ProcessedPaymentRecord {
        tx_id: tx_id.clone(),
        account_id: acc.account_id.clone(),
        tier: applied_tier,
        amount_vnd: amount,
        days_added,
        processed_at: chrono::Utc::now(),
    };
    if let Err(msg) = state.processed_payments.record(tx_guard, rec).await {
        tracing::error!(
            "CRITICAL: SePay tx_id={tx_id} applied to {} (+{}s {applied_tier:?}, incoming={incoming_tier:?}) but failed to persist sepay_processed.json: {msg}",
            acc.account_id,
            outcome.added_seconds
        );
        state
            .store
            .record_ops_event(
                "error",
                &tx_id,
                &format!(
                    "CRITICAL SePay persist failed for {} ({applied_tier:?}): {msg}",
                    acc.account_id
                ),
            )
            .await;
        if !outcome.unchanged {
            if let Err(req_err) = state
                .requests
                .approve_pending_for_account(
                    &acc.account_id,
                    applied_tier,
                    &format!("Auto-approved via SePay tx {tx_id}"),
                )
                .await
            {
                tracing::warn!(
                    "SePay webhook upgraded {} (tx_id={tx_id}, tier={applied_tier:?}) but could not update pending request: {req_err}",
                    acc.account_id
                );
            }
        }
        return err_json(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Plan applied but failed to record transaction id.",
        );
    }
    if !outcome.unchanged {
        if let Err(msg) = state
            .requests
            .approve_pending_for_account(
                &acc.account_id,
                applied_tier,
                &format!("Auto-approved via SePay tx {tx_id}"),
            )
            .await
        {
            tracing::warn!(
                "SePay webhook upgraded {} (tx_id={tx_id}, tier={applied_tier:?}) but could not update pending request: {msg}",
                acc.account_id
            );
        }
    }
    tracing::info!(
        "SePay webhook applied: tx_id={tx_id} account_id={} tier={applied_tier:?} incoming={incoming_tier:?} added_secs={} amount={amount}",
        acc.account_id,
        outcome.added_seconds
    );
    Json(json!({
        "ok": true,
        "tx_id": tx_id,
        "account_id": acc.account_id,
        "tier": applied_tier,
        "days_added": days_added,
        "added_seconds": outcome.added_seconds
    }))
    .into_response()
}

async fn create_plan_request(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    req: Request,
) -> Response {
    let (account, _) = resolve_session(&state, &headers).await;
    let Some(acc) = account else {
        return err_json(StatusCode::UNAUTHORIZED, "Not signed in.");
    };
    let catalog = state.plan_catalog.get().await;
    if !catalog.enabled {
        return err_json(
            StatusCode::SERVICE_UNAVAILABLE,
            "Upgrade requests are not configured yet.",
        );
    }
    let body = match to_bytes(req.into_body(), 32 * 1024).await {
        Ok(bytes) => match serde_json::from_slice::<PlanRequestCreateBody>(&bytes) {
            Ok(body) => body,
            Err(_) => return err_json(StatusCode::BAD_REQUEST, "Invalid request payload."),
        },
        Err(_) => return err_json(StatusCode::PAYLOAD_TOO_LARGE, "Request payload is too large."),
    };
    let Some(target_tier) = plan_request_tier(&body.target_tier) else {
        return err_json(
            StatusCode::BAD_REQUEST,
            "target_tier must be donation or premium.",
        );
    };
    let amount_note = body.amount_note.trim();
    let amount_len = amount_note.chars().count();
    if amount_len == 0 || amount_len > 80 {
        return err_json(
            StatusCode::BAD_REQUEST,
            "amount_note must be between 1 and 80 characters.",
        );
    }
    let transfer_note = body.transfer_note.trim();
    if transfer_note.chars().count() > 200 {
        return err_json(
            StatusCode::BAD_REQUEST,
            "transfer_note must be 200 characters or fewer.",
        );
    }
    if state.requests.has_pending(&acc.account_id, target_tier).await {
        return err_json(
            StatusCode::CONFLICT,
            "You already have a pending request for this plan.",
        );
    }
    if let Err(msg) = state
        .plan_req_limiter
        .check_and_record(&acc.account_id, std::time::Instant::now())
    {
        return err_json(StatusCode::TOO_MANY_REQUESTS, msg);
    }
    let transfer_code = catalog.transfer_code_for(&acc.account_id);
    match state
        .requests
        .create_pending(
            &acc.account_id,
            &acc.display_name,
            target_tier,
            &transfer_code,
            amount_note,
            transfer_note,
        )
        .await
    {
        Ok(rec) => {
            spawn_plan_request_webhook(&state, &rec);
            (StatusCode::CREATED, Json(json!({ "ok": true, "request": rec }))).into_response()
        }
        Err(requests::RequestCreateError::DuplicatePending) => err_json(
            StatusCode::CONFLICT,
            "You already have a pending request for this plan.",
        ),
        Err(requests::RequestCreateError::InvalidTier) => err_json(
            StatusCode::BAD_REQUEST,
            "target_tier must be donation or premium.",
        ),
        Err(requests::RequestCreateError::Io(msg)) => {
            tracing::error!("Failed to save plan request: {msg}");
            err_json(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not save your request right now.",
            )
        }
    }
}

async fn my_plan_requests(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let (account, _) = resolve_session(&state, &headers).await;
    let Some(acc) = account else {
        return err_json(StatusCode::UNAUTHORIZED, "Not signed in.");
    };
    Json(json!({ "requests": state.requests.list_by_account(&acc.account_id).await }))
        .into_response()
}

async fn ops_requests_list(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let status = ops::check_ops_auth(state.ops_token.as_deref(), &headers);
    if status != StatusCode::OK {
        return status.into_response();
    }
    Json(json!({ "requests": state.requests.list_all().await })).into_response()
}

async fn ops_request_approve(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    RoutePath(id): RoutePath<String>,
    body: Option<Json<PlanRequestApproveBody>>,
) -> Response {
    let status = ops::check_ops_auth(state.ops_token.as_deref(), &headers);
    if status != StatusCode::OK {
        return status.into_response();
    }
    let body = body.map(|Json(b)| b).unwrap_or_default();
    let Some(current) = state.requests.get(&id).await else {
        return err_json(StatusCode::NOT_FOUND, requests::ERR_REQUEST_NOT_FOUND);
    };
    if current.status != requests::RequestStatus::Pending {
        return err_json(StatusCode::CONFLICT, requests::ERR_ALREADY_REVIEWED);
    }
    let catalog = state.plan_catalog.get().await;
    let days = body
        .days
        .filter(|d| *d > 0)
        .unwrap_or_else(|| catalog.days_for(current.target_tier));
    let admin_note = body.admin_note.unwrap_or_default();
    let rec = match state.requests.mark_approved(&id, &admin_note).await {
        Ok(rec) => rec,
        Err(msg) if msg == requests::ERR_ALREADY_REVIEWED => {
            return err_json(StatusCode::CONFLICT, msg)
        }
        Err(msg) if msg == requests::ERR_REQUEST_NOT_FOUND => {
            return err_json(StatusCode::NOT_FOUND, msg)
        }
        Err(msg) => {
            tracing::error!("Failed to approve plan request {id}: {msg}");
            return err_json(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("Could not approve request: {msg}"),
            );
        }
    };
    let plan_req = plans::UpsertPlanReq {
        tier: rec.target_tier,
        days: None,
        add_days: Some(days),
        permanent: None,
        note: Some(format!("Approved {}", rec.request_id)),
    };
    match state.plans.upsert(&rec.account_id, plan_req).await {
        Ok(plan) => Json(json!({ "ok": true, "request": rec, "plan": plan })).into_response(),
        Err(msg) => {
            tracing::error!(
                "Plan request {} approved but adding plan days failed: {msg}",
                rec.request_id
            );
            err_json(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!(
                    "Request {} is already approved, but adding {days} plan days failed: {msg}. Do NOT approve it again (that returns 409). Add the days manually with +Donation / +Pro on /ops.",
                    rec.request_id
                ),
            )
        }
    }
}

async fn ops_request_reject(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    RoutePath(id): RoutePath<String>,
    body: Option<Json<PlanRequestRejectBody>>,
) -> Response {
    let status = ops::check_ops_auth(state.ops_token.as_deref(), &headers);
    if status != StatusCode::OK {
        return status.into_response();
    }
    let body = body.map(|Json(b)| b).unwrap_or_default();
    let admin_note = body.admin_note.unwrap_or_default();
    match state.requests.mark_rejected(&id, &admin_note).await {
        Ok(rec) => Json(json!({ "ok": true, "request": rec })).into_response(),
        Err(msg) if msg == requests::ERR_ALREADY_REVIEWED => {
            err_json(StatusCode::CONFLICT, msg)
        }
        Err(msg) if msg == requests::ERR_REQUEST_NOT_FOUND => {
            err_json(StatusCode::NOT_FOUND, msg)
        }
        Err(msg) => err_json(StatusCode::BAD_REQUEST, msg),
    }
}

#[derive(Serialize)]
struct OpsAccountView {
    account_id: String,
    display_name: String,
    discord_id: Option<String>,
    google_id: Option<String>,
    tier: plans::PlanTier,
    plan_id: String,
    has_explicit_plan: bool,
    expires_at: Option<chrono::DateTime<chrono::Utc>>,
    note: String,
    created_at: chrono::DateTime<chrono::Utc>,
    last_login_at: chrono::DateTime<chrono::Utc>,
}

async fn ops_accounts_list(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let status = ops::check_ops_auth(state.ops_token.as_deref(), &headers);
    if status != StatusCode::OK {
        return status.into_response();
    }
    let accounts = state.accounts.list().await;
    let mut matched_plan_ids: Vec<String> = Vec::new();
    let mut views = Vec::with_capacity(accounts.len());
    for acc in &accounts {
        let mut candidates = vec![acc.account_id.clone()];
        if let Some(d) = acc.discord.as_deref() {
            candidates.push(format!("discord:{d}"));
        }
        if let Some(g) = acc.google.as_deref() {
            candidates.push(format!("google:{g}"));
        }
        let mut found = None;
        for id in &candidates {
            if let Some(plan) = state.plans.get_entry(id).await {
                found = Some((id.clone(), plan));
                break;
            }
        }
        let (plan_id, tier, has_explicit_plan, expires_at, note) = match found {
            Some((id, plan)) => {
                matched_plan_ids.push(id.clone());
                (id, plan.tier, true, plan.expires_at, plan.note)
            }
            None => (
                acc.account_id.clone(),
                plans::PlanTier::Free,
                false,
                None,
                String::new(),
            ),
        };
        views.push(OpsAccountView {
            account_id: acc.account_id.clone(),
            display_name: acc.display_name.clone(),
            discord_id: acc.discord.clone(),
            google_id: acc.google.clone(),
            tier,
            plan_id,
            has_explicit_plan,
            expires_at,
            note,
            created_at: acc.created_at,
            last_login_at: acc.last_login_at,
        });
    }
    let unassigned_plans: Vec<plans::PlanView> = state
        .plans
        .list()
        .await
        .into_iter()
        .filter(|p| {
            (p.id.starts_with("discord:") || p.id.starts_with("google:"))
                && !matched_plan_ids.contains(&p.id)
        })
        .collect();
    Json(json!({ "accounts": views, "unassigned_plans": unassigned_plans })).into_response()
}

async fn ops_accounts_delete(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    RoutePath(id): RoutePath<String>,
) -> Response {
    let status = ops::check_ops_auth(state.ops_token.as_deref(), &headers);
    if status != StatusCode::OK {
        return status.into_response();
    }
    match state.accounts.delete(&id).await {
        Ok(Some(acc)) => {
            let _ = state.plans.delete(&acc.account_id).await;
            if let Some(d) = acc.discord.as_deref() {
                let _ = state.plans.delete(&format!("discord:{d}")).await;
            }
            if let Some(g) = acc.google.as_deref() {
                let _ = state.plans.delete(&format!("google:{g}")).await;
            }
            Json(json!({ "ok": true })).into_response()
        }
        Ok(None) => err_json(StatusCode::NOT_FOUND, "Account not found."),
        Err(msg) => err_json(StatusCode::BAD_REQUEST, msg),
    }
}

fn append_set_cookie(mut res: Response, cookie: &str) -> Response {
    if let Ok(value) = HeaderValue::from_str(cookie) {
        res.headers_mut().append(header::SET_COOKIE, value);
    }
    res
}

fn redirect_with_cookies(location: &str, cookies: &[String]) -> Response {
    let mut res = Response::builder()
        .status(StatusCode::FOUND)
        .header(header::LOCATION, location)
        .body(Body::empty())
        .unwrap();
    for cookie in cookies {
        res = append_set_cookie(res, cookie);
    }
    res
}

#[derive(Deserialize)]
struct AuthCallbackQuery {
    code: String,
    state: String,
}

#[derive(Deserialize)]
struct AuthStartQuery {
    mode: Option<String>,
}

async fn oauth_start_mode(
    state: &AppState,
    headers: &HeaderMap,
    q: &AuthStartQuery,
) -> Result<(String, Option<String>), Response> {
    if q.mode.as_deref() == Some("link") {
        let (account, _) = resolve_session(state, headers).await;
        let Some(acc) = account else {
            return Err(StatusCode::UNAUTHORIZED.into_response());
        };
        return Ok(("link".to_string(), Some(acc.account_id)));
    }
    Ok(("login".to_string(), None))
}

fn session_cookie_for(state: &AppState, uid: &str, name: &str) -> String {
    let claims = auth::SessionClaims {
        uid: uid.to_string(),
        name: name.to_string(),
        exp: chrono::Utc::now().timestamp() + auth::SESSION_TTL_SEC,
    };
    let token = auth::sign_json_token(&state.session_secret, &claims);
    auth::build_cookie(
        auth::SESSION_COOKIE_NAME,
        &token,
        auth::SESSION_TTL_SEC,
        state.cookie_secure,
    )
}

async fn finish_oauth_callback(
    state: &Arc<AppState>,
    headers: &HeaderMap,
    oauth_state: &auth::OAuthState,
    provider: accounts::OAuthProvider,
    provider_uid: &str,
    display_name: &str,
) -> Response {
    let clear_state_cookie = auth::build_cookie(
        auth::OAUTH_STATE_COOKIE_NAME,
        "",
        0,
        state.cookie_secure,
    );
    if oauth_state.mode == "link" {
        let (account, _) = resolve_session(state, headers).await;
        let Some(acc) = account else {
            return redirect_with_cookies("/?auth_error=link_session", &[clear_state_cookie]);
        };
        if oauth_state.link_account_id.as_deref() != Some(acc.account_id.as_str()) {
            return redirect_with_cookies("/?auth_error=link_session", &[clear_state_cookie]);
        }
        return match state
            .accounts
            .link_provider(&acc.account_id, provider, provider_uid)
            .await
        {
            Ok(_) => {
                let legacy_id = format!("{}:{provider_uid}", provider.as_str());
                let _ = state.plans.migrate_key(&legacy_id, &acc.account_id).await;
                redirect_with_cookies(
                    &format!("/?auth_linked={}", provider.as_str()),
                    &[clear_state_cookie],
                )
            }
            Err(e) if e == "This account is already linked to another Cernia account." => {
                redirect_with_cookies("/?auth_error=already_linked", &[clear_state_cookie])
            }
            Err(e) => {
                tracing::warn!("Account link failed: {e}");
                redirect_with_cookies("/?auth_error=link_failed", &[clear_state_cookie])
            }
        };
    }
    let acc = match state
        .accounts
        .login_or_create(provider, provider_uid, display_name)
        .await
    {
        Ok(acc) => acc,
        Err(e) => {
            tracing::warn!("Account login failed: {e}");
            return err_json(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not create account right now.",
            );
        }
    };
    let legacy_id = format!("{}:{provider_uid}", provider.as_str());
    let _ = state.plans.migrate_key(&legacy_id, &acc.account_id).await;
    let session_cookie = session_cookie_for(state, &acc.account_id, &acc.display_name);
    redirect_with_cookies("/", &[session_cookie, clear_state_cookie])
}

async fn auth_discord_start(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(q): Query<AuthStartQuery>,
) -> Response {
    let Some((client_id, _)) = state.auth_cfg.discord_oauth.as_ref() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let (mode, link_account_id) = match oauth_start_mode(&state, &headers, &q).await {
        Ok(v) => v,
        Err(res) => return res,
    };
    let oauth_state_val = auth::generate_state();
    let oauth_state = auth::OAuthState {
        provider: "discord".to_string(),
        state: oauth_state_val.clone(),
        mode,
        link_account_id,
        pkce_verifier: None,
        exp: chrono::Utc::now().timestamp() + auth::OAUTH_STATE_TTL_SEC,
    };
    let state_token = auth::sign_json_token(&state.session_secret, &oauth_state);
    let state_cookie = auth::build_cookie(
        auth::OAUTH_STATE_COOKIE_NAME,
        &state_token,
        auth::OAUTH_STATE_TTL_SEC,
        state.cookie_secure,
    );
    let redirect_uri = format!("{}/api/auth/discord/callback", state.auth_cfg.public_base_url);
    let location = auth::build_url_with_params(
        "https://discord.com/oauth2/authorize",
        &[
            ("client_id", client_id.as_str()),
            ("response_type", "code"),
            ("redirect_uri", redirect_uri.as_str()),
            ("scope", "identify"),
            ("state", oauth_state_val.as_str()),
        ],
    );
    redirect_with_cookies(&location, &[state_cookie])
}

async fn auth_discord_callback(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(query): Query<AuthCallbackQuery>,
) -> Response {
    let Some((client_id, client_secret)) = state.auth_cfg.discord_oauth.as_ref() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(raw_state_cookie) = crate::ops::extract_cookie(&headers, auth::OAUTH_STATE_COOKIE_NAME)
    else {
        return err_json(StatusCode::BAD_REQUEST, "OAuth state cookie is missing.");
    };
    let Some(oauth_state) =
        auth::verify_json_token::<auth::OAuthState>(&state.session_secret, raw_state_cookie)
    else {
        return err_json(StatusCode::BAD_REQUEST, "OAuth state is invalid or expired.");
    };
    if oauth_state.provider != "discord"
        || !crate::ops::constant_time_eq(oauth_state.state.as_bytes(), query.state.as_bytes())
    {
        return err_json(StatusCode::BAD_REQUEST, "OAuth state mismatch.");
    }
    let redirect_uri = format!("{}/api/auth/discord/callback", state.auth_cfg.public_base_url);
    let (provider_uid, display_name) =
        match auth::complete_discord_oauth(client_id, client_secret, &query.code, &redirect_uri)
            .await
        {
            Ok(v) => v,
            Err(e) => {
                tracing::warn!("Discord OAuth failed: {e}");
                return err_json(StatusCode::BAD_GATEWAY, "Discord sign-in failed.");
            }
        };
    finish_oauth_callback(
        &state,
        &headers,
        &oauth_state,
        accounts::OAuthProvider::Discord,
        &provider_uid,
        &display_name,
    )
    .await
}

async fn auth_google_start(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(q): Query<AuthStartQuery>,
) -> Response {
    let Some((client_id, _)) = state.auth_cfg.google_oauth.as_ref() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let (mode, link_account_id) = match oauth_start_mode(&state, &headers, &q).await {
        Ok(v) => v,
        Err(res) => return res,
    };
    let oauth_state_val = auth::generate_state();
    let (pkce_verifier, pkce_challenge) = auth::generate_pkce_pair();
    let oauth_state = auth::OAuthState {
        provider: "google".to_string(),
        state: oauth_state_val.clone(),
        mode,
        link_account_id,
        pkce_verifier: Some(pkce_verifier),
        exp: chrono::Utc::now().timestamp() + auth::OAUTH_STATE_TTL_SEC,
    };
    let state_token = auth::sign_json_token(&state.session_secret, &oauth_state);
    let state_cookie = auth::build_cookie(
        auth::OAUTH_STATE_COOKIE_NAME,
        &state_token,
        auth::OAUTH_STATE_TTL_SEC,
        state.cookie_secure,
    );
    let redirect_uri = format!("{}/api/auth/google/callback", state.auth_cfg.public_base_url);
    let location = auth::build_url_with_params(
        "https://accounts.google.com/o/oauth2/v2/auth",
        &[
            ("client_id", client_id.as_str()),
            ("response_type", "code"),
            ("redirect_uri", redirect_uri.as_str()),
            ("scope", "openid profile"),
            ("state", oauth_state_val.as_str()),
            ("code_challenge", pkce_challenge.as_str()),
            ("code_challenge_method", "S256"),
        ],
    );
    redirect_with_cookies(&location, &[state_cookie])
}

async fn auth_google_callback(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(query): Query<AuthCallbackQuery>,
) -> Response {
    let Some((client_id, client_secret)) = state.auth_cfg.google_oauth.as_ref() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(raw_state_cookie) = crate::ops::extract_cookie(&headers, auth::OAUTH_STATE_COOKIE_NAME)
    else {
        return err_json(StatusCode::BAD_REQUEST, "OAuth state cookie is missing.");
    };
    let Some(oauth_state) =
        auth::verify_json_token::<auth::OAuthState>(&state.session_secret, raw_state_cookie)
    else {
        return err_json(StatusCode::BAD_REQUEST, "OAuth state is invalid or expired.");
    };
    if oauth_state.provider != "google"
        || !crate::ops::constant_time_eq(oauth_state.state.as_bytes(), query.state.as_bytes())
    {
        return err_json(StatusCode::BAD_REQUEST, "OAuth state mismatch.");
    }
    let Some(pkce_verifier) = oauth_state.pkce_verifier.as_deref() else {
        return err_json(StatusCode::BAD_REQUEST, "OAuth PKCE verifier is missing.");
    };
    let redirect_uri = format!("{}/api/auth/google/callback", state.auth_cfg.public_base_url);
    let (provider_uid, display_name) = match auth::complete_google_oauth(
        client_id,
        client_secret,
        &query.code,
        &redirect_uri,
        pkce_verifier,
    )
    .await
    {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!("Google OAuth failed: {e}");
            return err_json(StatusCode::BAD_GATEWAY, "Google sign-in failed.");
        }
    };
    finish_oauth_callback(
        &state,
        &headers,
        &oauth_state,
        accounts::OAuthProvider::Google,
        &provider_uid,
        &display_name,
    )
    .await
}

#[derive(Deserialize)]
struct UnlinkRequest {
    provider: accounts::OAuthProvider,
}

async fn auth_unlink(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<UnlinkRequest>,
) -> Response {
    let (account, _) = resolve_session(&state, &headers).await;
    let Some(acc) = account else {
        return err_json(StatusCode::UNAUTHORIZED, "Not signed in.");
    };
    match state
        .accounts
        .unlink_provider(&acc.account_id, body.provider)
        .await
    {
        Ok(_) => Json(json!({ "ok": true })).into_response(),
        Err(msg) => err_json(StatusCode::BAD_REQUEST, msg),
    }
}

async fn auth_me(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let session = auth::extract_session(&state.session_secret, &headers);
    let mut cookies: Vec<HeaderValue> = Vec::new();
    let account = match &session {
        Some(claims) => match resolve_session_account(&state, claims).await {
            Some(acc) => Some(acc),
            None => {
                if let Ok(value) = HeaderValue::from_str(&auth::build_cookie(
                    auth::SESSION_COOKIE_NAME,
                    "",
                    0,
                    state.cookie_secure,
                )) {
                    cookies.push(value);
                }
                None
            }
        },
        None => None,
    };
    let (authenticated, uid_short, name, tier, quota_snapshot) = if let Some(acc) = &account {
        let tier = resolve_account_tier(&state, acc).await;
        (
            true,
            auth::mask_uid(&acc.account_id),
            acc.display_name.clone(),
            tier,
            state.quota.snapshot_for_user(&acc.account_id, tier),
        )
    } else {
        let (did, cookie) = quota::extract_or_mint_device_id(
            &headers,
            &state.session_secret,
            state.cookie_secure,
        );
        if let Some(cookie) = cookie {
            cookies.push(cookie);
        }
        (
            false,
            String::new(),
            String::new(),
            plans::PlanTier::Free,
            state.quota.snapshot_for_guest(&did),
        )
    };
    let limits = tier.limits();
    let max_upload_mb = tier_upload_limit_mb(&state, tier);
    let mut res = Json(json!({
        "authenticated": authenticated,
        "uid_short": uid_short,
        "name": name,
        "plan": tier,
        "plan_label": limits.label,
        "max_upload_mb": max_upload_mb,
        "max_download_mb": tier_download_limit_mb(&state, tier),
        "quota": quota_snapshot,
        "providers": {
            "discord": state.auth_cfg.discord_oauth.is_some(),
            "google": state.auth_cfg.google_oauth.is_some()
        },
        "linked": {
            "discord": account.as_ref().is_some_and(|a| a.discord.is_some()),
            "google": account.as_ref().is_some_and(|a| a.google.is_some())
        }
    }))
    .into_response();
    for cookie in cookies {
        res.headers_mut().append(header::SET_COOKIE, cookie);
    }
    res
}

async fn auth_key_removed() -> StatusCode {
    StatusCode::NOT_FOUND
}

async fn auth_logout(State(state): State<Arc<AppState>>) -> Response {
    let cookie = auth::build_cookie(
        auth::SESSION_COOKIE_NAME,
        "",
        0,
        state.cookie_secure,
    );
    append_set_cookie(Json(json!({ "ok": true })).into_response(), &cookie)
}

fn build_router(state: Arc<AppState>, static_dir: &Path, allowed_origins: &[String]) -> Router {
    let pro_upload_bytes = plans::PlanTier::Premium
        .limits()
        .max_upload_mb
        .saturating_mul(1024 * 1024);
    let max_body = state.limits.max_upload_bytes().max(pro_upload_bytes) as usize;
    let api_routes = Router::new()
        .route("/health", get(get_health))
        .route("/healthz", get(get_health))
        .route("/api/config", get(get_config))
        .route("/api/stats", get(get_stats))
        .route("/api/auth/discord/start", get(auth_discord_start))
        .route("/api/auth/discord/callback", get(auth_discord_callback))
        .route("/api/auth/google/start", get(auth_google_start))
        .route("/api/auth/google/callback", get(auth_google_callback))
        .route("/api/auth/key", post(auth_key_removed))
        .route("/api/auth/unlink", post(auth_unlink))
        .route("/api/auth/me", get(auth_me))
        .route("/api/auth/logout", post(auth_logout))
        .route("/api/plans/catalog", get(plans_catalog))
        .route("/api/plans/requests", post(create_plan_request))
        .route("/api/plans/requests/me", get(my_plan_requests))
        .route(
            "/api/webhooks/payment",
            post(payment_webhook).layer(DefaultBodyLimit::max(64 * 1024)),
        )
        .route(
            "/api/report",
            post(submit_bug_report).layer(DefaultBodyLimit::max(report::REPORT_ROUTE_BODY_LIMIT)),
        )
        .route("/api/ops/login", post(ops_login))
        .route("/api/ops/logout", post(ops_logout))
        .route("/api/ops/stream", get(ops_stream))
        .route("/api/ops/plans", get(ops_plans_list))
        .route("/api/ops/plans/reload", post(ops_plans_reload))
        .route(
            "/api/ops/plans/:id",
            put(ops_plans_put).delete(ops_plans_delete),
        )
        .route("/api/ops/accounts", get(ops_accounts_list))
        .route("/api/ops/accounts/:id", delete(ops_accounts_delete))
        .route("/api/ops/requests", get(ops_requests_list))
        .route("/api/ops/requests/:id/approve", post(ops_request_approve))
        .route("/api/ops/requests/:id/reject", post(ops_request_reject))
        .route("/api/chunked-upload/init", post(init_chunked_upload))
        .route("/api/chunked-upload/:id", post(append_chunk).delete(abort_chunked_upload))
        .route("/api/chunked-upload/:id/complete", post(complete_chunked_upload))
        .route("/api/file-meta/:id", get(get_file_meta))
        .route("/api/preview", get(preview_media))
        .route("/api/thumb", get(proxy_thumbnail))
        .route("/api/download", post(start_download))
        .route("/api/compress", post(start_compress))
        .route("/api/convert", post(start_convert))
        .route("/api/status/:token", get(get_job_status))
        .route("/d/:id", get(download_result));

    let serve_dir = ServeDir::new(static_dir).fallback(ServeFile::new(static_dir.join("index.html")));
    Router::new()
        .merge(api_routes)
        .fallback_service(serve_dir)
        .layer(middleware::from_fn_with_state(state.clone(), ops_guard_middleware))
        .layer(middleware::from_fn(spa_cache_middleware))
        .layer(build_cors_layer(allowed_origins))
        .layer(DefaultBodyLimit::max(max_body))
        .with_state(state)
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            sig.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    tracing::info!("Shutdown signal received, stopping active jobs...");
}

#[tokio::main]
async fn main() {
    tracing_subscriber::registry()
        .with(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .with(tracing_subscriber::fmt::layer())
        .init();

    let cfg = config::AppConfig::from_env();
    for sub in ["uploads", "outputs", "jobs"] {
        let _ = tokio::fs::create_dir_all(cfg.tmp_dir.join(sub)).await;
    }

    let store = Arc::new(store::MemoryStore::with_paths(cfg.stats_file.clone(), cfg.tmp_dir.join("uploads")));
    let cleanup_store = store.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(60));
        loop {
            tick.tick().await;
            let count = cleanup_store.cleanup_expired().await;
            if count > 0 {
                tracing::info!("Cleaned up {count} expired items/files.");
            }
        }
    });

    let (shutdown_tx, _) = watch::channel(false);
    let ffmpeg_ready = media::check_ffmpeg_available();
    let ytdlp_ready = downloader::check_ytdlp_available();
    let gifsicle_ready = media::check_gifsicle_available();
    let gallery_dl_ready = downloader::check_gallery_dl_available();
    let ytdlp_env = std::env::var("YTDLP_BIN").unwrap_or_else(|_| "yt-dlp".to_string());
    let tool_paths = ops::OpsToolPaths {
        ffmpeg: ops::resolve_in_path(&media::resolve_binary("ffmpeg")),
        ytdlp: ops::resolve_in_path(&ytdlp_env),
        gallery_dl: downloader::resolve_gallery_dl_bin()
            .map(|p| p.to_string_lossy().into_owned())
            .or_else(|| ops::resolve_in_path("gallery-dl")),
        gifsicle: media::resolve_gifsicle_bin()
            .map(|p| p.to_string_lossy().into_owned())
            .or_else(|| ops::resolve_in_path("gifsicle")),
    };
    tracing::info!(
        "Config loaded: port={} max_upload_mb={} max_concurrent_jobs={} job_timeout_sec={} ffmpeg={} yt-dlp={} gallery-dl={} gifsicle={} ops={}",
        cfg.port,
        cfg.limits.max_upload_mb,
        cfg.limits.max_concurrent_jobs,
        cfg.job_timeout_sec,
        ffmpeg_ready,
        ytdlp_ready,
        gallery_dl_ready,
        gifsicle_ready,
        cfg.ops_token.is_some()
    );

    let state = Arc::new(AppState {
        store: store.clone(),
        media_sem: Arc::new(Semaphore::new(cfg.limits.max_concurrent_jobs)),
        heavy_dl_sem: Arc::new(Semaphore::new(2)),
        tmp_dir: cfg.tmp_dir.clone(),
        limits: cfg.limits.clone(),
        features: cfg.features.clone(),
        job_timeout_sec: cfg.job_timeout_sec,
        ffmpeg_ready,
        ytdlp_ready,
        gifsicle_ready,
        gallery_dl_ready,
        tool_paths,
        bug_report_webhook_url: cfg.bug_report_webhook_url.clone(),
        plan_webhook_url: cfg.plan_webhook_url.clone(),
        payment_webhook_secret: cfg.payment_webhook_secret.clone(),
        donation_min_vnd: cfg.donation_min_vnd,
        pro_min_vnd: cfg.pro_min_vnd,
        ops_token: cfg.ops_token.clone(),
        report_limiter: Arc::new(report::RateLimiter::new()),
        plan_req_limiter: Arc::new(report::RateLimiter::new()),
        plans: plans::PlansStore::load_or_empty(cfg.plans_file.clone()),
        accounts: accounts::AccountsStore::load_or_empty(cfg.accounts_file.clone()),
        requests: requests::RequestsStore::load_or_empty(cfg.requests_file.clone()),
        processed_payments: requests::ProcessedPaymentsStore::load_or_empty(
            cfg.payment_processed_file.clone(),
        ),
        plan_catalog: requests::PlanCatalogStore::load_or_placeholder(
            cfg.plan_catalog_file.clone(),
            cfg.limits.max_download_mb,
            cfg.limits.max_pro_download_mb,
            cfg.payment_env.clone(),
            cfg.donation_min_vnd,
            cfg.pro_min_vnd,
        ),
        quota: quota::QuotaTracker::new(),
        auth_cfg: auth::AuthConfig {
            public_base_url: cfg.public_base_url.clone(),
            discord_oauth: cfg.discord_oauth.clone(),
            google_oauth: cfg.google_oauth.clone(),
        },
        session_secret: cfg.session_secret.clone(),
        trust_proxy_headers: cfg.trust_proxy_headers,
        cookie_secure: cfg.cookie_secure,
        shutdown_tx: shutdown_tx.clone(),
        running_tasks: Arc::new(AtomicUsize::new(0)),
        tasks_idle: Arc::new(Notify::new()),
        active_users: Arc::new(std::sync::Mutex::new(std::collections::HashSet::new())),
    });

    let app = build_router(state.clone(), &cfg.static_dir, &cfg.allowed_origins);
    let addr: SocketAddr = format!("0.0.0.0:{}", cfg.port).parse().expect("Invalid address");
    tracing::info!("Cernia Rust backend listening on {addr}");
    let listener = tokio::net::TcpListener::bind(addr).await.unwrap();
    let shutdown_state = state.clone();
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
        .with_graceful_shutdown(async move {
            shutdown_signal().await;
            let _ = shutdown_state.shutdown_tx.send(true);
        })
        .await
        .unwrap();

    let wait_idle = async {
        while state.running_tasks.load(Ordering::SeqCst) > 0 {
            state.tasks_idle.notified().await;
        }
    };
    let _ = tokio::time::timeout(std::time::Duration::from_secs(10), wait_idle).await;
    store.fail_incomplete_jobs("Server restarted before job completed.").await;
    let _ = store.cleanup_expired().await;
    tracing::info!("Cernia Rust backend stopped cleanly.");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_state() -> Arc<AppState> {
        test_state_with_token(None)
    }

    fn test_state_with_token(ops_token: Option<&str>) -> Arc<AppState> {
        let dir = std::env::temp_dir().join(format!("cernia_api_{}", Uuid::new_v4()));
        let plans = plans::PlansStore::load_or_empty(dir.join("plans.json"));
        test_state_in(dir, plans, ops_token, auth::AuthConfig::default())
    }

    fn test_state_in(
        dir: PathBuf,
        plans: plans::PlansStore,
        ops_token: Option<&str>,
        auth_cfg: auth::AuthConfig,
    ) -> Arc<AppState> {
        let store = Arc::new(store::MemoryStore::with_paths(dir.join("stats.json"), dir.join("uploads")));
        let accounts = accounts::AccountsStore::load_or_empty(dir.join("accounts.json"));
        let requests_store = requests::RequestsStore::load_or_empty(dir.join("requests.json"));
        let processed_payments =
            requests::ProcessedPaymentsStore::load_or_empty(dir.join("sepay_processed.json"));
        let plan_catalog = requests::PlanCatalogStore::load_or_placeholder(
            dir.join("plan_catalog.json"),
            800,
            1500,
            requests::PlanCatalogPayment::default(),
            10_000,
            39_000,
        );
        let (shutdown_tx, _) = watch::channel(false);
        Arc::new(AppState {
            store,
            media_sem: Arc::new(Semaphore::new(3)),
            heavy_dl_sem: Arc::new(Semaphore::new(2)),
            tmp_dir: dir,
            limits: config::PlanLimits {
                max_upload_mb: 300,
                max_download_mb: 800,
                max_pro_download_mb: 1500,
                max_concurrent_jobs: 3,
                daily_free_jobs: Some(20),
                require_ad_after_limit: false,
            },
            active_users: Arc::new(std::sync::Mutex::new(std::collections::HashSet::new())),
            features: config::FeatureFlags {
                enable_pinterest: true,
                enable_reddit: true,
                enable_pixiv: true,
                enable_spotify: true,
                enable_soundcloud: true,
            },
            job_timeout_sec: 60,
            ffmpeg_ready: true,
            ytdlp_ready: true,
            gifsicle_ready: false,
            gallery_dl_ready: true,
            tool_paths: ops::OpsToolPaths {
                ffmpeg: Some("ffmpeg".into()),
                ytdlp: Some("yt-dlp".into()),
                gallery_dl: None,
                gifsicle: None,
            },
            bug_report_webhook_url: None,
            plan_webhook_url: None,
            payment_webhook_secret: None,
            donation_min_vnd: 10_000,
            pro_min_vnd: 39_000,
            ops_token: ops_token.map(str::to_string),
            report_limiter: Arc::new(report::RateLimiter::new()),
            plan_req_limiter: Arc::new(report::RateLimiter::new()),
            plans,
            accounts,
            requests: requests_store,
            processed_payments,
            plan_catalog,
            quota: quota::QuotaTracker::new(),
            auth_cfg,
            session_secret: b"test-session-secret".to_vec(),
            trust_proxy_headers: false,
            cookie_secure: false,
            shutdown_tx,
            running_tasks: Arc::new(AtomicUsize::new(0)),
            tasks_idle: Arc::new(Notify::new()),
        })
    }

    #[test]
    fn test_active_user_guard_releases_slot() {
        let active = Arc::new(std::sync::Mutex::new(std::collections::HashSet::new()));
        let first = ActiveUserGuard::try_acquire(&active, "u:a".into());
        assert!(first.is_some());
        assert!(ActiveUserGuard::try_acquire(&active, "u:a".into()).is_none());
        {
            let other = ActiveUserGuard::try_acquire(&active, "u:b".into());
            assert!(other.is_some());
        }
        drop(first);
        assert!(ActiveUserGuard::try_acquire(&active, "u:a".into()).is_some());
    }

    #[test]
    fn test_tier_download_limits() {
        let state = test_state();
        assert_eq!(tier_download_limit_mb(&state, plans::PlanTier::Free), 800);
        assert_eq!(tier_download_limit_mb(&state, plans::PlanTier::Donation), 800);
        assert_eq!(tier_download_limit_mb(&state, plans::PlanTier::Premium), 1500);
        assert_eq!(tier_download_limit_mb(&state, plans::PlanTier::Developer), 1500);
    }

    #[tokio::test]
    async fn test_auth_me_and_config_download_limits_guest_and_developer() {
        let origins = ["https://dev.c0mplex.site".to_string()];
        let state = test_state();
        let app = build_router(state.clone(), Path::new("."), &origins);

        let res = tower_http_call(
            &app,
            Request::builder()
                .uri("/api/auth/me")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let me: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        assert_eq!(me["authenticated"], false);
        assert_eq!(me["max_download_mb"], 800);

        let dev = state
            .accounts
            .login_or_create(accounts::OAuthProvider::Discord, "dev-1", "Dev User")
            .await
            .unwrap();
        state
            .plans
            .upsert(
                &dev.account_id,
                plans::UpsertPlanReq {
                    tier: plans::PlanTier::Developer,
                    days: Some(30),
                    add_days: None,
                    permanent: None,
                    note: Some("Dev".into()),
                },
            )
            .await
            .unwrap();
        let cookie = session_cookie_for(&state, &dev);

        let res = tower_http_call(
            &app,
            Request::builder()
                .uri("/api/auth/me")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        let me: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        assert_eq!(me["plan"], "developer");
        assert_eq!(me["plan_label"], "Developer Plan");
        assert_eq!(me["max_upload_mb"], 15_360);
        assert_eq!(me["max_download_mb"], 1500);

        let res = tower_http_call(
            &app,
            Request::builder()
                .uri("/api/config")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        let cfg_body: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        assert_eq!(cfg_body["max_upload_mb"], 15_360);
        assert_eq!(cfg_body["max_download_mb"], 1500);

        let pro = state
            .accounts
            .login_or_create(accounts::OAuthProvider::Google, "pro-1", "Pro User")
            .await
            .unwrap();
        state
            .plans
            .upsert(
                &pro.account_id,
                plans::UpsertPlanReq {
                    tier: plans::PlanTier::Premium,
                    days: Some(30),
                    add_days: None,
                    permanent: None,
                    note: Some("Pro".into()),
                },
            )
            .await
            .unwrap();
        let pro_cookie = session_cookie_for(&state, &pro);
        let res = tower_http_call(
            &app,
            Request::builder()
                .uri("/api/auth/me")
                .header(header::COOKIE, &pro_cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        let pro_me: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        assert_eq!(pro_me["plan"], "premium");
        assert_eq!(pro_me["max_upload_mb"], 800);
        assert_eq!(pro_me["max_download_mb"], 1500);
    }

    #[tokio::test]
    async fn test_heavy_download_slots_return_503_without_consuming_quota() {
        let origins = ["https://dev.c0mplex.site".to_string()];
        let state = test_state();
        let pro = state
            .accounts
            .login_or_create(accounts::OAuthProvider::Discord, "heavy-pro", "Pro User")
            .await
            .unwrap();
        state
            .plans
            .upsert(
                &pro.account_id,
                plans::UpsertPlanReq {
                    tier: plans::PlanTier::Premium,
                    days: Some(30),
                    add_days: None,
                    permanent: None,
                    note: Some("Pro".into()),
                },
            )
            .await
            .unwrap();
        let donation = state
            .accounts
            .login_or_create(
                accounts::OAuthProvider::Discord,
                "heavy-donation",
                "Donation User",
            )
            .await
            .unwrap();
        state
            .plans
            .upsert(
                &donation.account_id,
                plans::UpsertPlanReq {
                    tier: plans::PlanTier::Donation,
                    days: Some(30),
                    add_days: None,
                    permanent: None,
                    note: Some("Donation".into()),
                },
            )
            .await
            .unwrap();
        let pro_cookie = session_cookie_for(&state, &pro);
        let donation_cookie = session_cookie_for(&state, &donation);
        let app = build_router(state.clone(), Path::new("."), &origins);

        let _heavy1 = state.heavy_dl_sem.clone().acquire_owned().await.unwrap();
        let _heavy2 = state.heavy_dl_sem.clone().acquire_owned().await.unwrap();

        let download_req = |cookie: &str| {
            Request::builder()
                .method("POST")
                .uri("/api/download")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::COOKIE, cookie)
                .body(Body::from(
                    r#"{"url":"https://www.youtube.com/watch?v=_xwOiIMM2a4","platform":"youtube","format":"mp4"}"#,
                ))
                .unwrap()
        };

        let before_pro = state
            .quota
            .snapshot_for_user(&pro.account_id, plans::PlanTier::Premium);
        let res = tower_http_call(&app, download_req(&pro_cookie)).await;
        assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
        let after_pro = state
            .quota
            .snapshot_for_user(&pro.account_id, plans::PlanTier::Premium);
        assert_eq!(after_pro.download_used, before_pro.download_used);
        assert!(after_pro.download_used == 0, "quota must not be consumed on 503");
        assert!(!state
            .active_users
            .lock()
            .unwrap()
            .contains(&format!("u:{}", pro.account_id)));

        let _media_permits = vec![
            state.media_sem.clone().acquire_owned().await.unwrap(),
            state.media_sem.clone().acquire_owned().await.unwrap(),
            state.media_sem.clone().acquire_owned().await.unwrap(),
        ];
        let before_donation = state
            .quota
            .snapshot_for_user(&donation.account_id, plans::PlanTier::Donation);
        let res = tower_http_call(&app, download_req(&donation_cookie)).await;
        assert_eq!(res.status(), StatusCode::ACCEPTED);
        let after_donation = state
            .quota
            .snapshot_for_user(&donation.account_id, plans::PlanTier::Donation);
        assert_eq!(
            after_donation.download_used,
            before_donation.download_used + 1
        );
        let _ = state.shutdown_tx.send(true);
        let key = format!("u:{}", donation.account_id);
        let mut guard_released = false;
        for _ in 0..100 {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            if !state.active_users.lock().unwrap().contains(&key) {
                guard_released = true;
                break;
            }
        }
        assert!(guard_released, "ActiveUserGuard should be released on shutdown");
    }

    #[tokio::test]
    async fn test_active_job_rejects_second_request_without_consuming_quota() {
        let state = test_state();
        let app = build_router(
            state.clone(),
            Path::new("."),
            &["https://dev.c0mplex.site".to_string()],
        );
        let did = "device-429";
        let cookie = format!(
            "{}={}",
            quota::DEVICE_COOKIE_NAME,
            quota::sign_device_id(&state.session_secret, did)
        );
        state
            .active_users
            .lock()
            .unwrap()
            .insert(format!("d:{did}"));
        let before = state.quota.snapshot_for_guest(did);
        let boundary = "----CerniaGuard429";
        let body = format!("--{boundary}--\r\n");

        for uri in ["/api/compress", "/api/convert"] {
            let req = Request::builder()
                .method("POST")
                .uri(uri)
                .header(
                    header::CONTENT_TYPE,
                    format!("multipart/form-data; boundary={boundary}"),
                )
                .header(header::COOKIE, &cookie)
                .body(Body::from(body.clone()))
                .unwrap();
            let res = tower_http_call(&app, req).await;
            assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS, "{uri}");
        }

        let after = state.quota.snapshot_for_guest(did);
        assert_eq!(after.process_used, before.process_used);
    }

    #[tokio::test]
    async fn test_active_job_rejects_download_without_consuming_quota() {
        let state = test_state();
        let app = build_router(
            state.clone(),
            Path::new("."),
            &["https://dev.c0mplex.site".to_string()],
        );
        let did = "device-download-429";
        let cookie = format!(
            "{}={}",
            quota::DEVICE_COOKIE_NAME,
            quota::sign_device_id(&state.session_secret, did)
        );
        state
            .active_users
            .lock()
            .unwrap()
            .insert(format!("d:{did}"));
        let before = state.quota.snapshot_for_guest(did);
        let req = Request::builder()
            .method("POST")
            .uri("/api/download")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::COOKIE, &cookie)
            .body(Body::from(
                r#"{"url":"https://youtu.be/_xwOiIMM2a4","platform":"youtube","format":"mp4"}"#,
            ))
            .unwrap();
        let res = tower_http_call(&app, req).await;
        assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS);
        let after = state.quota.snapshot_for_guest(did);
        assert_eq!(after.download_used, before.download_used);
    }

    #[tokio::test]
    async fn test_429_keeps_existing_chunked_upload_file() {
        let state = test_state();
        let app = build_router(
            state.clone(),
            Path::new("."),
            &["https://dev.c0mplex.site".to_string()],
        );
        let did = "device-chunked-429";
        let cookie = format!(
            "{}={}",
            quota::DEVICE_COOKIE_NAME,
            quota::sign_device_id(&state.session_secret, did)
        );

        let res = tower_http_call(
            &app,
            Request::builder()
                .method("POST")
                .uri("/api/chunked-upload/init")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::COOKIE, &cookie)
                .body(Body::from(
                    r#"{"filename":"clip.mp4","total_bytes":4}"#,
                ))
                .unwrap(),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let init: Value = serde_json::from_slice(
            &to_bytes(res.into_body(), 16 * 1024).await.unwrap(),
        )
        .unwrap();
        let upload_id = init["upload_id"].as_str().unwrap().to_string();

        let res = tower_http_call(
            &app,
            Request::builder()
                .method("POST")
                .uri(format!("/api/chunked-upload/{upload_id}"))
                .header(header::CONTENT_TYPE, "application/octet-stream")
                .header(header::COOKIE, &cookie)
                .body(Body::from(vec![1u8, 2, 3, 4]))
                .unwrap(),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);

        let res = tower_http_call(
            &app,
            Request::builder()
                .method("POST")
                .uri(format!("/api/chunked-upload/{upload_id}/complete"))
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let complete: Value = serde_json::from_slice(
            &to_bytes(res.into_body(), 16 * 1024).await.unwrap(),
        )
        .unwrap();
        let file_id = complete["file_id"].as_str().unwrap().to_string();
        let file_path = state
            .store
            .files
            .read()
            .await
            .get(&file_id)
            .unwrap()
            .path
            .clone();

        state
            .active_users
            .lock()
            .unwrap()
            .insert(format!("d:{did}"));
        let boundary = "----CerniaChunk429";
        let body = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"source_file_id\"\r\n\r\n{file_id}\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"media_type\"\r\n\r\nvideo\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"target_mb\"\r\n\r\n8\r\n--{boundary}--\r\n"
        );
        let res = tower_http_call(
            &app,
            Request::builder()
                .method("POST")
                .uri("/api/compress")
                .header(
                    header::CONTENT_TYPE,
                    format!("multipart/form-data; boundary={boundary}"),
                )
                .header(header::COOKIE, &cookie)
                .body(Body::from(body))
                .unwrap(),
        )
        .await;
        assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS);
        assert!(file_path.exists(), "chunked upload must survive a 429");
        assert_eq!(state.quota.snapshot_for_guest(did).process_used, 0);
    }

    #[tokio::test]
    async fn test_append_chunk_refreshes_chunked_upload_expiry() {
        let state = test_state();
        let app = build_router(
            state.clone(),
            Path::new("."),
            &["https://dev.c0mplex.site".to_string()],
        );
        let res = tower_http_call(
            &app,
            Request::builder()
                .method("POST")
                .uri("/api/chunked-upload/init")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"filename":"slow.mp4","total_bytes":8}"#,
                ))
                .unwrap(),
        )
        .await;
        let init: Value = serde_json::from_slice(
            &to_bytes(res.into_body(), 16 * 1024).await.unwrap(),
        )
        .unwrap();
        let upload_id = init["upload_id"].as_str().unwrap().to_string();
        state
            .store
            .chunked_uploads
            .write()
            .await
            .get_mut(&upload_id)
            .unwrap()
            .expires_at = chrono::Utc::now() + chrono::Duration::seconds(1);

        let res = tower_http_call(
            &app,
            Request::builder()
                .method("POST")
                .uri(format!("/api/chunked-upload/{upload_id}"))
                .header(header::CONTENT_TYPE, "application/octet-stream")
                .body(Body::from(vec![1u8, 2, 3, 4]))
                .unwrap(),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let expires_at = state
            .store
            .chunked_uploads
            .read()
            .await
            .get(&upload_id)
            .unwrap()
            .expires_at;
        assert!(
            expires_at > chrono::Utc::now() + chrono::Duration::seconds(170),
            "append_chunk must refresh the upload TTL"
        );
    }

    #[tokio::test]
    async fn test_health_config_and_removed_routes() {
        let state = test_state();
        let app = build_router(state, Path::new("."), &["https://dev.c0mplex.site".to_string()]);

        let req = Request::builder().uri("/health").body(Body::empty()).unwrap();
        let res = tower_http_call(&app, req).await;
        assert_eq!(res.status(), StatusCode::OK);
        let body: Value = serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        assert_eq!(body["status"], "ok");
        assert_eq!(body["max_concurrent_jobs"], 3);

        let req = Request::builder().uri("/api/config").body(Body::empty()).unwrap();
        let res = tower_http_call(&app, req).await;
        assert_eq!(res.status(), StatusCode::OK);
        let body: Value = serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        assert_eq!(body["max_upload_mb"], 100);
        assert_eq!(body["max_download_mb"], 800);
        assert_eq!(body["max_concurrent_jobs"], 3);
        assert_eq!(body["features"]["pinterest"], true);
        assert_eq!(body["features"]["bug_report"], false);

        let req = Request::builder()
            .method("POST")
            .uri("/api/report")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"category":"ui","message":"bot spam message here","website":"http://spam"}"#))
            .unwrap();
        let res = tower_http_call(&app, req).await;
        assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);

        let req = Request::builder()
            .method("POST")
            .uri("/api/report")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"category":"ui","message":"real bug report message"}"#))
            .unwrap();
        let res = tower_http_call(&app, req).await;
        assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);

        let req = Request::builder()
            .method("POST")
            .uri("/api/download")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"url":"https://youtu.be/_xwOiIMM2a4","platform":"youtube","format":"png"}"#))
            .unwrap();
        let res = tower_http_call(&app, req).await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);

        for uri in ["/api/audio-video", "/api/image-tool", "/api/local-batch-images", "/api/discord-asset"] {
            let req = Request::builder().method("POST").uri(uri).body(Body::empty()).unwrap();
            let res = tower_http_call(&app, req).await;
            assert_ne!(res.status(), StatusCode::NOT_IMPLEMENTED, "route {uri} still returns 501");
        }
    }

    #[tokio::test]
    async fn test_compress_and_convert_accept_media_type_and_kind_aliases() {
        let state = test_state();
        let app = build_router(state, Path::new("."), &["https://dev.c0mplex.site".to_string()]);
        let boundary = "----CerniaTestBoundary";

        let comp_body = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"kind\"\r\n\r\nvideo\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"target_mb\"\r\n\r\n8\r\n--{boundary}--\r\n"
        );
        let req = Request::builder()
            .method("POST")
            .uri("/api/compress")
            .header(header::CONTENT_TYPE, format!("multipart/form-data; boundary={boundary}"))
            .body(Body::from(comp_body))
            .unwrap();
        let res = tower_http_call(&app, req).await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        let body: Value = serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        assert_eq!(body["detail"], "Please select a file.");

        let conv_body = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"kind\"\r\n\r\nvideo\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"format\"\r\n\r\nmp4\r\n--{boundary}--\r\n"
        );
        let req = Request::builder()
            .method("POST")
            .uri("/api/convert")
            .header(header::CONTENT_TYPE, format!("multipart/form-data; boundary={boundary}"))
            .body(Body::from(conv_body))
            .unwrap();
        let res = tower_http_call(&app, req).await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        let body: Value = serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        assert_eq!(body["detail"], "Please select a file.");
    }

    #[tokio::test]
    async fn test_ops_plans_routes_auth_and_crud() {
        let origins = ["https://dev.c0mplex.site".to_string()];

        let app = build_router(test_state(), Path::new("."), &origins);
        let req = Request::builder()
            .uri("/api/ops/plans")
            .body(Body::empty())
            .unwrap();
        let res = tower_http_call(&app, req).await;
        assert_eq!(res.status(), StatusCode::NOT_FOUND);

        let app = build_router(
            test_state_with_token(Some("secret-token")),
            Path::new("."),
            &origins,
        );

        let req = Request::builder()
            .uri("/api/ops/plans")
            .header(header::AUTHORIZATION, "Bearer wrong-token")
            .body(Body::empty())
            .unwrap();
        let res = tower_http_call(&app, req).await;
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

        let req = Request::builder()
            .uri("/api/ops/plans")
            .header(header::AUTHORIZATION, "Bearer secret-token")
            .body(Body::empty())
            .unwrap();
        let res = tower_http_call(&app, req).await;
        assert_eq!(res.status(), StatusCode::OK);

        let req = Request::builder()
            .method("PUT")
            .uri("/api/ops/plans/discord:42")
            .header(header::AUTHORIZATION, "Bearer secret-token")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"tier":"donation","days":30,"note":"tester"}"#))
            .unwrap();
        let res = tower_http_call(&app, req).await;
        assert_eq!(res.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        assert_eq!(body["plan"]["id"], "discord:42");
        assert_eq!(body["plan"]["tier"], "donation");
        assert!(body.get("raw_key").is_none());

        let req = Request::builder()
            .method("PUT")
            .uri("/api/ops/plans/key:vip1")
            .header(header::AUTHORIZATION, "Bearer secret-token")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"tier":"premium","days":30}"#))
            .unwrap();
        let res = tower_http_call(&app, req).await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);

        let req = Request::builder()
            .uri("/api/ops/plans")
            .header(header::AUTHORIZATION, "Bearer secret-token")
            .body(Body::empty())
            .unwrap();
        let res = tower_http_call(&app, req).await;
        assert_eq!(res.status(), StatusCode::OK);
        let raw_body = to_bytes(res.into_body(), 64 * 1024).await.unwrap();
        let text = String::from_utf8_lossy(&raw_body);
        assert!(text.contains("discord:42"));
        assert!(!text.contains("key:vip1"));
        assert!(!text.contains("key_hash"));

        let req = Request::builder()
            .method("DELETE")
            .uri("/api/ops/plans/discord:42")
            .header(header::AUTHORIZATION, "Bearer secret-token")
            .body(Body::empty())
            .unwrap();
        let res = tower_http_call(&app, req).await;
        assert_eq!(res.status(), StatusCode::OK);

        let req = Request::builder()
            .method("POST")
            .uri("/api/ops/plans/reload")
            .header(header::AUTHORIZATION, "Bearer secret-token")
            .body(Body::empty())
            .unwrap();
        let res = tower_http_call(&app, req).await;
        assert_eq!(res.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn test_auth_oauth_starts_link_and_account_session_flow() {
        let origins = ["https://dev.c0mplex.site".to_string()];

        let app = build_router(test_state(), Path::new("."), &origins);
        for uri in ["/api/auth/discord/start", "/api/auth/google/start"] {
            let req = Request::builder().uri(uri).body(Body::empty()).unwrap();
            let res = tower_http_call(&app, req).await;
            assert_eq!(res.status(), StatusCode::NOT_FOUND, "{uri}");
        }

        let auth_cfg = auth::AuthConfig {
            public_base_url: "https://cernia.test".to_string(),
            discord_oauth: Some(("discord-cid".into(), "discord-secret".into())),
            google_oauth: Some(("google-cid".into(), "google-secret".into())),
        };
        let dir = std::env::temp_dir().join(format!("cernia_auth_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let plans_path = dir.join("plans.json");
        let now = chrono::Utc::now();
        let plans_json = json!({
            "plans": {
                "discord:123": {
                    "tier": "donation",
                    "expires_at": (now + chrono::Duration::days(30)).to_rfc3339(),
                    "note": "Legacy",
                    "updated_at": now.to_rfc3339()
                },
                "google:456": {
                    "tier": "premium",
                    "expires_at": (now + chrono::Duration::days(30)).to_rfc3339(),
                    "note": "Legacy Google",
                    "updated_at": now.to_rfc3339()
                }
            }
        });
        std::fs::write(&plans_path, serde_json::to_string(&plans_json).unwrap()).unwrap();
        let plans = plans::PlansStore::load_or_empty(plans_path);
        let state = test_state_in(dir, plans, None, auth_cfg);
        let app = build_router(state.clone(), Path::new("."), &origins);

        let req = Request::builder()
            .uri("/api/auth/discord/start")
            .body(Body::empty())
            .unwrap();
        let res = tower_http_call(&app, req).await;
        assert_eq!(res.status(), StatusCode::FOUND);
        let loc = res
            .headers()
            .get(header::LOCATION)
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        assert!(loc.starts_with("https://discord.com/oauth2/authorize?"));
        assert!(loc.contains("client_id=discord-cid"));
        assert!(loc.contains(
            "redirect_uri=https%3A%2F%2Fcernia.test%2Fapi%2Fauth%2Fdiscord%2Fcallback"
        ));
        assert!(loc.contains("scope=identify"));
        assert!(loc.contains("state="));
        let cookie = res
            .headers()
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        assert!(cookie.starts_with("cernia_oauth_state="));
        assert!(cookie.contains("HttpOnly"));
        assert!(cookie.contains("SameSite=Lax"));

        let req = Request::builder()
            .uri("/api/auth/google/start")
            .body(Body::empty())
            .unwrap();
        let res = tower_http_call(&app, req).await;
        assert_eq!(res.status(), StatusCode::FOUND);
        let loc = res
            .headers()
            .get(header::LOCATION)
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        assert!(loc.starts_with("https://accounts.google.com/o/oauth2/v2/auth?"));
        assert!(loc.contains("scope=openid%20profile"));
        assert!(!loc.contains("email"));
        assert!(loc.contains("code_challenge="));
        assert!(loc.contains("code_challenge_method=S256"));
        let cookie = res
            .headers()
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        assert!(cookie.starts_with("cernia_oauth_state="));

        let req = Request::builder()
            .uri("/api/auth/google/start?mode=link")
            .body(Body::empty())
            .unwrap();
        let res = tower_http_call(&app, req).await;
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

        let req = Request::builder()
            .method("POST")
            .uri("/api/auth/key")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"key":"CRN-any"}"#))
            .unwrap();
        let res = tower_http_call(&app, req).await;
        assert_eq!(res.status(), StatusCode::NOT_FOUND);

        let oauth_state = auth::OAuthState {
            provider: "discord".to_string(),
            state: "login-state".to_string(),
            mode: "login".to_string(),
            link_account_id: None,
            pkce_verifier: None,
            exp: chrono::Utc::now().timestamp() + auth::OAUTH_STATE_TTL_SEC,
        };
        let res = finish_oauth_callback(
            &state,
            &HeaderMap::new(),
            &oauth_state,
            accounts::OAuthProvider::Discord,
            "123",
            "Tester",
        )
        .await;
        assert_eq!(res.status(), StatusCode::FOUND);
        assert_eq!(res.headers().get(header::LOCATION).unwrap(), "/");
        let session_set_cookie = set_cookie_header(&res, "cernia_session");
        assert!(session_set_cookie.contains("HttpOnly"));
        assert!(session_set_cookie.contains("SameSite=Lax"));
        let session_cookie = session_set_cookie.split(';').next().unwrap().to_string();

        let acc = state
            .accounts
            .find_by_provider(accounts::OAuthProvider::Discord, "123")
            .await
            .unwrap();
        assert!(state.plans.get_entry("discord:123").await.is_none());
        assert_eq!(
            state.plans.resolve_tier(&acc.account_id).await,
            plans::PlanTier::Donation
        );

        let req = Request::builder()
            .uri("/api/auth/me")
            .header(header::COOKIE, &session_cookie)
            .body(Body::empty())
            .unwrap();
        let res = tower_http_call(&app, req).await;
        assert_eq!(res.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        assert_eq!(body["authenticated"], true);
        assert_eq!(body["plan"], "donation");
        assert_eq!(body["plan_label"], "Donation Plan");
        assert_eq!(body["max_upload_mb"], 300);
        assert_eq!(body["name"], "Tester");
        assert!(body["uid_short"].as_str().unwrap().starts_with("acc_..."));
        assert_eq!(body["providers"]["discord"], true);
        assert_eq!(body["providers"]["google"], true);
        assert!(body["providers"].get("key").is_none());
        assert_eq!(body["linked"]["discord"], true);
        assert_eq!(body["linked"]["google"], false);

        let req = Request::builder()
            .uri("/api/auth/google/start?mode=link")
            .header(header::COOKIE, &session_cookie)
            .body(Body::empty())
            .unwrap();
        let res = tower_http_call(&app, req).await;
        assert_eq!(res.status(), StatusCode::FOUND);
        let state_set_cookie = set_cookie_header(&res, "cernia_oauth_state");
        let raw_state = state_set_cookie
            .split(';')
            .next()
            .unwrap()
            .trim_start_matches("cernia_oauth_state=");
        let parsed_state: auth::OAuthState =
            auth::verify_json_token(&state.session_secret, raw_state).unwrap();
        assert_eq!(parsed_state.mode, "link");
        assert_eq!(
            parsed_state.link_account_id.as_deref(),
            Some(acc.account_id.as_str())
        );

        let req = Request::builder()
            .method("POST")
            .uri("/api/auth/unlink")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::COOKIE, &session_cookie)
            .body(Body::from(r#"{"provider":"discord"}"#))
            .unwrap();
        let res = tower_http_call(&app, req).await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);

        let mismatched_state = auth::OAuthState {
            provider: "google".to_string(),
            state: "link-state".to_string(),
            mode: "link".to_string(),
            link_account_id: Some("acc_other".to_string()),
            pkce_verifier: None,
            exp: chrono::Utc::now().timestamp() + auth::OAUTH_STATE_TTL_SEC,
        };
        let res = finish_oauth_callback(
            &state,
            &HeaderMap::new(),
            &mismatched_state,
            accounts::OAuthProvider::Google,
            "456",
            "Google User",
        )
        .await;
        assert_eq!(res.status(), StatusCode::FOUND);
        assert_eq!(
            res.headers().get(header::LOCATION).unwrap(),
            "/?auth_error=link_session"
        );

        let mut link_headers = HeaderMap::new();
        link_headers.insert(
            header::COOKIE,
            HeaderValue::from_str(&session_cookie).unwrap(),
        );
        let link_state = auth::OAuthState {
            provider: "google".to_string(),
            state: "link-state".to_string(),
            mode: "link".to_string(),
            link_account_id: Some(acc.account_id.clone()),
            pkce_verifier: None,
            exp: chrono::Utc::now().timestamp() + auth::OAUTH_STATE_TTL_SEC,
        };
        let res = finish_oauth_callback(
            &state,
            &link_headers,
            &link_state,
            accounts::OAuthProvider::Google,
            "456",
            "Google User",
        )
        .await;
        assert_eq!(res.status(), StatusCode::FOUND);
        assert_eq!(
            res.headers().get(header::LOCATION).unwrap(),
            "/?auth_linked=google"
        );
        let linked_acc = state.accounts.get(&acc.account_id).await.unwrap();
        assert_eq!(linked_acc.google.as_deref(), Some("456"));

        let req = Request::builder()
            .uri("/api/auth/me")
            .header(header::COOKIE, &session_cookie)
            .body(Body::empty())
            .unwrap();
        let res = tower_http_call(&app, req).await;
        let body: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        assert_eq!(body["linked"]["discord"], true);
        assert_eq!(body["linked"]["google"], true);

        let req = Request::builder()
            .method("POST")
            .uri("/api/auth/unlink")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::COOKIE, &session_cookie)
            .body(Body::from(r#"{"provider":"google"}"#))
            .unwrap();
        let res = tower_http_call(&app, req).await;
        assert_eq!(res.status(), StatusCode::OK);
        let req = Request::builder()
            .method("POST")
            .uri("/api/auth/unlink")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::COOKIE, &session_cookie)
            .body(Body::from(r#"{"provider":"discord"}"#))
            .unwrap();
        let res = tower_http_call(&app, req).await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);

        let req = Request::builder()
            .method("POST")
            .uri("/api/auth/logout")
            .header(header::COOKIE, &session_cookie)
            .body(Body::empty())
            .unwrap();
        let res = tower_http_call(&app, req).await;
        assert_eq!(res.status(), StatusCode::OK);
        let clear_cookie = set_cookie_header(&res, "cernia_session");
        assert!(clear_cookie.starts_with("cernia_session=;"));
        assert!(clear_cookie.contains("Max-Age=0"));
    }

    #[tokio::test]
    async fn test_ops_accounts_lists_all_and_delete_cleans_plans() {
        let origins = ["https://dev.c0mplex.site".to_string()];
        let state = test_state_with_token(Some("secret-token"));
        let free = state
            .accounts
            .login_or_create(accounts::OAuthProvider::Discord, "free1", "Free User")
            .await
            .unwrap();
        let paid = state
            .accounts
            .login_or_create(accounts::OAuthProvider::Discord, "paid1", "Paid User")
            .await
            .unwrap();
        state
            .accounts
            .link_provider(&paid.account_id, accounts::OAuthProvider::Google, "gsub1")
            .await
            .unwrap();
        state
            .plans
            .upsert(
                "discord:paid1",
                plans::UpsertPlanReq {
                    tier: plans::PlanTier::Donation,
                    days: Some(30),
                    add_days: None,
                    permanent: None,
                    note: Some("Legacy".into()),
                },
            )
            .await
            .unwrap();
        state
            .plans
            .upsert(
                "google:orphan",
                plans::UpsertPlanReq {
                    tier: plans::PlanTier::Premium,
                    days: Some(30),
                    add_days: None,
                    permanent: None,
                    note: Some("Unassigned".into()),
                },
            )
            .await
            .unwrap();
        let app = build_router(state.clone(), Path::new("."), &origins);

        let res = tower_http_call(
            &app,
            Request::builder()
                .uri("/api/ops/accounts")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

        let res = tower_http_call(
            &app,
            Request::builder()
                .uri("/api/ops/accounts")
                .header(header::AUTHORIZATION, "Bearer secret-token")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let raw = to_bytes(res.into_body(), 64 * 1024).await.unwrap();
        let text = String::from_utf8_lossy(&raw);
        for secret in ["key_hash", "cernia_session", "secret-token"] {
            assert!(!text.contains(secret), "leaked {secret}");
        }
        let body: Value = serde_json::from_slice(&raw).unwrap();
        let accounts_arr = body["accounts"].as_array().unwrap();
        assert_eq!(accounts_arr.len(), 2);
        let free_view = accounts_arr
            .iter()
            .find(|a| a["account_id"] == free.account_id.as_str())
            .unwrap();
        assert_eq!(free_view["tier"], "free");
        assert_eq!(free_view["has_explicit_plan"], false);
        assert!(free_view["expires_at"].is_null());
        assert_eq!(free_view["note"], "");
        let paid_view = accounts_arr
            .iter()
            .find(|a| a["account_id"] == paid.account_id.as_str())
            .unwrap();
        assert_eq!(paid_view["plan_id"], "discord:paid1");
        assert_eq!(paid_view["tier"], "donation");
        assert_eq!(paid_view["has_explicit_plan"], true);
        assert_eq!(paid_view["discord_id"], "paid1");
        assert_eq!(paid_view["google_id"], "gsub1");
        let unassigned = body["unassigned_plans"].as_array().unwrap();
        assert!(unassigned.iter().any(|p| p["id"] == "google:orphan"));
        assert!(!unassigned.iter().any(|p| p["id"] == "discord:paid1"));

        let res = tower_http_call(
            &app,
            Request::builder()
                .method("DELETE")
                .uri(format!("/api/ops/accounts/{}", paid.account_id))
                .header(header::AUTHORIZATION, "Bearer secret-token")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        assert!(state.accounts.get(&paid.account_id).await.is_none());
        assert!(state.plans.get_entry("discord:paid1").await.is_none());
        assert!(state.plans.get_entry("google:gsub1").await.is_none());
        assert!(state.plans.get_entry(&paid.account_id).await.is_none());

        let res = tower_http_call(
            &app,
            Request::builder()
                .method("DELETE")
                .uri(format!("/api/ops/accounts/{}", paid.account_id))
                .header(header::AUTHORIZATION, "Bearer secret-token")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn test_plan_requests_user_and_ops_flow() {
        let origins = ["https://dev.c0mplex.site".to_string()];
        let state = test_state_with_token(Some("secret-token"));
        std::fs::create_dir_all(&state.tmp_dir).unwrap();
        let catalog_path = state.tmp_dir.join("plan_catalog.json");
        std::fs::write(
            &catalog_path,
            json!({
                "enabled": true,
                "currency": "VND",
                "payment": {
                    "bank_name": "Test Bank",
                    "account_number": "000000",
                    "account_holder": "CERNIA",
                    "qr_image_url": "",
                    "note_prefix": "CERNIA"
                },
                "tiers": {
                    "donation": { "price_display": "Từ 10.000đ", "duration_days": 15 },
                    "premium": { "price_display": "20k", "duration_days": 30 }
                }
            })
            .to_string(),
        )
        .unwrap();
        assert!(state
            .plan_catalog
            .reload(state.limits.max_download_mb, state.limits.max_pro_download_mb)
            .await
            .unwrap());

        let no_ops_app = build_router(test_state(), Path::new("."), &origins);
        let res = tower_http_call(
            &no_ops_app,
            Request::builder()
                .uri("/api/ops/requests")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(res.status(), StatusCode::NOT_FOUND);

        let acc = state
            .accounts
            .login_or_create(accounts::OAuthProvider::Discord, "plan-1", "Plan User")
            .await
            .unwrap();
        let session_token = auth::sign_json_token(
            &state.session_secret,
            &auth::SessionClaims {
                uid: acc.account_id.clone(),
                name: acc.display_name.clone(),
                exp: chrono::Utc::now().timestamp() + 3600,
            },
        );
        let cookie = format!("{}={}", auth::SESSION_COOKIE_NAME, session_token);
        let app = build_router(state.clone(), Path::new("."), &origins);

        let post_request = |cookie: &str, body: &str| {
            Request::builder()
                .method("POST")
                .uri("/api/plans/requests")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::COOKIE, cookie)
                .body(Body::from(body.to_string()))
                .unwrap()
        };

        let res = tower_http_call(
            &app,
            Request::builder()
                .uri("/api/plans/catalog")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        assert_eq!(body["enabled"], true);
        assert!(body["transfer_code"].is_null());
        let res = tower_http_call(
            &app,
            Request::builder()
                .uri("/api/plans/catalog")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        let body: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        assert!(body["transfer_code"].as_str().unwrap().starts_with("CERNIA "));

        let res = tower_http_call(
            &app,
            post_request("", r#"{"target_tier":"donation","amount_note":"50k"}"#),
        )
        .await;
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        let res = tower_http_call(
            &app,
            Request::builder()
                .method("POST")
                .uri("/api/plans/requests")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

        let res = tower_http_call(
            &app,
            post_request(&cookie, r#"{"target_tier":"donation","amount_note":"50k"}"#),
        )
        .await;
        assert_eq!(res.status(), StatusCode::CREATED);
        let created: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        let request_id = created["request"]["request_id"].as_str().unwrap().to_string();
        assert_eq!(created["request"]["status"], "pending");
        assert!(created["request"]["request_id"].as_str().unwrap().starts_with("req_"));
        assert!(created["request"]["transfer_code"]
            .as_str()
            .unwrap()
            .starts_with("CERNIA "));

        let res = tower_http_call(
            &app,
            post_request(&cookie, r#"{"target_tier":"donation","amount_note":"50k"}"#),
        )
        .await;
        assert_eq!(res.status(), StatusCode::CONFLICT);

        let res = tower_http_call(
            &app,
            Request::builder()
                .uri("/api/plans/requests/me")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        assert_eq!(body["requests"].as_array().unwrap().len(), 1);
        assert_eq!(body["requests"][0]["request_id"], request_id.as_str());

        let res = tower_http_call(
            &app,
            Request::builder()
                .uri("/api/ops/requests")
                .header(header::AUTHORIZATION, "Bearer wrong-token")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        let res = tower_http_call(
            &app,
            Request::builder()
                .uri("/api/ops/requests")
                .header(header::AUTHORIZATION, "Bearer secret-token")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        assert_eq!(body["requests"].as_array().unwrap().len(), 1);

        let approve_request = |id: &str| {
            Request::builder()
                .method("POST")
                .uri(format!("/api/ops/requests/{id}/approve"))
                .header(header::AUTHORIZATION, "Bearer secret-token")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"admin_note":"verified"}"#))
                .unwrap()
        };

        let res = tower_http_call(&app, approve_request(&request_id)).await;
        assert_eq!(res.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        assert_eq!(body["request"]["status"], "approved");
        assert_eq!(body["plan"]["tier"], "donation");
        let first_expiry: chrono::DateTime<chrono::Utc> =
            serde_json::from_value(body["plan"]["expires_at"].clone()).unwrap();
        let now = chrono::Utc::now();
        assert!(first_expiry > now + chrono::Duration::days(14));
        assert!(first_expiry <= now + chrono::Duration::days(16));

        let res = tower_http_call(
            &app,
            Request::builder()
                .uri("/api/auth/me")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        let me: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        assert_eq!(me["plan"], "donation");
        assert_eq!(me["plan_label"], "Donation Plan");
        assert_eq!(me["max_download_mb"], 800);
        let res = tower_http_call(
            &app,
            Request::builder()
                .uri("/api/config")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        let cfg_body: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        assert_eq!(cfg_body["max_download_mb"], 800);

        let res = tower_http_call(&app, approve_request(&request_id)).await;
        assert_eq!(res.status(), StatusCode::CONFLICT);
        let plan = state.plans.get_entry(&acc.account_id).await.unwrap();
        assert_eq!(plan.expires_at, Some(first_expiry));

        let acc2 = state
            .accounts
            .login_or_create(accounts::OAuthProvider::Discord, "plan-2", "Reject User")
            .await
            .unwrap();
        let session2 = auth::sign_json_token(
            &state.session_secret,
            &auth::SessionClaims {
                uid: acc2.account_id.clone(),
                name: acc2.display_name.clone(),
                exp: chrono::Utc::now().timestamp() + 3600,
            },
        );
        let cookie2 = format!("{}={}", auth::SESSION_COOKIE_NAME, session2);
        let res = tower_http_call(
            &app,
            post_request(&cookie2, r#"{"target_tier":"premium","amount_note":"100k"}"#),
        )
        .await;
        assert_eq!(res.status(), StatusCode::CREATED);
        let created2: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        let request_id2 = created2["request"]["request_id"].as_str().unwrap().to_string();
        let res = tower_http_call(
            &app,
            Request::builder()
                .method("POST")
                .uri(format!("/api/ops/requests/{request_id2}/reject"))
                .header(header::AUTHORIZATION, "Bearer secret-token")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"admin_note":"not received"}"#))
                .unwrap(),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        assert_eq!(body["request"]["status"], "rejected");
        assert!(state.plans.get_entry(&acc2.account_id).await.is_none());
        let res = tower_http_call(
            &app,
            Request::builder()
                .uri("/api/auth/me")
                .header(header::COOKIE, &cookie2)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        let me2: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        assert_eq!(me2["plan"], "free");
        assert_eq!(me2["max_download_mb"], 800);

        let acc3 = state
            .accounts
            .login_or_create(accounts::OAuthProvider::Discord, "plan-3", "Pro User")
            .await
            .unwrap();
        let cookie3 = session_cookie_for(&state, &acc3);
        let res = tower_http_call(
            &app,
            post_request(&cookie3, r#"{"target_tier":"premium","amount_note":"39.000đ"}"#),
        )
        .await;
        assert_eq!(res.status(), StatusCode::CREATED);
        let created3: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        let request_id3 = created3["request"]["request_id"].as_str().unwrap().to_string();
        let res = tower_http_call(&app, approve_request(&request_id3)).await;
        assert_eq!(res.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        assert_eq!(body["plan"]["tier"], "premium");
        let pro_expiry: chrono::DateTime<chrono::Utc> =
            serde_json::from_value(body["plan"]["expires_at"].clone()).unwrap();
        let now = chrono::Utc::now();
        assert!(pro_expiry > now + chrono::Duration::days(29));
        assert!(pro_expiry <= now + chrono::Duration::days(31));
        let res = tower_http_call(
            &app,
            Request::builder()
                .uri("/api/auth/me")
                .header(header::COOKIE, &cookie3)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        let me3: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        assert_eq!(me3["plan"], "premium");
        assert_eq!(me3["plan_label"], "Pro Plan");
        assert_eq!(me3["max_download_mb"], 1500);
        let res = tower_http_call(
            &app,
            Request::builder()
                .uri("/api/config")
                .header(header::COOKIE, &cookie3)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        let cfg_body: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        assert_eq!(cfg_body["max_download_mb"], 1500);

        let res = tower_http_call(
            &app,
            Request::builder()
                .method("POST")
                .uri("/api/ops/plans/reload")
                .header(header::AUTHORIZATION, "Bearer secret-token")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        assert_eq!(body["requests"], 3);
        assert_eq!(body["catalog"], true);
    }

    #[tokio::test]
    async fn test_approve_partial_failure_keeps_request_approved_and_returns_500() {
        let origins = ["https://dev.c0mplex.site".to_string()];
        let state = test_state_with_token(Some("secret-token"));
        std::fs::create_dir_all(&state.tmp_dir).unwrap();
        std::fs::write(
            state.tmp_dir.join("plan_catalog.json"),
            json!({
                "enabled": true,
                "payment": {
                    "bank_name": "Test Bank",
                    "account_number": "000000",
                    "account_holder": "CERNIA",
                    "note_prefix": "CERNIA"
                },
                "tiers": {
                    "donation": { "price_display": "10k", "duration_days": 15 },
                    "premium": { "price_display": "20k", "duration_days": 30 }
                }
            })
            .to_string(),
        )
        .unwrap();
        assert!(state
            .plan_catalog
            .reload(state.limits.max_download_mb, state.limits.max_pro_download_mb)
            .await
            .unwrap());

        let acc = state
            .accounts
            .login_or_create(accounts::OAuthProvider::Discord, "plan-fail", "Fail User")
            .await
            .unwrap();
        let session_token = auth::sign_json_token(
            &state.session_secret,
            &auth::SessionClaims {
                uid: acc.account_id.clone(),
                name: acc.display_name.clone(),
                exp: chrono::Utc::now().timestamp() + 3600,
            },
        );
        let cookie = format!("{}={}", auth::SESSION_COOKIE_NAME, session_token);
        let app = build_router(state.clone(), Path::new("."), &origins);

        let res = tower_http_call(
            &app,
            Request::builder()
                .method("POST")
                .uri("/api/plans/requests")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::COOKIE, &cookie)
                .body(Body::from(r#"{"target_tier":"donation","amount_note":"50k"}"#))
                .unwrap(),
        )
        .await;
        assert_eq!(res.status(), StatusCode::CREATED);
        let created: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        let request_id = created["request"]["request_id"].as_str().unwrap().to_string();

        std::fs::create_dir_all(state.tmp_dir.join("plans.json")).unwrap();

        let res = tower_http_call(
            &app,
            Request::builder()
                .method("POST")
                .uri(format!("/api/ops/requests/{request_id}/approve"))
                .header(header::AUTHORIZATION, "Bearer secret-token")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await;
        assert_eq!(res.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let body: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        let detail = body["detail"].as_str().unwrap();
        assert!(detail.contains("already approved"), "{detail}");
        assert!(detail.contains("+Donation"), "{detail}");
        assert!(detail.contains("+Pro"), "{detail}");
        assert!(state.plans.get_entry(&acc.account_id).await.is_none());
        assert_eq!(
            state.requests.get(&request_id).await.unwrap().status,
            requests::RequestStatus::Approved
        );

        let res = tower_http_call(
            &app,
            Request::builder()
                .method("POST")
                .uri(format!("/api/ops/requests/{request_id}/approve"))
                .header(header::AUTHORIZATION, "Bearer secret-token")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await;
        assert_eq!(res.status(), StatusCode::CONFLICT);
    }

    fn session_cookie_for(state: &AppState, acc: &accounts::AccountRecord) -> String {
        let token = auth::sign_json_token(
            &state.session_secret,
            &auth::SessionClaims {
                uid: acc.account_id.clone(),
                name: acc.display_name.clone(),
                exp: chrono::Utc::now().timestamp() + 3600,
            },
        );
        format!("{}={}", auth::SESSION_COOKIE_NAME, token)
    }

    fn set_cookie_header(res: &Response, name: &str) -> String {
        let prefix = format!("{name}=");
        res.headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find(|v| v.starts_with(&prefix))
            .unwrap_or_else(|| panic!("missing {name} cookie"))
            .to_string()
    }

    fn test_state_with_report_webhook() -> Arc<AppState> {
        test_state_with_report_webhook_url("https://discord.com/api/webhooks/1/test")
    }

    fn test_state_with_report_webhook_url(url: &str) -> Arc<AppState> {
        let mut state = test_state();
        Arc::get_mut(&mut state).unwrap().bug_report_webhook_url = Some(url.to_string());
        state
    }

    fn push_report_part(body: &mut Vec<u8>, boundary: &str, name: &str, filename: Option<&str>, data: &[u8]) {
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        match filename {
            Some(filename) => body.extend_from_slice(
                format!(
                    "Content-Disposition: form-data; name=\"{name}\"; filename=\"{filename}\"\r\nContent-Type: image/png\r\n\r\n"
                )
                .as_bytes(),
            ),
            None => body.extend_from_slice(
                format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n").as_bytes(),
            ),
        }
        body.extend_from_slice(data);
        body.extend_from_slice(b"\r\n");
    }

    fn report_multipart_request(boundary: &str, body: Vec<u8>) -> Request {
        Request::builder()
            .method("POST")
            .uri("/api/report")
            .header(
                header::CONTENT_TYPE,
                format!("multipart/form-data; boundary={boundary}"),
            )
            .body(Body::from(body))
            .unwrap()
    }

    #[tokio::test]
    async fn test_report_multipart_validation_limits_and_rate_limit() {
        let state = test_state_with_report_webhook();
        let app = build_router(
            state.clone(),
            Path::new("."),
            &["https://dev.c0mplex.site".to_string()],
        );
        let boundary = "----CerniaReportBoundary";
        let png: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

        let req = Request::builder()
            .method("POST")
            .uri("/api/report")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                r#"{"category":"ui","message":"bot spam message here","website":"http://spam"}"#,
            ))
            .unwrap();
        let res = tower_http_call(&app, req).await;
        assert_eq!(res.status(), StatusCode::OK);

        let mut body = Vec::new();
        push_report_part(&mut body, boundary, "category", None, b"ui");
        push_report_part(&mut body, boundary, "message", None, b"valid report message");
        push_report_part(
            &mut body,
            boundary,
            "image",
            Some("fake.png"),
            b"<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>",
        );
        body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
        let res = tower_http_call(&app, report_multipart_request(boundary, body)).await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        let err: Value = serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        assert!(err["detail"].as_str().unwrap().contains("Unsupported image format"));

        let mut body = Vec::new();
        push_report_part(&mut body, boundary, "category", None, b"ui");
        push_report_part(&mut body, boundary, "message", None, b"valid report message");
        push_report_part(&mut body, boundary, "image", Some("one.png"), png);
        push_report_part(&mut body, boundary, "image", Some("two.png"), png);
        body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
        let res = tower_http_call(&app, report_multipart_request(boundary, body)).await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        let err: Value = serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        assert_eq!(err["detail"], "Only one image attachment is allowed.");

        let mut oversized = png.to_vec();
        oversized.resize(report::MAX_REPORT_IMAGE_BYTES + 1, 0);
        let mut body = Vec::new();
        push_report_part(&mut body, boundary, "category", None, b"ui");
        push_report_part(&mut body, boundary, "message", None, b"valid report message");
        push_report_part(&mut body, boundary, "image", Some("big.png"), &oversized);
        body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
        let res = tower_http_call_with_limit(
            &app,
            report_multipart_request(boundary, body),
            12 * 1024 * 1024,
        )
        .await;
        assert_eq!(res.status(), StatusCode::PAYLOAD_TOO_LARGE);
        let err: Value = serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        assert_eq!(err["detail"], "Image exceeds the 10 MB limit.");

        let rate_state = test_state_with_report_webhook_url("https://example.invalid/not-discord");
        let rate_app = build_router(
            rate_state,
            Path::new("."),
            &["https://dev.c0mplex.site".to_string()],
        );
        let mut body = Vec::new();
        push_report_part(&mut body, boundary, "category", None, b"ui");
        push_report_part(&mut body, boundary, "message", None, b"valid report message");
        push_report_part(&mut body, boundary, "image", Some("one.png"), png);
        body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
        let res = tower_http_call(&rate_app, report_multipart_request(boundary, body.clone())).await;
        assert_eq!(res.status(), StatusCode::BAD_GATEWAY);
        let res = tower_http_call(&rate_app, report_multipart_request(boundary, body)).await;
        assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS);
    }

    #[tokio::test]
    async fn test_sepay_payment_webhook_auth_idempotency_and_tiers() {
        let origins = ["https://dev.c0mplex.site".to_string()];

        let unconfigured_app = build_router(test_state(), Path::new("."), &origins);
        let res = tower_http_call(
            &unconfigured_app,
            Request::builder()
                .method("POST")
                .uri("/api/webhooks/payment")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"id":1,"transferAmount":39000}"#))
                .unwrap(),
        )
        .await;
        assert_eq!(res.status(), StatusCode::NOT_FOUND);

        let dir = std::env::temp_dir().join(format!("cernia_sepay_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let plans = plans::PlansStore::load_or_empty(dir.join("plans.json"));
        let mut inner = Arc::try_unwrap(test_state_in(
            dir.clone(),
            plans,
            Some("ops-secret"),
            auth::AuthConfig::default(),
        ))
        .ok()
        .expect("unique state");
        inner.payment_webhook_secret = Some("sepay-secret-key".to_string());
        let state = Arc::new(inner);
        let app = build_router(state.clone(), Path::new("."), &origins);

        let acc_pro = state
            .accounts
            .login_or_create(accounts::OAuthProvider::Discord, "sepay-pro", "Pro Buyer")
            .await
            .unwrap();
        let acc_donate = state
            .accounts
            .login_or_create(accounts::OAuthProvider::Google, "sepay-don", "Donor")
            .await
            .unwrap();
        let catalog = state.plan_catalog.get().await;
        let pro_code = catalog.transfer_code_for(&acc_pro.account_id);
        let donate_code = catalog.transfer_code_for(&acc_donate.account_id);

        let pending_req = state
            .requests
            .create_pending(
                &acc_pro.account_id,
                &acc_pro.display_name,
                plans::PlanTier::Premium,
                &pro_code,
                "39.000đ",
                "",
            )
            .await
            .unwrap();

        let post_webhook = |auth_hdr: Option<&str>, body: Value| {
            let mut b = Request::builder()
                .method("POST")
                .uri("/api/webhooks/payment")
                .header(header::CONTENT_TYPE, "application/json");
            if let Some(h) = auth_hdr {
                b = b.header(header::AUTHORIZATION, h);
            }
            b.body(Body::from(body.to_string())).unwrap()
        };

        let res = tower_http_call(
            &app,
            post_webhook(None, json!({ "id": 100, "transferAmount": 39000, "content": pro_code })),
        )
        .await;
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        let res = tower_http_call(
            &app,
            post_webhook(
                Some("Apikey wrong-secret"),
                json!({ "id": 100, "transferAmount": 39000, "content": pro_code }),
            ),
        )
        .await;
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

        let res = tower_http_call(
            &app,
            post_webhook(
                Some("Apikey sepay-secret-key"),
                json!({
                    "id": 9001,
                    "transferType": "in",
                    "transferAmount": 39000,
                    "content": format!("MBVCB thanh toan {pro_code}")
                }),
            ),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        assert_eq!(body["ok"], true);
        assert_eq!(body["tier"], "premium");
        assert_eq!(body["days_added"], 30);
        let pro_plan = state.plans.get_entry(&acc_pro.account_id).await.unwrap();
        assert_eq!(pro_plan.tier, plans::PlanTier::Premium);
        let first_exp = pro_plan.expires_at.unwrap();
        let now = chrono::Utc::now();
        assert!(first_exp > now + chrono::Duration::days(29));
        assert!(first_exp <= now + chrono::Duration::days(31));
        assert_eq!(
            state.requests.get(&pending_req.request_id).await.unwrap().status,
            requests::RequestStatus::Approved
        );

        let res = tower_http_call(
            &app,
            post_webhook(
                Some("Apikey sepay-secret-key"),
                json!({
                    "id": 9001,
                    "transferType": "in",
                    "transferAmount": 39000,
                    "content": format!("MBVCB thanh toan {pro_code}")
                }),
            ),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let dup_body: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        assert_eq!(dup_body["duplicate"], true);
        assert_eq!(
            state.plans.get_entry(&acc_pro.account_id).await.unwrap().expires_at,
            Some(first_exp)
        );

        let res = tower_http_call(
            &app,
            post_webhook(
                Some("Bearer sepay-secret-key"),
                json!({
                    "id": "tx-don-1",
                    "transferType": "in",
                    "transferAmount": 15000,
                    "content": donate_code.replace(' ', "")
                }),
            ),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        assert_eq!(body["tier"], "donation");
        assert_eq!(body["days_added"], 15);
        let don_plan = state.plans.get_entry(&acc_donate.account_id).await.unwrap();
        assert_eq!(don_plan.tier, plans::PlanTier::Donation);
        let don_exp = don_plan.expires_at.unwrap();
        assert!(don_exp > now + chrono::Duration::days(14));
        assert!(don_exp <= now + chrono::Duration::days(16));

        let acc_untouched = state
            .accounts
            .login_or_create(accounts::OAuthProvider::Discord, "sepay-none", "Untouched")
            .await
            .unwrap();
        let untouched_code = catalog.transfer_code_for(&acc_untouched.account_id);

        let res = tower_http_call(
            &app,
            post_webhook(
                Some("Apikey sepay-secret-key"),
                json!({
                    "id": 9002,
                    "transferType": "out",
                    "transferAmount": 50000,
                    "content": untouched_code
                }),
            ),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        assert_eq!(body["ignored"], "not_incoming");

        let res = tower_http_call(
            &app,
            post_webhook(
                Some("Apikey sepay-secret-key"),
                json!({
                    "id": 9003,
                    "transferType": "in",
                    "transferAmount": 5000,
                    "content": untouched_code
                }),
            ),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        assert_eq!(body["ignored"], "below_min");

        let res = tower_http_call(
            &app,
            post_webhook(
                Some("Apikey sepay-secret-key"),
                json!({
                    "id": 9004,
                    "transferType": "in",
                    "transferAmount": 50000,
                    "content": "chuyen tien an trua khong co ma"
                }),
            ),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        assert_eq!(body["ignored"], "unmatched");
        assert!(state.plans.get_entry(&acc_untouched.account_id).await.is_none());
    }

    fn sepay_test_state(dir: PathBuf) -> Arc<AppState> {
        let plans = plans::PlansStore::load_or_empty(dir.join("plans.json"));
        let mut inner = Arc::try_unwrap(test_state_in(
            dir,
            plans,
            None,
            auth::AuthConfig::default(),
        ))
        .ok()
        .expect("unique state");
        inner.payment_webhook_secret = Some("sepay-secret-key".to_string());
        Arc::new(inner)
    }

    fn sepay_post(body: Value) -> Request {
        Request::builder()
            .method("POST")
            .uri("/api/webhooks/payment")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::AUTHORIZATION, "Apikey sepay-secret-key")
            .body(Body::from(body.to_string()))
            .unwrap()
    }

    #[tokio::test]
    async fn test_sepay_webhook_missing_transfer_type_is_ignored() {
        let origins = ["https://dev.c0mplex.site".to_string()];
        let dir = std::env::temp_dir().join(format!("cernia_sepay_in_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let state = sepay_test_state(dir);
        let app = build_router(state.clone(), Path::new("."), &origins);
        let acc = state
            .accounts
            .login_or_create(accounts::OAuthProvider::Discord, "sepay-no-type", "No Type")
            .await
            .unwrap();
        let code = state
            .plan_catalog
            .get()
            .await
            .transfer_code_for(&acc.account_id);

        let res = tower_http_call(
            &app,
            sepay_post(json!({
                "id": 7100,
                "transferAmount": 39000,
                "content": format!("MBVCB {code}")
            })),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        assert_eq!(body["ok"], true);
        assert_eq!(body["ignored"], "not_incoming");
        assert!(state.plans.get_entry(&acc.account_id).await.is_none());
    }

    #[tokio::test]
    async fn test_sepay_webhook_persist_failure_500_then_retry_is_duplicate() {
        let origins = ["https://dev.c0mplex.site".to_string()];
        let dir = std::env::temp_dir().join(format!("cernia_sepay_disk_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(dir.join("sepay_processed.json")).unwrap();
        let state = sepay_test_state(dir);
        let app = build_router(state.clone(), Path::new("."), &origins);
        let acc = state
            .accounts
            .login_or_create(accounts::OAuthProvider::Discord, "sepay-disk", "Disk Fail")
            .await
            .unwrap();
        let code = state
            .plan_catalog
            .get()
            .await
            .transfer_code_for(&acc.account_id);
        let payload = json!({
            "id": "tx-disk-fail",
            "transferType": "in",
            "transferAmount": 39000,
            "content": format!("MBVCB {code}")
        });

        let res = tower_http_call(&app, sepay_post(payload.clone())).await;
        assert_eq!(res.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let plan = state.plans.get_entry(&acc.account_id).await.unwrap();
        let first_exp = plan.expires_at.unwrap();
        let events = state.store.recent_ops_events().await;
        assert!(
            events
                .iter()
                .any(|e| e.level == "error" && e.message.contains("CRITICAL SePay persist failed")),
            "ops event must record the critical persist failure"
        );

        let res = tower_http_call(&app, sepay_post(payload)).await;
        assert_eq!(res.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        assert_eq!(body["duplicate"], true);
        assert_eq!(
            state.plans.get_entry(&acc.account_id).await.unwrap().expires_at,
            Some(first_exp)
        );
    }

    #[tokio::test]
    async fn test_plans_catalog_amount_bank_transfer_code_without_secret() {
        let origins = ["https://dev.c0mplex.site".to_string()];
        let dir = std::env::temp_dir().join(format!("cernia_catalog_api_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("plan_catalog.json"),
            json!({
                "enabled": true,
                "currency": "VND",
                "payment": {
                    "bank_name": "Test Bank",
                    "account_number": "000000",
                    "account_holder": "CERNIA",
                    "qr_image_url": "",
                    "note_prefix": "CERNIA"
                },
                "tiers": {
                    "donation": { "price_display": "10.000đ", "amount_vnd": 10000, "duration_days": 15 },
                    "premium": { "price_display": "39.000đ / tháng", "amount_vnd": 39000, "duration_days": 30 }
                }
            })
            .to_string(),
        )
        .unwrap();
        let plans = plans::PlansStore::load_or_empty(dir.join("plans.json"));
        let mut inner = Arc::try_unwrap(test_state_in(
            dir,
            plans,
            None,
            auth::AuthConfig::default(),
        ))
        .ok()
        .expect("unique state");
        inner.payment_webhook_secret = Some("super-secret-webhook-token".to_string());
        let state = Arc::new(inner);
        assert!(state
            .plan_catalog
            .reload(state.limits.max_download_mb, state.limits.max_pro_download_mb)
            .await
            .unwrap());
        let acc = state
            .accounts
            .login_or_create(accounts::OAuthProvider::Discord, "catalog-api", "Catalog User")
            .await
            .unwrap();
        let code = state
            .plan_catalog
            .get()
            .await
            .transfer_code_for(&acc.account_id);
        let token = auth::sign_json_token(
            &state.session_secret,
            &auth::SessionClaims {
                uid: acc.account_id.clone(),
                name: acc.display_name.clone(),
                exp: chrono::Utc::now().timestamp() + 3600,
            },
        );
        let cookie = format!("{}={}", auth::SESSION_COOKIE_NAME, token);
        let app = build_router(state, Path::new("."), &origins);
        let res = tower_http_call(
            &app,
            Request::builder()
                .uri("/api/plans/catalog")
                .header(header::COOKIE, cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let raw = to_bytes(res.into_body(), 32 * 1024).await.unwrap();
        let text = String::from_utf8_lossy(&raw);
        assert!(!text.contains("super-secret-webhook-token"));
        let body: Value = serde_json::from_slice(&raw).unwrap();
        assert_eq!(body["enabled"], true);
        assert_eq!(body["tiers"]["donation"]["amount_vnd"], 10000);
        assert_eq!(body["tiers"]["premium"]["amount_vnd"], 39000);
        assert_eq!(body["payment"]["bank_name"], "Test Bank");
        assert_eq!(body["payment"]["account_number"], "000000");
        assert_eq!(body["payment"]["account_holder"], "CERNIA");
        assert_eq!(body["transfer_code"], code);
    }

    #[tokio::test]
    async fn test_sepay_webhook_pro_active_renewal_and_no_downgrade() {
        let origins = ["https://dev.c0mplex.site".to_string()];
        let dir = std::env::temp_dir().join(format!("cernia_sepay_pro_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let plans = plans::PlansStore::load_or_empty(dir.join("plans.json"));
        let mut inner = Arc::try_unwrap(test_state_in(
            dir,
            plans,
            Some("ops-secret"),
            auth::AuthConfig::default(),
        ))
        .ok()
        .expect("unique state");
        inner.payment_webhook_secret = Some("sepay-secret-key".to_string());
        let state = Arc::new(inner);
        let app = build_router(state.clone(), Path::new("."), &origins);

        let acc = state
            .accounts
            .login_or_create(accounts::OAuthProvider::Discord, "pro-keep", "Pro Keep")
            .await
            .unwrap();
        let code = state
            .plan_catalog
            .get()
            .await
            .transfer_code_for(&acc.account_id);

        let initial = state
            .plans
            .upsert(
                &acc.account_id,
                plans::UpsertPlanReq {
                    tier: plans::PlanTier::Premium,
                    days: Some(10),
                    add_days: None,
                    permanent: None,
                    note: Some("Initial Pro".into()),
                },
            )
            .await
            .unwrap();
        let exp0 = initial.expires_at.unwrap();

        let don_req = state
            .requests
            .create_pending(
                &acc.account_id,
                &acc.display_name,
                plans::PlanTier::Donation,
                &code,
                "10.000đ",
                "",
            )
            .await
            .unwrap();

        let post_webhook = |body: Value| {
            Request::builder()
                .method("POST")
                .uri("/api/webhooks/payment")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, "Apikey sepay-secret-key")
                .body(Body::from(body.to_string()))
                .unwrap()
        };

        let res = tower_http_call(
            &app,
            post_webhook(json!({
                "id": "tx-pro-10k",
                "transferType": "in",
                "transferAmount": 10000,
                "content": format!("MBVCB {code}")
            })),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        assert_eq!(body["tier"], "premium");
        assert_eq!(body["added_seconds"], 664_615);
        assert_eq!(body["days_added"], 7);
        let after_10k = state.plans.get_entry(&acc.account_id).await.unwrap();
        assert_eq!(after_10k.tier, plans::PlanTier::Premium);
        let exp1 = after_10k.expires_at.unwrap();
        assert_eq!(exp1, exp0 + chrono::Duration::seconds(664_615));
        assert_eq!(
            state.requests.get(&don_req.request_id).await.unwrap().status,
            requests::RequestStatus::Pending
        );

        let res = tower_http_call(
            &app,
            post_webhook(json!({
                "id": "tx-pro-39k",
                "transferType": "in",
                "transferAmount": 39000,
                "content": format!("MBVCB {code}")
            })),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 16 * 1024).await.unwrap()).unwrap();
        assert_eq!(body["tier"], "premium");
        assert_eq!(body["added_seconds"], 30 * 86_400);
        assert_eq!(body["days_added"], 30);
        let after_39k = state.plans.get_entry(&acc.account_id).await.unwrap();
        assert_eq!(after_39k.tier, plans::PlanTier::Premium);
        assert_eq!(
            after_39k.expires_at.unwrap(),
            exp1 + chrono::Duration::days(30)
        );
    }

    async fn tower_http_call(app: &Router, req: Request) -> Response {
        tower_http_call_with_limit(app, req, 64 * 1024).await
    }

    async fn tower_http_call_with_limit(app: &Router, req: Request, body_limit: usize) -> Response {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app_clone = app.clone();
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, app_clone).await;
        });
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        let url = format!("http://{addr}{}", req.uri());
        let mut rb = match *req.method() {
            Method::POST => client.post(&url),
            Method::PUT => client.put(&url),
            Method::DELETE => client.delete(&url),
            _ => client.get(&url),
        };
        if let Some(ct) = req.headers().get(header::CONTENT_TYPE) {
            rb = rb.header(header::CONTENT_TYPE, ct.to_str().unwrap());
        }
        if let Some(auth) = req.headers().get(header::AUTHORIZATION) {
            rb = rb.header(header::AUTHORIZATION, auth.to_str().unwrap());
        }
        if let Some(cookie) = req.headers().get(header::COOKIE) {
            rb = rb.header(header::COOKIE, cookie.to_str().unwrap());
        }
        let body_bytes = to_bytes(req.into_body(), body_limit).await.unwrap();
        if !body_bytes.is_empty() {
            rb = rb.body(body_bytes);
        }
        let resp = rb.send().await.unwrap();
        let status = StatusCode::from_u16(resp.status().as_u16()).unwrap();
        let mut builder = Response::builder().status(status);
        for (name, value) in resp.headers() {
            if let Ok(v) = HeaderValue::from_bytes(value.as_bytes()) {
                builder = builder.header(name.as_str(), v);
            }
        }
        let bytes = resp.bytes().await.unwrap();
        srv.abort();
        builder.body(Body::from(bytes)).unwrap()
    }
}
