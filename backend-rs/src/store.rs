use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Instant, SystemTime};
use tokio::sync::{Mutex, RwLock};
use uuid::Uuid;

pub const FILE_TTL_SEC: i64 = 180;
pub const CHUNKED_UPLOAD_TTL_SEC: i64 = 180;
pub const ORPHAN_UPLOAD_TTL_SEC: u64 = 180;
pub const ORPHAN_JOB_TTL_SEC: u64 = 1800;
pub const MAX_OPS_EVENTS: usize = 100;
pub const MAX_OPS_SAMPLES: usize = 60;

#[derive(Debug, Clone, Serialize)]
pub struct OpsEvent {
    pub ts: DateTime<Utc>,
    pub level: String,
    pub job_id: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct OpsSample {
    pub ts_ms: i64,
    pub active: u64,
    pub queued: u64,
}

pub fn sanitize_ops_message(msg: &str) -> String {
    let mut out = String::with_capacity(msg.len().min(220));
    let mut rest = msg;
    while let Some(pos) = rest.find("http://").or_else(|| rest.find("https://")) {
        out.push_str(&rest[..pos]);
        let after = &rest[pos..];
        let end = after
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ')' | ']'))
            .unwrap_or(after.len());
        let url = &after[..end];
        if let Some(q) = url.find('?') {
            out.push_str(&url[..q]);
            out.push_str("?[redacted]");
        } else {
            out.push_str(url);
        }
        rest = &after[end..];
    }
    out.push_str(rest);
    let mut masked = out;
    for key in ["token=", "sessionid=", "auth_token=", "cookie=", "Bearer "] {
        if let Some(idx) = masked.find(key) {
            let start = idx + key.len();
            let tail = &masked[start..];
            let end_rel = tail
                .find(|c: char| c.is_whitespace() || matches!(c, ';' | '&' | '"' | '\''))
                .unwrap_or(tail.len());
            masked.replace_range(start..start + end_rel, "[redacted]");
        }
    }
    masked.chars().take(220).collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobState {
    Queued,
    Processing,
    Done,
    Failed,
}

#[derive(Debug, Clone)]
pub struct JobStatus {
    pub token: String,
    pub status: JobState,
    pub message: String,
    pub progress: u8,
    pub file_id: Option<String>,
    pub filename: Option<String>,
    pub original_bytes: Option<u64>,
    pub output_bytes: Option<u64>,
    pub duration_sec: Option<f64>,
    pub discord_sent: bool,
    pub note: Option<String>,
    pub files: Option<serde_json::Value>,
    pub created_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

fn job_expired(job: &JobStatus, now: DateTime<Utc>) -> bool {
    match job.status {
        JobState::Queued | JobState::Processing => {
            now >= job.created_at + Duration::seconds(ORPHAN_JOB_TTL_SEC as i64)
        }
        JobState::Done | JobState::Failed => {
            now >= job.finished_at.unwrap_or(job.created_at) + Duration::seconds(FILE_TTL_SEC)
        }
    }
}

#[derive(Debug, Clone)]
pub struct StoredFile {
    pub file_id: String,
    pub path: PathBuf,
    pub download_name: String,
    pub media_type: String,
    pub size_bytes: u64,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct ChunkedUploadMeta {
    pub path: PathBuf,
    pub filename: String,
    pub total_bytes: u64,
    pub received_bytes: u64,
    pub expires_at: DateTime<Utc>,
}

pub fn sanitize_download_name(name: &str, fallback_ext: &str) -> String {
    let raw = name.replace('\\', "/");
    let base = Path::new(&raw)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .trim();
    let cleaned: String = base
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '"' | '\\' | '/' | ';') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let mut out = cleaned
        .trim_start_matches(|c: char| c == '.' || c == ' ')
        .to_string();

    let dot_ext = if fallback_ext.is_empty() {
        String::new()
    } else if fallback_ext.starts_with('.') {
        fallback_ext.to_ascii_lowercase()
    } else {
        format!(".{}", fallback_ext.to_ascii_lowercase())
    };

    if out.is_empty() || out == "." || out == ".." {
        return format!("cernia_output{dot_ext}");
    }
    if out.chars().count() > 120 {
        let p = Path::new(&out);
        let stem: String = p
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("cernia_output")
            .chars()
            .take(100)
            .collect();
        let ext: String = p
            .extension()
            .and_then(|s| s.to_str())
            .map(|e| format!(".{}", e.chars().take(19).collect::<String>()))
            .unwrap_or_default();
        out = format!("{stem}{ext}");
    }
    if !dot_ext.is_empty() && !out.to_ascii_lowercase().ends_with(&dot_ext) {
        let stem = Path::new(&out)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("cernia_output");
        out = format!("{stem}{dot_ext}");
    }
    out
}

pub struct MemoryStore {
    pub jobs: RwLock<HashMap<String, JobStatus>>,
    pub files: RwLock<HashMap<String, StoredFile>>,
    pub chunked_uploads: RwLock<HashMap<String, ChunkedUploadMeta>>,
    ops_events: RwLock<VecDeque<OpsEvent>>,
    ops_samples: RwLock<VecDeque<OpsSample>>,
    stats_path: PathBuf,
    uploads_dir: PathBuf,
    active_paths: Arc<std::sync::Mutex<HashMap<PathBuf, usize>>>,
    stats_write_lock: Mutex<()>,
    total_completed: AtomicU64,
    failed_count: AtomicU64,
    fallback_count: AtomicU64,
    started_at: Instant,
}

impl MemoryStore {
    pub fn new() -> Self {
        Self::with_paths(PathBuf::from("data/stats.json"), PathBuf::from("tmp/uploads"))
    }

    pub fn with_paths(stats_path: PathBuf, uploads_dir: PathBuf) -> Self {
        let initial = load_total_completed(&stats_path);
        Self {
            jobs: RwLock::new(HashMap::new()),
            files: RwLock::new(HashMap::new()),
            chunked_uploads: RwLock::new(HashMap::new()),
            ops_events: RwLock::new(VecDeque::with_capacity(MAX_OPS_EVENTS)),
            ops_samples: RwLock::new(VecDeque::with_capacity(MAX_OPS_SAMPLES)),
            stats_path,
            uploads_dir,
            active_paths: Arc::new(std::sync::Mutex::new(HashMap::new())),
            stats_write_lock: Mutex::new(()),
            total_completed: AtomicU64::new(initial),
            failed_count: AtomicU64::new(0),
            fallback_count: AtomicU64::new(0),
            started_at: Instant::now(),
        }
    }

    pub async fn record_ops_event(&self, level: &str, job_id: &str, message: &str) {
        let mut events = self.ops_events.write().await;
        if events.len() >= MAX_OPS_EVENTS {
            events.pop_front();
        }
        let short_id: String = job_id.chars().take(8).collect();
        events.push_back(OpsEvent {
            ts: Utc::now(),
            level: level.to_string(),
            job_id: short_id,
            message: sanitize_ops_message(message),
        });
    }

    pub async fn recent_ops_events(&self) -> Vec<OpsEvent> {
        self.ops_events.read().await.iter().rev().cloned().collect()
    }

    pub async fn record_ops_sample(&self, active: u64, queued: u64) -> Vec<OpsSample> {
        let mut samples = self.ops_samples.write().await;
        if samples.len() >= MAX_OPS_SAMPLES {
            samples.pop_front();
        }
        samples.push_back(OpsSample {
            ts_ms: Utc::now().timestamp_millis(),
            active,
            queued,
        });
        samples.iter().cloned().collect()
    }

    pub fn ops_counts(&self) -> (u64, u64, u64) {
        (
            self.total_completed.load(Ordering::Relaxed),
            self.failed_count.load(Ordering::Relaxed),
            self.fallback_count.load(Ordering::Relaxed),
        )
    }

    pub fn uptime_seconds(&self) -> u64 {
        self.started_at.elapsed().as_secs()
    }

    pub fn total_completed(&self) -> u64 {
        self.total_completed.load(Ordering::Relaxed)
    }

    pub async fn active_jobs_count(&self) -> u64 {
        let (processing, queued) = self.job_counts().await;
        processing + queued
    }

    pub async fn job_counts(&self) -> (u64, u64) {
        let now = Utc::now();
        let mut processing = 0u64;
        let mut queued = 0u64;
        for j in self.jobs.read().await.values() {
            if job_expired(j, now) {
                continue;
            }
            match j.status {
                JobState::Processing => processing += 1,
                JobState::Queued => queued += 1,
                _ => {}
            }
        }
        (processing, queued)
    }

    pub async fn fail_incomplete_jobs(&self, reason: &str) {
        let now = Utc::now();
        let failed_ids: Vec<String> = {
            let mut jobs = self.jobs.write().await;
            let mut ids = Vec::new();
            for job in jobs.values_mut() {
                if matches!(job.status, JobState::Queued | JobState::Processing) {
                    job.status = JobState::Failed;
                    job.finished_at = Some(now);
                    job.message = reason.to_string();
                    ids.push(job.token.clone());
                }
            }
            ids
        };
        for id in failed_ids {
            self.failed_count.fetch_add(1, Ordering::Relaxed);
            self.record_ops_event("error", &id, reason).await;
        }
    }

    async fn persist_total_completed(&self, count: u64) {
        let _guard = self.stats_write_lock.lock().await;
        let path = self.stats_path.clone();
        let _ = tokio::task::spawn_blocking(move || {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let tmp = path.with_extension("json.tmp");
            let body = format!("{{\n  \"total_completed\": {count}\n}}");
            if std::fs::write(&tmp, body).is_ok() {
                let _ = std::fs::rename(&tmp, &path);
            }
        })
        .await;
    }

    pub async fn create_job(&self, token: String, message: impl Into<String>) {
        let now = Utc::now();
        let job = JobStatus {
            token: token.clone(),
            status: JobState::Queued,
            message: message.into(),
            progress: 0,
            file_id: None,
            filename: None,
            original_bytes: None,
            output_bytes: None,
            duration_sec: None,
            discord_sent: false,
            note: None,
            files: None,
            created_at: now,
            finished_at: None,
        };
        self.jobs.write().await.insert(token, job);
    }

    pub async fn get_job(&self, token: &str) -> Option<JobStatus> {
        let now = Utc::now();
        let expired = {
            let jobs = self.jobs.read().await;
            match jobs.get(token) {
                Some(j) if !job_expired(j, now) => return Some(j.clone()),
                Some(_) => true,
                None => return None,
            }
        };
        if expired {
            self.jobs.write().await.remove(token);
        }
        None
    }

    pub async fn update_job(&self, token: &str, f: impl FnOnce(&mut JobStatus)) {
        let (new_total, event) = {
            let mut jobs = self.jobs.write().await;
            let Some(job) = jobs.get_mut(token) else {
                return;
            };
            let prev = job.status.clone();
            f(job);
            if prev != job.status && matches!(job.status, JobState::Done | JobState::Failed) {
                job.finished_at = Some(Utc::now());
            }
            job.progress = job.progress.min(100);
            let total = if prev != JobState::Done && job.status == JobState::Done {
                Some(self.total_completed.fetch_add(1, Ordering::Relaxed) + 1)
            } else {
                None
            };
            let ev = if prev != job.status && matches!(job.status, JobState::Done | JobState::Failed) {
                if job.status == JobState::Failed {
                    self.failed_count.fetch_add(1, Ordering::Relaxed);
                    let label = job.filename.as_deref().unwrap_or(&job.message);
                    Some(("error", label.to_string()))
                } else {
                    let is_fallback = job
                        .note
                        .as_deref()
                        .is_some_and(|n| n.to_ascii_lowercase().contains("compatibility mode"));
                    if is_fallback {
                        self.fallback_count.fetch_add(1, Ordering::Relaxed);
                        let label = job.note.as_deref().unwrap_or("Used compatibility mode");
                        Some(("warn", label.to_string()))
                    } else {
                        let label = job.filename.as_deref().unwrap_or(&job.message);
                        Some(("ok", label.to_string()))
                    }
                }
            } else {
                None
            };
            (total, ev)
        };
        if let Some((level, msg)) = event {
            self.record_ops_event(level, token, &msg).await;
        }
        if let Some(total) = new_total {
            self.persist_total_completed(total).await;
        }
    }

    pub async fn register_file(
        &self,
        path: PathBuf,
        download_name: String,
        media_type: String,
    ) -> String {
        let now = Utc::now();
        let file_id = Uuid::new_v4().to_string();
        let fallback_ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
        let safe_name = sanitize_download_name(&download_name, fallback_ext);
        let size_bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let stored = StoredFile {
            file_id: file_id.clone(),
            path,
            download_name: safe_name,
            media_type,
            size_bytes,
            created_at: now,
            expires_at: now + Duration::seconds(FILE_TTL_SEC),
        };
        self.files.write().await.insert(file_id.clone(), stored);
        file_id
    }

    pub async fn get_file(&self, file_id: &str) -> Option<StoredFile> {
        let now = Utc::now();
        let stale = {
            let mut files = self.files.write().await;
            match files.get_mut(file_id) {
                Some(f) if now < f.expires_at && f.path.is_file() => {
                    if f.expires_at - now < Duration::seconds(60) {
                        f.expires_at = now + Duration::seconds(60);
                    }
                    return Some(f.clone());
                }
                Some(_) => true,
                None => return None,
            }
        };
        if stale {
            if let Some(f) = self.files.write().await.remove(file_id) {
                let _ = tokio::fs::remove_file(&f.path).await;
            }
        }
        None
    }

    pub fn protect_file(&self, path: PathBuf) -> ActivePathGuard {
        let mut active = self
            .active_paths
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *active.entry(path.clone()).or_insert(0) += 1;
        ActivePathGuard {
            path,
            active_paths: Arc::clone(&self.active_paths),
        }
    }

    pub async fn cleanup_expired(&self) -> usize {
        let now = Utc::now();
        let mut removed = 0usize;

        {
            let mut jobs = self.jobs.write().await;
            let before = jobs.len();
            jobs.retain(|_, j| !job_expired(j, now));
            removed += before - jobs.len();
        }

        let mut active_paths: HashSet<PathBuf> = self
            .active_paths
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .keys()
            .cloned()
            .collect();
        let mut to_delete = Vec::new();
        {
            let mut files = self.files.write().await;
            files.retain(|_, f| {
                if now < f.expires_at {
                    active_paths.insert(f.path.clone());
                    true
                } else {
                    to_delete.push(f.path.clone());
                    false
                }
            });
        }
        {
            let mut chunks = self.chunked_uploads.write().await;
            chunks.retain(|_, c| {
                if now < c.expires_at {
                    active_paths.insert(c.path.clone());
                    true
                } else {
                    to_delete.push(c.path.clone());
                    false
                }
            });
        }
        for p in to_delete {
            if active_paths.contains(&p) {
                continue;
            }
            let _ = tokio::fs::remove_file(p).await;
            removed += 1;
        }

        let sys_now = SystemTime::now();
        let tmp_root = self.uploads_dir.parent().unwrap_or(&self.uploads_dir);
        for sub in ["uploads", "outputs"] {
            let dir = tmp_root.join(sub);
            if let Ok(rd) = std::fs::read_dir(&dir) {
                for entry in rd.flatten() {
                    let p = entry.path();
                    if !p.is_file() || active_paths.contains(&p) {
                        continue;
                    }
                    let is_orphan = entry
                        .metadata()
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| sys_now.duration_since(t).ok())
                        .map_or(false, |d| d.as_secs() > ORPHAN_UPLOAD_TTL_SEC);
                    if is_orphan && tokio::fs::remove_file(&p).await.is_ok() {
                        removed += 1;
                    }
                }
            }
        }
        let jobs_dir = tmp_root.join("jobs");
        if let Ok(rd) = std::fs::read_dir(&jobs_dir) {
            for entry in rd.flatten() {
                let p = entry.path();
                let is_stale = entry
                    .metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| sys_now.duration_since(t).ok())
                    .map_or(false, |d| d.as_secs() > ORPHAN_JOB_TTL_SEC);
                if !is_stale {
                    continue;
                }
                let ok = if p.is_dir() {
                    tokio::fs::remove_dir_all(&p).await.is_ok()
                } else {
                    tokio::fs::remove_file(&p).await.is_ok()
                };
                if ok {
                    removed += 1;
                }
            }
        }
        removed
    }
}

pub struct ActivePathGuard {
    path: PathBuf,
    active_paths: Arc<std::sync::Mutex<HashMap<PathBuf, usize>>>,
}

impl Drop for ActivePathGuard {
    fn drop(&mut self) {
        let mut active = self
            .active_paths
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(count) = active.get_mut(&self.path) {
            *count -= 1;
            if *count == 0 {
                active.remove(&self.path);
            }
        }
    }
}

fn load_total_completed(path: &Path) -> u64 {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
        .and_then(|v| v["total_completed"].as_u64())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sanitize_download_name() {
        assert_eq!(sanitize_download_name("../../evil\"name", "mp4"), "evil_name.mp4");
        assert_eq!(sanitize_download_name("cơm thố.mp4", "mp4"), "cơm thố.mp4");
        assert_eq!(sanitize_download_name("...", "png"), "cernia_output.png");
    }

    #[tokio::test]
    async fn test_stats_persist_and_cleanup() {
        let dir = std::env::temp_dir().join(format!("cernia_st_{}", Uuid::new_v4()));
        let stats = dir.join("stats.json");
        let uploads = dir.join("uploads");
        let s1 = MemoryStore::with_paths(stats.clone(), uploads.clone());
        s1.create_job("t1".into(), "q").await;
        s1.update_job("t1", |j| j.status = JobState::Done).await;
        let s2 = MemoryStore::with_paths(stats, uploads);
        assert_eq!(s2.total_completed(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    fn set_modified_time(path: &Path, secs: u64) {
        use std::os::windows::fs::OpenOptionsExt;
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(0x02000000)
            .open(path)
            .unwrap();
        file.set_modified(SystemTime::now() - std::time::Duration::from_secs(secs))
            .unwrap();
    }

    #[cfg(not(windows))]
    fn set_modified_time(path: &Path, secs: u64) {
        let file = std::fs::File::open(path).unwrap();
        file.set_modified(SystemTime::now() - std::time::Duration::from_secs(secs))
            .unwrap();
    }

    #[tokio::test]
    async fn test_cleanup_removes_stale_outputs_and_jobs_but_keeps_active() {
        let dir = std::env::temp_dir().join(format!("cernia_cleanup_{}", Uuid::new_v4()));
        let uploads = dir.join("uploads");
        let outputs = dir.join("outputs");
        let jobs = dir.join("jobs");
        std::fs::create_dir_all(&uploads).unwrap();
        std::fs::create_dir_all(&outputs).unwrap();
        let stale_job = jobs.join("stale_job");
        std::fs::create_dir_all(&stale_job).unwrap();
        let young_job = jobs.join("young_job");
        std::fs::create_dir_all(&young_job).unwrap();
        std::fs::write(outputs.join("stale.mp4"), b"x").unwrap();
        std::fs::write(outputs.join("fresh.mp4"), b"x").unwrap();
        let active_out = outputs.join("active.mp4");
        std::fs::write(&active_out, b"x").unwrap();
        std::fs::write(uploads.join("stale.bin"), b"x").unwrap();
        let active_in = uploads.join("active.bin");
        std::fs::write(&active_in, b"x").unwrap();
        std::fs::write(stale_job.join("a.part"), b"x").unwrap();
        std::fs::write(young_job.join("b.part"), b"x").unwrap();
        std::fs::write(jobs.join("fresh_job.part"), b"x").unwrap();
        set_modified_time(&outputs.join("stale.mp4"), 200);
        set_modified_time(&active_out, 200);
        set_modified_time(&uploads.join("stale.bin"), 200);
        set_modified_time(&active_in, 200);
        set_modified_time(&stale_job.join("a.part"), 31 * 60);
        set_modified_time(&stale_job, 31 * 60);
        set_modified_time(&young_job.join("b.part"), 400);
        set_modified_time(&young_job, 400);

        let store = MemoryStore::with_paths(dir.join("stats.json"), uploads.clone());
        store
            .register_file(active_out.clone(), "active.mp4".into(), "video/mp4".into())
            .await;
        store.chunked_uploads.write().await.insert(
            "u1".into(),
            ChunkedUploadMeta {
                path: active_in.clone(),
                filename: "active.bin".into(),
                total_bytes: 1,
                received_bytes: 1,
                expires_at: Utc::now() + Duration::seconds(600),
            },
        );

        let removed = store.cleanup_expired().await;
        assert!(removed >= 2, "removed={removed}");
        assert!(!outputs.join("stale.mp4").exists());
        assert!(!stale_job.exists());
        assert!(young_job.exists(), "young jobs/ dir must survive ORPHAN_JOB_TTL");
        assert!(!uploads.join("stale.bin").exists());
        assert!(outputs.join("fresh.mp4").exists());
        assert!(active_out.exists(), "active output must be kept");
        assert!(active_in.exists(), "active upload must be kept");
        assert!(jobs.join("fresh_job.part").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_batch14_ttl_constants() {
        assert_eq!(FILE_TTL_SEC, 180);
        assert_eq!(CHUNKED_UPLOAD_TTL_SEC, 180);
        assert_eq!(ORPHAN_UPLOAD_TTL_SEC, 180);
        assert_eq!(ORPHAN_JOB_TTL_SEC, 1800);
    }

    #[tokio::test]
    async fn test_cleanup_keeps_upload_protected_by_running_job() {
        let dir = std::env::temp_dir().join(format!("cernia_protect_{}", Uuid::new_v4()));
        let uploads = dir.join("uploads");
        std::fs::create_dir_all(&uploads).unwrap();
        let input = uploads.join("job_input.mp4");
        std::fs::write(&input, b"x").unwrap();
        set_modified_time(&input, 200);

        let store = MemoryStore::with_paths(dir.join("stats.json"), uploads);
        let protection = store.protect_file(input.clone());
        let _ = store.cleanup_expired().await;
        assert!(input.exists(), "input of an unfinished job must survive cleanup");

        drop(protection);
        let _ = store.cleanup_expired().await;
        assert!(!input.exists(), "unprotected orphan must be deleted");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn test_get_file_extends_ttl_near_expiry() {
        let dir = std::env::temp_dir().join(format!("cernia_stream_{}", Uuid::new_v4()));
        let uploads = dir.join("uploads");
        std::fs::create_dir_all(&uploads).unwrap();
        let path = uploads.join("stream.mp4");
        std::fs::write(&path, b"x").unwrap();

        let store = MemoryStore::with_paths(dir.join("stats.json"), uploads);
        let file_id = store
            .register_file(path.clone(), "stream.mp4".into(), "video/mp4".into())
            .await;
        store
            .files
            .write()
            .await
            .get_mut(&file_id)
            .unwrap()
            .expires_at = Utc::now() + Duration::seconds(10);

        let file = store.get_file(&file_id).await.unwrap();
        assert!(
            file.expires_at >= Utc::now() + Duration::seconds(55),
            "streaming near expiry must extend the TTL"
        );
        let _ = store.cleanup_expired().await;
        assert!(path.exists(), "extended file must not be deleted immediately");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn test_cleanup_keeps_running_job_and_drops_finished_jobs_after_ttl() {
        let dir = std::env::temp_dir().join(format!("cernia_jobs_ttl_{}", Uuid::new_v4()));
        let store = MemoryStore::with_paths(dir.join("stats.json"), dir.join("uploads"));
        store.create_job("running".into(), "running").await;
        store.create_job("done".into(), "done").await;
        store.create_job("failed".into(), "failed").await;
        store.create_job("stuck".into(), "stuck").await;
        {
            let mut jobs = store.jobs.write().await;
            let running = jobs.get_mut("running").unwrap();
            running.status = JobState::Processing;
            running.created_at = Utc::now() - Duration::seconds(200);

            let done = jobs.get_mut("done").unwrap();
            done.status = JobState::Done;
            done.finished_at = Some(Utc::now() - Duration::seconds(200));

            let failed = jobs.get_mut("failed").unwrap();
            failed.status = JobState::Failed;
            failed.finished_at = Some(Utc::now() - Duration::seconds(200));

            let stuck = jobs.get_mut("stuck").unwrap();
            stuck.status = JobState::Processing;
            stuck.created_at =
                Utc::now() - Duration::seconds(ORPHAN_JOB_TTL_SEC as i64 + 1);
        }

        store.cleanup_expired().await;
        let jobs = store.jobs.read().await;
        assert!(jobs.contains_key("running"), "running job must survive 180s TTL");
        assert!(!jobs.contains_key("done"), "finished job must expire 180s after completion");
        assert!(!jobs.contains_key("failed"), "failed job must expire 180s after completion");
        assert!(!jobs.contains_key("stuck"), "stuck job must respect ORPHAN_JOB_TTL_SEC");
        drop(jobs);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_sanitize_ops_message_masks_query_and_tokens() {
        let s = sanitize_ops_message("fetch https://example.com/v?token=abc&sig=1 failed Bearer secret123");
        assert!(s.contains("https://example.com/v?[redacted]"));
        assert!(!s.contains("secret123"));
        assert!(!s.contains("sig=1"));
    }
}
