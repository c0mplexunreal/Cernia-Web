use reqwest::{Client, StatusCode};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const MIN_INTERVAL: Duration = Duration::from_secs(30);
const WINDOW_HOUR: Duration = Duration::from_secs(3600);
const MAX_PER_HOUR: usize = 5;
const ALLOWED_CATEGORIES: &[&str] = &["download", "compress", "convert", "ui", "other"];
pub const MAX_REPORT_IMAGE_BYTES: usize = 10 * 1024 * 1024;
pub const REPORT_ROUTE_BODY_LIMIT: usize = 12 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct ReportAttachment {
    pub filename: String,
    pub mime: &'static str,
    pub bytes: Vec<u8>,
}

#[derive(Debug)]
pub enum WebhookError {
    PayloadTooLarge,
    Other(String),
}

pub fn detect_safe_image_mime(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return Some(("image/png", "png"));
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some(("image/jpeg", "jpg"));
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some(("image/gif", "gif"));
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(("image/webp", "webp"));
    }
    None
}

fn image_ext_for_mime(mime: &str) -> &'static str {
    match mime {
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        _ => "png",
    }
}

pub fn safe_report_filename(raw: &str, mime: &str) -> String {
    let cleaned = crate::fetcher::ascii_header_filename(raw).replace(' ', "_");
    let stem = cleaned.rsplit_once('.').map(|(s, _)| s).unwrap_or(cleaned.as_str());
    let stem: String = stem.chars().take(80).collect();
    let stem = stem.trim_matches(|c: char| c == '.' || c == '_');
    let stem = if stem.is_empty() { "image" } else { stem };
    format!("{stem}.{}", image_ext_for_mime(mime))
}

pub fn new_report_boundary() -> String {
    format!("cernia-{}", uuid::Uuid::new_v4().simple())
}

pub fn build_discord_multipart_body(
    payload_json: &[u8],
    attachment: &ReportAttachment,
    boundary: &str,
) -> Vec<u8> {
    let safe_name = safe_report_filename(&attachment.filename, attachment.mime);
    let mut body = Vec::with_capacity(payload_json.len() + attachment.bytes.len() + 512);
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"payload_json\"\r\nContent-Type: application/json\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(payload_json);
    body.extend_from_slice(b"\r\n");
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"files[0]\"; filename=\"{safe_name}\"\r\nContent-Type: {}\r\n\r\n",
            attachment.mime
        )
        .as_bytes(),
    );
    body.extend_from_slice(&attachment.bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    body
}

#[derive(Debug, Clone, Deserialize)]
pub struct BugReportRequest {
    pub category: String,
    pub message: String,
    #[serde(default)]
    pub target_url: Option<String>,
    #[serde(default)]
    pub page_path: Option<String>,
    #[serde(default)]
    pub error_detail: Option<String>,
    #[serde(default)]
    pub contact: Option<String>,
    #[serde(default)]
    pub website: Option<String>,
}

pub fn is_valid_discord_webhook_url(raw: &str) -> bool {
    let clean = raw.trim();
    clean.starts_with("https://discord.com/api/webhooks/")
        || clean.starts_with("https://discordapp.com/api/webhooks/")
}

pub fn neutralize_backticks(input: &str) -> String {
    input.replace('`', "'").trim().to_string()
}

pub fn validate_report(req: &BugReportRequest) -> Result<(), String> {
    let cat = req.category.trim().to_ascii_lowercase();
    if !ALLOWED_CATEGORIES.contains(&cat.as_str()) {
        return Err("Invalid report category (download, compress, convert, ui or other).".into());
    }
    let msg_len = req.message.trim().chars().count();
    if !(10..=1000).contains(&msg_len) {
        return Err("Please describe the issue using between 10 and 1000 characters.".into());
    }
    if req.target_url.as_deref().is_some_and(|s| s.trim().chars().count() > 500) {
        return Err("Target URL must be 500 characters or fewer.".into());
    }
    if req.page_path.as_deref().is_some_and(|s| s.trim().chars().count() > 120) {
        return Err("Page path must be 120 characters or fewer.".into());
    }
    if req.error_detail.as_deref().is_some_and(|s| s.trim().chars().count() > 400) {
        return Err("Error detail must be 400 characters or fewer.".into());
    }
    if req.contact.as_deref().is_some_and(|s| s.trim().chars().count() > 100) {
        return Err("Contact info must be 100 characters or fewer.".into());
    }
    Ok(())
}

pub fn is_honeypot_triggered(req: &BugReportRequest) -> bool {
    req.website.as_deref().is_some_and(|s| !s.trim().is_empty())
}

pub struct RateLimiter {
    hits: Mutex<HashMap<String, Vec<Instant>>>,
}

impl Default for RateLimiter {
    fn default() -> Self {
        Self::new()
    }
}

impl RateLimiter {
    pub fn new() -> Self {
        Self {
            hits: Mutex::new(HashMap::new()),
        }
    }

    fn check_entry(entry: &[Instant], now: Instant) -> Result<(), &'static str> {
        if let Some(last) = entry.last() {
            if now.saturating_duration_since(*last) < MIN_INTERVAL {
                return Err("Please wait 30 seconds before sending another report.");
            }
        }
        if entry.len() >= MAX_PER_HOUR {
            return Err("Too many reports from your connection. Please try again later.");
        }
        Ok(())
    }

    pub fn check_only(&self, key: &str, now: Instant) -> Result<(), &'static str> {
        let Ok(mut map) = self.hits.lock() else {
            return Ok(());
        };
        map.retain(|_, times| {
            times.retain(|t| now.saturating_duration_since(*t) < WINDOW_HOUR);
            !times.is_empty()
        });
        match map.get(key) {
            Some(entry) => Self::check_entry(entry, now),
            None => Ok(()),
        }
    }

    pub fn check_and_record(&self, key: &str, now: Instant) -> Result<(), &'static str> {
        let Ok(mut map) = self.hits.lock() else {
            return Ok(());
        };
        map.retain(|_, times| {
            times.retain(|t| now.saturating_duration_since(*t) < WINDOW_HOUR);
            !times.is_empty()
        });
        let entry = map.entry(key.to_string()).or_default();
        Self::check_entry(entry, now)?;
        entry.push(now);
        Ok(())
    }
}

pub fn build_discord_embed_payload(req: &BugReportRequest, user_agent: &str) -> Value {
    let cat = req.category.trim().to_ascii_uppercase();
    let msg = neutralize_backticks(&req.message);
    let mut fields = vec![json!({
        "name": "Category",
        "value": cat,
        "inline": true
    })];
    if let Some(page) = req.page_path.as_deref().map(neutralize_backticks).filter(|s| !s.is_empty()) {
        fields.push(json!({ "name": "Page", "value": page, "inline": true }));
    }
    if let Some(contact) = req.contact.as_deref().map(neutralize_backticks).filter(|s| !s.is_empty()) {
        fields.push(json!({ "name": "Contact", "value": contact, "inline": true }));
    }
    if let Some(url) = req.target_url.as_deref().map(neutralize_backticks).filter(|s| !s.is_empty()) {
        fields.push(json!({ "name": "Target URL", "value": url, "inline": false }));
    }
    if let Some(err) = req.error_detail.as_deref().map(neutralize_backticks).filter(|s| !s.is_empty()) {
        fields.push(json!({ "name": "Error Detail", "value": err, "inline": false }));
    }
    let ua_short: String = neutralize_backticks(user_agent).chars().take(120).collect();
    if !ua_short.is_empty() {
        fields.push(json!({ "name": "User-Agent", "value": ua_short, "inline": false }));
    }

    json!({
        "allowed_mentions": { "parse": [] },
        "embeds": [{
            "title": "New Bug Report",
            "description": msg,
            "color": 0x38bdf8,
            "fields": fields,
            "timestamp": chrono::Utc::now().to_rfc3339()
        }]
    })
}

pub async fn send_report_webhook(
    webhook_url: &str,
    req: &BugReportRequest,
    user_agent: &str,
    attachment: Option<&ReportAttachment>,
) -> Result<(), WebhookError> {
    if !is_valid_discord_webhook_url(webhook_url) {
        return Err(WebhookError::Other("Bug report webhook URL is invalid.".into()));
    }
    let mut payload = build_discord_embed_payload(req, user_agent);
    if let Some(att) = attachment {
        let safe_name = safe_report_filename(&att.filename, att.mime);
        payload["embeds"][0]["image"] = json!({ "url": format!("attachment://{safe_name}") });
    }
    let client = Client::builder()
        .timeout(Duration::from_secs(if attachment.is_some() { 25 } else { 10 }))
        .build()
        .map_err(|e| WebhookError::Other(format!("http client: {e}")))?;
    let (content_type, body) = match attachment {
        Some(att) => {
            let boundary = new_report_boundary();
            let payload_json =
                serde_json::to_vec(&payload).map_err(|e| WebhookError::Other(format!("serialize report: {e}")))?;
            let body = build_discord_multipart_body(&payload_json, att, &boundary);
            (format!("multipart/form-data; boundary={boundary}"), body)
        }
        None => (
            "application/json".to_string(),
            serde_json::to_vec(&payload).map_err(|e| WebhookError::Other(format!("serialize report: {e}")))?,
        ),
    };
    let resp = client
        .post(webhook_url.trim())
        .header("Content-Type", content_type)
        .body(body)
        .send()
        .await
        .map_err(|_| WebhookError::Other("Could not deliver bug report to Discord.".to_string()))?;
    if resp.status() == StatusCode::PAYLOAD_TOO_LARGE {
        return Err(WebhookError::PayloadTooLarge);
    }
    if !resp.status().is_success() {
        return Err(WebhookError::Other(format!(
            "Discord webhook rejected report (HTTP {}).",
            resp.status().as_u16()
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_req() -> BugReportRequest {
        BugReportRequest {
            category: "download".into(),
            message: "Preview failed on a public video link.".into(),
            target_url: Some("https://example.com/v".into()),
            page_path: Some("/download/youtube".into()),
            error_detail: Some("HTTP 400 `bad`".into()),
            contact: Some("user#0001".into()),
            website: None,
        }
    }

    #[test]
    fn test_webhook_url_validation() {
        assert!(is_valid_discord_webhook_url("https://discord.com/api/webhooks/123/abc"));
        assert!(is_valid_discord_webhook_url("https://discordapp.com/api/webhooks/123/abc"));
        assert!(!is_valid_discord_webhook_url("http://discord.com/api/webhooks/123/abc"));
        assert!(!is_valid_discord_webhook_url("https://evil.example/api/webhooks/123/abc"));
    }

    #[test]
    fn test_validate_and_honeypot() {
        assert!(validate_report(&sample_req()).is_ok());
        let mut bad_cat = sample_req();
        bad_cat.category = "spam".into();
        assert!(validate_report(&bad_cat).is_err());
        let mut short_msg = sample_req();
        short_msg.message = "too short".into();
        assert!(validate_report(&short_msg).is_err());
        let mut bot = sample_req();
        bot.website = Some("https://spam.bot".into());
        assert!(is_honeypot_triggered(&bot));
    }

    #[test]
    fn test_rate_limiter_30s_and_5_per_hour() {
        let rl = RateLimiter::new();
        let t0 = Instant::now();
        assert!(rl.check_and_record("1.2.3.4", t0).is_ok());
        assert!(rl.check_and_record("1.2.3.4", t0 + Duration::from_secs(10)).is_err());
        for i in 1..5u64 {
            assert!(rl.check_and_record("1.2.3.4", t0 + Duration::from_secs(i * 40)).is_ok());
        }
        assert!(rl.check_and_record("1.2.3.4", t0 + Duration::from_secs(240)).is_err());
        assert!(rl.check_and_record("1.2.3.4", t0 + Duration::from_secs(3700)).is_ok());
    }

    #[test]
    fn test_embed_neutralizes_backticks_and_mentions() {
        let payload = build_discord_embed_payload(&sample_req(), "TestAgent/1.0");
        assert_eq!(payload["allowed_mentions"]["parse"], json!([]));
        let fields = payload["embeds"][0]["fields"].as_array().unwrap();
        let err_field = fields.iter().find(|f| f["name"] == "Error Detail").unwrap();
        assert!(!err_field["value"].as_str().unwrap().contains('`'));
    }

    #[test]
    fn test_detect_safe_image_mime_rejects_fake_files() {
        assert_eq!(
            detect_safe_image_mime(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]),
            Some(("image/png", "png"))
        );
        assert_eq!(
            detect_safe_image_mime(&[0xFF, 0xD8, 0xFF, 0xE0]),
            Some(("image/jpeg", "jpg"))
        );
        assert_eq!(detect_safe_image_mime(b"GIF89a...."), Some(("image/gif", "gif")));
        assert_eq!(
            detect_safe_image_mime(b"RIFF\0\0\0\0WEBP...."),
            Some(("image/webp", "webp"))
        );
        assert!(detect_safe_image_mime(b"<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>").is_none());
        assert!(detect_safe_image_mime(b"<html><body>fake png</body></html>").is_none());
        assert!(detect_safe_image_mime(b"").is_none());
        assert!(detect_safe_image_mime(b"just text renamed to .png").is_none());
    }

    #[test]
    fn test_safe_filename_weird_chars_and_multipart_body() {
        let boundary = new_report_boundary();
        let other = new_report_boundary();
        assert_ne!(boundary, other);
        assert!(!boundary.is_empty());
        assert!(boundary
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-'));

        let raw_name = "  my \"report\";\r\n/evil\\name.png  ";
        let safe = safe_report_filename(raw_name, "image/jpeg");
        assert!(safe.ends_with(".jpg"), "extension must follow MIME: {safe}");
        assert!(safe
            .chars()
            .all(|c| c.is_ascii() && !c.is_whitespace() && !matches!(c, '"' | ';' | '/' | '\\' | '\r' | '\n')));

        let att = ReportAttachment {
            filename: raw_name.into(),
            mime: "image/jpeg",
            bytes: vec![0xFF, 0xD8, 0xFF, 0xE0],
        };
        let payload = br#"{"embeds":[]}"#;
        let body = build_discord_multipart_body(payload, &att, &boundary);
        let text = String::from_utf8_lossy(&body);
        assert!(text.starts_with(&format!("--{boundary}\r\n")));
        assert!(text.contains("name=\"payload_json\""));
        assert!(text.contains(&format!("name=\"files[0]\"; filename=\"{safe}\"")));
        assert!(text.contains("Content-Type: image/jpeg\r\n\r\n"));
        assert!(text.ends_with(&format!("\r\n--{boundary}--\r\n")));
        assert!(!text.contains("\"report\""));
    }

    #[test]
    fn test_rate_limiter_check_only_does_not_record() {
        let rl = RateLimiter::new();
        let t0 = Instant::now();
        for _ in 0..10 {
            assert!(rl.check_only("1.2.3.4", t0).is_ok());
        }
        assert!(rl.check_and_record("1.2.3.4", t0).is_ok());
        assert!(rl.check_only("1.2.3.4", t0 + Duration::from_secs(10)).is_err());
        assert!(rl.check_only("1.2.3.4", t0 + Duration::from_secs(31)).is_ok());
    }
}
