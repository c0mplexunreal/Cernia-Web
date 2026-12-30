use crate::fetcher;
use serde_json::Value;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::{mpsc::UnboundedSender, watch};
use uuid::Uuid;

pub type Result<T> = std::result::Result<T, String>;
pub type ProgressTx = UnboundedSender<(u8, Option<String>)>;

pub const VIDEO_FORMATS: &[&str] = &["mp4", "webm", "mov", "mkv", "avi", "gif"];
pub const AUDIO_FORMATS: &[&str] = &["mp3", "wav", "ogg", "m4a", "flac", "opus", "aac"];
pub const IMAGE_FORMATS: &[&str] = &["png", "jpg", "webp", "bmp", "tiff", "ico"];
pub const GIF_TARGET_FORMATS: &[&str] = &["mp4", "webm", "webp", "png"];
const IMAGE_CODECS: &[&str] = &["png", "mjpeg", "webp", "bmp", "tiff", "ico", "ppm", "pgm", "pbm"];
pub const GIF_MAX_DURATION_SEC: f64 = 60.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GifSizeMode {
    ByWidth,
    ByHeight,
    Original,
}

impl GifSizeMode {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "by_height" | "height" => Self::ByHeight,
            "original" | "orig" => Self::Original,
            _ => Self::ByWidth,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GifMethod {
    DiffBayer,
    FullBayer,
    FloydSteinberg,
    Sierra24a,
    None,
}

impl GifMethod {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "full_bayer" | "full" => Self::FullBayer,
            "floyd_steinberg" | "floyd" => Self::FloydSteinberg,
            "sierra2_4a" | "sierra" => Self::Sierra24a,
            "none" | "no_dither" => Self::None,
            _ => Self::DiffBayer,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GifCrop {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GifOptions {
    pub size_mode: GifSizeMode,
    pub size: u32,
    pub crop: Option<GifCrop>,
    pub aspect_ratio: Option<String>,
    pub aspect_mode: String,
    pub fps: u32,
    pub method: GifMethod,
    pub quality: u32,
    pub loop_count: u32,
    pub target_mb: Option<f64>,
}

impl Default for GifOptions {
    fn default() -> Self {
        Self {
            size_mode: GifSizeMode::ByWidth,
            size: 480,
            crop: None,
            aspect_ratio: None,
            aspect_mode: "crop".to_string(),
            fps: 12,
            method: GifMethod::DiffBayer,
            quality: 65,
            loop_count: 0,
            target_mb: None,
        }
    }
}

impl GifOptions {
    pub fn sanitized(&self) -> Self {
        let aspect_ratio = self.aspect_ratio.as_deref().and_then(|r| {
            let clean = r.trim();
            if matches!(clean, "16:9" | "4:3" | "1:1" | "9:16" | "4:5") {
                Some(clean.to_string())
            } else {
                None
            }
        });
        let aspect_mode = if self.aspect_mode.eq_ignore_ascii_case("pad") {
            "pad".to_string()
        } else {
            "crop".to_string()
        };
        let crop = self.crop.filter(|c| c.width >= 16 && c.height >= 16);
        let target_mb = self.target_mb.filter(|v| v.is_finite() && *v > 0.0);
        Self {
            size_mode: self.size_mode,
            size: self.size.clamp(120, 1280),
            crop,
            aspect_ratio,
            aspect_mode,
            fps: self.fps.clamp(5, 30),
            method: self.method,
            quality: self.quality.clamp(1, 100),
            loop_count: self.loop_count.clamp(0, 100),
            target_mb,
        }
    }

    pub fn max_colors(&self) -> u32 {
        let q = self.quality.clamp(1, 100) as f64;
        let colors = if q <= 30.0 {
            16.0 + (q / 30.0) * 32.0
        } else if q <= 70.0 {
            48.0 + ((q - 30.0) / 40.0) * 80.0
        } else {
            128.0 + ((q - 70.0) / 30.0) * 128.0
        };
        colors.round().clamp(16.0, 256.0) as u32
    }

    pub fn bayer_scale(&self) -> u32 {
        let q = self.quality.clamp(1, 100);
        if q >= 90 {
            2
        } else if q >= 70 {
            3
        } else if q >= 45 {
            4
        } else {
            5
        }
    }
}

pub fn gifsicle_lossy_for_quality(quality: u32) -> Option<u32> {
    let q = quality.clamp(1, 100);
    if q >= 100 {
        None
    } else {
        Some(((100 - q) as f64 * 2.0).round().clamp(10.0, 200.0) as u32)
    }
}

pub fn resolve_gifsicle_bin() -> Option<PathBuf> {
    if let Ok(env_bin) = std::env::var("GIFSICLE_BIN") {
        let trimmed = env_bin.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    for rel in ["bin/gifsicle.exe", "bin/gifsicle", "gifsicle.exe", "gifsicle"] {
        let p = Path::new(rel);
        if p.is_file() {
            return Some(PathBuf::from(crate::config::abs_bin(rel)));
        }
    }
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            let cand = dir.join(if cfg!(windows) { "gifsicle.exe" } else { "gifsicle" });
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

pub fn check_gifsicle_available() -> bool {
    let Some(bin) = resolve_gifsicle_bin() else {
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

fn parse_aspect_value(ratio: &str) -> Option<(u32, u32)> {
    match ratio {
        "16:9" => Some((16, 9)),
        "4:3" => Some((4, 3)),
        "1:1" => Some((1, 1)),
        "9:16" => Some((9, 16)),
        "4:5" => Some((4, 5)),
        _ => None,
    }
}

pub fn build_gif_filter_chain(
    opts: &GifOptions,
    src_w: Option<u32>,
    src_h: Option<u32>,
) -> (String, String, String) {
    let o = opts.sanitized();
    let mut parts = vec![format!("fps={}", o.fps)];

    if let Some(c) = o.crop {
        let (x, y, w, h) = match (src_w, src_h) {
            (Some(sw), Some(sh)) if sw >= 16 && sh >= 16 => {
                let cx = c.x.min(sw.saturating_sub(16));
                let cy = c.y.min(sh.saturating_sub(16));
                let cw = c.width.min(sw.saturating_sub(cx)).max(16);
                let ch = c.height.min(sh.saturating_sub(cy)).max(16);
                (cx, cy, cw, ch)
            }
            _ => (c.x, c.y, c.width, c.height),
        };
        parts.push(format!("crop={w}:{h}:{x}:{y}"));
    }

    if let Some((aw, ah)) = o.aspect_ratio.as_deref().and_then(parse_aspect_value) {
        if o.aspect_mode == "pad" {
            parts.push(format!(
                "pad='if(gt(iw/ih\\,{aw}/{ah})\\,iw\\,trunc(ih*{aw}/{ah}))':'if(gt(iw/ih\\,{aw}/{ah})\\,trunc(iw*{ah}/{aw})\\,ih)':(ow-iw)/2:(oh-ih)/2:black"
            ));
        } else {
            parts.push(format!(
                "crop='if(gt(iw/ih\\,{aw}/{ah})\\,trunc(ih*{aw}/{ah})\\,iw)':'if(gt(iw/ih\\,{aw}/{ah})\\,ih\\,trunc(iw*{ah}/{aw}))'"
            ));
        }
    }

    let scale_expr = match o.size_mode {
        GifSizeMode::ByWidth => format!("scale=min({}\\,iw):-2:flags=lanczos", o.size),
        GifSizeMode::ByHeight => format!("scale=-2:min({}\\,ih):flags=lanczos", o.size),
        GifSizeMode::Original => "scale=min(1920\\,iw):-2:flags=lanczos".to_string(),
    };
    parts.push(scale_expr);

    let max_colors = o.max_colors();
    let bayer = o.bayer_scale();
    let (stats_mode, use_opts) = match o.method {
        GifMethod::DiffBayer => ("diff", format!("dither=bayer:bayer_scale={bayer}:diff_mode=rectangle")),
        GifMethod::FullBayer => ("full", format!("dither=bayer:bayer_scale={bayer}")),
        GifMethod::FloydSteinberg => ("diff", "dither=floyd_steinberg:diff_mode=rectangle".to_string()),
        GifMethod::Sierra24a => ("diff", "dither=sierra2_4a:diff_mode=rectangle".to_string()),
        GifMethod::None => ("diff", "dither=none:diff_mode=rectangle".to_string()),
    };
    let gen_opts = format!("max_colors={max_colors}:stats_mode={stats_mode}");
    (parts.join(","), gen_opts, use_opts)
}

fn image_convert_args(input_path: &Path, out_fmt: &str, output_path: &Path) -> Vec<OsString> {
    let mut args = vec![
        "-i".into(),
        input_path.as_os_str().to_os_string(),
        "-map_metadata".into(),
        "-1".into(),
        "-frames:v".into(),
        "1".into(),
    ];
    if out_fmt == "ico" {
        push_all(
            &mut args,
            &["-vf", "scale='min(256,iw)':'min(256,ih)':force_original_aspect_ratio=decrease"],
        );
    }
    match out_fmt {
        "jpg" => push_all(&mut args, &["-c:v", "mjpeg", "-q:v", "2", "-qmin", "1", "-update", "1"]),
        "webp" => push_all(&mut args, &["-c:v", "libwebp", "-quality", "92", "-compression_level", "6", "-update", "1"]),
        "bmp" => push_all(&mut args, &["-c:v", "bmp", "-update", "1"]),
        "tiff" => push_all(&mut args, &["-c:v", "tiff", "-update", "1"]),
        "ico" => push_all(&mut args, &["-f", "ico"]),
        _ => push_all(&mut args, &["-c:v", "png", "-compression_level", "6", "-update", "1"]),
    }
    args.push(output_path.as_os_str().to_os_string());
    args
}

pub struct FileGuard(pub PathBuf);
impl Drop for FileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

pub struct DirGuard(pub PathBuf);
impl Drop for DirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKind {
    Video,
    Audio,
    Image,
    Gif,
}

impl MediaKind {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "video" => Some(Self::Video),
            "audio" => Some(Self::Audio),
            "image" => Some(Self::Image),
            "gif" => Some(Self::Gif),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Video => "video",
            Self::Audio => "audio",
            Self::Image => "image",
            Self::Gif => "gif",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessMode {
    Compress,
    Convert,
}

#[derive(Debug, Clone)]
pub struct ProbeInfo {
    pub kind: MediaKind,
    pub duration: f64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub has_audio: bool,
    pub fps: Option<f64>,
    pub vcodec: Option<String>,
    pub acodec: Option<String>,
}

pub struct MediaResult {
    pub output_path: PathBuf,
    pub display_name: String,
    pub media_type: &'static str,
    pub original_bytes: u64,
    pub output_bytes: u64,
    pub elapsed_sec: f64,
    pub note: Option<String>,
}

pub fn resolve_binary(name: &str) -> String {
    if let Ok(dir) = std::env::var("FFMPEG_DIR") {
        let p = Path::new(&dir).join(name);
        if p.is_file() {
            return p.to_string_lossy().into_owned();
        }
        #[cfg(windows)]
        {
            let exe = Path::new(&dir).join(format!("{name}.exe"));
            if exe.is_file() {
                return exe.to_string_lossy().into_owned();
            }
        }
    }
    name.to_string()
}

pub fn check_ffmpeg_available() -> bool {
    let bin = resolve_binary("ffmpeg");
    std::process::Command::new(&bin)
        .arg("-version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn null_device() -> &'static str {
    if cfg!(windows) { "NUL" } else { "/dev/null" }
}

fn ffmpeg_threads() -> String {
    std::env::var("FFMPEG_THREADS")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && s.parse::<u32>().is_ok())
        .unwrap_or_else(|| if cfg!(windows) { "0".to_string() } else { "2".to_string() })
}

pub fn gif_compress_ladder() -> &'static [(u32, u32, u32)] {
    &[
        (15, 480, 128),
        (12, 400, 96),
        (10, 360, 64),
        (8, 320, 48),
        (6, 240, 32),
    ]
}

pub fn validate_kind_match(expected: MediaKind, probed: MediaKind) -> Result<()> {
    if expected == probed {
        return Ok(());
    }
    Err(format!(
        "Expected a {} file, but detected {}.",
        expected.as_str(),
        probed.as_str()
    ))
}

pub fn validate_conversion(kind: MediaKind, fmt: &str, has_audio: bool) -> Result<()> {
    let f = fmt.trim().to_ascii_lowercase();
    let f = f.trim_start_matches('.');
    match kind {
        MediaKind::Video => {
            if VIDEO_FORMATS.contains(&f) {
                Ok(())
            } else if AUDIO_FORMATS.contains(&f) {
                if has_audio {
                    Ok(())
                } else {
                    Err("This video has no audio track to extract.".into())
                }
            } else {
                Err(format!("Cannot convert video to `{f}`."))
            }
        }
        MediaKind::Audio => {
            if AUDIO_FORMATS.contains(&f) {
                Ok(())
            } else {
                Err(format!("Cannot convert audio file to `{f}`."))
            }
        }
        MediaKind::Image => {
            if IMAGE_FORMATS.contains(&f) {
                Ok(())
            } else {
                Err(format!("Cannot convert image file to `{f}`."))
            }
        }
        MediaKind::Gif => {
            if GIF_TARGET_FORMATS.contains(&f) {
                Ok(())
            } else {
                Err(format!(
                    "GIF conversion supports: {}.",
                    GIF_TARGET_FORMATS.join(", ")
                ))
            }
        }
    }
}

pub fn calculate_video_bitrates(target_mb: f64, duration_sec: f64, has_audio: bool) -> Result<(u32, u32)> {
    if !target_mb.is_finite() || target_mb <= 0.0 || duration_sec <= 0.0 {
        return Err("Invalid target size or video duration.".into());
    }
    let total_kbps = (target_mb * 0.95 * 8192.0) / duration_sec;
    if !has_audio {
        let v = total_kbps as i64;
        if v < 48 {
            let min_mb = ((48.0 * duration_sec) / (0.95 * 8192.0)).max(0.1);
            return Err(format!(
                "Target size is too small for this video ({duration_sec:.0}s). Try at least {min_mb:.1} MB."
            ));
        }
        return Ok((v as u32, 0));
    }
    for a in [128u32, 96, 64, 48, 32] {
        let v = (total_kbps - a as f64) as i64;
        if v >= 48 {
            return Ok((v as u32, a));
        }
    }
    let min_mb = (((48.0 + 32.0) * duration_sec) / (0.95 * 8192.0)).max(0.1);
    Err(format!(
        "Target size is too small for this video ({duration_sec:.0}s). Try at least {min_mb:.1} MB."
    ))
}

pub fn calculate_audio_bitrate(target_mb: f64, duration_sec: f64) -> Result<u32> {
    if !target_mb.is_finite() || target_mb <= 0.0 || duration_sec <= 0.0 {
        return Err("Invalid target size or audio duration.".into());
    }
    Ok(((target_mb * 0.95 * 8192.0) / duration_sec).clamp(32.0, 320.0) as u32)
}

pub fn can_stream_copy(probe: &ProbeInfo, out_fmt: &str) -> bool {
    if probe.kind != MediaKind::Video {
        return false;
    }
    let vc = probe.vcodec.as_deref().unwrap_or("");
    let ac = probe.acodec.as_deref().unwrap_or("");
    match out_fmt {
        "mp4" | "mov" => matches!(vc, "h264" | "hevc") && (!probe.has_audio || matches!(ac, "aac" | "mp3")),
        "mkv" => {
            matches!(vc, "h264" | "hevc" | "vp9" | "av1")
                && (!probe.has_audio || matches!(ac, "aac" | "opus" | "mp3" | "vorbis" | "flac"))
        }
        "webm" => matches!(vc, "vp8" | "vp9" | "av1") && (!probe.has_audio || matches!(ac, "opus" | "vorbis")),
        _ => false,
    }
}

pub fn parse_ffmpeg_progress_line(line: &str, duration_sec: f64) -> Option<u8> {
    let text = line.trim();
    if text == "progress=end" {
        return Some(100);
    }
    if (text.starts_with("out_time_us=") || text.starts_with("out_time_ms=")) && duration_sec > 0.0 {
        let raw = text.split_once('=')?.1.trim();
        let us = raw.parse::<i64>().ok()?;
        if us < 0 {
            return None;
        }
        let pct = ((us as f64 / (duration_sec * 1_000_000.0)) * 100.0).round();
        return Some(pct.clamp(0.0, 100.0) as u8);
    }
    None
}

fn emit(tx: Option<&ProgressTx>, pct: u8, msg: &str) {
    if let Some(tx) = tx {
        let _ = tx.send((pct.min(100), Some(msg.to_string())));
    }
}

fn json_f64(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse::<f64>().ok()))
}

fn parse_rate(raw: Option<&str>) -> Option<f64> {
    let (n, d) = raw?.split_once('/')?;
    let (num, den) = (n.parse::<f64>().ok()?, d.parse::<f64>().ok()?);
    if num > 0.0 && den > 0.0 {
        Some(((num / den) * 100.0).round() / 100.0)
    } else {
        None
    }
}

pub async fn probe_media(input_path: &Path) -> Result<ProbeInfo> {
    let bin = resolve_binary("ffprobe");
    let mut cmd = Command::new(&bin);
    cmd.args(["-v", "error", "-show_format", "-show_streams", "-of", "json"])
        .arg(input_path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let child = cmd.spawn().map_err(|e| format!("Could not spawn `{bin}`: {e}"))?;
    let out = tokio::time::timeout(Duration::from_secs(30), child.wait_with_output())
        .await
        .map_err(|_| "ffprobe timed out.".to_string())?
        .map_err(|e| format!("ffprobe failed: {e}"))?;
    if !out.status.success() || out.stdout.is_empty() {
        return Err("Invalid or corrupted media file (ffprobe failed to read it).".into());
    }
    let data: Value = serde_json::from_slice(&out.stdout).map_err(|_| "Could not read media metadata.".to_string())?;
    let streams = data["streams"].as_array().cloned().unwrap_or_default();
    let format_name = data["format"]["format_name"].as_str().unwrap_or("").to_ascii_lowercase();

    let video_streams: Vec<&Value> = streams
        .iter()
        .filter(|s| {
            s["codec_type"].as_str() == Some("video")
                && s["disposition"]["attached_pic"].as_u64().unwrap_or(0) == 0
                && !s["disposition"]["attached_pic"].as_bool().unwrap_or(false)
        })
        .collect();
    let audio_streams: Vec<&Value> = streams
        .iter()
        .filter(|s| s["codec_type"].as_str() == Some("audio"))
        .collect();

    let mut duration = 0.0;
    for src in std::iter::once(&data["format"]["duration"]).chain(streams.iter().map(|s| &s["duration"])) {
        if let Some(d) = json_f64(src) {
            if d > 0.0 {
                duration = d;
                break;
            }
        }
    }

    if let Some(vs) = video_streams.first() {
        let codec = vs["codec_name"].as_str().unwrap_or("").to_ascii_lowercase();
        let nb_frames = vs["nb_frames"]
            .as_str()
            .map(str::to_string)
            .or_else(|| vs["nb_frames"].as_u64().map(|n| n.to_string()))
            .unwrap_or_default();
        let width = vs["width"].as_u64().map(|n| n as u32);
        let height = vs["height"].as_u64().map(|n| n as u32);
        let fps = parse_rate(vs["avg_frame_rate"].as_str()).or_else(|| parse_rate(vs["r_frame_rate"].as_str()));
        let ext = input_path.extension().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
        let acodec = audio_streams.first().and_then(|a| a["codec_name"].as_str()).map(|s| s.to_ascii_lowercase());

        if audio_streams.is_empty() && codec == "gif" {
            return Ok(ProbeInfo {
                kind: MediaKind::Gif,
                duration,
                width,
                height,
                has_audio: false,
                fps,
                vcodec: Some(codec),
                acodec: None,
            });
        }

        let is_still = audio_streams.is_empty()
            && (format_name.contains("image2")
                || format_name.contains("_pipe")
                || (IMAGE_CODECS.contains(&codec.as_str())
                    && (nb_frames == "1" || duration <= 0.1 || fetcher::IMAGE_EXTS.contains(&ext.as_str()))));
        if is_still {
            return Ok(ProbeInfo {
                kind: MediaKind::Image,
                duration: 0.0,
                width,
                height,
                has_audio: false,
                fps: None,
                vcodec: Some(codec),
                acodec: None,
            });
        }
        return Ok(ProbeInfo {
            kind: MediaKind::Video,
            duration,
            width,
            height,
            has_audio: !audio_streams.is_empty(),
            fps,
            vcodec: Some(codec),
            acodec,
        });
    }

    if let Some(a) = audio_streams.first() {
        return Ok(ProbeInfo {
            kind: MediaKind::Audio,
            duration,
            width: None,
            height: None,
            has_audio: true,
            fps: None,
            vcodec: None,
            acodec: a["codec_name"].as_str().map(|s| s.to_ascii_lowercase()),
        });
    }
    Err("File does not contain a valid video, audio, image or GIF stream.".into())
}

pub fn map_ffmpeg_error(stderr: &str) -> String {
    let low = stderr.to_ascii_lowercase();
    if low.contains("no space left on device") {
        "Server ran out of temporary disk space while processing.".into()
    } else if low.contains("invalid data found when processing input") || low.contains("moov atom not found") {
        "This file appears corrupted or incomplete.".into()
    } else if low.contains("2nd pass has more frames") || low.contains("ratecontrol_init: can't open stats file") {
        "Video frame timing was inconsistent during compression.".into()
    } else if low.contains("unknown decoder") || low.contains("unsupported codec") {
        "This video uses a codec that is not supported.".into()
    } else if low.contains("height not divisible by 2") || low.contains("width not divisible by 2") {
        "Video dimensions are incompatible with MP4 encoding.".into()
    } else {
        "Failed to process this media file.".into()
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_ffmpeg(
    args: &[OsString],
    duration_sec: f64,
    progress_tx: Option<&ProgressTx>,
    start_pct: u8,
    end_pct: u8,
    stage_msg: &str,
    timeout_sec: u64,
    shutdown_rx: &mut watch::Receiver<bool>,
) -> Result<()> {
    run_ffmpeg_in_dir(args, None, duration_sec, progress_tx, start_pct, end_pct, stage_msg, timeout_sec, shutdown_rx).await
}

#[allow(clippy::too_many_arguments)]
async fn run_ffmpeg_in_dir(
    args: &[OsString],
    work_dir: Option<&Path>,
    duration_sec: f64,
    progress_tx: Option<&ProgressTx>,
    start_pct: u8,
    end_pct: u8,
    stage_msg: &str,
    timeout_sec: u64,
    shutdown_rx: &mut watch::Receiver<bool>,
) -> Result<()> {
    if *shutdown_rx.borrow() {
        return Err("Server is shutting down.".into());
    }
    let bin = resolve_binary("ffmpeg");
    let threads = ffmpeg_threads();
    let mut cmd = Command::new(&bin);
    if let Some(dir) = work_dir {
        cmd.current_dir(dir);
    }
    cmd.args(["-y", "-hide_banner", "-loglevel", "error", "-threads", &threads]);
    if progress_tx.is_some() {
        cmd.args(["-nostats", "-progress", "pipe:1"]);
        emit(progress_tx, start_pct, stage_msg);
    }
    cmd.args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = cmd.spawn().map_err(|e| format!("Could not spawn `{bin}`: {e}"))?;
    let stdout = child.stdout.take().ok_or("ffmpeg missing stdout")?;
    let mut stderr = child.stderr.take().ok_or("ffmpeg missing stderr")?;

    let mut last_pct: i16 = -1;
    let out_fut = async {
        let mut lines = BufReader::new(stdout).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if let Some(tx) = progress_tx {
                if let Some(raw) = parse_ffmpeg_progress_line(&line, duration_sec) {
                    let mapped = (start_pct as f64
                        + (raw as f64 / 100.0) * (end_pct.saturating_sub(start_pct) as f64))
                        .round() as u8;
                    if mapped as i16 != last_pct {
                        last_pct = mapped as i16;
                        emit(Some(tx), mapped, stage_msg);
                    }
                }
            }
        }
    };
    let err_fut = async {
        let mut buf = Vec::new();
        let _ = stderr.read_to_end(&mut buf).await;
        buf
    };
    let run_fut = async {
        let (_, err_bytes) = tokio::join!(out_fut, err_fut);
        let status = child.wait().await.map_err(|e| format!("ffmpeg wait: {e}"))?;
        Ok::<_, String>((status.code().unwrap_or(-1), err_bytes))
    };

    let res = tokio::select! {
        r = tokio::time::timeout(Duration::from_secs(timeout_sec), run_fut) => {
            r.map_err(|_| format!("Processing timed out ({timeout_sec}s). Please try a shorter file."))?
        }
        _ = shutdown_rx.changed() => {
            Err("Server is shutting down.".into())
        }
    };
    let (code, err_bytes) = res?;
    if code != 0 {
        let err_str = String::from_utf8_lossy(&err_bytes);
        let cmd_str = args
            .iter()
            .map(|a| a.to_string_lossy())
            .collect::<Vec<_>>()
            .join(" ");
        tracing::error!(
            "ffmpeg failed (code={code}) cmd=`{bin} {cmd_str}` stderr={}",
            err_str.chars().take(1500).collect::<String>()
        );
        return Err(map_ffmpeg_error(&err_str));
    }
    emit(progress_tx, end_pct, stage_msg);
    Ok(())
}

fn push_all(args: &mut Vec<OsString>, items: &[&str]) {
    for s in items {
        args.push((*s).into());
    }
}

pub fn cleanup_passlogs(prefix: &Path) {
    let base = prefix.to_string_lossy();
    for suffix in ["-0.log", "-0.log.mbtree", "-0.log.temp", "-0.log.mbtree.temp"] {
        let p = PathBuf::from(format!("{base}{suffix}"));
        if p.exists() {
            let _ = std::fs::remove_file(&p);
        }
    }
}

struct PassLogGuard(PathBuf);

impl Drop for PassLogGuard {
    fn drop(&mut self) {
        cleanup_passlogs(&self.0);
    }
}

fn passlog_ready(prefix: &Path) -> bool {
    let base = prefix.to_string_lossy();
    let log = PathBuf::from(format!("{base}-0.log"));
    let mbtree = PathBuf::from(format!("{base}-0.log.mbtree"));
    log.is_file() && mbtree.is_file()
}

pub fn build_video_2pass_args(
    abs_input: &Path,
    abs_output: &Path,
    vf: &str,
    vk: u32,
    ak: u32,
    has_audio: bool,
    pass_name: &str,
) -> (Vec<OsString>, Vec<OsString>) {
    let vbit = format!("{vk}k");
    let mut p1 = vec!["-i".into(), abs_input.as_os_str().to_os_string()];
    push_all(
        &mut p1,
        &[
            "-map", "0:v:0",
            "-sn", "-dn",
            "-fps_mode", "cfr",
            "-c:v", "libx264",
            "-preset", "veryfast",
            "-x264-params", "mbtree=1",
            "-pix_fmt", "yuv420p",
            "-vf", vf,
            "-b:v", &vbit,
            "-max_muxing_queue_size", "1024",
            "-pass", "1",
            "-passlogfile", pass_name,
            "-an",
            "-f", "null",
            null_device(),
        ],
    );

    let mut p2 = vec!["-i".into(), abs_input.as_os_str().to_os_string()];
    push_all(
        &mut p2,
        &[
            "-map", "0:v:0",
            "-sn", "-dn",
            "-fps_mode", "cfr",
            "-c:v", "libx264",
            "-preset", "veryfast",
            "-x264-params", "mbtree=1",
            "-pix_fmt", "yuv420p",
            "-vf", vf,
            "-b:v", &vbit,
            "-max_muxing_queue_size", "1024",
            "-pass", "2",
            "-passlogfile", pass_name,
        ],
    );
    if has_audio && ak > 0 {
        push_all(&mut p2, &["-map", "0:a:0?", "-c:a", "aac", "-b:a", &format!("{ak}k"), "-ac", "2"]);
    } else {
        p2.push("-an".into());
    }
    push_all(&mut p2, &["-movflags", "+faststart"]);
    p2.push(abs_output.as_os_str().to_os_string());
    (p1, p2)
}

fn build_output_name(original_name: &str, out_ext: &str, mode: ProcessMode) -> String {
    let cleaned = crate::store::sanitize_download_name(original_name, "");
    let stem = Path::new(&cleaned).file_stem().and_then(|s| s.to_str()).unwrap_or("cernia");
    let suffix = if mode == ProcessMode::Compress { "compressed" } else { "converted" };
    crate::store::sanitize_download_name(&format!("{stem}_{suffix}.{out_ext}"), out_ext)
}

pub async fn copy_or_link(src: &Path, dst: &Path) -> Result<()> {
    if tokio::fs::hard_link(src, dst).await.is_ok() {
        return Ok(());
    }
    tokio::fs::copy(src, dst)
        .await
        .map_err(|e| format!("copy: {e}"))?;
    Ok(())
}

fn resolve_compress_ext(probe: &ProbeInfo, input_path: &Path) -> String {
    match probe.kind {
        MediaKind::Video => "mp4".to_string(),
        MediaKind::Gif => "gif".to_string(),
        MediaKind::Audio => {
            let ext = input_path.extension().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
            if matches!(ext.as_str(), "mp3" | "ogg" | "m4a" | "opus") {
                ext
            } else {
                "mp3".to_string()
            }
        }
        MediaKind::Image => {
            let ext = input_path.extension().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
            if ext == "jpeg" {
                "jpg".to_string()
            } else if IMAGE_FORMATS.contains(&ext.as_str()) {
                ext
            } else {
                "jpg".to_string()
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn compress_media(
    input_path: &Path,
    expected_kind: MediaKind,
    target_mb: f64,
    original_name: &str,
    tmp_dir: &Path,
    timeout_sec: u64,
    progress_tx: Option<&ProgressTx>,
    shutdown_rx: &mut watch::Receiver<bool>,
) -> Result<MediaResult> {
    if !target_mb.is_finite() || target_mb <= 0.0 {
        return Err("Target size must be greater than 0 MB.".into());
    }
    let started = Instant::now();
    emit(progress_tx, 3, "Inspecting media file...");
    let probe = probe_media(input_path).await?;
    validate_kind_match(expected_kind, probe.kind)?;

    let orig_bytes = tokio::fs::metadata(input_path).await.map(|m| m.len()).unwrap_or(0);
    let target_bytes = (target_mb * 1024.0 * 1024.0) as u64;
    let out_fmt = if orig_bytes <= target_bytes {
        let ext = input_path.extension().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
        if ext == "jpeg" { "jpg".to_string() } else if !ext.is_empty() { ext } else { resolve_compress_ext(&probe, input_path) }
    } else {
        resolve_compress_ext(&probe, input_path)
    };

    let job_id = Uuid::new_v4().to_string();
    let jobs_dir = tmp_dir.join("jobs").join(&job_id);
    let outputs_dir = tmp_dir.join("outputs");
    tokio::fs::create_dir_all(&jobs_dir).await.map_err(|e| format!("create job dir: {e}"))?;
    tokio::fs::create_dir_all(&outputs_dir).await.map_err(|e| format!("create outputs dir: {e}"))?;
    let _job_guard = DirGuard(jobs_dir.clone());
    let output_path = outputs_dir.join(format!("{}.{out_fmt}", Uuid::new_v4()));

    let res: Result<Option<String>> = async {
        if orig_bytes <= target_bytes {
            copy_or_link(input_path, &output_path).await?;
            emit(progress_tx, 98, "File is already within target size.");
            return Ok(Some("File is already smaller than the target size, so original quality was preserved.".into()));
        }

        match probe.kind {
            MediaKind::Video => {
                if probe.duration <= 0.0 {
                    return Err("Could not determine video duration to compute target bitrate.".into());
                }
                let abs_input = tokio::fs::canonicalize(input_path).await.unwrap_or_else(|_| input_path.to_path_buf());
                let abs_output = std::env::current_dir().map(|d| d.join(&output_path)).unwrap_or_else(|_| output_path.clone());
                let (vk, ak) = calculate_video_bitrates(target_mb, probe.duration, probe.has_audio)?;
                let mut vf = "scale=trunc(iw/2)*2:trunc(ih/2)*2:flags=lanczos,format=yuv420p".to_string();
                if probe.fps.is_some_and(|f| f >= 30.0) {
                    vf.push_str(",fps=30");
                }
                let pass_name = format!("pass_{job_id}");
                let pass_prefix = jobs_dir.join(&pass_name);
                let _pass_guard = PassLogGuard(pass_prefix.clone());
                let (p1, p2) = build_video_2pass_args(
                    &abs_input,
                    &abs_output,
                    &vf,
                    vk,
                    ak,
                    probe.has_audio,
                    &pass_name,
                );
                let two_pass_res = match run_ffmpeg_in_dir(&p1, Some(&jobs_dir), probe.duration, progress_tx, 5, 45, "Analyzing video...", timeout_sec, shutdown_rx).await {
                    Ok(()) => {
                        if !passlog_ready(&pass_prefix) {
                            Err("Video analysis stats files were not generated.".to_string())
                        } else {
                            run_ffmpeg_in_dir(&p2, Some(&jobs_dir), probe.duration, progress_tx, 45, 98, "Compressing video...", timeout_sec, shutdown_rx).await
                        }
                    }
                    Err(e) => Err(e),
                };
                cleanup_passlogs(&pass_prefix);

                if let Err(err) = two_pass_res {
                    if err.contains("shutting down") || err.contains("timed out") {
                        return Err(err);
                    }
                    tracing::warn!("2-pass video compress failed ({err}); falling back to 1-pass ABR");
                    let maxrate = ((vk as f64) * 1.2).round() as u32;
                    let bufsize = vk.saturating_mul(2);
                    let mut fb = vec!["-i".into(), abs_input.as_os_str().to_os_string()];
                    push_all(&mut fb, &["-map", "0:v:0", "-sn", "-dn", "-fps_mode", "cfr", "-c:v", "libx264", "-preset", "veryfast", "-pix_fmt", "yuv420p", "-vf", &vf, "-b:v", &format!("{vk}k"), "-maxrate", &format!("{maxrate}k"), "-bufsize", &format!("{bufsize}k"), "-max_muxing_queue_size", "1024"]);
                    if probe.has_audio && ak > 0 {
                        push_all(&mut fb, &["-map", "0:a:0?", "-c:a", "aac", "-b:a", &format!("{ak}k"), "-ac", "2"]);
                    } else {
                        fb.push("-an".into());
                    }
                    push_all(&mut fb, &["-movflags", "+faststart"]);
                    fb.push(abs_output.as_os_str().to_os_string());
                    run_ffmpeg_in_dir(&fb, Some(&jobs_dir), probe.duration, progress_tx, 50, 98, "Compressing video (compatibility mode)...", timeout_sec, shutdown_rx).await?;
                    return Ok(Some("Used compatibility mode for this video's variable frame timing.".into()));
                }
                Ok(None)
            }
            MediaKind::Audio => {
                if probe.duration <= 0.0 {
                    return Err("Could not determine audio duration to compute target bitrate.".into());
                }
                let kbps = calculate_audio_bitrate(target_mb, probe.duration)?;
                let codec = match out_fmt.as_str() {
                    "ogg" => "libvorbis",
                    "m4a" | "aac" => "aac",
                    "opus" => "libopus",
                    _ => "libmp3lame",
                };
                let mut args = vec!["-i".into(), input_path.as_os_str().to_os_string(), "-vn".into()];
                push_all(&mut args, &["-c:a", codec, "-b:a", &format!("{kbps}k")]);
                if codec == "libopus" {
                    push_all(&mut args, &["-ar", "48000"]);
                }
                args.push(output_path.as_os_str().to_os_string());
                run_ffmpeg(&args, probe.duration, progress_tx, 5, 98, "Compressing audio...", timeout_sec, shutdown_rx).await?;
                Ok(None)
            }
            MediaKind::Image => compress_image(input_path, &out_fmt, &output_path, target_bytes, progress_tx, timeout_sec, shutdown_rx).await,
            MediaKind::Gif => compress_gif(input_path, probe.duration, &jobs_dir, &output_path, target_bytes, progress_tx, timeout_sec, shutdown_rx).await,
        }
    }
    .await;

    let note = match res {
        Ok(n) => n,
        Err(e) => {
            let _ = tokio::fs::remove_file(&output_path).await;
            return Err(e);
        }
    };
    let output_bytes = tokio::fs::metadata(&output_path).await.map(|m| m.len()).unwrap_or(0);
    if output_bytes == 0 {
        let _ = tokio::fs::remove_file(&output_path).await;
        return Err("Failed to generate compressed output.".into());
    }
    Ok(MediaResult {
        output_path,
        display_name: build_output_name(original_name, &out_fmt, ProcessMode::Compress),
        media_type: fetcher::mime_for_ext(&out_fmt),
        original_bytes: orig_bytes,
        output_bytes,
        elapsed_sec: (started.elapsed().as_secs_f64() * 100.0).round() / 100.0,
        note,
    })
}

async fn compress_image(
    input_path: &Path,
    out_fmt: &str,
    output_path: &Path,
    target_bytes: u64,
    progress_tx: Option<&ProgressTx>,
    timeout_sec: u64,
    shutdown_rx: &mut watch::Receiver<bool>,
) -> Result<Option<String>> {
    let mut scale = 1.0f64;
    for attempt in 0..5usize {
        emit(progress_tx, 15 + (attempt as u8) * 16, &format!("Compressing image (pass {}/5)...", attempt + 1));
        let mut args = vec!["-i".into(), input_path.as_os_str().to_os_string()];
        push_all(&mut args, &["-map_metadata", "-1"]);
        if out_fmt == "ico" {
            push_all(&mut args, &["-vf", "scale='min(256,iw)':'min(256,ih)':force_original_aspect_ratio=decrease"]);
        } else if scale < 1.0 {
            push_all(&mut args, &["-vf", &format!("scale=max(2\\,trunc(iw*{scale:.4})):-1")]);
        }
        match out_fmt {
            "jpg" => {
                let q = [3, 7, 13, 20, 28][attempt];
                push_all(&mut args, &["-c:v", "mjpeg", "-q:v", &q.to_string()]);
            }
            "webp" => {
                let q = [85, 70, 55, 40, 25][attempt];
                push_all(&mut args, &["-c:v", "libwebp", "-quality", &q.to_string()]);
            }
            "bmp" => push_all(&mut args, &["-c:v", "bmp"]),
            "tiff" => push_all(&mut args, &["-c:v", "tiff"]),
            "ico" => push_all(&mut args, &["-f", "ico"]),
            _ => push_all(&mut args, &["-c:v", "png", "-compression_level", "9"]),
        }
        args.push(output_path.as_os_str().to_os_string());
        run_ffmpeg(&args, 0.0, None, 0, 0, "", timeout_sec, shutdown_rx).await?;
        let sz = tokio::fs::metadata(output_path).await.map(|m| m.len()).unwrap_or(u64::MAX);
        if sz <= target_bytes {
            emit(progress_tx, 98, "Image compression complete.");
            return Ok(None);
        }
        scale *= 0.8;
    }
    emit(progress_tx, 98, "Image compression complete.");
    Ok(Some("Reached maximum 5 passes; image is as small as possible without losing clarity.".into()))
}

#[allow(clippy::too_many_arguments)]
async fn compress_gif(
    input_path: &Path,
    duration_sec: f64,
    jobs_dir: &Path,
    output_path: &Path,
    target_bytes: u64,
    progress_tx: Option<&ProgressTx>,
    timeout_sec: u64,
    shutdown_rx: &mut watch::Receiver<bool>,
) -> Result<Option<String>> {
    let palette = jobs_dir.join("palette.png");
    let ladder = gif_compress_ladder();
    for (idx, &(fps, max_w, colors)) in ladder.iter().enumerate() {
        let base_pct = 10 + (idx as u8) * 17;
        emit(progress_tx, base_pct, &format!("Compressing GIF (pass {}/5: {fps}fps, {max_w}px, {colors} colors)...", idx + 1));
        let vf = format!("fps={fps},scale=min({max_w}\\,iw):-1:flags=lanczos");
        let p1 = vec![
            "-i".into(),
            input_path.as_os_str().to_os_string(),
            "-vf".into(),
            format!("{vf},palettegen=max_colors={colors}:stats_mode=diff").into(),
            palette.as_os_str().to_os_string(),
        ];
        run_ffmpeg(&p1, duration_sec, None, 0, 0, "", timeout_sec, shutdown_rx).await?;
        let p2 = vec![
            "-i".into(),
            input_path.as_os_str().to_os_string(),
            "-i".into(),
            palette.as_os_str().to_os_string(),
            "-lavfi".into(),
            format!("{vf}[x];[x][1:v]paletteuse=dither=bayer:bayer_scale=3").into(),
            output_path.as_os_str().to_os_string(),
        ];
        run_ffmpeg(&p2, duration_sec, None, 0, 0, "", timeout_sec, shutdown_rx).await?;
        let sz = tokio::fs::metadata(output_path).await.map(|m| m.len()).unwrap_or(u64::MAX);
        if sz <= target_bytes {
            emit(progress_tx, 98, "GIF compression complete.");
            return Ok(None);
        }
    }
    emit(progress_tx, 98, "GIF compression complete.");
    Ok(Some("Reduced FPS, width and colors for 5 passes, but the GIF is still above target.".into()))
}

#[allow(clippy::too_many_arguments)]
pub async fn convert_media(
    input_path: &Path,
    expected_kind: MediaKind,
    target_format: &str,
    original_name: &str,
    tmp_dir: &Path,
    timeout_sec: u64,
    progress_tx: Option<&ProgressTx>,
    shutdown_rx: &mut watch::Receiver<bool>,
) -> Result<MediaResult> {
    convert_media_with_options(
        input_path,
        expected_kind,
        target_format,
        original_name,
        tmp_dir,
        timeout_sec,
        None,
        progress_tx,
        shutdown_rx,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub fn effective_gif_output_width(opts: &GifOptions, src_w: Option<u32>, src_h: Option<u32>) -> u32 {
    let o = opts.sanitized();
    let mut cw = src_w.unwrap_or(640).max(16) as f64;
    let mut ch = src_h.unwrap_or(360).max(16) as f64;
    if let Some(c) = o.crop {
        cw = (c.width as f64).min(cw).max(16.0);
        ch = (c.height as f64).min(ch).max(16.0);
    }
    if let Some((aw, ah)) = o.aspect_ratio.as_deref().and_then(parse_aspect_value) {
        let target_r = aw as f64 / ah as f64;
        let cur_r = cw / ch;
        if o.aspect_mode == "pad" {
            if cur_r > target_r {
                ch = cw / target_r;
            } else {
                cw = ch * target_r;
            }
        } else if cur_r > target_r {
            cw = ch * target_r;
        } else {
            ch = cw / target_r;
        }
    }
    let out_w = match o.size_mode {
        GifSizeMode::ByWidth => cw.min(o.size as f64),
        GifSizeMode::ByHeight => {
            let target_h = ch.min(o.size as f64);
            cw * (target_h / ch)
        }
        GifSizeMode::Original => cw.min(1920.0),
    };
    (((out_w.round() as u32) / 2) * 2).max(120)
}

pub fn compute_next_gif_width(cur_w: u32, cur_bytes: u64, target_bytes: u64, min_w: u32) -> Option<u32> {
    if cur_w <= min_w || cur_bytes <= target_bytes || target_bytes == 0 {
        return None;
    }
    let ratio = ((target_bytes as f64) / (cur_bytes as f64)).sqrt() * 0.88;
    let clamped = ratio.clamp(0.45, 0.85);
    let raw_w = ((cur_w as f64) * clamped).floor() as u32;
    let even_w = (raw_w / 2) * 2;
    let upper = cur_w.saturating_sub(16).max(min_w);
    let next_w = even_w.clamp(min_w, upper);
    if next_w >= cur_w {
        None
    } else {
        Some(next_w)
    }
}

#[allow(clippy::too_many_arguments)]
async fn render_gif_once(
    input_path: &Path,
    dest_path: &Path,
    jobs_dir: &Path,
    probe: &ProbeInfo,
    opts: &GifOptions,
    timeout_sec: u64,
    start_pct: u8,
    end_pct: u8,
    progress_tx: Option<&ProgressTx>,
    shutdown_rx: &mut watch::Receiver<bool>,
) -> Result<u64> {
    let (vf_base, gen_opts, use_opts) = build_gif_filter_chain(opts, probe.width, probe.height);
    let palette = jobs_dir.join("palette.png");
    let p1 = vec![
        "-i".into(),
        input_path.as_os_str().to_os_string(),
        "-map".into(),
        "0:v:0".into(),
        "-an".into(),
        "-sn".into(),
        "-dn".into(),
        "-vf".into(),
        format!("{vf_base},palettegen={gen_opts}").into(),
        palette.as_os_str().to_os_string(),
    ];
    let mid_pct = start_pct.saturating_add((end_pct.saturating_sub(start_pct)) / 3);
    let ff_end = if resolve_gifsicle_bin().is_some() {
        end_pct.saturating_sub((end_pct.saturating_sub(mid_pct)) / 5).max(mid_pct)
    } else {
        end_pct
    };
    run_ffmpeg(&p1, probe.duration, progress_tx, start_pct, mid_pct, "Generating GIF palette...", timeout_sec, shutdown_rx).await?;
    let p2 = vec![
        "-i".into(),
        input_path.as_os_str().to_os_string(),
        "-i".into(),
        palette.as_os_str().to_os_string(),
        "-lavfi".into(),
        format!("{vf_base}[x];[x][1:v]paletteuse={use_opts}").into(),
        "-an".into(),
        "-sn".into(),
        "-dn".into(),
        "-gifflags".into(),
        "+transdiff".into(),
        "-loop".into(),
        opts.loop_count.to_string().into(),
        dest_path.as_os_str().to_os_string(),
    ];
    run_ffmpeg(&p2, probe.duration, progress_tx, mid_pct, ff_end, "Rendering GIF...", timeout_sec, shutdown_rx).await?;
    let mut final_sz = tokio::fs::metadata(dest_path).await.map(|m| m.len()).unwrap_or(0);
    if let Some(gs_bin) = resolve_gifsicle_bin() {
        emit(progress_tx, ff_end, "Optimizing GIF size...");
        let opt_path = jobs_dir.join("optimized.gif");
        let max_colors = opts.max_colors();
        let mut cmd = Command::new(&gs_bin);
        cmd.arg("-O3");
        if let Some(lossy) = gifsicle_lossy_for_quality(opts.quality) {
            cmd.arg(format!("--lossy={lossy}"));
        }
        cmd.arg("--colors")
            .arg(max_colors.to_string())
            .arg("-o")
            .arg(&opt_path)
            .arg(dest_path)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let gs_timeout = timeout_sec.clamp(10, 120);
        if let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(gs_timeout), cmd.output()).await {
            if out.status.success() {
                let opt_sz = tokio::fs::metadata(&opt_path).await.map(|m| m.len()).unwrap_or(0);
                if opt_sz > 0 && opt_sz < final_sz {
                    let _ = copy_or_link(&opt_path, dest_path).await;
                    final_sz = opt_sz;
                    emit(progress_tx, end_pct, "GIF optimized.");
                }
            } else {
                let err_s = String::from_utf8_lossy(&out.stderr);
                tracing::warn!("gifsicle optimization skipped: {err_s}");
            }
        }
        let _ = tokio::fs::remove_file(&opt_path).await;
    }
    let _ = tokio::fs::remove_file(&palette).await;
    Ok(final_sz)
}

pub async fn convert_media_with_options(
    input_path: &Path,
    expected_kind: MediaKind,
    target_format: &str,
    original_name: &str,
    tmp_dir: &Path,
    timeout_sec: u64,
    gif_opts: Option<GifOptions>,
    progress_tx: Option<&ProgressTx>,
    shutdown_rx: &mut watch::Receiver<bool>,
) -> Result<MediaResult> {
    let started = Instant::now();
    let out_fmt = target_format.trim().to_ascii_lowercase().trim_start_matches('.').to_string();
    let out_fmt = if out_fmt == "jpeg" { "jpg".to_string() } else { out_fmt };
    emit(progress_tx, 3, "Inspecting media file...");
    let probe = probe_media(input_path).await?;
    validate_kind_match(expected_kind, probe.kind)?;
    validate_conversion(probe.kind, &out_fmt, probe.has_audio)?;

    let orig_bytes = tokio::fs::metadata(input_path).await.map(|m| m.len()).unwrap_or(0);
    let jobs_dir = tmp_dir.join("jobs").join(Uuid::new_v4().to_string());
    let outputs_dir = tmp_dir.join("outputs");
    tokio::fs::create_dir_all(&jobs_dir).await.map_err(|e| format!("create job dir: {e}"))?;
    tokio::fs::create_dir_all(&outputs_dir).await.map_err(|e| format!("create outputs dir: {e}"))?;
    let _job_guard = DirGuard(jobs_dir.clone());
    let output_path = outputs_dir.join(format!("{}.{out_fmt}", Uuid::new_v4()));

    let mut out_note: Option<String> = None;
    let res: Result<()> = async {
        match probe.kind {
            MediaKind::Gif => {
                let mut args = vec!["-i".into(), input_path.as_os_str().to_os_string()];
                match out_fmt.as_str() {
                    "mp4" => push_all(&mut args, &["-c:v", "libx264", "-preset", "veryfast", "-crf", "22", "-pix_fmt", "yuv420p", "-vf", "scale=trunc(iw/2)*2:trunc(ih/2)*2", "-an", "-movflags", "+faststart"]),
                    "webm" => push_all(&mut args, &["-c:v", "libvpx-vp9", "-deadline", "realtime", "-cpu-used", "4", "-crf", "32", "-b:v", "0", "-pix_fmt", "yuv420p", "-vf", "scale=trunc(iw/2)*2:trunc(ih/2)*2", "-an"]),
                    "webp" => push_all(&mut args, &["-c:v", "libwebp", "-loop", "0", "-quality", "88"]),
                    _ => push_all(&mut args, &["-frames:v", "1", "-update", "1"]),
                }
                args.push(output_path.as_os_str().to_os_string());
                run_ffmpeg(&args, probe.duration, progress_tx, 10, 98, &format!("Converting GIF to {}...", out_fmt.to_ascii_uppercase()), timeout_sec, shutdown_rx).await
            }
            MediaKind::Image => {
                let in_ext = input_path
                    .extension()
                    .and_then(|s| s.to_str())
                    .map(|s| s.to_ascii_lowercase())
                    .unwrap_or_default();
                let norm_in = if in_ext == "jpeg" { "jpg" } else { in_ext.as_str() };
                if norm_in == out_fmt {
                    copy_or_link(input_path, &output_path).await?;
                    emit(progress_tx, 98, "Image already matches target format.");
                    return Ok(());
                }
                let args = image_convert_args(input_path, &out_fmt, &output_path);
                run_ffmpeg(&args, 0.0, progress_tx, 15, 98, &format!("Converting image to {}...", out_fmt.to_ascii_uppercase()), timeout_sec, shutdown_rx).await
            }
            MediaKind::Audio => {
                let codec = match out_fmt.as_str() {
                    "wav" => "pcm_s16le",
                    "ogg" => "libvorbis",
                    "m4a" | "aac" => "aac",
                    "flac" => "flac",
                    "opus" => "libopus",
                    _ => "libmp3lame",
                };
                let mut args = vec!["-i".into(), input_path.as_os_str().to_os_string(), "-vn".into(), "-c:a".into(), codec.into()];
                if codec == "libopus" {
                    push_all(&mut args, &["-ar", "48000"]);
                }
                if !matches!(out_fmt.as_str(), "wav" | "flac") {
                    push_all(&mut args, &["-b:a", if out_fmt == "opus" { "128k" } else { "192k" }]);
                }
                args.push(output_path.as_os_str().to_os_string());
                run_ffmpeg(&args, probe.duration, progress_tx, 10, 98, &format!("Converting audio to {}...", out_fmt.to_ascii_uppercase()), timeout_sec, shutdown_rx).await
            }
            MediaKind::Video => {
                if AUDIO_FORMATS.contains(&out_fmt.as_str()) {
                    let codec = match out_fmt.as_str() {
                        "wav" => "pcm_s16le",
                        "ogg" => "libvorbis",
                        "m4a" | "aac" => "aac",
                        "flac" => "flac",
                        "opus" => "libopus",
                        _ => "libmp3lame",
                    };
                    let mut args = vec!["-i".into(), input_path.as_os_str().to_os_string(), "-vn".into(), "-c:a".into(), codec.into()];
                    if codec == "libopus" {
                        push_all(&mut args, &["-ar", "48000"]);
                    }
                    if !matches!(out_fmt.as_str(), "wav" | "flac") {
                        push_all(&mut args, &["-b:a", if out_fmt == "opus" { "128k" } else { "192k" }]);
                    }
                    args.push(output_path.as_os_str().to_os_string());
                    return run_ffmpeg(&args, probe.duration, progress_tx, 10, 98, &format!("Extracting {} audio...", out_fmt.to_ascii_uppercase()), timeout_sec, shutdown_rx).await;
                }
                if out_fmt == "gif" {
                    if probe.duration > GIF_MAX_DURATION_SEC {
                        return Err(format!("GIF conversion supports videos up to {} seconds.", GIF_MAX_DURATION_SEC as u32));
                    }
                    let opts = gif_opts.unwrap_or_default().sanitized();
                    let gif_timeout = timeout_sec.max(300);
                    let deadline = Instant::now() + Duration::from_secs(gif_timeout);
                    let orig_w = effective_gif_output_width(&opts, probe.width, probe.height);

                    let cand0 = jobs_dir.join("cand_0.gif");
                    let bytes0 = render_gif_once(
                        input_path,
                        &cand0,
                        &jobs_dir,
                        &probe,
                        &opts,
                        gif_timeout,
                        5,
                        if opts.target_mb.is_some() { 55 } else { 98 },
                        progress_tx,
                        shutdown_rx,
                    )
                    .await?;

                    let mut best_path = cand0;
                    let mut best_bytes = bytes0;
                    let mut best_w = orig_w;
                    let mut cur_w = orig_w;
                    let mut cur_bytes = bytes0;

                    if let Some(target_mb) = opts.target_mb {
                        let target_bytes = (target_mb * 1024.0 * 1024.0).round() as u64;
                        if best_bytes > target_bytes {
                            for step in 1..=4usize {
                                let remaining = deadline.saturating_duration_since(Instant::now());
                                if remaining < Duration::from_secs(15) {
                                    break;
                                }
                                let Some(next_w) = compute_next_gif_width(cur_w, cur_bytes, target_bytes, 120) else {
                                    break;
                                };
                                let step_opts = GifOptions {
                                    size_mode: GifSizeMode::ByWidth,
                                    size: next_w,
                                    ..opts.clone()
                                };
                                let start_p = (55 + (step - 1) * 10).min(90) as u8;
                                let end_p = (start_p + 10).min(98);
                                emit(progress_tx, start_p, &format!("Adjusting GIF resolution ({next_w}px)..."));
                                let cand_p = jobs_dir.join(format!("cand_{step}.gif"));
                                let step_timeout = remaining.as_secs().max(1);
                                let sz = render_gif_once(
                                    input_path,
                                    &cand_p,
                                    &jobs_dir,
                                    &probe,
                                    &step_opts,
                                    step_timeout,
                                    start_p,
                                    end_p,
                                    progress_tx,
                                    shutdown_rx,
                                )
                                .await?;
                                cur_w = next_w;
                                cur_bytes = sz;
                                if sz > 0 && sz < best_bytes {
                                    let _ = tokio::fs::remove_file(&best_path).await;
                                    best_path = cand_p;
                                    best_bytes = sz;
                                    best_w = next_w;
                                } else {
                                    let _ = tokio::fs::remove_file(&cand_p).await;
                                }
                                if best_bytes <= target_bytes || next_w == 120 {
                                    break;
                                }
                            }
                            if best_bytes <= target_bytes {
                                out_note = Some(format!(
                                    "Auto-resized width from {orig_w}px to {best_w}px to fit within {target_mb:.1} MB."
                                ));
                            } else {
                                let best_mb = (best_bytes as f64) / (1024.0 * 1024.0);
                                out_note = Some(format!(
                                    "Resized to {best_w}px ({best_mb:.2} MB), the smallest size possible at current FPS and duration."
                                ));
                            }
                        }
                    }
                    copy_or_link(&best_path, &output_path).await?;
                    let _ = tokio::fs::remove_file(&best_path).await;
                    return Ok(());
                }
                if can_stream_copy(&probe, &out_fmt) {
                    let mut args = vec!["-i".into(), input_path.as_os_str().to_os_string(), "-c".into(), "copy".into()];
                    if matches!(out_fmt.as_str(), "mp4" | "mov") {
                        push_all(&mut args, &["-movflags", "+faststart"]);
                    }
                    args.push(output_path.as_os_str().to_os_string());
                    return run_ffmpeg(&args, probe.duration, progress_tx, 15, 98, &format!("Fast remuxing to {}...", out_fmt.to_ascii_uppercase()), timeout_sec, shutdown_rx).await;
                }
                let mut args = vec!["-i".into(), input_path.as_os_str().to_os_string()];
                if out_fmt == "webm" {
                    push_all(&mut args, &["-c:v", "libvpx-vp9", "-deadline", "realtime", "-cpu-used", "4", "-crf", "32", "-b:v", "0", "-vf", "scale=trunc(iw/2)*2:trunc(ih/2)*2"]);
                    if probe.has_audio {
                        push_all(&mut args, &["-c:a", "libopus", "-b:a", "128k"]);
                    } else {
                        args.push("-an".into());
                    }
                } else {
                    let acodec = if out_fmt == "avi" { "libmp3lame" } else { "aac" };
                    push_all(&mut args, &["-c:v", "libx264", "-preset", "veryfast", "-crf", "23", "-pix_fmt", "yuv420p", "-vf", "scale=trunc(iw/2)*2:trunc(ih/2)*2"]);
                    if probe.has_audio {
                        push_all(&mut args, &["-c:a", acodec, "-b:a", "128k"]);
                    } else {
                        args.push("-an".into());
                    }
                    if matches!(out_fmt.as_str(), "mp4" | "mov") {
                        push_all(&mut args, &["-movflags", "+faststart"]);
                    }
                }
                args.push(output_path.as_os_str().to_os_string());
                run_ffmpeg(&args, probe.duration, progress_tx, 10, 98, &format!("Converting to {}...", out_fmt.to_ascii_uppercase()), timeout_sec, shutdown_rx).await
            }
        }
    }
    .await;

    if let Err(e) = res {
        let _ = tokio::fs::remove_file(&output_path).await;
        return Err(e);
    }
    let output_bytes = tokio::fs::metadata(&output_path).await.map(|m| m.len()).unwrap_or(0);
    if output_bytes == 0 {
        let _ = tokio::fs::remove_file(&output_path).await;
        return Err("Failed to generate converted output.".into());
    }
    Ok(MediaResult {
        output_path,
        display_name: build_output_name(original_name, &out_fmt, ProcessMode::Convert),
        media_type: fetcher::mime_for_ext(&out_fmt),
        original_bytes: orig_bytes,
        output_bytes,
        elapsed_sec: (started.elapsed().as_secs_f64() * 100.0).round() / 100.0,
        note: out_note,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_gif_validation_and_ladder() {
        assert!(validate_conversion(MediaKind::Gif, "mp4", false).is_ok());
        assert!(validate_conversion(MediaKind::Gif, "webm", false).is_ok());
        assert!(validate_conversion(MediaKind::Gif, "webp", false).is_ok());
        assert!(validate_conversion(MediaKind::Gif, "png", false).is_ok());
        assert!(validate_conversion(MediaKind::Gif, "mp3", false).is_err());
        assert!(validate_conversion(MediaKind::Gif, "exe", false).is_err());
        let ladder = gif_compress_ladder();
        assert_eq!(ladder.len(), 5);
        assert!(ladder[0].0 > ladder[4].0 && ladder[0].1 > ladder[4].1 && ladder[0].2 > ladder[4].2);
    }

    #[test]
    fn test_kind_match_and_bitrates() {
        assert!(validate_kind_match(MediaKind::Gif, MediaKind::Gif).is_ok());
        assert!(validate_kind_match(MediaKind::Gif, MediaKind::Video).is_err());
        assert!(validate_kind_match(MediaKind::Video, MediaKind::Image).is_err());
        assert_eq!(calculate_video_bitrates(10.0, 60.0, true).unwrap().1, 128);
        assert_eq!(calculate_audio_bitrate(100.0, 10.0).unwrap(), 320);
        assert_eq!(parse_ffmpeg_progress_line("out_time_us=5000000", 10.0), Some(50));
        assert_eq!(parse_ffmpeg_progress_line("progress=end", 10.0), Some(100));
    }

    #[test]
    fn test_video_bitrate_steps_audio_down_and_reports_min_mb() {
        let (v, a) = calculate_video_bitrates(1.0, 90.0, true).unwrap();
        assert!(v >= 48);
        assert!(a <= 48);
        let err = calculate_video_bitrates(0.5, 600.0, true).unwrap_err();
        assert!(err.contains("MB"));
    }

    #[test]
    fn test_gif_filter_chain_ezgif_options() {
        let opts = GifOptions {
            size_mode: GifSizeMode::ByWidth,
            size: 320,
            crop: Some(GifCrop { x: 40, y: 20, width: 9999, height: 9999 }),
            aspect_ratio: Some("1:1".to_string()),
            aspect_mode: "crop".to_string(),
            fps: 15,
            method: GifMethod::FloydSteinberg,
            quality: 100,
            loop_count: 0,
            target_mb: None,
        };
        let (vf, gen, use_o) = build_gif_filter_chain(&opts, Some(640), Some(360));
        assert!(vf.contains("fps=15"));
        assert!(vf.contains("crop=600:340:40:20"));
        assert!(vf.contains("scale=min(320\\,iw):-2:flags=lanczos"));
        assert!(gen.contains("max_colors=256"));
        assert!(use_o.contains("floyd_steinberg"));

        let low = GifOptions { quality: 1, method: GifMethod::None, size_mode: GifSizeMode::ByHeight, size: 400, ..Default::default() };
        let (vf2, gen2, use2) = build_gif_filter_chain(&low, None, None);
        assert!(vf2.contains("scale=-2:min(400\\,ih):flags=lanczos"));
        assert!(gen2.contains("max_colors=17"));
        assert!(use2.contains("dither=none"));

        let def = GifOptions::default();
        assert_eq!(def.quality, 65);
        assert!(def.max_colors() <= 128);
        assert!(def.bayer_scale() >= 3);
        assert_eq!(gifsicle_lossy_for_quality(100), None);
        assert_eq!(gifsicle_lossy_for_quality(65), Some(70));
        assert_eq!(gifsicle_lossy_for_quality(1), Some(198));
        assert_eq!(compute_next_gif_width(480, 500_000, 1_000_000, 120), None);
        let nw = compute_next_gif_width(480, 1_500_000, 500_000, 120).unwrap();
        assert!(nw >= 120 && nw < 480 && nw % 2 == 0);
        assert_eq!(compute_next_gif_width(120, 900_000, 100_000, 120), None);
    }

    #[test]
    fn test_map_ffmpeg_error_readable() {
        assert!(map_ffmpeg_error("Invalid data found when processing input").contains("corrupted"));
        assert!(map_ffmpeg_error("No space left on device").contains("disk space"));
        assert!(map_ffmpeg_error("2nd pass has more frames than 1st pass").contains("frame timing"));
    }

    #[test]
    fn test_image_convert_args_preserve_quality() {
        let jpg: Vec<String> = image_convert_args(Path::new("a.png"), "jpg", Path::new("b.jpg"))
            .into_iter()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        assert!(jpg.contains(&"-frames:v".to_string()));
        assert!(jpg.contains(&"2".to_string()));
        let webp: Vec<String> = image_convert_args(Path::new("a.png"), "webp", Path::new("b.webp"))
            .into_iter()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        assert!(webp.contains(&"-quality".to_string()));
        assert!(webp.contains(&"92".to_string()));
    }

    #[test]
    fn test_video_2pass_args_sync_preset_mbtree_and_passlogfile() {
        let pass_name = "pass_job-1234";
        let (p1, p2) = build_video_2pass_args(
            Path::new("tmp/in.mp4"),
            Path::new("tmp/out.mp4"),
            "scale=trunc(iw/2)*2:trunc(ih/2)*2:flags=lanczos,format=yuv420p",
            1200,
            128,
            true,
            pass_name,
        );
        let s1: Vec<String> = p1.into_iter().map(|s| s.to_string_lossy().into_owned()).collect();
        let s2: Vec<String> = p2.into_iter().map(|s| s.to_string_lossy().into_owned()).collect();

        let val_after = |args: &[String], flag: &str| -> Option<String> {
            args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone())
        };
        assert_eq!(val_after(&s1, "-passlogfile").as_deref(), Some(pass_name));
        assert_eq!(val_after(&s2, "-passlogfile").as_deref(), Some(pass_name));
        assert_eq!(val_after(&s1, "-preset"), val_after(&s2, "-preset"));
        assert_eq!(val_after(&s1, "-preset").as_deref(), Some("veryfast"));
        assert_eq!(val_after(&s1, "-x264-params"), val_after(&s2, "-x264-params"));
        assert_eq!(val_after(&s1, "-x264-params").as_deref(), Some("mbtree=1"));
        assert_eq!(val_after(&s1, "-pass").as_deref(), Some("1"));
        assert_eq!(val_after(&s2, "-pass").as_deref(), Some("2"));
        assert!(s2.contains(&"aac".to_string()));
    }
}
