use reqwest::{header, redirect::Policy, Client, StatusCode, Url};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use uuid::Uuid;

pub type Result<T> = std::result::Result<T, String>;

const MAX_REDIRECTS: usize = 7;
const BROWSER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

pub const VIDEO_EXTS: &[&str] = &["mp4", "mov", "mkv", "webm", "avi", "flv", "m4v", "wmv", "ts", "gif"];
pub const AUDIO_EXTS: &[&str] = &["mp3", "wav", "ogg", "m4a", "flac", "aac", "opus", "wma"];
pub const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "webp", "bmp", "tiff", "tif", "ico"];
pub const ALLOWED_EXTS: &[&str] = &[
    "mp4", "mov", "mkv", "webm", "avi", "flv", "m4v", "wmv", "ts", "gif",
    "mp3", "wav", "ogg", "m4a", "flac", "aac", "opus", "wma",
    "png", "jpg", "jpeg", "webp", "bmp", "tiff", "tif", "ico",
];

pub fn validate_ext(filename: &str) -> Result<String> {
    let ext = Path::new(filename)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if ALLOWED_EXTS.contains(&ext.as_str()) {
        Ok(ext)
    } else {
        Err(format!("Unsupported file extension: .{ext}"))
    }
}

pub fn mime_for_ext(ext: &str) -> &'static str {
    match ext.to_ascii_lowercase().trim_start_matches('.') {
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "avi" => "video/x-msvideo",
        "gif" => "image/gif",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "tiff" => "image/tiff",
        "ico" => "image/x-icon",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "flac" => "audio/flac",
        "opus" => "audio/opus",
        _ => "application/octet-stream",
    }
}

pub use crate::store::sanitize_download_name;

pub fn percent_encode(s: &str) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

fn ext_from_mime(mime: &str) -> Option<&'static str> {
    match mime {
        "video/mp4" => Some("mp4"),
        "video/quicktime" => Some("mov"),
        "video/webm" => Some("webm"),
        "video/x-matroska" => Some("mkv"),
        "video/x-msvideo" => Some("avi"),
        "image/gif" => Some("gif"),
        "image/png" => Some("png"),
        "image/jpeg" | "image/jpg" => Some("jpg"),
        "image/webp" => Some("webp"),
        "image/bmp" => Some("bmp"),
        "image/tiff" => Some("tiff"),
        "image/x-icon" | "image/vnd.microsoft.icon" => Some("ico"),
        "audio/mpeg" => Some("mp3"),
        "audio/wav" | "audio/x-wav" => Some("wav"),
        "audio/ogg" => Some("ogg"),
        "audio/mp4" => Some("m4a"),
        "audio/aac" => Some("aac"),
        "audio/flac" => Some("flac"),
        "audio/opus" => Some("opus"),
        _ => None,
    }
}

pub fn ascii_header_filename(raw: &str) -> String {
    let s: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ' ') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = s.trim_matches(|c: char| c == ' ' || c == '.');
    if trimmed.is_empty() {
        "media".to_string()
    } else {
        trimmed.to_string()
    }
}

pub fn is_ip_safe(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_documentation()
                || v4.is_unspecified()
                || v4.is_multicast()
                || o[0] == 0
                || (o[0] == 100 && (64..=127).contains(&o[1]))
                || (o[0] == 192 && o[1] == 0 && o[2] == 0)
                || (o[0] == 198 && (18..=19).contains(&o[1]))
                || o[0] >= 240)
        }
        IpAddr::V6(v6) => {
            let s = v6.segments();
            if s[..5] == [0, 0, 0, 0, 0] && s[5] == 0xffff {
                let v4 = Ipv4Addr::new(
                    (s[6] >> 8) as u8,
                    s[6] as u8,
                    (s[7] >> 8) as u8,
                    s[7] as u8,
                );
                return is_ip_safe(IpAddr::V4(v4));
            }
            let is_global_unicast = (s[0] & 0xe000) == 0x2000;
            let is_doc = s[0] == 0x2001 && s[1] == 0x0db8;
            let is_teredo = s[0] == 0x2001 && s[1] == 0x0000;
            let is_6to4 = s[0] == 0x2002;
            is_global_unicast && !is_doc && !is_teredo && !is_6to4
        }
    }
}

pub fn validate_url_syntax(raw: &str) -> Result<Url> {
    let url = Url::parse(raw.trim()).map_err(|_| "Invalid URL.".to_string())?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("Only http:// and https:// URLs are supported.".to_string());
    }
    let Some(host) = url.host_str() else {
        return Err("Invalid URL (missing hostname).".to_string());
    };
    if !url.username().is_empty() || url.password().is_some() {
        return Err("URLs containing credentials are not supported.".to_string());
    }
    let clean_host = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = clean_host.parse::<IpAddr>() {
        if !is_ip_safe(ip) {
            return Err("URL points to a private or restricted network address.".to_string());
        }
    }
    Ok(url)
}

pub async fn validate_url_target(raw: &str) -> Result<(Url, Option<(String, Vec<SocketAddr>)>)> {
    let url = validate_url_syntax(raw)?;
    let host = url
        .host_str()
        .unwrap()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_string();
    let port = url.port_or_known_default().unwrap_or(80);
    if host.parse::<IpAddr>().is_ok() {
        return Ok((url, None));
    }
    let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), port))
        .await
        .map_err(|_| "Could not resolve the URL hostname.".to_string())?
        .collect();
    if addrs.is_empty() {
        return Err("No valid IP address found for this URL.".to_string());
    }
    for addr in &addrs {
        if !is_ip_safe(addr.ip()) {
            return Err("URL points to a private or restricted network address.".to_string());
        }
    }
    Ok((url, Some((host, addrs))))
}

pub fn is_allowed_thumb_host(host: &str) -> bool {
    let h = host.trim().trim_end_matches('.').to_ascii_lowercase();
    matches!(
        h.as_str(),
        "i.pinimg.com"
            | "i.ytimg.com"
            | "i9.ytimg.com"
            | "yt3.ggpht.com"
            | "yt3.googleusercontent.com"
            | "lh3.googleusercontent.com"
            | "pbs.twimg.com"
            | "i.redd.it"
            | "preview.redd.it"
            | "external-preview.redd.it"
            | "i.pximg.net"
            | "i.scdn.co"
            | "i1.sndcdn.com"
    ) || h.ends_with(".pinimg.com")
        || h.ends_with(".tiktokcdn.com")
        || h.ends_with(".tiktokcdn-us.com")
        || h.ends_with(".tiktokcdn-eu.com")
        || h.ends_with(".tiktokv.com")
        || h.ends_with(".ttwstatic.com")
        || h.ends_with(".ibyteimg.com")
        || h.ends_with(".muscdn.com")
        || h.ends_with(".fbcdn.net")
        || h.ends_with(".cdninstagram.com")
        || h.ends_with(".instagram.com")
        || h.ends_with(".sndcdn.com")
        || h.ends_with(".spotifycdn.com")
        || h.ends_with(".scdn.co")
        || h.ends_with(".pximg.net")
        || h.ends_with(".googleusercontent.com")
}

pub fn load_cookie_header_for_url(cookies_file: &Path, url: &Url) -> Option<String> {
    let raw = std::fs::read_to_string(cookies_file).ok()?;
    let host = url.host_str()?.to_ascii_lowercase();
    let req_path = if url.path().is_empty() { "/" } else { url.path() };
    let is_https = url.scheme() == "https";
    let now = chrono::Utc::now().timestamp();
    let mut pairs = Vec::new();
    let mut seen = std::collections::HashSet::new();

    for line in raw.lines() {
        let mut trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("#HttpOnly_") {
            trimmed = rest;
        } else if trimmed.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = trimmed.split('\t').collect();
        if parts.len() < 7 {
            continue;
        }
        let dom = parts[0].trim_start_matches('.').to_ascii_lowercase();
        let c_path = parts[2];
        let secure = parts[3].eq_ignore_ascii_case("true");
        let expires = parts[4].parse::<i64>().unwrap_or(0);
        let name = parts[5];
        let value = parts[6];
        if dom.is_empty() || name.is_empty() || seen.contains(name) {
            continue;
        }
        if host != dom && !host.ends_with(&format!(".{dom}")) {
            continue;
        }
        if !c_path.is_empty() && !req_path.starts_with(c_path) {
            continue;
        }
        if secure && !is_https {
            continue;
        }
        if expires > 0 && expires < now {
            continue;
        }
        seen.insert(name.to_string());
        pairs.push(format!("{name}={value}"));
    }

    if pairs.is_empty() {
        None
    } else {
        Some(pairs.join("; "))
    }
}

async fn get_safe(raw_url: &str, timeout_sec: u64) -> Result<(reqwest::Response, Url)> {
    get_safe_with_headers_and_cookies(raw_url, timeout_sec, &[], None).await
}

pub async fn get_safe_with_headers(
    raw_url: &str,
    timeout_sec: u64,
    extra_headers: &[(&str, &str)],
) -> Result<(reqwest::Response, Url)> {
    get_safe_with_headers_and_cookies(raw_url, timeout_sec, extra_headers, None).await
}

pub async fn get_safe_with_headers_and_cookies(
    raw_url: &str,
    timeout_sec: u64,
    extra_headers: &[(&str, &str)],
    cookies_file: Option<&Path>,
) -> Result<(reqwest::Response, Url)> {
    let mut current = raw_url.trim().to_string();
    let mut custom_ua: Option<&str> = None;
    for (k, v) in extra_headers {
        if k.eq_ignore_ascii_case("user-agent") {
            custom_ua = Some(*v);
        }
    }
    for _ in 0..=MAX_REDIRECTS {
        let (url, pin) = validate_url_target(&current).await?;
        let mut builder = Client::builder()
            .redirect(Policy::none())
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(timeout_sec))
            .user_agent(custom_ua.unwrap_or(BROWSER_UA));
        if let Some((host, addrs)) = &pin {
            builder = builder.resolve_to_addrs(host, addrs);
        }
        let client = builder.build().map_err(|e| format!("http client: {e}"))?;
        let mut req = client.get(url.clone());
        let host_low = url.host_str().unwrap_or("").to_ascii_lowercase();
        let has_referer = extra_headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("referer"));
        if !has_referer {
            if host_low == "pximg.net" || host_low.ends_with(".pximg.net") {
                req = req.header(header::REFERER, "https://www.pixiv.net/");
            } else if host_low == "pinimg.com" || host_low.ends_with(".pinimg.com") {
                req = req.header(header::REFERER, "https://www.pinterest.com/");
            }
        }
        if let Some(ck) = cookies_file {
            if let Some(cookie_hdr) = load_cookie_header_for_url(ck, &url) {
                req = req.header(header::COOKIE, cookie_hdr);
            }
        }
        for (k, v) in extra_headers {
            if !k.eq_ignore_ascii_case("user-agent") {
                req = req.header(*k, *v);
            }
        }
        let resp = req
            .send()
            .await
            .map_err(|_| "Could not connect to the URL.".to_string())?;
        if resp.status().is_redirection() {
            let Some(loc) = resp.headers().get(header::LOCATION).and_then(|v| v.to_str().ok())
            else {
                return Err("Invalid redirect URL.".to_string());
            };
            let next = url.join(loc).map_err(|_| "Invalid redirect URL.".to_string())?;
            current = next.to_string();
            continue;
        }
        return Ok((resp, url));
    }
    Err("Too many redirects while fetching URL.".to_string())
}

fn infer_filename_and_ext(
    final_url: &Url,
    content_type: Option<&str>,
    preferred_name: Option<&str>,
) -> Result<(String, String)> {
    let url_name = final_url
        .path_segments()
        .and_then(|s| s.last())
        .filter(|s| !s.is_empty());
    for cand in [preferred_name, url_name].into_iter().flatten() {
        if let Ok(ext) = validate_ext(cand) {
            return Ok((sanitize_download_name(cand, &ext), ext));
        }
    }
    let mime = content_type
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let Some(ext) = ext_from_mime(&mime) else {
        return Err("Unsupported file format from URL.".to_string());
    };
    let name = sanitize_download_name(preferred_name.or(url_name).unwrap_or("media"), ext);
    Ok((name, ext.to_string()))
}

pub async fn download_url_to_file(
    raw_url: &str,
    dest_dir: &Path,
    limit_bytes: u64,
    preferred_name: Option<&str>,
) -> Result<(PathBuf, String)> {
    download_url_with_headers(raw_url, dest_dir, limit_bytes, preferred_name, &[]).await
}

pub async fn download_url_with_headers(
    raw_url: &str,
    dest_dir: &Path,
    limit_bytes: u64,
    preferred_name: Option<&str>,
    extra_headers: &[(&str, &str)],
) -> Result<(PathBuf, String)> {
    tokio::fs::create_dir_all(dest_dir)
        .await
        .map_err(|e| format!("create dir: {e}"))?;
    let limit_mb = (limit_bytes as f64 / (1024.0 * 1024.0)).round();
    let (mut resp, final_url) = get_safe_with_headers(raw_url, 120, extra_headers).await?;
    if resp.status() != StatusCode::OK {
        return Err(format!("Failed to download file (HTTP {}).", resp.status().as_u16()));
    }
    if let Some(cl) = resp.content_length() {
        if cl > limit_bytes {
            return Err(format!("File exceeds the maximum limit of {limit_mb} MB."));
        }
    }
    let ct = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let (display_name, ext) = infer_filename_and_ext(&final_url, ct.as_deref(), preferred_name)?;
    let dest = dest_dir.join(format!("{}.{ext}", Uuid::new_v4()));

    let write_res: Result<u64> = async {
        let mut file = tokio::fs::File::create(&dest)
            .await
            .map_err(|e| format!("create file: {e}"))?;
        let mut written = 0u64;
        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|_| "Connection timed out while downloading the file.".to_string())?
        {
            written = written.saturating_add(chunk.len() as u64);
            if written > limit_bytes {
                return Err(format!("File exceeds the maximum limit of {limit_mb} MB."));
            }
            file.write_all(&chunk)
                .await
                .map_err(|e| format!("write file: {e}"))?;
        }
        file.flush().await.map_err(|e| format!("flush file: {e}"))?;
        Ok(written)
    }
    .await;

    match write_res {
        Ok(0) => {
            let _ = tokio::fs::remove_file(&dest).await;
            Err("Downloaded file is empty.".to_string())
        }
        Ok(_) => Ok((dest, display_name)),
        Err(e) => {
            let _ = tokio::fs::remove_file(&dest).await;
            Err(e)
        }
    }
}

pub async fn fetch_text_with_url(raw_url: &str, max_bytes: usize) -> Result<(String, Url)> {
    fetch_text_with_headers(raw_url, max_bytes, &[]).await
}

pub async fn fetch_text_with_headers(
    raw_url: &str,
    max_bytes: usize,
    extra_headers: &[(&str, &str)],
) -> Result<(String, Url)> {
    fetch_text_with_cookies(raw_url, max_bytes, extra_headers, None).await
}

pub async fn fetch_text_with_cookies(
    raw_url: &str,
    max_bytes: usize,
    extra_headers: &[(&str, &str)],
    cookies_file: Option<&Path>,
) -> Result<(String, Url)> {
    let (mut resp, final_url) =
        get_safe_with_headers_and_cookies(raw_url, 15, extra_headers, cookies_file).await?;
    if !resp.status().is_success() {
        return Err(format!("Failed to fetch metadata (HTTP {}).", resp.status().as_u16()));
    }
    let mut buf = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|_| "Timed out while reading page metadata.".to_string())?
    {
        let remaining = max_bytes.saturating_sub(buf.len());
        if remaining == 0 {
            break;
        }
        let take = chunk.len().min(remaining);
        buf.extend_from_slice(&chunk[..take]);
        if buf.len() >= max_bytes {
            break;
        }
    }
    Ok((String::from_utf8_lossy(&buf).into_owned(), final_url))
}

pub async fn download_first_available(
    urls: &[String],
    dest_dir: &Path,
    limit_bytes: u64,
    preferred_name: Option<&str>,
) -> Result<(PathBuf, String)> {
    let mut last_err = String::from("No valid media URL available.");
    for candidate in urls {
        match download_url_to_file(candidate, dest_dir, limit_bytes, preferred_name).await {
            Ok(res) => return Ok(res),
            Err(e) => {
                if e.contains("exceeds the maximum") || e.contains("private or restricted") {
                    return Err(e);
                }
                last_err = e;
            }
        }
    }
    Err(last_err)
}

pub async fn fetch_thumbnail_bytes(raw_url: &str, max_bytes: usize) -> Result<(Vec<u8>, String)> {
    let parsed = validate_url_syntax(raw_url)?;
    let host = parsed.host_str().unwrap_or("");
    if !is_allowed_thumb_host(host) {
        return Err("Thumbnail host is not allowed.".to_string());
    }
    let (mut resp, _) = get_safe(raw_url, 20).await?;
    if resp.status() != StatusCode::OK {
        return Err("Failed to fetch thumbnail image.".to_string());
    }
    let mime = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if !mime.starts_with("image/") {
        return Err("Thumbnail URL is not a valid image.".to_string());
    }
    let mut buf = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|_| "Timed out while loading thumbnail image.".to_string())?
    {
        if buf.len() + chunk.len() > max_bytes {
            return Err("Thumbnail image is too large.".to_string());
        }
        buf.extend_from_slice(&chunk);
    }
    if buf.is_empty() {
        return Err("Thumbnail image is empty.".to_string());
    }
    Ok((buf, mime))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_ip_safe() {
        assert!(!is_ip_safe("127.0.0.1".parse().unwrap()));
        assert!(!is_ip_safe("10.0.0.5".parse().unwrap()));
        assert!(!is_ip_safe("192.168.1.1".parse().unwrap()));
        assert!(!is_ip_safe("100.64.0.1".parse().unwrap()));
        assert!(!is_ip_safe("169.254.169.254".parse().unwrap()));
        assert!(!is_ip_safe("::1".parse().unwrap()));
        assert!(!is_ip_safe("::ffff:127.0.0.1".parse().unwrap()));
        assert!(!is_ip_safe("fe80::1".parse().unwrap()));
        assert!(is_ip_safe("1.1.1.1".parse().unwrap()));
        assert!(is_ip_safe("2606:4700:4700::1111".parse().unwrap()));
    }

    #[test]
    fn test_sanitize_and_header_name() {
        assert_eq!(sanitize_download_name("../../evil\"name", "mp4"), "evil_name.mp4");
        assert_eq!(ascii_header_filename("cơm_thố.mp4"), "c_m_th_.mp4");
        assert!(validate_ext("clip.MP4").unwrap() == "mp4");
        assert!(validate_ext("malware.exe").is_err());
    }

    #[test]
    fn test_allowed_thumb_host() {
        assert!(is_allowed_thumb_host("i.pinimg.com"));
        assert!(is_allowed_thumb_host("i.ytimg.com"));
        assert!(is_allowed_thumb_host("yt3.googleusercontent.com"));
        assert!(is_allowed_thumb_host("scontent.cdninstagram.com"));
        assert!(is_allowed_thumb_host("p16-sign-sg.tiktokcdn-eu.com"));
        assert!(is_allowed_thumb_host("p16.tiktokv.com"));
        assert!(is_allowed_thumb_host("i.redd.it"));
        assert!(is_allowed_thumb_host("preview.redd.it"));
        assert!(is_allowed_thumb_host("i.pximg.net"));
        assert!(is_allowed_thumb_host("i.scdn.co"));
        assert!(is_allowed_thumb_host("image-cdn-ak.spotifycdn.com"));
        assert!(is_allowed_thumb_host("i1.sndcdn.com"));
        assert!(!is_allowed_thumb_host("evil.example.com"));
        assert!(!is_allowed_thumb_host("i.pinimg.com.evil.com"));
    }

    #[test]
    fn test_load_cookie_header_for_url_httponly_and_security() {
        let tmp = std::env::temp_dir().join(format!("cernia_ck_{}.txt", Uuid::new_v4()));
        let future = chrono::Utc::now().timestamp() + 3600;
        let past = chrono::Utc::now().timestamp() - 3600;
        let content = format!(
            "# Netscape HTTP Cookie File\n\
             # regular comment\n\
             #HttpOnly_.instagram.com\tTRUE\t/\tTRUE\t{future}\tsessionid\tabc123\n\
             .facebook.com\tTRUE\t/\tTRUE\t{future}\tc_user\t10001\n\
             .facebook.com\tTRUE\t/\tFALSE\t{past}\texpired_ck\told\n\
             .instagram.com\tTRUE\t/secret\tTRUE\t{future}\tscoped\tval\n"
        );
        std::fs::write(&tmp, content).unwrap();
        let ig_https = Url::parse("https://www.instagram.com/stories/user/123").unwrap();
        assert_eq!(load_cookie_header_for_url(&tmp, &ig_https).as_deref(), Some("sessionid=abc123"));
        let ig_http = Url::parse("http://www.instagram.com/stories/user/123").unwrap();
        assert_eq!(load_cookie_header_for_url(&tmp, &ig_http), None);
        let other = Url::parse("https://evil.example.com/").unwrap();
        assert_eq!(load_cookie_header_for_url(&tmp, &other), None);
        let fb_https = Url::parse("https://www.facebook.com/stories/123").unwrap();
        assert_eq!(load_cookie_header_for_url(&tmp, &fb_https).as_deref(), Some("c_user=10001"));
        let _ = std::fs::remove_file(tmp);
    }
}
