use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use chrono::{NaiveDate, Utc};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr};
use std::sync::Mutex;
use uuid::Uuid;

use crate::plans::{PlanTier, TierLimits};

pub const DEVICE_COOKIE_NAME: &str = "cernia_did";
const GUEST_IP_DOWNLOAD_LIMIT: u32 = 18;
const GUEST_IP_PROCESS_LIMIT: u32 = 9;

type HmacSha256 = Hmac<Sha256>;

pub fn normalize_ip_bucket(raw_ip: &str) -> String {
    match raw_ip.trim().parse::<IpAddr>() {
        Ok(IpAddr::V4(v4)) => v4.to_string(),
        Ok(IpAddr::V6(v6)) => {
            let s = v6.segments();
            let prefix = Ipv6Addr::new(s[0], s[1], s[2], s[3], 0, 0, 0, 0);
            format!("{prefix}/64")
        }
        Err(_) => "unknown".to_string(),
    }
}

fn device_mac(secret: &[u8], did: &str) -> Vec<u8> {
    let mut mac = HmacSha256::new_from_slice(secret).expect("HMAC-SHA256 accepts any key size");
    mac.update(did.as_bytes());
    mac.finalize().into_bytes().to_vec()
}

pub fn sign_device_id(secret: &[u8], did: &str) -> String {
    format!("{did}.{}", URL_SAFE_NO_PAD.encode(device_mac(secret, did)))
}

pub fn verify_device_cookie(secret: &[u8], raw_val: &str) -> Option<String> {
    let (did, sig) = raw_val.trim().split_once('.')?;
    if did.is_empty() || sig.is_empty() {
        return None;
    }
    let expected = URL_SAFE_NO_PAD.encode(device_mac(secret, did));
    if crate::ops::constant_time_eq(expected.as_bytes(), sig.as_bytes()) {
        Some(did.to_string())
    } else {
        None
    }
}

pub fn extract_or_mint_device_id(
    headers: &axum::http::HeaderMap,
    secret: &[u8],
    secure: bool,
) -> (String, Option<axum::http::HeaderValue>) {
    if let Some(raw) = crate::ops::extract_cookie(headers, DEVICE_COOKIE_NAME) {
        if let Some(did) = verify_device_cookie(secret, raw) {
            return (did, None);
        }
    }
    let did = Uuid::new_v4().to_string();
    let signed = sign_device_id(secret, &did);
    let mut cookie = format!(
        "{DEVICE_COOKIE_NAME}={signed}; HttpOnly; SameSite=Lax; Path=/; Max-Age=31536000"
    );
    if secure {
        cookie.push_str("; Secure");
    }
    (did, axum::http::HeaderValue::from_str(&cookie).ok())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuotaKind {
    Download,
    Process,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct QuotaSnapshot {
    pub download_used: u32,
    pub download_limit: u32,
    pub process_used: u32,
    pub process_limit: u32,
}

#[derive(Debug, Clone, Copy)]
struct DailyCounts {
    day: NaiveDate,
    downloads: u32,
    process: u32,
}

impl DailyCounts {
    fn new(day: NaiveDate) -> Self {
        Self {
            day,
            downloads: 0,
            process: 0,
        }
    }

    fn used(&self, kind: QuotaKind) -> u32 {
        match kind {
            QuotaKind::Download => self.downloads,
            QuotaKind::Process => self.process,
        }
    }

    fn increment(&mut self, kind: QuotaKind) {
        match kind {
            QuotaKind::Download => self.downloads = self.downloads.saturating_add(1),
            QuotaKind::Process => self.process = self.process.saturating_add(1),
        }
    }
}

fn limit_for(limits: TierLimits, kind: QuotaKind) -> u32 {
    match kind {
        QuotaKind::Download => limits.daily_downloads,
        QuotaKind::Process => limits.daily_process,
    }
}

fn limit_error(used: u32, limit: u32) -> String {
    format!(
        "Daily limit reached ({used}/{limit}). Sign in or upgrade plan for higher limits."
    )
}

pub struct QuotaTracker {
    inner: Mutex<HashMap<String, DailyCounts>>,
}

impl Default for QuotaTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl QuotaTracker {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(HashMap::new()),
        }
    }

    fn ensure_count(counts: &mut HashMap<String, DailyCounts>, today: NaiveDate, key: &str) -> DailyCounts {
        let entry = counts.entry(key.to_string()).or_insert_with(|| DailyCounts::new(today));
        if entry.day != today {
            *entry = DailyCounts::new(today);
        }
        *entry
    }

    fn cleanup_if_bloated(counts: &mut HashMap<String, DailyCounts>, today: NaiveDate) {
        if counts.len() > 2000 {
            counts.retain(|_, c| c.day == today);
        }
    }

    pub fn check_and_consume_user(
        &self,
        uid: &str,
        tier: PlanTier,
        kind: QuotaKind,
    ) -> Result<(), String> {
        let mut counts = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let today = Utc::now().date_naive();
        let key = format!("u:{uid}");
        let mut c = Self::ensure_count(&mut counts, today, &key);
        let limit = limit_for(tier.limits(), kind);
        let used = c.used(kind);
        if used >= limit {
            return Err(limit_error(used, limit));
        }
        c.increment(kind);
        counts.insert(key, c);
        Self::cleanup_if_bloated(&mut counts, today);
        Ok(())
    }

    fn guest_blocker(
        counts: &mut HashMap<String, DailyCounts>,
        today: NaiveDate,
        did: &str,
        ip_bucket: &str,
        kind: QuotaKind,
    ) -> Result<(String, String), String> {
        let did_key = format!("d:{did}");
        let ip_key = format!("ip:{ip_bucket}");
        let did_c = Self::ensure_count(counts, today, &did_key);
        let ip_c = Self::ensure_count(counts, today, &ip_key);
        let free = PlanTier::Free.limits();
        let did_limit = limit_for(free, kind);
        let ip_limit = match kind {
            QuotaKind::Download => GUEST_IP_DOWNLOAD_LIMIT,
            QuotaKind::Process => GUEST_IP_PROCESS_LIMIT,
        };
        let did_used = did_c.used(kind);
        if did_used >= did_limit {
            return Err(limit_error(did_used, did_limit));
        }
        let ip_used = ip_c.used(kind);
        if ip_used >= ip_limit {
            return Err(limit_error(ip_used, ip_limit));
        }
        Ok((did_key, ip_key))
    }

    pub fn check_and_consume_guest(
        &self,
        did: &str,
        ip_bucket: &str,
        kind: QuotaKind,
    ) -> Result<(), String> {
        let mut counts = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let today = Utc::now().date_naive();
        let (did_key, ip_key) = Self::guest_blocker(&mut counts, today, did, ip_bucket, kind)?;
        for key in [did_key, ip_key] {
            let mut c = Self::ensure_count(&mut counts, today, &key);
            c.increment(kind);
            counts.insert(key, c);
        }
        Self::cleanup_if_bloated(&mut counts, today);
        Ok(())
    }

    pub fn check_guest_available(
        &self,
        did: &str,
        ip_bucket: &str,
        kind: QuotaKind,
    ) -> Result<(), String> {
        let mut counts = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let today = Utc::now().date_naive();
        Self::guest_blocker(&mut counts, today, did, ip_bucket, kind).map(|_| ())
    }

    pub fn snapshot_for_user(&self, uid: &str, tier: PlanTier) -> QuotaSnapshot {
        let mut counts = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let today = Utc::now().date_naive();
        let key = format!("u:{uid}");
        let used = counts
            .get(&key)
            .filter(|c| c.day == today)
            .map(|c| (c.downloads, c.process))
            .unwrap_or((0, 0));
        let limits = tier.limits();
        QuotaSnapshot {
            download_used: used.0,
            download_limit: limits.daily_downloads,
            process_used: used.1,
            process_limit: limits.daily_process,
        }
    }

    pub fn snapshot_for_guest(&self, did: &str) -> QuotaSnapshot {
        let mut counts = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let today = Utc::now().date_naive();
        let key = format!("d:{did}");
        let used = counts
            .get(&key)
            .filter(|c| c.day == today)
            .map(|c| (c.downloads, c.process))
            .unwrap_or((0, 0));
        let limits = PlanTier::Free.limits();
        QuotaSnapshot {
            download_used: used.0,
            download_limit: limits.daily_downloads,
            process_used: used.1,
            process_limit: limits.daily_process,
        }
    }
}

use serde::Serialize;

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{header, HeaderMap, HeaderValue};
    use std::net::SocketAddr;

    #[test]
    fn test_ipv6_slash64_grouping_and_spoof_protection() {
        let a = normalize_ip_bucket("2001:db8:abcd:1234::1");
        let b = normalize_ip_bucket("2001:db8:abcd:1234:ffff::9");
        assert_eq!(a, b);
        assert!(a.ends_with("/64"));
        assert_ne!(a, normalize_ip_bucket("2001:db8:abcd:9999::1"));
        assert_eq!(normalize_ip_bucket("203.0.113.7"), "203.0.113.7");
        assert_eq!(normalize_ip_bucket("not-an-ip"), "unknown");

        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", HeaderValue::from_static("203.0.113.9"));
        headers.insert("cf-connecting-ip", HeaderValue::from_static("198.51.100.1"));
        headers.insert("x-real-ip", HeaderValue::from_static("198.51.100.2"));
        let peer: SocketAddr = "127.0.0.1:4321".parse().unwrap();
        assert_eq!(crate::extract_client_ip(&headers, Some(peer), false), "127.0.0.1");
        assert_eq!(
            crate::extract_client_ip(&headers, Some(peer), true),
            "198.51.100.1"
        );
    }

    #[test]
    fn test_guest_two_layer_quota_and_signed_cookie() {
        let tracker = QuotaTracker::new();
        let ip = normalize_ip_bucket("2001:db8:abcd:1234::1");

        for _ in 0..10 {
            tracker
                .check_and_consume_guest("device-a", &ip, QuotaKind::Download)
                .unwrap();
        }
        let err = tracker
            .check_and_consume_guest("device-a", &ip, QuotaKind::Download)
            .unwrap_err();
        assert!(err.contains("Daily limit reached (10/10)"));

        for i in 0..8 {
            tracker
                .check_and_consume_guest(&format!("device-{i}"), &ip, QuotaKind::Download)
                .unwrap();
        }
        let err = tracker
            .check_and_consume_guest("device-fresh", &ip, QuotaKind::Download)
            .unwrap_err();
        assert!(err.contains("Daily limit reached (18/18)"));

        for _ in 0..5 {
            tracker
                .check_and_consume_guest("proc-a", &ip, QuotaKind::Process)
                .unwrap();
        }
        let err = tracker
            .check_and_consume_guest("proc-a", &ip, QuotaKind::Process)
            .unwrap_err();
        assert!(err.contains("(5/5)"));
        for _ in 0..4 {
            tracker
                .check_and_consume_guest("proc-b", &ip, QuotaKind::Process)
                .unwrap();
        }
        let err = tracker
            .check_and_consume_guest("proc-b", &ip, QuotaKind::Process)
            .unwrap_err();
        assert!(err.contains("(9/9)"));

        let secret = b"unit-test-secret";
        let signed = sign_device_id(secret, "device-a");
        assert_eq!(verify_device_cookie(secret, &signed), Some("device-a".to_string()));
        let mut tampered = signed.clone();
        let last = tampered.pop().unwrap();
        tampered.push(if last == 'A' { 'B' } else { 'A' });
        assert_eq!(verify_device_cookie(secret, &tampered), None);

        let mut headers = HeaderMap::new();
        let cookie = format!("{DEVICE_COOKIE_NAME}={signed}");
        headers.insert(header::COOKIE, HeaderValue::from_str(&cookie).unwrap());
        let (did, set_cookie) = extract_or_mint_device_id(&headers, secret, false);
        assert_eq!(did, "device-a");
        assert!(set_cookie.is_none());

        let (minted, set_cookie) = extract_or_mint_device_id(&HeaderMap::new(), secret, true);
        let cookie = set_cookie.unwrap();
        let raw = cookie.to_str().unwrap();
        assert!(raw.starts_with("cernia_did="));
        assert!(raw.contains("HttpOnly"));
        assert!(raw.contains("SameSite=Lax"));
        assert!(raw.contains("Path=/"));
        assert!(raw.contains("Max-Age=31536000"));
        assert!(raw.contains("Secure"));
        let value = raw.split(';').next().unwrap().trim_start_matches("cernia_did=");
        assert_eq!(verify_device_cookie(secret, value), Some(minted));
    }
}
