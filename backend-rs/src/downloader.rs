use crate::config::FeatureFlags;
use crate::extractors::{self, ExtractedItem, ExtractedPost, MAX_ALBUM_ITEMS};
use crate::fetcher;
use crate::media;
use crate::pinterest;
use crate::url_resolver;
use serde_json::{json, Value};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::watch;
use uuid::Uuid;

pub type Result<T> = std::result::Result<T, String>;

const PURE_VIDEO_FORMATS: &[&str] = &["mp4"];
const PURE_AUDIO_FORMATS: &[&str] = &["mp3", "m4a"];
const PURE_IMAGE_FORMATS: &[&str] = &["jpg", "png", "webp"];
const FB_BROWSER_HEADERS: &[(&str, &str)] = &[
    (
        "accept",
        "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8",
    ),
    ("accept-language", "en-US,en;q=0.9"),
    ("sec-fetch-dest", "document"),
    ("sec-fetch-mode", "navigate"),
    ("sec-fetch-site", "none"),
];
const FB_CRAWLER_HEADERS: &[(&str, &str)] = &[("user-agent", "facebookexternalhit/1.1")];
const X_SYNDICATION_HEADERS: &[(&str, &str)] = &[
    ("user-agent", "Googlebot"),
    ("accept", "application/json"),
];
const PIXIV_HEADERS: &[(&str, &str)] = &[
    ("referer", "https://www.pixiv.net/"),
    ("accept", "application/json"),
];
const PRIVATE_FB_MSG: &str = "This Facebook post is private, friends-only or inside a private group. Configure COOKIES_FILE to download it.";
const FB_LOGIN_REQUIRED_NO_CK: &str = "This Facebook link (Story or private post) requires login. Configure Facebook cookies in COOKIES_FILE on the server.";
const FB_LOGIN_REQUIRED_WITH_CK: &str = "Facebook redirected to login. This Story may have expired (>24h), be private/friends-only or need refreshed Facebook cookies in COOKIES_FILE.";
const X_RESTRICTED_MSG: &str = "Could not load media from this X post. It may be protected, age-restricted or require COOKIES_FILE.";

fn fb_login_error(has_cookies: bool) -> String {
    if has_cookies {
        FB_LOGIN_REQUIRED_WITH_CK
    } else {
        FB_LOGIN_REQUIRED_NO_CK
    }
    .to_string()
}

pub struct DirGuard(pub PathBuf);
impl Drop for DirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn check_ytdlp_available() -> bool {
    let bin = std::env::var("YTDLP_BIN").unwrap_or_else(|_| "yt-dlp".to_string());
    std::process::Command::new(&bin)
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn find_in_path(name: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&paths) {
        let cand = dir.join(name);
        if cand.is_file() {
            return Some(cand);
        }
        if cfg!(windows) {
            let exe = dir.join(format!("{name}.exe"));
            if exe.is_file() {
                return Some(exe);
            }
        }
    }
    None
}

pub fn resolve_gallery_dl_bin() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        for name in ["bin/gallery-dl.exe", "bin/gallery-dl.cmd", "bin/gallery-dl.bat"] {
            let p = Path::new(name);
            if p.is_file() {
                return Some(PathBuf::from(crate::config::abs_bin(name)));
            }
        }
        find_in_path("gallery-dl")
    }
    #[cfg(not(windows))]
    {
        if let Ok(env_bin) = std::env::var("GALLERY_DL_BIN") {
            let trimmed = env_bin.trim();
            if !trimmed.is_empty() {
                let p = PathBuf::from(trimmed);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
        let local = Path::new("bin/gallery-dl");
        if local.is_file() {
            return Some(PathBuf::from(crate::config::abs_bin("bin/gallery-dl")));
        }
        find_in_path("gallery-dl")
    }
}

pub fn check_gallery_dl_available() -> bool {
    let Some(bin) = resolve_gallery_dl_bin() else {
        return false;
    };
    std::process::Command::new(bin)
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub fn validate_pure_download_format(platform: Option<&str>, target_format: Option<&str>) -> Result<String> {
    let plat = platform.unwrap_or("").trim().to_ascii_lowercase();
    let raw = target_format
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
        .trim_start_matches('.')
        .to_string();
    let fmt = match raw.as_str() {
        "" | "auto" => match plat.as_str() {
            "pinterest" => "auto".to_string(),
            "pixiv" => "jpg".to_string(),
            "spotify" | "soundcloud" => "mp3".to_string(),
            _ => "mp4".to_string(),
        },
        "jpeg" => "jpg".to_string(),
        other => other.to_string(),
    };

    if plat == "youtube" {
        return if PURE_VIDEO_FORMATS.contains(&fmt.as_str()) || PURE_AUDIO_FORMATS.contains(&fmt.as_str()) {
            Ok(fmt)
        } else {
            Err(format!("YouTube downloads only support mp4, mp3 or m4a (got `{fmt}`)."))
        };
    }

    if plat == "pinterest" {
        return if fmt == "auto"
            || fmt == "gif"
            || PURE_VIDEO_FORMATS.contains(&fmt.as_str())
            || PURE_IMAGE_FORMATS.contains(&fmt.as_str())
        {
            Ok(fmt)
        } else {
            Err(format!("Pinterest downloads support mp4, jpg, png, webp or gif (got `{fmt}`)."))
        };
    }

    if fmt == "gif" {
        return Err("GIF downloads are only supported on Pinterest. Use Convert to create a GIF.".into());
    }
    if PURE_VIDEO_FORMATS.contains(&fmt.as_str())
        || PURE_AUDIO_FORMATS.contains(&fmt.as_str())
        || PURE_IMAGE_FORMATS.contains(&fmt.as_str())
    {
        Ok(fmt)
    } else {
        Err(format!("Unsupported download format `{fmt}`."))
    }
}

fn detect_js_runtime() -> Option<String> {
    for rel in ["deno", "deno.exe", "bin/deno"] {
        let p = Path::new(rel);
        if p.is_file() {
            return Some(format!("deno:{}", p.display()));
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        let p = PathBuf::from(home).join(".deno/bin/deno");
        if p.is_file() {
            return Some(format!("deno:{}", p.display()));
        }
    }
    let node = Path::new("bin/node");
    if node.is_file() {
        return Some(format!("node:{}", node.display()));
    }
    for rt in ["deno", "node", "bun", "quickjs"] {
        if let Some(p) = find_in_path(rt) {
            return Some(format!("{rt}:{}", p.display()));
        }
    }
    None
}

pub fn is_valid_netscape_cookies_file(path: &Path) -> bool {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return false;
    };
    let lines: Vec<&str> = raw.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    if lines.is_empty() {
        return false;
    }
    if lines
        .iter()
        .take(3)
        .any(|l| l.starts_with("# Netscape HTTP Cookie File") || l.starts_with("# HTTP Cookie File"))
    {
        return true;
    }
    lines.iter().any(|l| !l.starts_with('#') && l.split('\t').count() == 7)
}

fn resolve_cookies_file() -> Option<PathBuf> {
    let cfg = std::env::var("COOKIES_FILE").unwrap_or_else(|_| "cookies.txt".to_string());
    let p = PathBuf::from(cfg);
    if p.is_file() && is_valid_netscape_cookies_file(&p) {
        Some(p)
    } else {
        None
    }
}

pub fn is_cookies_configured() -> bool {
    resolve_cookies_file().is_some()
}

fn stage_job_cookies(cookies: Option<&Path>, job_dir: &Path) -> Option<PathBuf> {
    let src = cookies?;
    let dst = job_dir.join("cookies.txt");
    if std::fs::copy(src, &dst).is_ok() {
        Some(dst)
    } else {
        Some(src.to_path_buf())
    }
}

fn staged_cookie_dir() -> PathBuf {
    let tmp_dir = std::env::var("TMP_DIR").unwrap_or_else(|_| "tmp".to_string());
    PathBuf::from(tmp_dir).join(format!("prev_ck_{}", Uuid::new_v4()))
}

fn resolve_ytdlp_impersonate() -> Option<String> {
    std::env::var("YTDLP_IMPERSONATE")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn resolve_youtube_fallback_clients() -> String {
    std::env::var("YTDLP_YOUTUBE_PLAYER_CLIENTS")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "android_vr,tv,web_embedded".into())
}

fn pixiv_refresh_token() -> Option<String> {
    std::env::var("PIXIV_REFRESH_TOKEN")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn build_ytdlp_args(
    url: &str,
    job_dir: &Path,
    fmt: &str,
    max_mb: u64,
    js_runtime: Option<&str>,
    ffmpeg_dir: Option<&Path>,
    cookies_file: Option<&Path>,
    extractor_args: Option<&str>,
) -> Vec<OsString> {
    let effective_fmt = if fmt.is_empty() || fmt == "auto" { "mp4" } else { fmt };
    let v_filter = format!("[filesize<?{max_mb}M]");
    let selector = if PURE_AUDIO_FORMATS.contains(&effective_fmt) {
        format!(
            "bestaudio[acodec!=none][filesize<?{max_mb}M]/bestaudio[acodec!=none]/best[acodec!=none][filesize<?{max_mb}M]/best[acodec!=none]"
        )
    } else {
        format!(
            "bestvideo[ext=mp4][vcodec^=avc]{v_filter}+bestaudio[ext=m4a]/best[ext=mp4][vcodec^=avc][acodec!=none]{v_filter}/best[ext=mp4][vcodec!=none][acodec!=none]{v_filter}/bestvideo[vcodec!=none]{v_filter}+bestaudio[acodec!=none]/bestvideo[vcodec!=none]+bestaudio[acodec!=none]/best[vcodec!=none][acodec!=none]/best[vcodec!=none]"
        )
    };

    let clean_url = url.trim();
    let mut args: Vec<OsString> = Vec::new();
    if !clean_url.starts_with("ytsearch") && !clean_url.starts_with("scsearch") {
        args.push("--no-playlist".into());
    }
    for s in [
        "--playlist-items",
        "1",
        "--concurrent-fragments",
        "4",
        "--max-filesize",
        &format!("{max_mb}M"),
        "--socket-timeout",
        "30",
        "--retries",
        "2",
        "--newline",
        "--progress",
        "--progress-template",
        "download:CERNIA_DL:%(progress.status)s|%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s|%(progress._percent_str)s",
        "--progress-template",
        "postprocess:CERNIA_PP:%(progress.status)s",
        "--restrict-filenames",
        "--no-write-subs",
        "--no-write-thumbnail",
        "--no-write-info-json",
        "-f",
        &selector,
    ] {
        args.push(s.into());
    }
    args.push("-P".into());
    args.push(job_dir.as_os_str().to_os_string());
    args.push("-o".into());
    args.push("%(title).80s.%(ext)s".into());
    if effective_fmt == "mp4" {
        args.push("--merge-output-format".into());
        args.push("mp4".into());
    }
    if let Some(rt) = js_runtime {
        args.push("--js-runtimes".into());
        args.push(rt.into());
    }
    if let Some(dir) = ffmpeg_dir {
        args.push("--ffmpeg-location".into());
        args.push(dir.as_os_str().to_os_string());
    }
    if let Some(ck) = cookies_file {
        args.push("--cookies".into());
        args.push(ck.as_os_str().to_os_string());
    }
    if let Some(val) = resolve_ytdlp_impersonate() {
        args.push("--impersonate".into());
        args.push(val.into());
    }
    if let Some(value) = extractor_args {
        args.push("--extractor-args".into());
        args.push(value.into());
    }
    args.push("--".into());
    args.push(clean_url.into());
    args
}

struct YtdlpProgressTracker {
    is_audio_only: bool,
    stream_idx: u8,
    in_stream: bool,
    last_pct: u8,
    last_stage: &'static str,
    last_emit: Instant,
}

impl YtdlpProgressTracker {
    fn new(is_audio_only: bool) -> Self {
        Self {
            is_audio_only,
            stream_idx: 0,
            in_stream: false,
            last_pct: 5,
            last_stage: "",
            last_emit: Instant::now() - Duration::from_secs(1),
        }
    }

    fn feed_line(&mut self, raw_line: &str, now: Instant) -> Option<(u8, &'static str)> {
        let line = raw_line.trim();
        if line.is_empty() {
            return None;
        }
        if line.starts_with("[download] Destination:") {
            self.stream_idx = self.stream_idx.saturating_add(1);
            self.in_stream = true;
            let pct = if !self.is_audio_only && self.stream_idx >= 2 {
                80
            } else {
                5
            };
            let msg = if self.is_audio_only || self.stream_idx >= 2 {
                "Downloading audio..."
            } else {
                "Downloading video..."
            };
            self.last_pct = self.last_pct.max(pct);
            return Some((self.last_pct, msg));
        }
        match parse_ytdlp_percent(line) {
            Some((Some("finished"), _)) => {
                self.in_stream = false;
                let end = if self.is_audio_only || self.stream_idx >= 2 {
                    92
                } else {
                    80
                };
                self.last_pct = self.last_pct.max(end);
                self.last_emit = now;
                Some((
                    self.last_pct,
                    if self.is_audio_only || self.stream_idx >= 2 {
                        "Downloading audio..."
                    } else {
                        "Downloading video..."
                    },
                ))
            }
            Some((Some("postprocess"), _)) => {
                let pct = 94.max(self.last_pct);
                let msg = if self.is_audio_only {
                    "Converting audio..."
                } else {
                    "Merging video and audio..."
                };
                self.last_pct = pct;
                self.last_stage = msg;
                self.last_emit = now;
                Some((pct, msg))
            }
            Some((Some("downloading"), pct)) => {
                if !self.in_stream {
                    self.stream_idx = self.stream_idx.saturating_add(1);
                    self.in_stream = true;
                }
                let (lo, hi, msg) = if self.is_audio_only {
                    (5.0, 92.0, "Downloading audio...")
                } else if self.stream_idx <= 1 {
                    (5.0, 80.0, "Downloading video...")
                } else {
                    (80.0, 92.0, "Downloading audio...")
                };
                let mapped = (lo + (pct / 100.0) * (hi - lo)).round() as u8;
                let clamped = mapped.max(self.last_pct).min(98);
                let should_emit = msg != self.last_stage
                    || (clamped > self.last_pct
                        && now.duration_since(self.last_emit) >= Duration::from_millis(350))
                    || clamped >= 94;
                if should_emit {
                    self.last_pct = clamped;
                    self.last_stage = msg;
                    self.last_emit = now;
                    Some((clamped, msg))
                } else {
                    None
                }
            }
            _ => None,
        }
    }
}

fn parse_ytdlp_percent(line: &str) -> Option<(Option<&'static str>, f64)> {
    if let Some(rest) = line.strip_prefix("CERNIA_DL:") {
        let mut parts = rest.split('|');
        let status = parts.next()?;
        let dl_raw = parts.next()?;
        let total_raw = parts.next()?;
        let est_raw = parts.next()?;
        let pct_raw = parts.next()?;
        if status == "finished" {
            return Some((Some("finished"), 100.0));
        }
        if let Ok(dl) = dl_raw.trim().parse::<u64>() {
            let denom = total_raw
                .trim()
                .parse::<u64>()
                .ok()
                .filter(|&v| v > 0)
                .or_else(|| {
                    est_raw
                        .trim()
                        .parse::<u64>()
                        .ok()
                        .filter(|&v| v > 0)
                });
            if let Some(denom) = denom {
                return Some((
                    Some("downloading"),
                    (dl as f64 / denom as f64 * 100.0).clamp(0.0, 100.0),
                ));
            }
        }
        if let Ok(pct) = pct_raw.trim().trim_end_matches('%').trim().parse::<f64>() {
            return Some((Some("downloading"), pct.clamp(0.0, 100.0)));
        }
        return None;
    }
    if line.starts_with("CERNIA_PP:")
        || line.contains("[Merger]")
        || line.contains("[ExtractAudio]")
        || line.contains("[Fixup")
    {
        return Some((Some("postprocess"), 100.0));
    }
    if line.starts_with("[download]") {
        if let Some(tok) = line.split_whitespace().find(|t| t.ends_with('%')) {
            if let Ok(pct) = tok.trim_end_matches('%').parse::<f64>() {
                return Some((Some("downloading"), pct.clamp(0.0, 100.0)));
            }
        }
    }
    None
}

async fn run_ytdlp(
    args: &[OsString],
    timeout_sec: u64,
    shutdown_rx: Option<&mut watch::Receiver<bool>>,
) -> Result<(i32, Vec<u8>, Vec<u8>)> {
    if shutdown_rx.as_ref().is_some_and(|rx| *rx.borrow()) {
        return Err("Server is shutting down.".into());
    }
    let bin = std::env::var("YTDLP_BIN").unwrap_or_else(|_| "yt-dlp".to_string());
    let mut cmd = Command::new(&bin);
    cmd.args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let child = cmd
        .spawn()
        .map_err(|e| format!("Could not spawn `{bin}`: {e}"))?;

    let out = if let Some(rx) = shutdown_rx {
        tokio::select! {
            r = tokio::time::timeout(Duration::from_secs(timeout_sec), child.wait_with_output()) => {
                r.map_err(|_| format!("yt-dlp timed out after {timeout_sec}s."))?
                    .map_err(|e| format!("yt-dlp failed: {e}"))?
            }
            _ = rx.changed() => {
                return Err("Server is shutting down.".into());
            }
        }
    } else {
        tokio::time::timeout(Duration::from_secs(timeout_sec), child.wait_with_output())
            .await
            .map_err(|_| format!("yt-dlp timed out after {timeout_sec}s."))?
            .map_err(|e| format!("yt-dlp failed: {e}"))?
    };

    Ok((out.status.code().unwrap_or(-1), out.stdout, out.stderr))
}

async fn run_ytdlp_streaming(
    args: &[OsString],
    is_audio_only: bool,
    progress_tx: Option<&media::ProgressTx>,
    timeout_sec: u64,
    shutdown_rx: Option<&mut watch::Receiver<bool>>,
) -> Result<(i32, Vec<u8>)> {
    if shutdown_rx.as_ref().is_some_and(|rx| *rx.borrow()) {
        return Err("Server is shutting down.".into());
    }
    let bin = std::env::var("YTDLP_BIN").unwrap_or_else(|_| "yt-dlp".to_string());
    let mut cmd = Command::new(&bin);
    cmd.args(args)
        .env("PYTHONUNBUFFERED", "1")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Could not spawn `{bin}`: {e}"))?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or("yt-dlp missing stdout")?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or("yt-dlp missing stderr")?;

    let out_fut = async {
        let mut tracker = YtdlpProgressTracker::new(is_audio_only);
        let mut buf = [0u8; 4096];
        let mut line_buf: Vec<u8> = Vec::new();
        loop {
            match stdout.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    for &b in &buf[..n] {
                        if b == b'\n' || b == b'\r' {
                            if !line_buf.is_empty() {
                                let line = String::from_utf8_lossy(&line_buf);
                                if let Some(tx) = progress_tx {
                                    if let Some((pct, msg)) =
                                        tracker.feed_line(&line, Instant::now())
                                    {
                                        let _ = tx.send((pct, Some(msg.to_string())));
                                    }
                                }
                                line_buf.clear();
                            }
                        } else {
                            line_buf.push(b);
                        }
                    }
                }
            }
        }
        if !line_buf.is_empty() {
            let line = String::from_utf8_lossy(&line_buf);
            if let Some(tx) = progress_tx {
                if let Some((pct, msg)) = tracker.feed_line(&line, Instant::now()) {
                    let _ = tx.send((pct, Some(msg.to_string())));
                }
            }
        }
    };
    let err_fut = async {
        let mut err_bytes = Vec::new();
        let _ = stderr.read_to_end(&mut err_bytes).await;
        err_bytes
    };
    let run_fut = async {
        let (_, err_bytes) = tokio::join!(out_fut, err_fut);
        let status = child
            .wait()
            .await
            .map_err(|e| format!("yt-dlp failed: {e}"))?;
        Ok::<_, String>((status.code().unwrap_or(-1), err_bytes))
    };

    let res = if let Some(rx) = shutdown_rx {
        tokio::select! {
            r = tokio::time::timeout(Duration::from_secs(timeout_sec), run_fut) => {
                r.map_err(|_| format!("yt-dlp timed out after {timeout_sec}s."))?
            }
            _ = rx.changed() => {
                return Err("Server is shutting down.".into());
            }
        }
    } else {
        tokio::time::timeout(Duration::from_secs(timeout_sec), run_fut)
            .await
            .map_err(|_| format!("yt-dlp timed out after {timeout_sec}s."))?
    };
    let (code, err_bytes) = res?;
    Ok((code, err_bytes))
}

async fn run_gallery_dl(
    args: &[OsString],
    timeout_sec: u64,
    shutdown_rx: Option<&mut watch::Receiver<bool>>,
) -> Result<(i32, Vec<u8>, Vec<u8>)> {
    let Some(bin) = resolve_gallery_dl_bin() else {
        return Err("gallery-dl is not installed on this server.".into());
    };
    if shutdown_rx.as_ref().is_some_and(|rx| *rx.borrow()) {
        return Err("Server is shutting down.".into());
    }
    let mut cmd = Command::new(&bin);
    cmd.env("PYTHONUTF8", "1")
        .env("PYTHONIOENCODING", "utf-8")
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let child = cmd
        .spawn()
        .map_err(|e| format!("Could not spawn gallery-dl: {e}"))?;
    let out = if let Some(rx) = shutdown_rx {
        tokio::select! {
            r = tokio::time::timeout(Duration::from_secs(timeout_sec), child.wait_with_output()) => {
                r.map_err(|_| format!("gallery-dl timed out after {timeout_sec}s."))?
                    .map_err(|e| format!("gallery-dl failed: {e}"))?
            }
            _ = rx.changed() => {
                return Err("Server is shutting down.".into());
            }
        }
    } else {
        tokio::time::timeout(Duration::from_secs(timeout_sec), child.wait_with_output())
            .await
            .map_err(|_| format!("gallery-dl timed out after {timeout_sec}s."))?
            .map_err(|e| format!("gallery-dl failed: {e}"))?
    };
    Ok((out.status.code().unwrap_or(-1), out.stdout, out.stderr))
}

async fn fetch_gallery_dl_post(url: &str) -> Option<ExtractedPost> {
    if resolve_gallery_dl_bin().is_none() {
        return None;
    }
    let plat = extractors::detect_platform_key(url);
    let mut args: Vec<OsString> = vec![
        "-j".into(),
        "--range".into(),
        format!("1-{MAX_ALBUM_ITEMS}").into(),
        "--http-timeout".into(),
        "12".into(),
        "-R".into(),
        "1".into(),
    ];
    let master_ck = resolve_cookies_file();
    let ck_dir = staged_cookie_dir();
    let _ck_guard = if master_ck.is_some() {
        let _ = std::fs::create_dir_all(&ck_dir);
        Some(DirGuard(ck_dir.clone()))
    } else {
        None
    };
    if let Some(ck) = stage_job_cookies(master_ck.as_deref(), &ck_dir) {
        args.push("-C".into());
        args.push(ck.as_os_str().to_os_string());
    }
    if plat == "x" {
        args.push("-o".into());
        args.push("extractor.twitter.previews=true".into());
    }
    if plat == "pixiv" {
        if let Some(tok) = pixiv_refresh_token() {
            args.push("-o".into());
            args.push(format!("extractor.pixiv.refresh-token={tok}").into());
        }
    }
    args.push("--".into());
    args.push(url.trim().into());

    let (code, stdout, stderr) = run_gallery_dl(&args, 15, None).await.ok()?;
    if code != 0 || stdout.is_empty() {
        let err = String::from_utf8_lossy(&stderr);
        if !err.trim().is_empty() {
            tracing::info!("gallery-dl preview skipped (code={code}): {}", extractors::truncate_chars(err.trim(), 220));
        }
        return None;
    }
    let raw = String::from_utf8_lossy(&stdout);
    let post = extractors::parse_gallery_dl_items(&raw, url, plat)?;
    extractors::cache_post(url, &post);
    Some(post)
}

async fn fetch_x_syndication_post(url: &str) -> Option<ExtractedPost> {
    let tweet_id = extractors::extract_x_tweet_id(url)?;
    let token = extractors::compute_x_syndication_token(&tweet_id);
    let api_url = format!("https://cdn.syndication.twimg.com/tweet-result?id={tweet_id}&lang=en&token={token}");
    let (body, _) = fetcher::fetch_text_with_headers(&api_url, 2 * 1024 * 1024, X_SYNDICATION_HEADERS).await.ok()?;
    let post = extractors::parse_x_syndication_payload(&body, url)?;
    extractors::cache_post(url, &post);
    Some(post)
}

async fn fetch_threads_post(url: &str) -> Result<Option<ExtractedPost>> {
    if let Some(post) = extractors::get_cached_post(url) {
        return Ok(Some(post));
    }
    let headers: &[(&str, &str)] = &[
        ("Accept", "text/html,application/xhtml+xml"),
        ("Accept-Language", "en-US,en;q=0.9"),
    ];
    let (html, final_url) =
        fetcher::fetch_text_with_cookies(url, 3 * 1024 * 1024, headers, None)
            .await
            .map_err(|e| format!("Could not load this Threads post ({e})"))?;
    match extractors::parse_threads_html(&html, final_url.as_str()) {
        Some(post) => {
            extractors::cache_post(url, &post);
            Ok(Some(post))
        }
        None => Ok(None),
    }
}

async fn fetch_facebook_story_post(url: &str) -> Result<Option<ExtractedPost>> {
    let ck = resolve_cookies_file();
    let (html, final_url) = match fetcher::fetch_text_with_cookies(
        url,
        3 * 1024 * 1024,
        FB_BROWSER_HEADERS,
        ck.as_deref(),
    )
    .await
    {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!(
                "Facebook story fetch failed (target={}, has_cookies={}): {}",
                crate::store::sanitize_ops_message(url),
                ck.is_some(),
                e
            );
            return Ok(None);
        }
    };
    if url_resolver::is_facebook_login_url(&final_url) {
        tracing::warn!(
            "Facebook story redirected to login (target={}, has_cookies={})",
            crate::store::sanitize_ops_message(url),
            ck.is_some()
        );
        return Err(fb_login_error(ck.is_some()));
    }
    if let Some(post) = extractors::parse_facebook_story_html(&html, final_url.as_str()) {
        extractors::cache_post(url, &post);
        return Ok(Some(post));
    }
    tracing::warn!(
        "Facebook story parse returned 0 items (target={}, html_len={}, has_cookies={})",
        crate::store::sanitize_ops_message(url),
        html.len(),
        ck.is_some()
    );
    if extractors::is_facebook_private_html(&html) {
        return Err(fb_login_error(ck.is_some()));
    }
    if let Ok((html, _)) =
        fetcher::fetch_text_with_headers(url, 3 * 1024 * 1024, FB_CRAWLER_HEADERS).await
    {
        if let Some(post) = extractors::parse_facebook_story_html(&html, url) {
            extractors::cache_post(url, &post);
            return Ok(Some(post));
        }
        tracing::warn!(
            "Facebook story crawler parse returned 0 items (target={}, html_len={})",
            crate::store::sanitize_ops_message(url),
            html.len()
        );
        if extractors::is_facebook_private_html(&html) {
            return Err(fb_login_error(ck.is_some()));
        }
    }
    Ok(None)
}

async fn fetch_tiktok_story_post(url: &str) -> Option<ExtractedPost> {
    let ck = resolve_cookies_file();
    let (html, _) = fetcher::fetch_text_with_cookies(url, 2 * 1024 * 1024, &[], ck.as_deref())
        .await
        .ok()?;
    let post = extractors::parse_tiktok_story_html(&html)?;
    extractors::cache_post(url, &post);
    Some(post)
}

async fn fetch_facebook_web_post(url: &str) -> Result<Option<ExtractedPost>> {
    let fetch = async {
        let ck = resolve_cookies_file();
        let has_video = |html: &str| {
            html.contains("\"browser_native_hd_url\"") || html.contains("\"playable_url\"")
        };
        if let Ok((html, final_url)) =
            fetcher::fetch_text_with_cookies(url, 3 * 1024 * 1024, FB_BROWSER_HEADERS, ck.as_deref()).await
        {
            if url_resolver::is_facebook_login_url(&final_url) {
                tracing::warn!(
                    "Facebook web post redirected to login (target={}, has_cookies={})",
                    crate::store::sanitize_ops_message(url),
                    ck.is_some()
                );
                return Err(fb_login_error(ck.is_some()));
            }
            let final_str = final_url.as_str();
            let final_low = final_str.to_ascii_lowercase();
            if final_low.contains("/stories/") {
                if let Some(post) = extractors::parse_facebook_story_html(&html, final_str) {
                    extractors::cache_post(url, &post);
                    return Ok(Some(post));
                }
                if extractors::is_facebook_private_html(&html) {
                    return Err(fb_login_error(ck.is_some()));
                }
                return Ok(None);
            }
            if has_video(&html) {
                return Ok(None);
            }
            if let Some(post) = extractors::parse_facebook_public_html(&html, url) {
                extractors::cache_post(url, &post);
                return Ok(Some(post));
            }
            if final_str != url.trim()
                && !final_low.contains("/share/p/")
                && !final_low.contains("/stories/")
                && !final_low.contains("/login.php")
                && !final_low.contains("/login/")
                && !final_low.contains("_fb_noscript=1")
            {
                if let Some(post) = fetch_gallery_dl_post(final_str).await {
                    extractors::cache_post(url, &post);
                    return Ok(Some(post));
                }
            }
            if extractors::is_facebook_private_html(&html) {
                return Err(PRIVATE_FB_MSG.into());
            }
        }
        if let Ok((html, _)) = fetcher::fetch_text_with_headers(url, 2 * 1024 * 1024, FB_CRAWLER_HEADERS).await {
            if has_video(&html) {
                return Ok(None);
            }
            if let Some(post) = extractors::parse_facebook_public_html(&html, url) {
                extractors::cache_post(url, &post);
                return Ok(Some(post));
            }
            if extractors::is_facebook_private_html(&html) {
                return Err(PRIVATE_FB_MSG.into());
            }
        }
        Ok(None)
    };
    match tokio::time::timeout(Duration::from_secs(18), fetch).await {
        Ok(result) => result,
        Err(_) => {
            tracing::warn!("Facebook web post preview timed out after 18s");
            Ok(None)
        }
    }
}

async fn fetch_pixiv_post(url: &str) -> Option<ExtractedPost> {
    let illust_id = extractors::extract_pixiv_illust_id(url)?;
    let ajax_url = format!("https://www.pixiv.net/ajax/illust/{illust_id}");
    let (ajax_raw, _) = fetcher::fetch_text_with_headers(&ajax_url, 2 * 1024 * 1024, PIXIV_HEADERS).await.ok()?;
    let (title, uploader, orig_url, width, height, page_count) = extractors::parse_pixiv_ajax_payload(&ajax_raw)?;

    let mut page_urls = Vec::new();
    if page_count > 1 {
        let pages_url = format!("https://www.pixiv.net/ajax/illust/{illust_id}/pages");
        if let Ok((pages_raw, _)) = fetcher::fetch_text_with_headers(&pages_url, 2 * 1024 * 1024, PIXIV_HEADERS).await {
            page_urls = extractors::parse_pixiv_pages_payload(&pages_raw);
        }
    }
    if page_urls.is_empty() {
        if let Some(u) = orig_url {
            page_urls.push(u);
        }
    }
    if page_urls.is_empty() {
        return None;
    }

    let items: Vec<ExtractedItem> = page_urls
        .into_iter()
        .take(MAX_ALBUM_ITEMS)
        .enumerate()
        .map(|(i, u)| ExtractedItem {
            index: i + 1,
            kind: "image".into(),
            thumbnail: Some(u.clone()),
            url: u,
            width,
            height,
            label: format!("Page {}", i + 1),
        })
        .collect();
    let media_kind = if items.len() > 1 { "album" } else { "image" };
    let post = ExtractedPost {
        title,
        platform: "Pixiv".into(),
        media_kind: media_kind.into(),
        thumbnail: items[0].thumbnail.clone(),
        uploader,
        duration: None,
        width,
        height,
        referer: Some("https://www.pixiv.net/".into()),
        embedded_video_url: None,
        items,
    };
    extractors::cache_post(url, &post);
    Some(post)
}

async fn fetch_spotify_metadata(url: &str) -> Result<extractors::SpotifyMeta> {
    if let Some(track_id) = extractors::extract_spotify_track_id(url) {
        let embed_url = format!("https://open.spotify.com/embed/track/{track_id}");
        if let Ok((html, _)) = fetcher::fetch_text_with_headers(&embed_url, 2 * 1024 * 1024, &[]).await {
            if let Some(meta) = extractors::parse_spotify_embed_html(&html) {
                return Ok(meta);
            }
        }
    }
    let oembed_url = format!("https://open.spotify.com/oembed?url={}", fetcher::percent_encode(url.trim()));
    if let Ok((raw, _)) = fetcher::fetch_text_with_headers(&oembed_url, 512 * 1024, &[]).await {
        if let Some(meta) = extractors::parse_spotify_oembed_json(&raw) {
            return Ok(meta);
        }
    }
    if let Ok((html, _)) = fetcher::fetch_text_with_headers(url, 2 * 1024 * 1024, &[]).await {
        if let Some(meta) = extractors::parse_spotify_meta_html(&html) {
            return Ok(meta);
        }
    }
    Err("Could not read Spotify track metadata. Ensure the link is a public Spotify track.".into())
}

async fn fetch_opengraph_preview(url: &str) -> Option<Value> {
    let (html, _) = fetcher::fetch_text_with_url(url, 2 * 1024 * 1024).await.ok()?;
    extractors::parse_opengraph_preview(&html, url)
}

fn is_max_filesize_error(stderr: &[u8]) -> bool {
    let low = String::from_utf8_lossy(stderr).to_ascii_lowercase();
    low.contains("max-filesize") || low.contains("exceeds max filesize")
}

fn sanitize_ytdlp_stderr(stderr: &[u8]) -> String {
    let raw = String::from_utf8_lossy(stderr);
    let mut errors: Vec<String> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    for line in raw.lines() {
        let t = line.trim();
        if t.contains("ERROR:") {
            errors.push(crate::store::sanitize_ops_message(t));
        } else if t.contains("WARNING:") {
            warnings.push(crate::store::sanitize_ops_message(t));
        }
    }
    let combined = if !errors.is_empty() || !warnings.is_empty() {
        errors
            .into_iter()
            .chain(warnings.into_iter().take(2))
            .collect::<Vec<_>>()
            .join(" | ")
    } else {
        crate::store::sanitize_ops_message(raw.trim())
    };
    extractors::truncate_chars(&combined, 500)
}

fn is_youtube_format_or_sabr_error(stderr: &[u8]) -> bool {
    let low = String::from_utf8_lossy(stderr).to_ascii_lowercase();
    [
        "requested format is not available",
        "only images are available",
        "sabr",
        "n challenge",
    ]
    .iter()
    .any(|needle| low.contains(needle))
}

fn ytdlp_playable_flags(data: &Value) -> (bool, bool) {
    let formats = data["formats"].as_array();
    let video = formats.is_some_and(|fs| {
        fs.iter().any(|f| {
            f["vcodec"].as_str().is_some_and(|v| v != "none")
                && f["ext"].as_str() != Some("mhtml")
        })
    });
    let audio = formats.is_some_and(|fs| {
        fs.iter()
            .any(|f| f["acodec"].as_str().is_some_and(|a| a != "none"))
    });
    (video, audio)
}

fn map_ytdlp_error(stderr: &[u8], max_mb: u64) -> String {
    let low = String::from_utf8_lossy(stderr).to_ascii_lowercase();
    if is_max_filesize_error(stderr) {
        format!("Source file exceeds the maximum limit of {max_mb} MB.")
    } else if low.contains("sign in to confirm your age") || low.contains("age-restricted") {
        "This video is age-restricted and requires valid COOKIES_FILE on the server.".into()
    } else if low.contains("not available in your country")
        || low.contains("geo-restricted")
        || low.contains("has not made this video available in your country")
    {
        "This video is geo-blocked in the server region (France).".into()
    } else if low.contains("sign in to confirm")
        || low.contains("confirm you're not a bot")
        || low.contains("login required")
        || low.contains("cookies are no longer valid")
    {
        "Platform requested bot verification or login. Refresh COOKIES_FILE on the server.".into()
    } else if low.contains("only images are available")
        || low.contains("n challenge")
        || low.contains("js challenge")
        || low.contains("po token")
    {
        "YouTube blocked playable streams on this server (JS challenge / SABR). Check deno/node runtime or COOKIES_FILE.".into()
    } else if low.contains("http error 429")
        || low.contains("too many requests")
        || low.contains("ip address is blocked")
    {
        "Platform temporarily rate-limited this server IP. Please try again later.".into()
    } else if low.contains("http error 403") || low.contains("403: forbidden") {
        "Platform denied access (HTTP 403). Check deno/node runtime or COOKIES_FILE.".into()
    } else if low.contains("video unavailable")
        || low.contains("private video")
        || low.contains("members-only")
        || low.contains("join this channel")
    {
        "This video is unavailable, private, deleted or members-only.".into()
    } else if low.contains("requested format is not available") {
        "No playable video/audio format was returned for this link.".into()
    } else if low.contains("facebook.com/login")
        || low.contains("login.php")
        || low.contains("_fb_noscript=1")
    {
        "Facebook requires login for this link. It may be private, friends-only or an expired Story (configure COOKIES_FILE).".into()
    } else if low.contains("unsupported url")
        || low.contains("unable to extract webpage video data")
    {
        "Could not extract playable media from this link (post may be a photo slideshow, removed or blocked).".into()
    } else if low.contains("status code 10231") {
        "This TikTok video is region-restricted, unavailable or blocked by TikTok (status 10231).".into()
    } else if low.contains("sigi state")
        || low.contains("status code 10204")
        || low.contains("impersonat")
        || low.contains("captcha")
    {
        "TikTok blocked automated extraction from this server IP. Try again later or configure COOKIES_FILE / YTDLP_IMPERSONATE.".into()
    } else {
        "Download extractor failed. Please try again or report this link.".into()
    }
}

async fn move_file(src: &Path, dst: &Path) -> Result<()> {
    if tokio::fs::rename(src, dst).await.is_ok() {
        return Ok(());
    }
    tokio::fs::copy(src, dst)
        .await
        .map_err(|e| format!("copy file: {e}"))?;
    let _ = tokio::fs::remove_file(src).await;
    Ok(())
}

fn collect_files(root: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(root) else {
        return;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_files(&p, out);
        } else if p.is_file() {
            out.push(p);
        }
    }
}

async fn extract_downloaded_file(
    job_dir: &Path,
    uploads_dir: &Path,
    limit_bytes: u64,
) -> Result<(PathBuf, String)> {
    let mut all = Vec::new();
    collect_files(job_dir, &mut all);
    let mut best: Option<(PathBuf, u64, String)> = None;
    for p in all {
        if p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.ends_with(".part")) {
            continue;
        }
        let Ok(ext) = fetcher::validate_ext(p.to_str().unwrap_or("")) else {
            continue;
        };
        let sz = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
        if best.as_ref().is_none_or(|(_, b_sz, _)| sz > *b_sz) {
            best = Some((p, sz, ext));
        }
    }
    let Some((picked, size, ext)) = best else {
        return Err("No valid media file found after download.".into());
    };
    if size == 0 {
        return Err("Downloaded file is empty.".into());
    }
    if size > limit_bytes {
        let mb = (limit_bytes as f64 / (1024.0 * 1024.0)).round();
        return Err(format!("File exceeds the maximum limit of {mb} MB."));
    }
    tokio::fs::create_dir_all(uploads_dir)
        .await
        .map_err(|e| format!("create uploads_dir: {e}"))?;
    let dest = uploads_dir.join(format!("{}.{ext}", Uuid::new_v4()));
    let disp = fetcher::sanitize_download_name(
        picked.file_name().and_then(|s| s.to_str()).unwrap_or("media"),
        &ext,
    );
    move_file(&picked, &dest).await?;
    Ok((dest, disp))
}

fn is_direct_media_url(raw: &str) -> bool {
    fetcher::validate_url_syntax(raw)
        .ok()
        .and_then(|u| {
            u.path_segments()
                .and_then(|s| s.last())
                .map(|last| fetcher::validate_ext(last).is_ok())
        })
        .unwrap_or(false)
}

fn is_empty_ytdlp_stub(data: &Value) -> bool {
    let has_formats = data["formats"].as_array().is_some_and(|a| !a.is_empty());
    let has_dims = data["width"].as_u64().unwrap_or(0) > 0 || data["height"].as_u64().unwrap_or(0) > 0;
    let has_thumb = data["thumbnail"].as_str().is_some_and(|s| !s.is_empty())
        || data["thumbnails"].as_array().is_some_and(|a| !a.is_empty());
    let has_dur = data["duration"].as_f64().unwrap_or(0.0) > 0.0;
    !has_formats && !has_dims && !has_thumb && !has_dur
}

fn check_platform_enabled(plat: &str, features: &FeatureFlags) -> Result<()> {
    match plat {
        "pinterest" if !features.enable_pinterest => Err("Pinterest downloads are currently disabled.".into()),
        "reddit" if !features.enable_reddit => Err("Reddit downloads are currently disabled.".into()),
        "pixiv" if !features.enable_pixiv => Err("Pixiv downloads are currently disabled.".into()),
        "spotify" if !features.enable_spotify => Err("Spotify downloads are currently disabled.".into()),
        "soundcloud" if !features.enable_soundcloud => Err("SoundCloud downloads are currently disabled.".into()),
        _ => Ok(()),
    }
}

pub async fn fetch_media_preview(url: &str, features: &FeatureFlags) -> Result<Value> {
    let ck = resolve_cookies_file();
    let resolved = url_resolver::resolve_and_normalize_url(url, ck.as_deref()).await?;
    if resolved.platform == "facebook" {
        tracing::info!(
            "Facebook preview resolved url={} requires_login={} has_cookies={}",
            crate::store::sanitize_ops_message(resolved.canonical.as_str()),
            resolved.requires_login,
            ck.is_some()
        );
        if resolved.requires_login {
            return Err(fb_login_error(ck.is_some()));
        }
    }
    let url = resolved.canonical.as_str();
    let (parsed, _) = fetcher::validate_url_target(url).await?;
    let plat = extractors::detect_platform_key(url);
    check_platform_enabled(plat, features)?;

    if plat == "pinterest" {
        return pinterest::fetch_pinterest_preview(url).await;
    }

    let last_seg = parsed.path_segments().and_then(|s| s.last()).unwrap_or("Media");
    if let Ok(ext) = fetcher::validate_ext(last_seg) {
        let kind = if ext == "gif" {
            "gif"
        } else if fetcher::IMAGE_EXTS.contains(&ext.as_str()) {
            "image"
        } else if fetcher::AUDIO_EXTS.contains(&ext.as_str()) {
            "audio"
        } else {
            "video"
        };
        return Ok(json!({
            "title": extractors::truncate_chars(last_seg, 160),
            "thumbnail": if kind == "image" || kind == "gif" { json!(url.trim()) } else { Value::Null },
            "uploader": parsed.host_str(),
            "duration": Value::Null,
            "width": Value::Null,
            "height": Value::Null,
            "fps": Value::Null,
            "media_kind": kind,
            "platform": format!("Direct {}", kind),
            "items": []
        }));
    }

    if plat == "spotify" {
        let meta = fetch_spotify_metadata(url).await?;
        return Ok(json!({
            "title": meta.title,
            "thumbnail": meta.thumbnail,
            "uploader": meta.artist,
            "duration": meta.duration,
            "width": Value::Null,
            "height": Value::Null,
            "fps": Value::Null,
            "media_kind": "audio",
            "platform": "Spotify",
            "items": []
        }));
    }

    if plat == "pixiv" && extractors::extract_pixiv_illust_id(url).is_some() {
        if let Some(post) = fetch_pixiv_post(url).await {
            return Ok(post.to_preview_json());
        }
        if let Some(post) = fetch_gallery_dl_post(url).await {
            return Ok(post.to_preview_json());
        }
        return Err("Could not load Pixiv artwork (may be private, R-18 or require PIXIV_REFRESH_TOKEN).".into());
    }

    if plat == "youtube" {
        if extractors::is_youtube_post_url(url) {
            if let Ok((html, _)) = fetcher::fetch_text_with_url(url, 3 * 1024 * 1024).await {
                if let Some(post) = extractors::parse_youtube_post_html(&html) {
                    extractors::cache_post(url, &post);
                    return Ok(post.to_preview_json());
                }
            }
            return Err("Could not load media from this YouTube Community Post.".into());
        }
        if extractors::is_youtube_channel_url(url) {
            if let Ok((html, _)) = fetcher::fetch_text_with_url(url, 3 * 1024 * 1024).await {
                if let Some(post) = extractors::parse_youtube_channel_avatar_html(&html) {
                    extractors::cache_post(url, &post);
                    return Ok(post.to_preview_json());
                }
            }
            return Err("Could not load avatar from this YouTube channel URL.".into());
        }
    }

    if plat == "x" && extractors::extract_x_tweet_id(url).is_some() {
        if let Some(post) = fetch_gallery_dl_post(url).await {
            return Ok(post.to_preview_json());
        }
        if let Some(post) = fetch_x_syndication_post(url).await {
            return Ok(post.to_preview_json());
        }
    }

    if plat == "threads" {
        if let Some(post) = fetch_threads_post(url).await? {
            return Ok(post.to_preview_json());
        }
        return Err("Could not load media from this Threads post. It may be private or removed.".into());
    }

    if plat == "instagram" && extractors::is_instagram_story_url(url) {
        if resolve_cookies_file().is_none() {
            return Err("Instagram Stories require login cookies. Add Instagram cookies (sessionid) to COOKIES_FILE on the server.".into());
        }
        if let Some(post) = fetch_gallery_dl_post(url).await {
            return Ok(post.to_preview_json());
        }
    }

    let mut gallery_dl_preview_tried = false;
    let mut facebook_web_preview_tried = false;
    if plat == "facebook" {
        if extractors::is_facebook_story_url(url) {
            if let Some(post) = fetch_facebook_story_post(url).await? {
                return Ok(post.to_preview_json());
            }
            tracing::warn!(
                "Facebook story preview skipped yt-dlp/gallery-dl (unsupported): url={} has_cookies={}",
                crate::store::sanitize_ops_message(url),
                ck.is_some()
            );
            return Err(fb_login_error(ck.is_some()));
        }
        let fb_low = url.to_ascii_lowercase();
        let is_video_url = ["/reel/", "/videos/", "/watch/"].iter().any(|part| fb_low.contains(part));
        if extractors::is_facebook_photo_url(url) && !is_video_url {
            facebook_web_preview_tried = true;
            if let Some(post) = fetch_facebook_web_post(url).await? {
                return Ok(post.to_preview_json());
            }
            gallery_dl_preview_tried = true;
            if !fb_low.contains("/share/") && !fb_low.contains("/stories/") {
                if let Some(post) = fetch_gallery_dl_post(url).await {
                    return Ok(post.to_preview_json());
                }
            }
        }
    }

    let mut effective_url = url.trim().to_string();
    if plat == "tiktok" {
        if extractors::is_tiktok_profile_url(url) {
            if let Ok((html, _)) = fetcher::fetch_text_with_url(url, 3 * 1024 * 1024).await {
                if let Some(post) = extractors::parse_tiktok_profile_avatar_html(&html, url) {
                    extractors::cache_post(url, &post);
                    return Ok(post.to_preview_json());
                }
            }
            return Err("Could not load avatar from this TikTok profile URL.".into());
        }
        if extractors::is_tiktok_story_url(url) {
            if let Some(post) = fetch_tiktok_story_post(url).await {
                return Ok(post.to_preview_json());
            }
            if let Some(canon) = extractors::normalize_tiktok_story_to_video_url(url) {
                effective_url = canon;
            }
        } else if url.to_ascii_lowercase().contains("/photo/") {
            if let Some(post) = fetch_gallery_dl_post(url).await {
                return Ok(post.to_preview_json());
            }
            let ck = resolve_cookies_file();
            if let Ok((html, _)) =
                fetcher::fetch_text_with_cookies(url, 2 * 1024 * 1024, &[], ck.as_deref()).await
            {
                if let Some(post) = extractors::parse_tiktok_photo_html(&html) {
                    extractors::cache_post(url, &post);
                    return Ok(post.to_preview_json());
                }
            }
            if let Some(og) = fetch_opengraph_preview(url).await {
                return Ok(og);
            }
            return Err("Could not load preview for this TikTok photo post.".into());
        }
    }

    if plat == "reddit" && url.to_ascii_lowercase().contains("/gallery/") {
        if let Some(post) = fetch_gallery_dl_post(url).await {
            return Ok(post.to_preview_json());
        }
    }

    let master_ck = resolve_cookies_file();
    let yt_ck_dir = staged_cookie_dir();
    let _yt_ck_guard = if master_ck.is_some() {
        let _ = std::fs::create_dir_all(&yt_ck_dir);
        Some(DirGuard(yt_ck_dir.clone()))
    } else {
        None
    };
    let cookies = stage_job_cookies(master_ck.as_deref(), &yt_ck_dir);
    let js_rt = detect_js_runtime();
    let mut args: Vec<OsString> = vec![
        "--dump-single-json".into(),
        "--no-playlist".into(),
        "--playlist-items".into(),
        "1".into(),
        "--skip-download".into(),
        "--ignore-no-formats-error".into(),
        "--socket-timeout".into(),
        "10".into(),
    ];
    if let Some(rt) = &js_rt {
        args.push("--js-runtimes".into());
        args.push(rt.into());
    }
    if let Some(ck) = &cookies {
        args.push("--cookies".into());
        args.push(ck.as_os_str().to_os_string());
    }
    if let Some(val) = resolve_ytdlp_impersonate() {
        args.push("--impersonate".into());
        args.push(val.into());
    }
    args.push("--".into());
    args.push(effective_url.clone().into());

    let (code, stdout, stderr) = run_ytdlp(&args, 18, None).await?;
    if code != 0 || stdout.is_empty() {
        tracing::warn!(
            "yt-dlp preview failed (code={code}, plat={plat}, url={}, js_rt={}, has_cookies={}): {}",
            crate::store::sanitize_ops_message(url),
            js_rt.as_deref().unwrap_or("none"),
            cookies.is_some(),
            sanitize_ytdlp_stderr(&stderr)
        );
        if plat == "youtube" {
            return Err(map_ytdlp_error(&stderr, 300));
        }
        if plat == "facebook" && !facebook_web_preview_tried {
            if let Some(post) = fetch_facebook_web_post(url).await? {
                return Ok(post.to_preview_json());
            }
        }
        if !gallery_dl_preview_tried {
            if let Some(post) = fetch_gallery_dl_post(url).await {
                return Ok(post.to_preview_json());
            }
        }
        if let Some(og) = fetch_opengraph_preview(url).await {
            return Ok(og);
        }
        if plat == "x" {
            return Err(X_RESTRICTED_MSG.into());
        }
        return Err(map_ytdlp_error(&stderr, 300));
    }
    let mut data: Value =
        serde_json::from_slice(&stdout).map_err(|_| "Invalid preview metadata.".to_string())?;
    let yt_no_media = plat == "youtube"
        && data["formats"].as_array().is_none_or(|a| a.is_empty())
        && data["duration"].as_f64().unwrap_or(0.0) <= 0.0;
    if is_empty_ytdlp_stub(&data) || yt_no_media {
        if plat == "youtube" {
            return Err("This YouTube video is unavailable, deleted or private.".into());
        }
        if plat == "facebook" && !facebook_web_preview_tried {
            if let Some(post) = fetch_facebook_web_post(url).await? {
                return Ok(post.to_preview_json());
            }
        }
        if !gallery_dl_preview_tried {
            if let Some(post) = fetch_gallery_dl_post(url).await {
                return Ok(post.to_preview_json());
            }
        }
        if let Some(og) = fetch_opengraph_preview(url).await {
            return Ok(og);
        }
        if plat == "x" {
            return Err(X_RESTRICTED_MSG.into());
        }
        return Err("No playable video or previewable image returned (may require COOKIES_FILE).".into());
    }

    let (mut has_playable_video, mut has_playable_audio) = ytdlp_playable_flags(&data);
    if plat == "youtube" && !has_playable_video && !has_playable_audio {
        let mut fallback_args = args.clone();
        let insert_at = fallback_args.len().saturating_sub(2);
        fallback_args.splice(
            insert_at..insert_at,
            [
                "--extractor-args".into(),
                format!(
                    "youtube:player_client={}",
                    resolve_youtube_fallback_clients()
                )
                .into(),
            ],
        );
        let (fallback_code, fallback_stdout, fallback_stderr) =
            run_ytdlp(&fallback_args, 15, None).await?;
        if fallback_code == 0 && !fallback_stdout.is_empty() {
            if let Ok(fallback_data) = serde_json::from_slice::<Value>(&fallback_stdout) {
                let (fallback_video, fallback_audio) = ytdlp_playable_flags(&fallback_data);
                if fallback_video || fallback_audio {
                    data = fallback_data;
                    has_playable_video = fallback_video;
                    has_playable_audio = fallback_audio;
                }
            }
        }
        if !has_playable_video && !has_playable_audio {
            let detail = if fallback_stderr.is_empty() {
                stderr.as_slice()
            } else {
                fallback_stderr.as_slice()
            };
            tracing::warn!(
                "yt-dlp YouTube preview returned no playable streams (code={fallback_code}, url={}, js_rt={}, has_cookies={}): {}",
                crate::store::sanitize_ops_message(url),
                js_rt.as_deref().unwrap_or("none"),
                cookies.is_some(),
                sanitize_ytdlp_stderr(detail)
            );
            if detail.is_empty() {
                return Err("YouTube blocked playable streams on this server (JS challenge / SABR). Check deno/node runtime, COOKIES_FILE or YTDLP_YOUTUBE_PLAYER_CLIENTS.".into());
            }
            return Err(map_ytdlp_error(detail, 300));
        }
    }

    let mut thumb = data["thumbnail"].as_str().map(str::to_string).or_else(|| {
        data["thumbnails"]
            .as_array()
            .and_then(|a| a.last())
            .and_then(|t| t["url"].as_str())
            .map(str::to_string)
    });
    if plat == "soundcloud" {
        thumb = thumb.map(|t| extractors::upgrade_soundcloud_thumb(&t));
    }
    let dur = data["duration"].as_f64().map(|d| d.round() as i64);
    let media_kind = if !has_playable_video && !has_playable_audio && dur.is_none() && thumb.is_some() {
        "image"
    } else if !has_playable_video && (has_playable_audio || plat == "soundcloud") {
        "audio"
    } else {
        "video"
    };

    Ok(json!({
        "title": extractors::truncate_chars(data["title"].as_str().unwrap_or(last_seg), 160),
        "thumbnail": thumb,
        "uploader": data["uploader"].as_str().or_else(|| data["channel"].as_str()),
        "duration": dur,
        "width": data["width"].as_u64(),
        "height": data["height"].as_u64(),
        "fps": data["fps"].as_f64().map(|f| f.round() as u32),
        "media_kind": media_kind,
        "platform": data["extractor_key"].as_str().or_else(|| data["extractor"].as_str()),
        "items": []
    }))
}

pub struct DownloadResult {
    pub output_path: PathBuf,
    pub display_name: String,
    pub mime: &'static str,
    pub original_bytes: u64,
    pub output_bytes: u64,
    pub duration_sec: Option<f64>,
    pub note: Option<String>,
}

async fn finalize_single_file(
    input_path: PathBuf,
    orig_name: String,
    fmt: &str,
    tmp_dir: &Path,
    outputs_dir: &Path,
    timeout_sec: u64,
    started: std::time::Instant,
    progress_tx: Option<&media::ProgressTx>,
    shutdown_rx: &mut watch::Receiver<bool>,
) -> Result<DownloadResult> {
    let input_guard = media::FileGuard(input_path);
    let original_bytes = tokio::fs::metadata(&input_guard.0).await.map(|m| m.len()).unwrap_or(0);
    let in_ext = input_guard
        .0
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let probe = media::probe_media(&input_guard.0).await?;

    if probe.kind == media::MediaKind::Video && PURE_IMAGE_FORMATS.contains(&fmt) {
        return Err("Video URLs cannot be downloaded as an image format.".into());
    }
    if probe.kind == media::MediaKind::Image
        && (PURE_VIDEO_FORMATS.contains(&fmt) || PURE_AUDIO_FORMATS.contains(&fmt))
    {
        return Err("Image URLs cannot be downloaded as video or audio.".into());
    }

    let normalized_in_ext = if in_ext == "jpeg" { "jpg" } else { in_ext.as_str() };
    let keep_as_is = fmt == "auto" || fmt == normalized_in_ext;
    if keep_as_is {
        let out_path = outputs_dir.join(format!("{}.{normalized_in_ext}", Uuid::new_v4()));
        move_file(&input_guard.0, &out_path).await?;
        let output_bytes = tokio::fs::metadata(&out_path).await.map(|m| m.len()).unwrap_or(0);
        return Ok(DownloadResult {
            output_path: out_path,
            display_name: orig_name,
            mime: fetcher::mime_for_ext(normalized_in_ext),
            original_bytes,
            output_bytes,
            duration_sec: Some((started.elapsed().as_secs_f64() * 100.0).round() / 100.0),
            note: None,
        });
    }

    let res = media::convert_media(
        &input_guard.0,
        probe.kind,
        fmt,
        &orig_name,
        tmp_dir,
        timeout_sec,
        progress_tx,
        shutdown_rx,
    )
    .await?;

    Ok(DownloadResult {
        output_path: res.output_path,
        display_name: res.display_name,
        mime: res.media_type,
        original_bytes: res.original_bytes,
        output_bytes: res.output_bytes,
        duration_sec: Some(res.elapsed_sec),
        note: res.note,
    })
}

async fn download_extracted_items(
    items: &[ExtractedItem],
    referer: Option<&str>,
    fmt: &str,
    tmp_dir: &Path,
    uploads_dir: &Path,
    outputs_dir: &Path,
    limit_bytes: u64,
    timeout_sec: u64,
    started: std::time::Instant,
    progress_tx: Option<&media::ProgressTx>,
    shutdown_rx: &mut watch::Receiver<bool>,
) -> Result<Vec<DownloadResult>> {
    let mut results: Vec<DownloadResult> = Vec::new();
    let mut total_bytes = 0u64;
    let headers: Vec<(&str, &str)> = match referer {
        Some(r) => vec![("referer", r)],
        None => Vec::new(),
    };
    let count = items.len().min(MAX_ALBUM_ITEMS);
    for (idx, item) in items.iter().take(count).enumerate() {
        let rem = limit_bytes.saturating_sub(total_bytes);
        if rem == 0 {
            for r in &results {
                let _ = tokio::fs::remove_file(&r.output_path).await;
            }
            return Err("Selected album items exceed the maximum size limit.".into());
        }
        if let Some(tx) = progress_tx {
            let pct = (10 + ((idx + 1) * 70) / count.max(1)).min(88) as u8;
            let _ = tx.send((pct, Some(format!("Downloading item {}/{count}...", idx + 1))));
        }
        let pref_name = format!("{:02}_{}", idx + 1, item.label.replace(' ', "_"));
        let downloaded = fetcher::download_url_with_headers(&item.url, uploads_dir, rem, Some(&pref_name), &headers).await;
        let (in_path, orig_name) = match downloaded {
            Ok(pair) => pair,
            Err(e) => {
                for r in &results {
                    let _ = tokio::fs::remove_file(&r.output_path).await;
                }
                return Err(e);
            }
        };
        total_bytes = total_bytes.saturating_add(tokio::fs::metadata(&in_path).await.map(|m| m.len()).unwrap_or(0));
        let item_fmt = if count > 1 && item.kind != "image" && PURE_IMAGE_FORMATS.contains(&fmt) {
            "auto"
        } else {
            fmt
        };
        match finalize_single_file(in_path, orig_name, item_fmt, tmp_dir, outputs_dir, timeout_sec, started, None, shutdown_rx).await {
            Ok(res) => results.push(res),
            Err(e) => {
                for r in &results {
                    let _ = tokio::fs::remove_file(&r.output_path).await;
                }
                return Err(e);
            }
        }
    }
    Ok(results)
}

#[allow(clippy::too_many_arguments)]
pub async fn download_thumbnail_only(
    url: &str,
    platform: Option<&str>,
    fmt: &str,
    tmp_dir: &Path,
    max_mb: u64,
    timeout_sec: u64,
    features: &FeatureFlags,
    progress_tx: Option<&media::ProgressTx>,
    shutdown_rx: &mut watch::Receiver<bool>,
) -> Result<DownloadResult> {
    let ck = resolve_cookies_file();
    let resolved = url_resolver::resolve_and_normalize_url(url, ck.as_deref()).await?;
    let url = resolved.canonical.as_str();
    fetcher::validate_url_target(url).await?;
    let plat = platform
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| extractors::detect_platform_key(url).to_string());
    check_platform_enabled(&plat, features)?;

    let out_fmt = match fmt.trim().to_ascii_lowercase().trim_start_matches('.') {
        "" | "auto" | "jpeg" | "jpg" => "jpg",
        "png" => "png",
        "webp" => "webp",
        other => return Err(format!("Unsupported thumbnail format `{other}` (use jpg, png or webp).")),
    };

    let started = std::time::Instant::now();
    let limit_bytes = max_mb.saturating_mul(1024 * 1024);
    let uploads_dir = tmp_dir.join("uploads");
    let outputs_dir = tmp_dir.join("outputs");
    tokio::fs::create_dir_all(&outputs_dir)
        .await
        .map_err(|e| format!("create outputs_dir: {e}"))?;

    if let Some(tx) = progress_tx {
        let _ = tx.send((20, Some("Fetching high-resolution thumbnail...".into())));
    }

    let (input_path, orig_name) = match plat.as_str() {
        "spotify" => {
            let meta = fetch_spotify_metadata(url).await?;
            let thumb = meta.thumbnail.ok_or_else(|| "This Spotify track has no cover image.".to_string())?;
            fetcher::download_url_to_file(&thumb, &uploads_dir, limit_bytes, Some(&format!("{}_cover", meta.title))).await?
        }
        "soundcloud" => {
            let prev = fetch_media_preview(url, features).await?;
            let thumb = prev["thumbnail"]
                .as_str()
                .ok_or_else(|| "This SoundCloud track has no cover image.".to_string())?;
            let title = prev["title"].as_str().unwrap_or("soundcloud");
            fetcher::download_url_to_file(thumb, &uploads_dir, limit_bytes, Some(&format!("{title}_cover"))).await?
        }
        "youtube" => {
            let mut candidates = Vec::new();
            let mut pref_title = "youtube_thumbnail".to_string();
            if let Some(vid) = extractors::extract_youtube_video_id(url) {
                candidates.push(format!("https://i.ytimg.com/vi/{vid}/maxresdefault.jpg"));
                candidates.push(format!("https://i.ytimg.com/vi/{vid}/sddefault.jpg"));
                pref_title = format!("youtube_{vid}_thumb");
            }
            if let Ok(prev) = fetch_media_preview(url, features).await {
                if let Some(t) = prev["title"].as_str().filter(|s| !s.trim().is_empty()) {
                    pref_title = format!("{t}_thumb");
                }
                if let Some(u) = prev["thumbnail"].as_str().filter(|s| s.starts_with("http")) {
                    if !candidates.iter().any(|c| c == u) {
                        candidates.push(u.to_string());
                    }
                }
            }
            if let Some(vid) = extractors::extract_youtube_video_id(url) {
                candidates.push(format!("https://i.ytimg.com/vi/{vid}/hqdefault.jpg"));
            }
            if candidates.is_empty() {
                return Err("No thumbnail found for this YouTube link.".into());
            }
            fetcher::download_first_available(&candidates, &uploads_dir, limit_bytes, Some(&pref_title)).await?
        }
        _ => return Err("Thumbnail download is only supported for YouTube, Spotify and SoundCloud.".into()),
    };

    finalize_single_file(
        input_path,
        orig_name,
        out_fmt,
        tmp_dir,
        &outputs_dir,
        timeout_sec,
        started,
        progress_tx,
        shutdown_rx,
    )
    .await
}

async fn run_gallery_dl_download(
    url: &str,
    jobs_dir: &Path,
    uploads_dir: &Path,
    max_mb: u64,
    limit_bytes: u64,
    timeout_sec: u64,
    shutdown_rx: &mut watch::Receiver<bool>,
) -> Result<(PathBuf, String)> {
    let job_dir = jobs_dir.join(Uuid::new_v4().to_string());
    tokio::fs::create_dir_all(&job_dir)
        .await
        .map_err(|e| format!("create job_dir: {e}"))?;
    let _dir_guard = DirGuard(job_dir.clone());

    let master_ck = resolve_cookies_file();
    let mut args: Vec<OsString> = vec![
        "-D".into(),
        job_dir.as_os_str().to_os_string(),
        "--range".into(),
        "1-1".into(),
        "--http-timeout".into(),
        "20".into(),
        "--filesize-max".into(),
        format!("{max_mb}M").into(),
    ];
    if let Some(ck) = stage_job_cookies(master_ck.as_deref(), &job_dir) {
        args.push("-C".into());
        args.push(ck.as_os_str().to_os_string());
    }
    args.push("--".into());
    args.push(url.trim().into());

    let (code, _stdout, stderr) = run_gallery_dl(&args, timeout_sec, Some(shutdown_rx)).await?;
    if code != 0 && code != 101 {
        let err = String::from_utf8_lossy(&stderr);
        tracing::warn!(
            "gallery-dl download failed (code={code}, url={}): {}",
            crate::store::sanitize_ops_message(url),
            extractors::truncate_chars(&crate::store::sanitize_ops_message(err.trim()), 300)
        );
        return Err(if err.trim().is_empty() {
            "Failed to download media using gallery-dl.".into()
        } else {
            format!("gallery-dl failed: {}", extractors::truncate_chars(err.trim(), 180))
        });
    }
    extract_downloaded_file(&job_dir, uploads_dir, limit_bytes).await
}

#[allow(clippy::too_many_arguments)]
pub async fn download_only_multi(
    url: &str,
    platform: Option<&str>,
    fmt: &str,
    selected_indices: Option<&[usize]>,
    all_slides: bool,
    tmp_dir: &Path,
    max_mb: u64,
    timeout_sec: u64,
    features: &FeatureFlags,
    progress_tx: Option<&media::ProgressTx>,
    shutdown_rx: &mut watch::Receiver<bool>,
) -> Result<Vec<DownloadResult>> {
    let ck = resolve_cookies_file();
    let resolved = url_resolver::resolve_and_normalize_url(url, ck.as_deref()).await?;
    if resolved.platform == "facebook" {
        tracing::info!(
            "Facebook download resolved url={} requires_login={} has_cookies={}",
            crate::store::sanitize_ops_message(resolved.canonical.as_str()),
            resolved.requires_login,
            ck.is_some()
        );
        if resolved.requires_login {
            return Err(fb_login_error(ck.is_some()));
        }
    }
    let url = resolved.canonical.as_str();
    fetcher::validate_url_target(url).await?;
    let plat = platform
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| extractors::detect_platform_key(url).to_string());
    check_platform_enabled(&plat, features)?;

    let started = std::time::Instant::now();
    let limit_bytes = max_mb.saturating_mul(1024 * 1024);
    let uploads_dir = tmp_dir.join("uploads");
    let outputs_dir = tmp_dir.join("outputs");
    let jobs_dir = tmp_dir.join("jobs");
    tokio::fs::create_dir_all(&outputs_dir)
        .await
        .map_err(|e| format!("create outputs_dir: {e}"))?;

    if plat == "spotify" {
        let meta = fetch_spotify_metadata(url).await?;
        if PURE_IMAGE_FORMATS.contains(&fmt) {
            let thumb = meta.thumbnail.ok_or_else(|| "This Spotify track has no cover image.".to_string())?;
            let (p, name) = fetcher::download_url_to_file(&thumb, &uploads_dir, limit_bytes, Some(&meta.title)).await?;
            return Ok(vec![finalize_single_file(p, name, fmt, tmp_dir, &outputs_dir, timeout_sec, started, progress_tx, shutdown_rx).await?]);
        }
        let query = match &meta.artist {
            Some(art) if !art.is_empty() => format!("{art} - {} audio", meta.title),
            _ => format!("{} audio", meta.title),
        };
        let audio_fmt = if PURE_AUDIO_FORMATS.contains(&fmt) { fmt } else { "mp3" };
        let yt_q = format!("ytsearch1:{query}");
        let dl = match run_ytdlp_download(&yt_q, &jobs_dir, &uploads_dir, audio_fmt, max_mb, limit_bytes, timeout_sec, progress_tx, shutdown_rx).await {
            Ok(pair) => pair,
            Err(_) => {
                let sc_q = format!("scsearch1:{query}");
                run_ytdlp_download(&sc_q, &jobs_dir, &uploads_dir, audio_fmt, max_mb, limit_bytes, timeout_sec, progress_tx, shutdown_rx).await?
            }
        };
        return Ok(vec![finalize_single_file(dl.0, dl.1, audio_fmt, tmp_dir, &outputs_dir, timeout_sec, started, progress_tx, shutdown_rx).await?]);
    }

    if plat == "soundcloud" && PURE_IMAGE_FORMATS.contains(&fmt) {
        let prev = fetch_media_preview(url, features).await?;
        let thumb = prev["thumbnail"]
            .as_str()
            .ok_or_else(|| "This SoundCloud track has no cover image.".to_string())?;
        let (p, name) = fetcher::download_url_to_file(thumb, &uploads_dir, limit_bytes, prev["title"].as_str()).await?;
        return Ok(vec![finalize_single_file(p, name, fmt, tmp_dir, &outputs_dir, timeout_sec, started, progress_tx, shutdown_rx).await?]);
    }

    if plat == "instagram" && extractors::is_instagram_story_url(url) {
        if resolve_cookies_file().is_none() {
            return Err("Instagram Stories require login cookies. Add Instagram cookies (sessionid) to COOKIES_FILE on the server.".into());
        }
        let dl = match run_gallery_dl_download(url, &jobs_dir, &uploads_dir, max_mb, limit_bytes, timeout_sec, shutdown_rx).await {
            Ok(pair) => pair,
            Err(_) => run_ytdlp_download(url, &jobs_dir, &uploads_dir, fmt, max_mb, limit_bytes, timeout_sec, progress_tx, shutdown_rx).await?,
        };
        return Ok(vec![finalize_single_file(dl.0, dl.1, fmt, tmp_dir, &outputs_dir, timeout_sec, started, progress_tx, shutdown_rx).await?]);
    }

    if plat == "facebook" && extractors::is_facebook_story_url(url) {
        if let Some(post) = extractors::get_cached_post(url) {
            if !post.items.is_empty() {
                return download_extracted_items(&post.items, None, fmt, tmp_dir, &uploads_dir, &outputs_dir, limit_bytes, timeout_sec, started, progress_tx, shutdown_rx).await;
            }
        }
        if let Some(post) = fetch_facebook_story_post(url).await? {
            if !post.items.is_empty() {
                return download_extracted_items(&post.items, None, fmt, tmp_dir, &uploads_dir, &outputs_dir, limit_bytes, timeout_sec, started, progress_tx, shutdown_rx).await;
            }
        }
        return Err(fb_login_error(ck.is_some()));
    }

    if plat == "tiktok" && extractors::is_tiktok_story_url(url) {
        if let Some(canon) = extractors::normalize_tiktok_story_to_video_url(url) {
            if let Ok(pair) = run_ytdlp_download(&canon, &jobs_dir, &uploads_dir, fmt, max_mb, limit_bytes, timeout_sec, progress_tx, shutdown_rx).await {
                return Ok(vec![finalize_single_file(pair.0, pair.1, fmt, tmp_dir, &outputs_dir, timeout_sec, started, progress_tx, shutdown_rx).await?]);
            }
        }
        if let Some(post) = extractors::get_cached_post(url).or(fetch_tiktok_story_post(url).await) {
            if !post.items.is_empty() {
                return download_extracted_items(&post.items, None, fmt, tmp_dir, &uploads_dir, &outputs_dir, limit_bytes, timeout_sec, started, progress_tx, shutdown_rx).await;
            }
        }
        if let Ok(pair) = run_gallery_dl_download(url, &jobs_dir, &uploads_dir, max_mb, limit_bytes, timeout_sec, shutdown_rx).await {
            return Ok(vec![finalize_single_file(pair.0, pair.1, fmt, tmp_dir, &outputs_dir, timeout_sec, started, progress_tx, shutdown_rx).await?]);
        }
        return Err("Could not download this TikTok Story. It may have expired (>24h) or require login cookies.".into());
    }

    if plat == "pinterest" || pinterest::is_pinterest_url(url) {
        let pin = pinterest::resolve_pinterest_media(url).await?;
        let (input_path, orig_name) = if pin.is_hls {
            run_ytdlp_download(&pin.final_url, &jobs_dir, &uploads_dir, "mp4", max_mb, limit_bytes, timeout_sec, progress_tx, shutdown_rx).await?
        } else {
            fetcher::download_first_available(&pin.media_urls, &uploads_dir, limit_bytes, None).await?
        };
        return Ok(vec![finalize_single_file(input_path, orig_name, fmt, tmp_dir, &outputs_dir, timeout_sec, started, progress_tx, shutdown_rx).await?]);
    }

    if plat == "threads" {
        let post = fetch_threads_post(url).await?.ok_or_else(|| {
            "Could not load media from this Threads post. It may be private or removed.".to_string()
        })?;
        let wants_image = PURE_IMAGE_FORMATS.contains(&fmt);
        let mut chosen: Vec<ExtractedItem> = if let Some(idxs) =
            selected_indices.filter(|s| !s.is_empty())
        {
            post.items
                .iter()
                .filter(|it| idxs.contains(&it.index) && (!wants_image || it.kind == "image"))
                .cloned()
                .collect()
        } else if wants_image {
            post.items
                .iter()
                .filter(|it| it.kind == "image")
                .cloned()
                .collect()
        } else if all_slides {
            post.items.clone()
        } else if let Some(video) = post.items.iter().find(|it| it.kind == "video") {
            vec![video.clone()]
        } else {
            post.items.clone()
        };
        if chosen.is_empty() && wants_image {
            if let Some(thumb) = post.thumbnail.clone() {
                chosen.push(ExtractedItem {
                    index: 1,
                    kind: "image".into(),
                    url: thumb.clone(),
                    thumbnail: Some(thumb),
                    width: post.width,
                    height: post.height,
                    label: "Photo 1".into(),
                });
            }
        }
        if chosen.len() > MAX_ALBUM_ITEMS {
            chosen.truncate(MAX_ALBUM_ITEMS);
        }
        if chosen.is_empty() {
            return Err(
                "Could not download media from this Threads post. It may be private or removed."
                    .into(),
            );
        }
        let has_image = chosen.iter().any(|it| it.kind == "image");
        let has_video = chosen.iter().any(|it| it.kind == "video");
        let effective_fmt = if (!wants_image && has_image) || (has_image && has_video) {
            "auto"
        } else {
            fmt
        };
        return download_extracted_items(
            &chosen,
            post.referer.as_deref(),
            effective_fmt,
            &tmp_dir,
            &uploads_dir,
            &outputs_dir,
            limit_bytes,
            timeout_sec,
            started,
            progress_tx,
            shutdown_rx,
        )
        .await;
    }

    let wants_image = PURE_IMAGE_FORMATS.contains(&fmt);
    let mut cached = extractors::get_cached_post(url);
    let needs_extract = all_slides
        || selected_indices.is_some_and(|s| !s.is_empty())
        || plat == "pixiv"
        || (plat == "tiktok" && (url.to_ascii_lowercase().contains("/photo/") || extractors::is_tiktok_profile_url(url)))
        || (plat == "youtube" && (extractors::is_youtube_post_url(url) || extractors::is_youtube_channel_url(url)))
        || (plat == "facebook" && extractors::is_facebook_photo_url(url))
        || (plat == "x" && wants_image);

    if cached.is_none() && needs_extract {
        let _ = fetch_media_preview(url, features).await;
        cached = extractors::get_cached_post(url);
    }

    if let Some(post) = cached {
        let mut chosen: Vec<ExtractedItem> = if let Some(idxs) = selected_indices.filter(|s| !s.is_empty()) {
            post.items.iter().filter(|it| idxs.contains(&it.index)).cloned().collect()
        } else if wants_image {
            post.items.iter().filter(|it| it.kind == "image").cloned().collect()
        } else if all_slides || post.items.len() > 1 {
            post.items.clone()
        } else {
            post.items.iter().take(1).cloned().collect()
        };

        if chosen.len() > MAX_ALBUM_ITEMS {
            chosen.truncate(MAX_ALBUM_ITEMS);
        }

        if !chosen.is_empty() && post.embedded_video_url.is_none() && (wants_image || chosen.iter().all(|it| it.kind == "image") || chosen.len() >= 2 || plat == "pixiv") {
            return download_extracted_items(
                &chosen,
                post.referer.as_deref(),
                fmt,
                &tmp_dir,
                &uploads_dir,
                &outputs_dir,
                limit_bytes,
                timeout_sec,
                started,
                progress_tx,
                shutdown_rx,
            )
            .await;
        }
    }

    if plat == "tiktok" && url.to_ascii_lowercase().contains("/photo/") {
        return Err("Could not download this TikTok photo post. It may be private, removed or require COOKIES_FILE.".into());
    }

    let dl_url = if plat == "tiktok" && extractors::is_tiktok_story_url(url) {
        extractors::normalize_tiktok_story_to_video_url(url).unwrap_or_else(|| url.to_string())
    } else {
        url.to_string()
    };

    let (input_path, orig_name) = if is_direct_media_url(&dl_url) {
        match fetcher::download_url_to_file(&dl_url, &uploads_dir, limit_bytes, None).await {
            Ok(pair) => pair,
            Err(e) if e.contains("exceeds the maximum") || e.contains("private or restricted") => return Err(e),
            Err(_) => {
                run_ytdlp_download(&dl_url, &jobs_dir, &uploads_dir, fmt, max_mb, limit_bytes, timeout_sec, progress_tx, shutdown_rx).await?
            }
        }
    } else {
        run_ytdlp_download(&dl_url, &jobs_dir, &uploads_dir, fmt, max_mb, limit_bytes, timeout_sec, progress_tx, shutdown_rx).await?
    };

    Ok(vec![finalize_single_file(input_path, orig_name, fmt, tmp_dir, &outputs_dir, timeout_sec, started, progress_tx, shutdown_rx).await?])
}

#[allow(clippy::too_many_arguments)]
async fn run_ytdlp_download(
    url: &str,
    jobs_dir: &Path,
    uploads_dir: &Path,
    fmt: &str,
    max_mb: u64,
    limit_bytes: u64,
    timeout_sec: u64,
    progress_tx: Option<&media::ProgressTx>,
    shutdown_rx: &mut watch::Receiver<bool>,
) -> Result<(PathBuf, String)> {
    let job_dir = jobs_dir.join(Uuid::new_v4().to_string());
    tokio::fs::create_dir_all(&job_dir)
        .await
        .map_err(|e| format!("create job_dir: {e}"))?;
    let _dir_guard = DirGuard(job_dir.clone());
    let is_audio_only = PURE_AUDIO_FORMATS.contains(&fmt);

    let master_ck = resolve_cookies_file();
    let staged_ck = stage_job_cookies(master_ck.as_deref(), &job_dir);
    let js_rt = detect_js_runtime();
    let ff_dir = std::env::var("FFMPEG_DIR").ok().map(PathBuf::from);
    let plat = extractors::detect_platform_key(url);
    let args = build_ytdlp_args(
        url,
        &job_dir,
        fmt,
        max_mb,
        js_rt.as_deref(),
        ff_dir.as_deref(),
        staged_ck.as_deref(),
        None,
    );
    let (code, stderr) =
        run_ytdlp_streaming(&args, is_audio_only, progress_tx, timeout_sec, Some(shutdown_rx))
            .await?;
    if code != 0 && code != 101 {
        tracing::warn!(
            "yt-dlp failed (code={code}, plat={plat}, url={}, js_rt={}, has_cookies={}): {}",
            crate::store::sanitize_ops_message(url),
            js_rt.as_deref().unwrap_or("none"),
            staged_ck.is_some(),
            sanitize_ytdlp_stderr(&stderr)
        );
        if plat == "youtube" && is_youtube_format_or_sabr_error(&stderr) {
            let extractor_args = format!(
                "youtube:player_client={}",
                resolve_youtube_fallback_clients()
            );
            let fallback_args = build_ytdlp_args(
                url,
                &job_dir,
                fmt,
                max_mb,
                js_rt.as_deref(),
                ff_dir.as_deref(),
                staged_ck.as_deref(),
                Some(&extractor_args),
            );
            let (fallback_code, fallback_stderr) = run_ytdlp_streaming(
                &fallback_args,
                is_audio_only,
                progress_tx,
                timeout_sec,
                Some(shutdown_rx),
            )
            .await?;
            if fallback_code != 0 && fallback_code != 101 {
                tracing::warn!(
                    "yt-dlp fallback failed (code={fallback_code}, plat={plat}, url={}, js_rt={}, has_cookies={}): {}",
                    crate::store::sanitize_ops_message(url),
                    js_rt.as_deref().unwrap_or("none"),
                    staged_ck.is_some(),
                    sanitize_ytdlp_stderr(&fallback_stderr)
                );
                return Err(map_ytdlp_error(&fallback_stderr, max_mb));
            }
        } else if plat == "tiktok" && !is_max_filesize_error(&stderr) {
            return run_gallery_dl_download(
                url,
                jobs_dir,
                uploads_dir,
                max_mb,
                limit_bytes,
                timeout_sec,
                shutdown_rx,
            )
            .await;
        } else {
            return Err(map_ytdlp_error(&stderr, max_mb));
        }
    }
    let out = extract_downloaded_file(&job_dir, uploads_dir, limit_bytes).await?;
    if let Some(tx) = progress_tx {
        let _ = tx.send((96, Some("Finalizing media...".into())));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_validate_pure_download_format() {
        assert_eq!(validate_pure_download_format(Some("youtube"), None).unwrap(), "mp4");
        assert_eq!(validate_pure_download_format(Some("youtube"), Some("auto")).unwrap(), "mp4");
        assert_eq!(validate_pure_download_format(Some("youtube"), Some("mp3")).unwrap(), "mp3");
        assert_eq!(validate_pure_download_format(Some("youtube"), Some("m4a")).unwrap(), "m4a");
        assert!(validate_pure_download_format(Some("youtube"), Some("gif")).is_err());
        assert!(validate_pure_download_format(Some("tiktok"), Some("gif")).is_err());
        assert_eq!(validate_pure_download_format(Some("pinterest"), Some("gif")).unwrap(), "gif");
        assert_eq!(validate_pure_download_format(Some("pinterest"), Some("webp")).unwrap(), "webp");
        assert_eq!(validate_pure_download_format(Some("pinterest"), None).unwrap(), "auto");
        assert_eq!(validate_pure_download_format(Some("pixiv"), None).unwrap(), "jpg");
        assert_eq!(validate_pure_download_format(Some("spotify"), None).unwrap(), "mp3");
        assert_eq!(validate_pure_download_format(Some("soundcloud"), None).unwrap(), "mp3");
    }

    #[test]
    fn test_build_ytdlp_args_defaults_and_search() {
        let args: Vec<String> = build_ytdlp_args(
            "https://youtu.be/_xwOiIMM2a4",
            Path::new("tmp/j1"),
            "auto",
            300,
            Some("deno:/bin/deno"),
            None,
            None,
            None,
        )
        .into_iter()
        .map(|s| s.to_string_lossy().into_owned())
        .collect();
        assert!(args.contains(&"--no-playlist".to_string()));
        assert!(args.contains(&"--merge-output-format".to_string()));
        let f_idx = args.iter().position(|a| a == "-f").unwrap();
        assert!(args[f_idx + 1].contains("vcodec^=avc"));
        assert!(args[f_idx + 1].contains("ext=m4a"));
        assert_eq!(&args[args.len() - 2..], &["--", "https://youtu.be/_xwOiIMM2a4"]);

        let s_args: Vec<String> = build_ytdlp_args(
            "ytsearch1:artist - song audio",
            Path::new("tmp/j2"),
            "mp3",
            300,
            None,
            None,
            None,
            None,
        )
        .into_iter()
        .map(|s| s.to_string_lossy().into_owned())
        .collect();
        assert!(!s_args.contains(&"--no-playlist".to_string()));
    }

    #[test]
    fn test_map_ytdlp_error_variants() {
        assert_eq!(
            map_ytdlp_error(b"ERROR: File is larger than max-filesize", 300),
            "Source file exceeds the maximum limit of 300 MB."
        );
        assert_eq!(
            map_ytdlp_error(b"ERROR: Sign in to confirm your age", 300),
            "This video is age-restricted and requires valid COOKIES_FILE on the server."
        );
        assert_eq!(
            map_ytdlp_error(
                b"ERROR: The uploader has not made this video available in your country",
                300
            ),
            "This video is geo-blocked in the server region (France)."
        );
        assert_eq!(
            map_ytdlp_error(b"ERROR: Sign in to confirm you're not a bot", 300),
            "Platform requested bot verification or login. Refresh COOKIES_FILE on the server."
        );
        assert_eq!(
            map_ytdlp_error(b"ERROR: Only images are available for download", 300),
            "YouTube blocked playable streams on this server (JS challenge / SABR). Check deno/node runtime or COOKIES_FILE."
        );
        assert_eq!(
            map_ytdlp_error(b"ERROR: HTTP Error 429: Too Many Requests", 300),
            "Platform temporarily rate-limited this server IP. Please try again later."
        );
        assert_eq!(
            map_ytdlp_error(b"ERROR: HTTP Error 403: Forbidden", 300),
            "Platform denied access (HTTP 403). Check deno/node runtime or COOKIES_FILE."
        );
        assert_eq!(
            map_ytdlp_error(b"ERROR: Video unavailable", 300),
            "This video is unavailable, private, deleted or members-only."
        );
        assert_eq!(
            map_ytdlp_error(b"ERROR: Requested format is not available", 300),
            "No playable video/audio format was returned for this link."
        );
        assert_eq!(
            map_ytdlp_error(b"ERROR: Unable to extract webpage video data", 300),
            "Could not extract playable media from this link (post may be a photo slideshow, removed or blocked)."
        );
        assert_eq!(
            map_ytdlp_error(b"ERROR: something else", 300),
            "Download extractor failed. Please try again or report this link."
        );
    }

    #[test]
    fn test_sanitize_ytdlp_stderr_keeps_error_before_long_warnings() {
        let stderr = format!(
            "WARNING: {}\nERROR: [tiktok] Unable to extract sigi state",
            "x".repeat(400)
        );
        let out = sanitize_ytdlp_stderr(stderr.as_bytes());
        assert!(out.starts_with("ERROR:"), "got: {out}");
        assert!(out.contains("Unable to extract sigi state"), "got: {out}");
    }

    #[test]
    fn test_map_ytdlp_error_tiktok_blocked() {
        for stderr in [
            b"ERROR: [tiktok] Unable to extract sigi state".as_slice(),
            b"ERROR: status code 10204".as_slice(),
        ] {
            let msg = map_ytdlp_error(stderr, 300);
            assert!(msg.contains("TikTok"), "got: {msg}");
            assert_ne!(
                msg,
                "Download extractor failed. Please try again or report this link."
            );
        }
    }

    #[test]
    fn test_map_ytdlp_error_tiktok_10231() {
        let msg = map_ytdlp_error(b"ERROR: [TikTok] ... status code 10231", 300);
        assert!(msg.contains("status 10231"), "got: {msg}");
        assert_ne!(
            msg,
            "Download extractor failed. Please try again or report this link."
        );
    }

    #[test]
    fn test_build_ytdlp_args_no_warnings_removed_and_extractor_args() {
        let args: Vec<String> = build_ytdlp_args(
            "https://www.youtube.com/watch?v=vjEykMM-8eQ",
            Path::new("tmp/j3"),
            "mp4",
            300,
            None,
            None,
            None,
            Some("youtube:player_client=android_vr,tv,web_embedded"),
        )
        .into_iter()
        .map(|s| s.to_string_lossy().into_owned())
        .collect();
        assert!(!args.iter().any(|a| a == "--no-warnings"));
        let f_idx = args.iter().position(|a| a == "-f").unwrap();
        let selector = &args[f_idx + 1];
        assert!(selector.contains("vcodec!=none"));
        assert!(selector.contains("acodec!=none"));
        let extractor_idx = args.iter().position(|a| a == "--extractor-args").unwrap();
        assert_eq!(
            args[extractor_idx + 1],
            "youtube:player_client=android_vr,tv,web_embedded"
        );
    }

    #[test]
    fn test_storyboard_only_formats_are_not_playable() {
        let data: Value = serde_json::from_str(
            r#"{"formats":[{"ext":"mhtml","vcodec":"none","acodec":"none"}]}"#,
        )
        .unwrap();
        assert_eq!(ytdlp_playable_flags(&data), (false, false));
    }

    #[test]
    fn test_ytdlp_progress_tracker_two_streams_and_merge() {
        let mut t = YtdlpProgressTracker::new(false);
        let t0 = Instant::now();
        assert_eq!(
            t.feed_line("[download] Destination: video.f137.mp4", t0)
                .unwrap()
                .0,
            5
        );
        let ev = t
            .feed_line(
                "CERNIA_DL:downloading|500|1000|NA| 50.0%",
                t0 + Duration::from_secs(1),
            )
            .unwrap();
        assert_eq!(ev.0, 43);
        assert_eq!(ev.1, "Downloading video...");
        assert_eq!(
            t.feed_line(
                "CERNIA_DL:finished|1000|1000|NA|100%",
                t0 + Duration::from_millis(1100),
            )
            .unwrap()
            .0,
            80
        );
        assert_eq!(
            t.feed_line(
                "[download] Destination: audio.f140.m4a",
                t0 + Duration::from_millis(1200),
            )
            .unwrap()
            .0,
            80
        );
        let ev = t
            .feed_line(
                "CERNIA_DL:downloading|250|NA|500| 50.0%",
                t0 + Duration::from_millis(1300),
            )
            .unwrap();
        assert_eq!(ev.0, 86);
        assert_eq!(ev.1, "Downloading audio...");
        let ev = t
            .feed_line("CERNIA_PP:started", t0 + Duration::from_millis(1400))
            .unwrap();
        assert_eq!(ev.0, 94);
        assert_eq!(ev.1, "Merging video and audio...");
        let ev = t
            .feed_line(
                "[Merger] Merging formats into \"out.mp4\"",
                t0 + Duration::from_millis(1500),
            )
            .unwrap();
        assert_eq!(ev.0, 94);
        assert_eq!(ev.1, "Merging video and audio...");
    }

    #[test]
    fn test_ytdlp_progress_fallback_standard_line_and_bare_cr() {
        assert_eq!(
            parse_ytdlp_percent("[download]  33.5% of ~120.00MiB at 4.50MiB/s"),
            Some((Some("downloading"), 33.5))
        );
        assert_eq!(
            parse_ytdlp_percent("CERNIA_DL:downloading|NA|NA|NA|NA"),
            None
        );
        let mut t = YtdlpProgressTracker::new(false);
        let t0 = Instant::now();
        t.feed_line("[download] Destination: video.mp4", t0);
        let ev = t
            .feed_line(
                "[download]  33.5% of ~120.00MiB at 4.50MiB/s",
                t0 + Duration::from_secs(1),
            )
            .unwrap();
        assert_eq!(ev.0, 30);
        assert_eq!(ev.1, "Downloading video...");
    }

    #[test]
    fn test_ytdlp_progress_throttle_and_monotonic() {
        let mut t = YtdlpProgressTracker::new(false);
        let t0 = Instant::now();
        t.feed_line("[download] Destination: video.mp4", t0);
        let first = t
            .feed_line(
                "CERNIA_DL:downloading|100|1000|NA|10%",
                t0 + Duration::from_millis(1000),
            )
            .unwrap();
        assert!(
            t.feed_line(
                "CERNIA_DL:downloading|200|1000|NA|20%",
                t0 + Duration::from_millis(1050),
            )
            .is_none()
        );
        if let Some((pct, _)) = t.feed_line(
            "CERNIA_DL:downloading|50|1000|NA|5%",
            t0 + Duration::from_millis(1500),
        ) {
            assert!(pct >= first.0);
        }
        let later = t
            .feed_line(
                "CERNIA_DL:downloading|300|1000|NA|30%",
                t0 + Duration::from_millis(2000),
            )
            .unwrap();
        assert!(later.0 > first.0);
    }

    #[test]
    fn test_map_ytdlp_error_facebook_login_not_slideshow() {
        let msg = map_ytdlp_error(
            b"ERROR: Unsupported URL: https://www.facebook.com/login.php?next=https%3A%2F%2Fwww.facebook.com%2Fstories%2F1%2F&_fb_noscript=1",
            300,
        );
        assert!(msg.contains("requires login"), "got: {msg}");
        assert!(!msg.contains("photo slideshow"), "got: {msg}");
    }
}
