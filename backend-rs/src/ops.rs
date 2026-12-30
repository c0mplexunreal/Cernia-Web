use crate::store::{OpsEvent, OpsSample, FILE_TTL_SEC};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::sse::Event;
use futures_core::Stream;
use serde::Serialize;
use std::convert::Infallible;
use std::path::Path;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::SystemTime;
use tokio::time::{interval, Interval};

pub const OPS_COOKIE_NAME: &str = "cernia_ops_session";
const MAX_TMP_ARTIFACTS: usize = 40;
const LARGE_TMP_BYTES: u64 = 50 * 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct OpsToolsStatus {
    pub ffmpeg: bool,
    pub ytdlp: bool,
    pub gallery_dl: bool,
    pub gifsicle: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct OpsToolPaths {
    pub ffmpeg: Option<String>,
    pub ytdlp: Option<String>,
    pub gallery_dl: Option<String>,
    pub gifsicle: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TmpArtifact {
    pub name: String,
    pub bytes: u64,
    pub age_sec: u64,
    pub kind: String,
}

#[derive(Serialize)]
pub struct OpsSnapshot {
    pub ts_ms: i64,
    pub uptime_sec: u64,
    pub active_jobs: u64,
    pub queued_jobs: u64,
    pub done_count: u64,
    pub failed_count: u64,
    pub fallback_count: u64,
    pub max_concurrent_jobs: usize,
    pub job_timeout_sec: u64,
    pub rss_mb: Option<f64>,
    pub tmp_bytes: u64,
    pub cookies_enabled: bool,
    pub tools: OpsToolsStatus,
    pub tool_paths: OpsToolPaths,
    pub samples: Vec<OpsSample>,
    pub artifacts: Vec<TmpArtifact>,
    pub events: Vec<OpsEvent>,
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn extract_cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let raw = headers.get(header::COOKIE)?.to_str().ok()?;
    for part in raw.split(';') {
        let trimmed = part.trim();
        if let Some((k, v)) = trimmed.split_once('=') {
            if k.trim() == name {
                return Some(v.trim());
            }
        }
    }
    None
}

pub fn extract_bearer<'a>(headers: &'a HeaderMap) -> Option<&'a str> {
    let raw = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    raw.strip_prefix("Bearer ").map(str::trim)
}

pub fn check_ops_auth(configured_token: Option<&str>, headers: &HeaderMap) -> StatusCode {
    let Some(expected) = configured_token.filter(|s| !s.is_empty()) else {
        return StatusCode::NOT_FOUND;
    };
    let expected_bytes = expected.as_bytes();
    if let Some(bearer) = extract_bearer(headers) {
        if constant_time_eq(bearer.as_bytes(), expected_bytes) {
            return StatusCode::OK;
        }
    }
    if let Some(cookie) = extract_cookie(headers, OPS_COOKIE_NAME) {
        if constant_time_eq(cookie.as_bytes(), expected_bytes) {
            return StatusCode::OK;
        }
    }
    StatusCode::UNAUTHORIZED
}

pub fn build_session_cookie(token: &str) -> Option<HeaderValue> {
    let val = format!("{OPS_COOKIE_NAME}={token}; Path=/; HttpOnly; SameSite=Lax");
    HeaderValue::from_str(&val).ok()
}

pub fn build_clear_cookie() -> HeaderValue {
    HeaderValue::from_static("cernia_ops_session=; Path=/; Max-Age=0; HttpOnly; SameSite=Lax")
}

pub fn read_rss_mb() -> Option<f64> {
    #[cfg(target_os = "linux")]
    {
        let statm = std::fs::read_to_string("/proc/self/statm").ok()?;
        let resident_pages: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;
        let bytes = resident_pages.saturating_mul(4096);
        Some((bytes as f64) / (1024.0 * 1024.0))
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

pub fn resolve_in_path(bin: &str) -> Option<String> {
    let p = Path::new(bin);
    if p.is_file() {
        return Some(p.to_string_lossy().into_owned());
    }
    let path_var = std::env::var_os("PATH")?;
    #[cfg(windows)]
    let exts = ["", ".exe", ".cmd", ".bat"];
    #[cfg(not(windows))]
    let exts = [""];
    for dir in std::env::split_paths(&path_var) {
        for ext in exts {
            let cand = dir.join(format!("{bin}{ext}"));
            if cand.is_file() {
                return Some(cand.to_string_lossy().into_owned());
            }
        }
    }
    None
}

fn classify_artifact(name: &str, bytes: u64, age_sec: u64) -> Option<&'static str> {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".mbtree") || lower.ends_with(".mbtree.temp") {
        return Some("mbtree");
    }
    if lower.starts_with("pass") && (lower.ends_with(".log") || lower.ends_with(".log.temp")) {
        return Some("passlog");
    }
    if lower.ends_with(".part") || lower.ends_with(".tmp") || lower.ends_with(".temp") {
        return Some("temp");
    }
    if age_sec > (FILE_TTL_SEC as u64) {
        return Some("expired");
    }
    if bytes >= LARGE_TMP_BYTES {
        return Some("large");
    }
    None
}

pub fn scan_tmp_dir(tmp_dir: &Path) -> (u64, Vec<TmpArtifact>) {
    let now = SystemTime::now();
    let mut total = 0u64;
    let mut artifacts = Vec::new();
    scan_recursive(tmp_dir, tmp_dir, now, &mut total, &mut artifacts);
    artifacts.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| b.age_sec.cmp(&a.age_sec)));
    artifacts.truncate(MAX_TMP_ARTIFACTS);
    (total, artifacts)
}

fn scan_recursive(
    root: &Path,
    dir: &Path,
    now: SystemTime,
    total: &mut u64,
    artifacts: &mut Vec<TmpArtifact>,
) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_dir() {
            scan_recursive(root, &path, now, total, artifacts);
        } else if meta.is_file() {
            let bytes = meta.len();
            *total = total.saturating_add(bytes);
            let age_sec = meta
                .modified()
                .ok()
                .and_then(|t| now.duration_since(t).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let fname = entry.file_name().to_string_lossy().into_owned();
            if let Some(kind) = classify_artifact(&fname, bytes, age_sec) {
                let rel = path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                artifacts.push(TmpArtifact {
                    name: rel,
                    bytes,
                    age_sec,
                    kind: kind.to_string(),
                });
            }
        }
    }
}

pub struct TickStream<F> {
    tick: Interval,
    fut: Option<Pin<Box<dyn std::future::Future<Output = Event> + Send>>>,
    make_event: F,
}

impl<F, Fut> TickStream<F>
where
    F: Fn() -> Fut + Unpin,
    Fut: std::future::Future<Output = Event> + Send + 'static,
{
    pub fn new(period: std::time::Duration, make_event: F) -> Self {
        Self {
            tick: interval(period),
            fut: None,
            make_event,
        }
    }
}

impl<F, Fut> Stream for TickStream<F>
where
    F: Fn() -> Fut + Unpin,
    Fut: std::future::Future<Output = Event> + Send + 'static,
{
    type Item = Result<Event, Infallible>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        loop {
            if let Some(fut) = this.fut.as_mut() {
                match fut.as_mut().poll(cx) {
                    Poll::Ready(ev) => {
                        this.fut = None;
                        return Poll::Ready(Some(Ok(ev)));
                    }
                    Poll::Pending => return Poll::Pending,
                }
            }
            match this.tick.poll_tick(cx) {
                Poll::Ready(_) => {
                    this.fut = Some(Box::pin((this.make_event)()));
                }
                Poll::Pending => return Poll::Pending,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn test_ops_auth_status_codes() {
        let empty = HeaderMap::new();
        assert_eq!(check_ops_auth(None, &empty), StatusCode::NOT_FOUND);
        assert_eq!(check_ops_auth(Some(""), &empty), StatusCode::NOT_FOUND);

        let token = Some("super-secret-token");
        assert_eq!(check_ops_auth(token, &empty), StatusCode::UNAUTHORIZED);

        let mut wrong_bearer = HeaderMap::new();
        wrong_bearer.insert(header::AUTHORIZATION, "Bearer wrong-token".parse().unwrap());
        assert_eq!(check_ops_auth(token, &wrong_bearer), StatusCode::UNAUTHORIZED);

        let mut ok_bearer = HeaderMap::new();
        ok_bearer.insert(header::AUTHORIZATION, "Bearer super-secret-token".parse().unwrap());
        assert_eq!(check_ops_auth(token, &ok_bearer), StatusCode::OK);

        let mut ok_cookie = HeaderMap::new();
        ok_cookie.insert(
            header::COOKIE,
            "other=1; cernia_ops_session=super-secret-token".parse().unwrap(),
        );
        assert_eq!(check_ops_auth(token, &ok_cookie), StatusCode::OK);
    }

    #[test]
    fn test_constant_time_eq() {
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"abc", b"ab"));
    }

    #[test]
    fn test_scan_tmp_dir_detects_passlog_and_mbtree() {
        let dir = std::env::temp_dir().join(format!("cernia_ops_{}", Uuid::new_v4()));
        let sub = dir.join("jobs").join("j1");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("pass_abc-0.log"), b"logdata").unwrap();
        std::fs::write(sub.join("pass_abc-0.log.mbtree"), b"mbtreedata").unwrap();
        std::fs::write(sub.join("normal.mp4"), b"1234").unwrap();

        let (total, arts) = scan_tmp_dir(&dir);
        assert_eq!(total, 7 + 10 + 4);
        assert_eq!(arts.len(), 2);
        assert!(arts.iter().any(|a| a.kind == "passlog"));
        assert!(arts.iter().any(|a| a.kind == "mbtree"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
