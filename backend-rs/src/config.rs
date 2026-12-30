use std::path::{Path, PathBuf};

use rand::rngs::OsRng;
use rand::RngCore;

#[derive(Debug, Clone)]
pub struct PlanLimits {
    pub max_upload_mb: u64,
    pub max_download_mb: u64,
    pub max_pro_download_mb: u64,
    pub max_concurrent_jobs: usize,
    pub daily_free_jobs: Option<u32>,
    pub require_ad_after_limit: bool,
}

impl PlanLimits {
    pub fn max_upload_bytes(&self) -> u64 {
        self.max_upload_mb.saturating_mul(1024 * 1024)
    }
}

pub fn limits_for_request(
    base: &PlanLimits,
    _user_id: Option<&str>,
    _device_id: Option<&str>,
) -> PlanLimits {
    base.clone()
}

#[derive(Debug, Clone)]
pub struct FeatureFlags {
    pub enable_pinterest: bool,
    pub enable_reddit: bool,
    pub enable_pixiv: bool,
    pub enable_spotify: bool,
    pub enable_soundcloud: bool,
}

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub port: u16,
    pub allowed_origins: Vec<String>,
    pub static_dir: PathBuf,
    pub tmp_dir: PathBuf,
    pub stats_file: PathBuf,
    pub job_timeout_sec: u64,
    pub limits: PlanLimits,
    pub features: FeatureFlags,
    pub bug_report_webhook_url: Option<String>,
    pub plan_webhook_url: Option<String>,
    pub ops_token: Option<String>,
    pub plans_file: PathBuf,
    pub accounts_file: PathBuf,
    pub requests_file: PathBuf,
    pub plan_catalog_file: PathBuf,
    pub payment_webhook_secret: Option<String>,
    pub payment_processed_file: PathBuf,
    pub payment_env: crate::requests::PlanCatalogPayment,
    pub donation_min_vnd: u64,
    pub pro_min_vnd: u64,
    pub trust_proxy_headers: bool,
    pub session_secret: Vec<u8>,
    pub cookie_secure: bool,
    pub public_base_url: String,
    pub discord_oauth: Option<(String, String)>,
    pub google_oauth: Option<(String, String)>,
}

pub fn load_dotenv_file(path: &Path) {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return;
    };
    for (k, v) in parse_dotenv_lines(&raw) {
        if std::env::var_os(&k).is_none() {
            std::env::set_var(k, v);
        }
    }
}

pub fn parse_dotenv_lines(raw: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((k, v)) = trimmed.split_once('=') else {
            continue;
        };
        let key = k.trim();
        if key.is_empty() {
            continue;
        }
        let val = v.trim();
        let unquoted = if (val.starts_with('"') && val.ends_with('"') && val.len() >= 2)
            || (val.starts_with('\'') && val.ends_with('\'') && val.len() >= 2)
        {
            &val[1..val.len() - 1]
        } else {
            val
        };
        out.push((key.to_string(), unquoted.to_string()));
    }
    out
}

pub fn parse_allowed_origins(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty() && (s.starts_with("http://") || s.starts_with("https://")))
        .collect()
}

fn env_u64(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .filter(|&v| v > 0)
        .unwrap_or(default)
}

fn env_bool(name: &str, default: bool) -> bool {
    match std::env::var(name) {
        Ok(val) => match val.trim().to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" | "on" => true,
            "0" | "false" | "no" | "off" => false,
            _ => default,
        },
        Err(_) => default,
    }
}

fn env_nonempty(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn oauth_pair(id_name: &str, secret_name: &str) -> Option<(String, String)> {
    match (env_nonempty(id_name), env_nonempty(secret_name)) {
        (Some(id), Some(secret)) => Some((id, secret)),
        _ => None,
    }
}

pub fn abs_dir(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    let p = Path::new(trimmed);
    if trimmed.is_empty() || p.is_absolute() {
        return p.to_path_buf();
    }
    std::env::current_dir()
        .map(|cwd| cwd.join(p))
        .unwrap_or_else(|_| p.to_path_buf())
}

pub fn abs_bin(raw: &str) -> String {
    let trimmed = raw.trim();
    let p = Path::new(trimmed);
    if trimmed.is_empty() || p.is_absolute() || trimmed.starts_with('/') {
        return trimmed.to_string();
    }
    if p.components().count() < 2 {
        return trimmed.to_string();
    }
    std::env::current_dir()
        .map(|cwd| cwd.join(p).to_string_lossy().into_owned())
        .unwrap_or_else(|_| trimmed.to_string())
}

fn normalize_tool_env_paths() {
    if let Ok(dir) = std::env::var("FFMPEG_DIR") {
        if !dir.trim().is_empty() {
            std::env::set_var("FFMPEG_DIR", abs_dir(&dir));
        }
    }
    for key in ["YTDLP_BIN", "GALLERY_DL_BIN", "GIFSICLE_BIN"] {
        if let Ok(val) = std::env::var(key) {
            if !val.trim().is_empty() {
                std::env::set_var(key, abs_bin(&val));
            }
        }
    }
}

impl AppConfig {
    pub fn from_env() -> Self {
        load_dotenv_file(Path::new(".env"));
        normalize_tool_env_paths();

        let port = std::env::var("PORT")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| std::env::var("WEB_PORT").ok().filter(|s| !s.trim().is_empty()))
            .and_then(|s| s.trim().parse::<u16>().ok())
            .filter(|&p| p > 0)
            .unwrap_or(8080);

        let origins_raw = std::env::var("ALLOWED_ORIGINS")
            .unwrap_or_else(|_| "http://localhost:5173,http://127.0.0.1:8080,http://localhost:8080".to_string());
        let allowed_origins = parse_allowed_origins(&origins_raw);

        let max_upload_mb = env_u64("MAX_UPLOAD_MB", 300);
        let max_download_mb = env_u64("MAX_DOWNLOAD_MB", 800);
        let max_pro_download_mb = env_u64("MAX_PRO_DOWNLOAD_MB", 1500);
        let max_concurrent_jobs = env_u64("MAX_CONCURRENT_JOBS", 3).max(1) as usize;
        let daily_free_jobs = match std::env::var("DAILY_FREE_JOBS") {
            Ok(s) if s.trim().is_empty() || s.trim().eq_ignore_ascii_case("none") => None,
            Ok(s) => s.trim().parse::<u32>().ok().or(Some(20)),
            Err(_) => Some(20),
        };
        let require_ad_after_limit = env_bool("REQUIRE_AD_AFTER_LIMIT", false);
        let enable_pinterest = env_bool("ENABLE_PINTEREST", true);
        let enable_reddit = env_bool("ENABLE_REDDIT", true);
        let enable_pixiv = env_bool("ENABLE_PIXIV", true);
        let enable_spotify = env_bool("ENABLE_SPOTIFY", true);
        let enable_soundcloud = env_bool("ENABLE_SOUNDCLOUD", true);

        let static_dir = match std::env::var("STATIC_DIR").ok().filter(|s| !s.trim().is_empty()) {
            Some(dir) => PathBuf::from(dir),
            None => {
                let root_rel = PathBuf::from("web-ui/dist");
                if root_rel.is_dir() {
                    root_rel
                } else {
                    PathBuf::from("../web-ui/dist")
                }
            }
        };
        let tmp_dir = PathBuf::from(std::env::var("TMP_DIR").unwrap_or_else(|_| "tmp".to_string()));
        let stats_file = PathBuf::from(
            std::env::var("STATS_FILE").unwrap_or_else(|_| "data/stats.json".to_string()),
        );
        let job_timeout_sec = env_u64("JOB_TIMEOUT_SEC", 300);
        let bug_report_webhook_url = std::env::var("BUG_REPORT_WEBHOOK_URL")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| crate::report::is_valid_discord_webhook_url(s));
        let plan_webhook_url = std::env::var("PLAN_REQUEST_WEBHOOK_URL")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| crate::report::is_valid_discord_webhook_url(s))
            .or_else(|| bug_report_webhook_url.clone());
        let ops_token = std::env::var("OPS_TOKEN")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let plans_file = PathBuf::from(
            std::env::var("PLANS_FILE")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "data/plans.json".to_string()),
        );
        let accounts_file = PathBuf::from(
            std::env::var("ACCOUNTS_FILE")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "data/accounts.json".to_string()),
        );
        let requests_file = PathBuf::from(
            std::env::var("REQUESTS_FILE")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "data/requests.json".to_string()),
        );
        let plan_catalog_file = PathBuf::from(
            std::env::var("PLAN_CATALOG_FILE")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "data/plan_catalog.json".to_string()),
        );
        let payment_webhook_secret = env_nonempty("SEPAY_WEBHOOK_SECRET")
            .or_else(|| env_nonempty("PAYMENT_WEBHOOK_SECRET"));
        let payment_processed_file = PathBuf::from(
            env_nonempty("SEPAY_PROCESSED_FILE")
                .unwrap_or_else(|| "data/sepay_processed.json".to_string()),
        );
        let donation_min_vnd = env_u64("DONATION_MIN_VND", 10_000);
        let pro_min_vnd = env_u64("PRO_MIN_VND", 39_000);
        let payment_env = crate::requests::PlanCatalogPayment {
            bank_name: env_nonempty("PAYMENT_BANK_NAME").unwrap_or_default(),
            account_number: env_nonempty("PAYMENT_ACCOUNT_NUMBER").unwrap_or_default(),
            account_holder: env_nonempty("PAYMENT_ACCOUNT_HOLDER").unwrap_or_default(),
            qr_image_url: env_nonempty("PAYMENT_QR_IMAGE_URL").unwrap_or_default(),
            note_prefix: env_nonempty("PAYMENT_NOTE_PREFIX")
                .unwrap_or_else(|| "CERNIA".to_string()),
        };
        let trust_proxy_headers = env_bool("TRUST_PROXY_HEADERS", false);
        let session_secret = match std::env::var("SESSION_SECRET") {
            Ok(s) if !s.trim().is_empty() => s.trim().as_bytes().to_vec(),
            _ => {
                tracing::warn!(
                    "SESSION_SECRET is not set; using ephemeral key (sessions reset on restart)"
                );
                let mut bytes = vec![0u8; 32];
                OsRng.fill_bytes(&mut bytes);
                bytes
            }
        };
        let public_base_url = match env_nonempty("PUBLIC_BASE_URL") {
            Some(raw) => raw.trim_end_matches('/').to_string(),
            None => format!("http://127.0.0.1:{port}"),
        };
        let cookie_secure = env_bool(
            "COOKIE_SECURE",
            public_base_url.starts_with("https://"),
        );
        let discord_oauth = oauth_pair("DISCORD_CLIENT_ID", "DISCORD_CLIENT_SECRET");
        let google_oauth = oauth_pair("GOOGLE_CLIENT_ID", "GOOGLE_CLIENT_SECRET");

        Self {
            port,
            allowed_origins,
            static_dir,
            tmp_dir,
            stats_file,
            job_timeout_sec,
            limits: PlanLimits {
                max_upload_mb,
                max_download_mb,
                max_pro_download_mb,
                max_concurrent_jobs,
                daily_free_jobs,
                require_ad_after_limit,
            },
            features: FeatureFlags {
                enable_pinterest,
                enable_reddit,
                enable_pixiv,
                enable_spotify,
                enable_soundcloud,
            },
            bug_report_webhook_url,
            plan_webhook_url,
            ops_token,
            plans_file,
            accounts_file,
            requests_file,
            plan_catalog_file,
            payment_webhook_secret,
            payment_processed_file,
            payment_env,
            donation_min_vnd,
            pro_min_vnd,
            trust_proxy_headers,
            session_secret,
            cookie_secure,
            public_base_url,
            discord_oauth,
            google_oauth,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_dotenv_lines() {
        let raw = "# comment\nPORT=9090\nALLOWED_ORIGINS=\"https://dev.c0mplex.site, http://localhost:5173\"\nEMPTY=\nINVALIDLINE\n";
        let parsed = parse_dotenv_lines(raw);
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0], ("PORT".to_string(), "9090".to_string()));
        assert_eq!(
            parsed[1],
            (
                "ALLOWED_ORIGINS".to_string(),
                "https://dev.c0mplex.site, http://localhost:5173".to_string()
            )
        );
    }

    #[test]
    fn test_parse_allowed_origins() {
        let origins = parse_allowed_origins("https://dev.c0mplex.site/, http://localhost:5173, , ftp://bad.example");
        assert_eq!(
            origins,
            vec![
                "https://dev.c0mplex.site".to_string(),
                "http://localhost:5173".to_string()
            ]
        );
    }

    #[test]
    fn test_default_plan_limits_values() {
        let limits = PlanLimits {
            max_upload_mb: 300,
            max_download_mb: 800,
            max_pro_download_mb: 1500,
            max_concurrent_jobs: 3,
            daily_free_jobs: Some(20),
            require_ad_after_limit: false,
        };
        assert_eq!(limits.max_upload_mb, 300);
        assert_eq!(limits.max_download_mb, 800);
        assert_eq!(limits.max_pro_download_mb, 1500);
        assert_eq!(limits.max_upload_bytes(), 300 * 1024 * 1024);
        assert_eq!(limits.max_concurrent_jobs, 3);
        assert_eq!(limits.daily_free_jobs, Some(20));
        let req_limits = limits_for_request(&limits, None, None);
        assert_eq!(req_limits.max_upload_mb, 300);
        assert_eq!(req_limits.max_download_mb, 800);
        assert_eq!(req_limits.max_pro_download_mb, 1500);
        assert!(!limits.require_ad_after_limit);
    }

    #[test]
    fn test_abs_dir_and_abs_bin() {
        let dir = abs_dir("bin");
        assert!(dir.is_absolute());
        assert_eq!(dir.file_name().and_then(|s| s.to_str()), Some("bin"));

        let bin = abs_bin("bin/gallery-dl");
        assert!(Path::new(&bin).is_absolute());
        assert_eq!(bin, abs_bin("bin/gallery-dl"));

        assert_eq!(abs_bin("yt-dlp"), "yt-dlp");
        assert_eq!(abs_bin("/usr/bin/ffmpeg"), "/usr/bin/ffmpeg");
    }
}
