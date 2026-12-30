use axum::http::HeaderMap;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use chrono::Utc;
use hmac::{Hmac, Mac};
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::time::Duration;

pub const SESSION_COOKIE_NAME: &str = "cernia_session";
pub const OAUTH_STATE_COOKIE_NAME: &str = "cernia_oauth_state";
pub(crate) const SESSION_TTL_SEC: i64 = 7 * 86400;
pub(crate) const OAUTH_STATE_TTL_SEC: i64 = 300;
const OAUTH_HTTP_TIMEOUT_SEC: u64 = 10;

type HmacSha256 = Hmac<Sha256>;

#[derive(Debug, Clone, Default)]
pub struct AuthConfig {
    pub public_base_url: String,
    pub discord_oauth: Option<(String, String)>,
    pub google_oauth: Option<(String, String)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionClaims {
    pub uid: String,
    pub name: String,
    pub exp: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OAuthState {
    pub provider: String,
    pub state: String,
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub link_account_id: Option<String>,
    #[serde(default)]
    pub pkce_verifier: Option<String>,
    pub exp: i64,
}

fn hmac_sha256(secret: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = HmacSha256::new_from_slice(secret).expect("HMAC-SHA256 accepts any key size");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

pub fn sign_json_token<T: Serialize>(secret: &[u8], val: &T) -> String {
    let json = serde_json::to_vec(val).expect("token payload is serializable");
    let payload = URL_SAFE_NO_PAD.encode(&json);
    let sig = URL_SAFE_NO_PAD.encode(hmac_sha256(secret, payload.as_bytes()));
    format!("{payload}.{sig}")
}

pub fn verify_json_token<T: DeserializeOwned>(secret: &[u8], raw: &str) -> Option<T> {
    let (payload, sig) = raw.trim().split_once('.')?;
    if payload.is_empty() || sig.is_empty() {
        return None;
    }
    let expected = URL_SAFE_NO_PAD.encode(hmac_sha256(secret, payload.as_bytes()));
    if !crate::ops::constant_time_eq(expected.as_bytes(), sig.as_bytes()) {
        return None;
    }
    let bytes = URL_SAFE_NO_PAD.decode(payload).ok()?;
    let val: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let exp = val.get("exp")?.as_i64()?;
    if exp <= Utc::now().timestamp() {
        return None;
    }
    serde_json::from_value(val).ok()
}

pub fn extract_session(secret: &[u8], headers: &HeaderMap) -> Option<SessionClaims> {
    let raw = crate::ops::extract_cookie(headers, SESSION_COOKIE_NAME)?;
    verify_json_token::<SessionClaims>(secret, raw)
}

pub fn build_cookie(name: &str, val: &str, max_age_secs: i64, secure: bool) -> String {
    let mut cookie = format!(
        "{name}={val}; Path=/; HttpOnly; SameSite=Lax; Max-Age={}",
        max_age_secs.max(0)
    );
    if secure {
        cookie.push_str("; Secure");
    }
    cookie
}

pub fn generate_state() -> String {
    let mut bytes = [0u8; 24];
    OsRng.fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn generate_pkce_pair() -> (String, String) {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    let verifier = URL_SAFE_NO_PAD.encode(bytes);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    (verifier, challenge)
}

pub fn build_url_with_params(base: &str, params: &[(&str, &str)]) -> String {
    let query = params
        .iter()
        .map(|(k, v)| {
            format!(
                "{}={}",
                crate::fetcher::percent_encode(k),
                crate::fetcher::percent_encode(v)
            )
        })
        .collect::<Vec<_>>()
        .join("&");
    format!("{base}?{query}")
}

fn form_body(params: &[(&str, &str)]) -> String {
    params
        .iter()
        .map(|(k, v)| {
            format!(
                "{}={}",
                crate::fetcher::percent_encode(k),
                crate::fetcher::percent_encode(v)
            )
        })
        .collect::<Vec<_>>()
        .join("&")
}

fn oauth_http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(OAUTH_HTTP_TIMEOUT_SEC))
        .build()
        .map_err(|e| format!("Could not build OAuth HTTP client: {e}"))
}

#[derive(Deserialize)]
struct OAuthTokenResponse {
    access_token: String,
}

#[derive(Deserialize)]
struct DiscordUserInfo {
    id: String,
    username: String,
    global_name: Option<String>,
}

#[derive(Deserialize)]
struct GoogleUserInfo {
    sub: String,
    name: Option<String>,
    given_name: Option<String>,
}

pub async fn complete_discord_oauth(
    client_id: &str,
    client_secret: &str,
    code: &str,
    redirect_uri: &str,
) -> Result<(String, String), String> {
    let client = oauth_http_client()?;
    let token_res = client
        .post("https://discord.com/api/oauth2/token")
        .header(reqwest::header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(form_body(&[
            ("client_id", client_id),
            ("client_secret", client_secret),
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", redirect_uri),
        ]))
        .send()
        .await
        .map_err(|e| format!("Discord token request failed: {e}"))?;
    if !token_res.status().is_success() {
        return Err(format!("Discord token exchange returned {}", token_res.status()));
    }
    let token_bytes = token_res
        .bytes()
        .await
        .map_err(|e| format!("Discord token response read failed: {e}"))?;
    let token: OAuthTokenResponse = serde_json::from_slice(&token_bytes)
        .map_err(|e| format!("Invalid Discord token response: {e}"))?;

    let user_res = client
        .get("https://discord.com/api/users/@me")
        .bearer_auth(&token.access_token)
        .send()
        .await
        .map_err(|e| format!("Discord user request failed: {e}"))?;
    if !user_res.status().is_success() {
        return Err(format!("Discord user request returned {}", user_res.status()));
    }
    let user_bytes = user_res
        .bytes()
        .await
        .map_err(|e| format!("Discord user response read failed: {e}"))?;
    let user: DiscordUserInfo = serde_json::from_slice(&user_bytes)
        .map_err(|e| format!("Invalid Discord user response: {e}"))?;
    let name = user
        .global_name
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(user.username);
    Ok((user.id, name))
}

pub async fn complete_google_oauth(
    client_id: &str,
    client_secret: &str,
    code: &str,
    redirect_uri: &str,
    pkce_verifier: &str,
) -> Result<(String, String), String> {
    let client = oauth_http_client()?;
    let token_res = client
        .post("https://oauth2.googleapis.com/token")
        .header(reqwest::header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(form_body(&[
            ("client_id", client_id),
            ("client_secret", client_secret),
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", redirect_uri),
            ("code_verifier", pkce_verifier),
        ]))
        .send()
        .await
        .map_err(|e| format!("Google token request failed: {e}"))?;
    if !token_res.status().is_success() {
        return Err(format!("Google token exchange returned {}", token_res.status()));
    }
    let token_bytes = token_res
        .bytes()
        .await
        .map_err(|e| format!("Google token response read failed: {e}"))?;
    let token: OAuthTokenResponse = serde_json::from_slice(&token_bytes)
        .map_err(|e| format!("Invalid Google token response: {e}"))?;

    let user_res = client
        .get("https://openidconnect.googleapis.com/v1/userinfo")
        .bearer_auth(&token.access_token)
        .send()
        .await
        .map_err(|e| format!("Google user request failed: {e}"))?;
    if !user_res.status().is_success() {
        return Err(format!("Google user request returned {}", user_res.status()));
    }
    let user_bytes = user_res
        .bytes()
        .await
        .map_err(|e| format!("Google user response read failed: {e}"))?;
    let user: GoogleUserInfo = serde_json::from_slice(&user_bytes)
        .map_err(|e| format!("Invalid Google user response: {e}"))?;
    let name = user
        .name
        .filter(|s| !s.trim().is_empty())
        .or_else(|| user.given_name.filter(|s| !s.trim().is_empty()))
        .unwrap_or_else(|| "Google User".to_string());
    Ok((user.sub, name))
}

pub fn mask_uid(uid: &str) -> String {
    if uid.starts_with("acc_") && uid.len() > 8 {
        let tail: String = uid.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
        return format!("acc_...{tail}");
    }
    let Some((provider, rest)) = uid.split_once(':') else {
        return uid.to_string();
    };
    let tail: String = rest.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
    format!("{provider}:...{tail}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_session_token_roundtrip_tamper_and_expiry() {
        let secret = b"unit-test-secret";
        let claims = SessionClaims {
            uid: "discord:123456789012".into(),
            name: "Tester".into(),
            exp: Utc::now().timestamp() + 60,
        };
        let token = sign_json_token(secret, &claims);
        let parsed: SessionClaims = verify_json_token(secret, &token).expect("valid token");
        assert_eq!(parsed.uid, claims.uid);
        assert_eq!(parsed.name, claims.name);
        assert_eq!(parsed.exp, claims.exp);

        let (payload, sig) = token.split_once('.').unwrap();
        let mut bad_payload = payload.as_bytes().to_vec();
        let last = bad_payload.len() - 1;
        bad_payload[last] = if bad_payload[last] == b'A' { b'B' } else { b'A' };
        let tampered_payload = format!("{}.{}", String::from_utf8(bad_payload).unwrap(), sig);
        assert!(verify_json_token::<SessionClaims>(secret, &tampered_payload).is_none());

        let mut bad_sig = sig.as_bytes().to_vec();
        let last = bad_sig.len() - 1;
        bad_sig[last] = if bad_sig[last] == b'A' { b'B' } else { b'A' };
        let tampered_sig = format!("{}.{}", payload, String::from_utf8(bad_sig).unwrap());
        assert!(verify_json_token::<SessionClaims>(secret, &tampered_sig).is_none());

        let expired = SessionClaims {
            exp: Utc::now().timestamp() - 10,
            ..claims
        };
        let expired_token = sign_json_token(secret, &expired);
        assert!(verify_json_token::<SessionClaims>(secret, &expired_token).is_none());
    }

    #[test]
    fn test_pkce_s256_challenge_format() {
        let (verifier, challenge) = generate_pkce_pair();
        assert!(verifier.len() >= 43);
        assert!(!verifier.contains('='));
        assert!(verifier
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
        let expected = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        assert_eq!(challenge, expected);
    }

    #[test]
    fn test_mask_uid() {
        assert_eq!(mask_uid("acc_0123456789abcdef"), "acc_...cdef");
        assert_eq!(mask_uid("discord:123456789012"), "discord:...9012");
        assert_eq!(mask_uid("google:9988776655"), "google:...6655");
    }
}
