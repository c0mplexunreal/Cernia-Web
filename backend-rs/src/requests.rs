use crate::plans::PlanTier;
use axum::http::{header, HeaderMap};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::{Mutex, RwLock};
use uuid::Uuid;

const DEFAULT_DONATION_DAYS: i64 = 15;
const DEFAULT_PRO_DAYS: i64 = 30;
const DEFAULT_NOTE_PREFIX: &str = "CERNIA";
const CURRENCY_DEFAULT: &str = "VND";

pub const ERR_REQUEST_NOT_FOUND: &str = "Request not found.";
pub const ERR_ALREADY_REVIEWED: &str = "Request has already been reviewed.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RequestStatus {
    Pending,
    Approved,
    Rejected,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlanRequestRecord {
    pub request_id: String,
    pub account_id: String,
    pub display_name: String,
    pub target_tier: PlanTier,
    pub transfer_code: String,
    pub amount_note: String,
    pub transfer_note: String,
    pub status: RequestStatus,
    pub created_at: DateTime<Utc>,
    pub reviewed_at: Option<DateTime<Utc>>,
    pub admin_note: String,
}

#[derive(Debug)]
pub enum RequestCreateError {
    InvalidTier,
    DuplicatePending,
    Io(String),
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PlanCatalogPayment {
    #[serde(default)]
    pub bank_name: String,
    #[serde(default)]
    pub account_number: String,
    #[serde(default)]
    pub account_holder: String,
    #[serde(default)]
    pub qr_image_url: String,
    #[serde(default)]
    pub note_prefix: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PlanCatalogTier {
    pub price_display: String,
    pub amount_vnd: u64,
    pub duration_days: i64,
    pub daily_downloads: u32,
    pub daily_process: u32,
    pub max_upload_mb: u64,
    pub max_download_mb: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct PlanCatalogTiers {
    pub donation: PlanCatalogTier,
    pub premium: PlanCatalogTier,
}

#[derive(Debug, Clone, Serialize)]
pub struct PlanCatalog {
    pub enabled: bool,
    pub currency: String,
    pub payment: PlanCatalogPayment,
    pub tiers: PlanCatalogTiers,
    pub transfer_code: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct CatalogTierFile {
    #[serde(default)]
    price_display: String,
    #[serde(default)]
    amount_vnd: u64,
    #[serde(default)]
    duration_days: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct CatalogTiersFile {
    #[serde(default)]
    donation: CatalogTierFile,
    #[serde(default)]
    premium: CatalogTierFile,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct CatalogFile {
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    currency: String,
    #[serde(default)]
    payment: PlanCatalogPayment,
    #[serde(default)]
    tiers: CatalogTiersFile,
}

fn normalize_note_prefix(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        DEFAULT_NOTE_PREFIX.to_string()
    } else {
        trimmed.to_string()
    }
}

fn default_days_for(tier: PlanTier) -> i64 {
    match tier {
        PlanTier::Donation => DEFAULT_DONATION_DAYS,
        _ => DEFAULT_PRO_DAYS,
    }
}

fn format_vnd(amount: u64) -> String {
    let s = amount.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3 + 3);
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push('.');
        }
        out.push(ch);
    }
    out.push('đ');
    out
}

fn merge_payment(mut file: PlanCatalogPayment, fallback: &PlanCatalogPayment) -> PlanCatalogPayment {
    if file.bank_name.trim().is_empty() {
        file.bank_name = fallback.bank_name.clone();
    }
    if file.account_number.trim().is_empty() {
        file.account_number = fallback.account_number.clone();
    }
    if file.account_holder.trim().is_empty() {
        file.account_holder = fallback.account_holder.clone();
    }
    if file.qr_image_url.trim().is_empty() {
        file.qr_image_url = fallback.qr_image_url.clone();
    }
    if file.note_prefix.trim().is_empty() {
        file.note_prefix = fallback.note_prefix.clone();
    }
    file
}

fn has_complete_bank_info(p: &PlanCatalogPayment) -> bool {
    !p.bank_name.trim().is_empty()
        && !p.account_number.trim().is_empty()
        && !p.account_holder.trim().is_empty()
}

fn catalog_tier_from_file(
    file: &CatalogTierFile,
    tier: PlanTier,
    free_dl_mb: u64,
    pro_dl_mb: u64,
    bank_ready: bool,
    default_amount_vnd: u64,
) -> PlanCatalogTier {
    let limits = tier.limits();
    let price = file.price_display.trim();
    let amount_vnd = if file.amount_vnd > 0 {
        file.amount_vnd
    } else {
        default_amount_vnd
    };
    PlanCatalogTier {
        price_display: if !price.is_empty() {
            price.to_string()
        } else if bank_ready && amount_vnd > 0 {
            format_vnd(amount_vnd)
        } else {
            "TBD".to_string()
        },
        amount_vnd,
        duration_days: if file.duration_days > 0 {
            file.duration_days
        } else {
            default_days_for(tier)
        },
        daily_downloads: limits.daily_downloads,
        daily_process: limits.daily_process,
        max_upload_mb: limits.max_upload_mb,
        max_download_mb: match tier {
            PlanTier::Donation => free_dl_mb,
            _ => pro_dl_mb,
        },
    }
}

fn account_tail_upper(account_id: &str) -> String {
    let chars: Vec<char> = account_id.chars().collect();
    let start = chars.len().saturating_sub(6);
    chars[start..].iter().collect::<String>().to_ascii_uppercase()
}

impl PlanCatalog {
    pub fn placeholder(free_dl_mb: u64, pro_dl_mb: u64) -> Self {
        let empty = CatalogTierFile::default();
        Self {
            enabled: false,
            currency: CURRENCY_DEFAULT.to_string(),
            payment: PlanCatalogPayment {
                note_prefix: DEFAULT_NOTE_PREFIX.to_string(),
                ..PlanCatalogPayment::default()
            },
            tiers: PlanCatalogTiers {
                donation: catalog_tier_from_file(
                    &empty,
                    PlanTier::Donation,
                    free_dl_mb,
                    pro_dl_mb,
                    false,
                    0,
                ),
                premium: catalog_tier_from_file(
                    &empty,
                    PlanTier::Premium,
                    free_dl_mb,
                    pro_dl_mb,
                    false,
                    0,
                ),
            },
            transfer_code: None,
        }
    }

    pub fn from_json(raw: &str, free_dl_mb: u64, pro_dl_mb: u64) -> Result<Self, String> {
        Self::from_json_with_fallback(
            raw,
            free_dl_mb,
            pro_dl_mb,
            &PlanCatalogPayment::default(),
            0,
            0,
        )
    }

    pub fn from_json_with_fallback(
        raw: &str,
        free_dl_mb: u64,
        pro_dl_mb: u64,
        env_payment: &PlanCatalogPayment,
        donation_min_vnd: u64,
        pro_min_vnd: u64,
    ) -> Result<Self, String> {
        let file: CatalogFile =
            serde_json::from_str(raw).map_err(|e| format!("Failed to parse plan catalog: {e}"))?;
        let currency = if file.currency.trim().is_empty() {
            CURRENCY_DEFAULT.to_string()
        } else {
            file.currency.trim().to_string()
        };
        let mut payment = merge_payment(file.payment, env_payment);
        payment.note_prefix = normalize_note_prefix(&payment.note_prefix);
        let bank_ready = has_complete_bank_info(&payment);
        Ok(Self {
            enabled: file.enabled && bank_ready,
            currency,
            payment,
            tiers: PlanCatalogTiers {
                donation: catalog_tier_from_file(
                    &file.tiers.donation,
                    PlanTier::Donation,
                    free_dl_mb,
                    pro_dl_mb,
                    bank_ready,
                    donation_min_vnd,
                ),
                premium: catalog_tier_from_file(
                    &file.tiers.premium,
                    PlanTier::Premium,
                    free_dl_mb,
                    pro_dl_mb,
                    bank_ready,
                    pro_min_vnd,
                ),
            },
            transfer_code: None,
        })
    }

    pub fn from_env_fallback(
        free_dl_mb: u64,
        pro_dl_mb: u64,
        env_payment: &PlanCatalogPayment,
        donation_min_vnd: u64,
        pro_min_vnd: u64,
    ) -> Self {
        let empty = CatalogTierFile::default();
        let mut payment = merge_payment(PlanCatalogPayment::default(), env_payment);
        payment.note_prefix = normalize_note_prefix(&payment.note_prefix);
        let bank_ready = has_complete_bank_info(&payment);
        Self {
            enabled: bank_ready,
            currency: CURRENCY_DEFAULT.to_string(),
            payment,
            tiers: PlanCatalogTiers {
                donation: catalog_tier_from_file(
                    &empty,
                    PlanTier::Donation,
                    free_dl_mb,
                    pro_dl_mb,
                    bank_ready,
                    donation_min_vnd,
                ),
                premium: catalog_tier_from_file(
                    &empty,
                    PlanTier::Premium,
                    free_dl_mb,
                    pro_dl_mb,
                    bank_ready,
                    pro_min_vnd,
                ),
            },
            transfer_code: None,
        }
    }

    pub fn transfer_code_for(&self, account_id: &str) -> String {
        format!(
            "{} {}",
            normalize_note_prefix(&self.payment.note_prefix),
            account_tail_upper(account_id)
        )
    }

    pub fn with_transfer_code(&self, account_id: Option<&str>) -> Self {
        let mut copy = self.clone();
        copy.transfer_code = account_id.map(|id| self.transfer_code_for(id));
        copy
    }

    pub fn days_for(&self, tier: PlanTier) -> i64 {
        let days = match tier {
            PlanTier::Donation => self.tiers.donation.duration_days,
            PlanTier::Premium => self.tiers.premium.duration_days,
            _ => default_days_for(tier),
        };
        if days > 0 {
            days
        } else {
            default_days_for(tier)
        }
    }
}

pub struct PlanCatalogStore {
    path: PathBuf,
    inner: Arc<RwLock<PlanCatalog>>,
    env_payment: PlanCatalogPayment,
    donation_min_vnd: u64,
    pro_min_vnd: u64,
}

impl PlanCatalogStore {
    pub fn load_or_placeholder(
        path: PathBuf,
        free_dl_mb: u64,
        pro_dl_mb: u64,
        env_payment: PlanCatalogPayment,
        donation_min_vnd: u64,
        pro_min_vnd: u64,
    ) -> Self {
        let catalog = match std::fs::read_to_string(&path) {
            Ok(raw) => match PlanCatalog::from_json_with_fallback(
                &raw,
                free_dl_mb,
                pro_dl_mb,
                &env_payment,
                donation_min_vnd,
                pro_min_vnd,
            ) {
                Ok(catalog) => catalog,
                Err(e) => {
                    tracing::warn!(
                        "Failed to parse plan catalog {}: {e}; using disabled placeholder",
                        path.display()
                    );
                    PlanCatalog::placeholder(free_dl_mb, pro_dl_mb)
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => PlanCatalog::from_env_fallback(
                free_dl_mb,
                pro_dl_mb,
                &env_payment,
                donation_min_vnd,
                pro_min_vnd,
            ),
            Err(e) => {
                tracing::warn!(
                    "Failed to read plan catalog {}: {e}; using disabled placeholder",
                    path.display()
                );
                PlanCatalog::placeholder(free_dl_mb, pro_dl_mb)
            }
        };
        Self {
            path,
            inner: Arc::new(RwLock::new(catalog)),
            env_payment,
            donation_min_vnd,
            pro_min_vnd,
        }
    }

    pub async fn reload(&self, free_dl_mb: u64, pro_dl_mb: u64) -> Result<bool, String> {
        match tokio::fs::read_to_string(&self.path).await {
            Ok(raw) => {
                let catalog = PlanCatalog::from_json_with_fallback(
                    &raw,
                    free_dl_mb,
                    pro_dl_mb,
                    &self.env_payment,
                    self.donation_min_vnd,
                    self.pro_min_vnd,
                )?;
                let enabled = catalog.enabled;
                *self.inner.write().await = catalog;
                Ok(enabled)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let catalog = PlanCatalog::from_env_fallback(
                    free_dl_mb,
                    pro_dl_mb,
                    &self.env_payment,
                    self.donation_min_vnd,
                    self.pro_min_vnd,
                );
                let enabled = catalog.enabled;
                *self.inner.write().await = catalog;
                Ok(enabled)
            }
            Err(e) => Err(format!("Failed to read plan catalog: {e}")),
        }
    }

    pub async fn get(&self) -> PlanCatalog {
        self.inner.read().await.clone()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct RequestsFile {
    #[serde(default)]
    requests: Vec<PlanRequestRecord>,
}

fn quarantine_corrupt(path: &Path) {
    let mut backup = PathBuf::from(format!("{}.corrupt", path.display()));
    if backup.exists() {
        backup = PathBuf::from(format!(
            "{}.{}.corrupt",
            path.display(),
            Utc::now().timestamp()
        ));
    }
    match std::fs::rename(path, &backup) {
        Ok(()) => tracing::warn!("Moved corrupt requests file to {}", backup.display()),
        Err(e) => tracing::warn!(
            "Could not move corrupt requests file {}; writes will be refused: {e}",
            path.display()
        ),
    }
}

pub struct RequestsStore {
    path: PathBuf,
    inner: Arc<RwLock<RequestsFile>>,
    io_lock: Arc<Mutex<()>>,
}

impl RequestsStore {
    pub fn load_or_empty(path: PathBuf) -> Self {
        let data = match std::fs::read_to_string(&path) {
            Ok(raw) => match serde_json::from_str::<RequestsFile>(&raw) {
                Ok(file) => file,
                Err(e) => {
                    tracing::warn!("Failed to parse requests file {}: {e}", path.display());
                    quarantine_corrupt(&path);
                    RequestsFile::default()
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => RequestsFile::default(),
            Err(e) => {
                tracing::warn!("Failed to read requests file {}: {e}", path.display());
                RequestsFile::default()
            }
        };
        Self {
            path,
            inner: Arc::new(RwLock::new(data)),
            io_lock: Arc::new(Mutex::new(())),
        }
    }

    pub async fn reload(&self) -> Result<usize, String> {
        let mut guard = self.inner.write().await;
        let parsed: RequestsFile = match tokio::fs::read_to_string(&self.path).await {
            Ok(raw) => serde_json::from_str(&raw)
                .map_err(|e| format!("Failed to parse requests file: {e}"))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => RequestsFile::default(),
            Err(e) => return Err(format!("Failed to read requests file: {e}")),
        };
        let count = parsed.requests.len();
        *guard = parsed;
        Ok(count)
    }

    async fn write_atomic(&self, data: &RequestsFile) -> Result<(), String> {
        let _io = self.io_lock.lock().await;
        if self.path.is_file() {
            let raw = tokio::fs::read_to_string(&self.path)
                .await
                .map_err(|e| format!("Failed to read requests file: {e}"))?;
            if serde_json::from_str::<RequestsFile>(&raw).is_err() {
                return Err(format!(
                    "Requests file {} is corrupt; refusing to overwrite it.",
                    self.path.display()
                ));
            }
        }
        if let Some(parent) = self.path.parent() {
            if !parent.as_os_str().is_empty() {
                tokio::fs::create_dir_all(parent)
                    .await
                    .map_err(|e| format!("Failed to create requests directory: {e}"))?;
            }
        }
        let tmp = PathBuf::from(format!("{}.tmp", self.path.display()));
        let json = serde_json::to_string_pretty(data)
            .map_err(|e| format!("Failed to serialize requests: {e}"))?;
        let write_result = async {
            let mut file = tokio::fs::File::create(&tmp)
                .await
                .map_err(|e| format!("Failed to write requests temp file: {e}"))?;
            tokio::io::AsyncWriteExt::write_all(&mut file, json.as_bytes())
                .await
                .map_err(|e| format!("Failed to write requests temp file: {e}"))?;
            file.sync_all()
                .await
                .map_err(|e| format!("Failed to sync requests temp file: {e}"))
        }
        .await;
        if let Err(e) = write_result {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(e);
        }
        if std::fs::rename(&tmp, &self.path).is_err() {
            if self.path.exists() {
                let _ = std::fs::remove_file(&self.path);
            }
            if let Err(e) = std::fs::rename(&tmp, &self.path) {
                let _ = std::fs::remove_file(&tmp);
                return Err(format!("Failed to replace requests file: {e}"));
            }
        }
        Ok(())
    }

    pub async fn get(&self, request_id: &str) -> Option<PlanRequestRecord> {
        self.inner
            .read()
            .await
            .requests
            .iter()
            .find(|r| r.request_id == request_id)
            .cloned()
    }

    pub async fn has_pending(&self, account_id: &str, target_tier: PlanTier) -> bool {
        self.inner.read().await.requests.iter().any(|r| {
            r.status == RequestStatus::Pending
                && r.account_id == account_id
                && r.target_tier == target_tier
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn create_pending(
        &self,
        account_id: &str,
        display_name: &str,
        target_tier: PlanTier,
        transfer_code: &str,
        amount_note: &str,
        transfer_note: &str,
    ) -> Result<PlanRequestRecord, RequestCreateError> {
        if !matches!(target_tier, PlanTier::Donation | PlanTier::Premium) {
            return Err(RequestCreateError::InvalidTier);
        }
        let mut guard = self.inner.write().await;
        if guard.requests.iter().any(|r| {
            r.status == RequestStatus::Pending
                && r.account_id == account_id
                && r.target_tier == target_tier
        }) {
            return Err(RequestCreateError::DuplicatePending);
        }
        let record = PlanRequestRecord {
            request_id: format!("req_{}", &Uuid::new_v4().simple().to_string()[..12]),
            account_id: account_id.to_string(),
            display_name: display_name.to_string(),
            target_tier,
            transfer_code: transfer_code.to_string(),
            amount_note: amount_note.to_string(),
            transfer_note: transfer_note.to_string(),
            status: RequestStatus::Pending,
            created_at: Utc::now(),
            reviewed_at: None,
            admin_note: String::new(),
        };
        let mut new_file = guard.clone();
        new_file.requests.push(record.clone());
        self.write_atomic(&new_file)
            .await
            .map_err(RequestCreateError::Io)?;
        *guard = new_file;
        Ok(record)
    }

    async fn mark_reviewed(
        &self,
        request_id: &str,
        status: RequestStatus,
        admin_note: &str,
    ) -> Result<PlanRequestRecord, String> {
        let mut guard = self.inner.write().await;
        let Some(existing) = guard
            .requests
            .iter()
            .find(|r| r.request_id == request_id)
            .cloned()
        else {
            return Err(ERR_REQUEST_NOT_FOUND.to_string());
        };
        if existing.status != RequestStatus::Pending {
            return Err(ERR_ALREADY_REVIEWED.to_string());
        }
        let mut updated = existing;
        updated.status = status;
        updated.reviewed_at = Some(Utc::now());
        updated.admin_note = admin_note.to_string();
        let mut new_file = guard.clone();
        for item in &mut new_file.requests {
            if item.request_id == request_id {
                *item = updated.clone();
            }
        }
        self.write_atomic(&new_file).await?;
        *guard = new_file;
        Ok(updated)
    }

    pub async fn mark_approved(
        &self,
        request_id: &str,
        admin_note: &str,
    ) -> Result<PlanRequestRecord, String> {
        self.mark_reviewed(request_id, RequestStatus::Approved, admin_note)
            .await
    }

    pub async fn mark_rejected(
        &self,
        request_id: &str,
        admin_note: &str,
    ) -> Result<PlanRequestRecord, String> {
        self.mark_reviewed(request_id, RequestStatus::Rejected, admin_note)
            .await
    }

    pub async fn list_all(&self) -> Vec<PlanRequestRecord> {
        let mut items = self.inner.read().await.requests.clone();
        items.sort_by(|a, b| {
            let a_pending = a.status == RequestStatus::Pending;
            let b_pending = b.status == RequestStatus::Pending;
            b_pending
                .cmp(&a_pending)
                .then_with(|| b.created_at.cmp(&a.created_at))
        });
        items
    }

    pub async fn list_by_account(&self, account_id: &str) -> Vec<PlanRequestRecord> {
        let mut items: Vec<PlanRequestRecord> = self
            .inner
            .read()
            .await
            .requests
            .iter()
            .filter(|r| r.account_id == account_id)
            .cloned()
            .collect();
        items.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        items.truncate(20);
        items
    }

    pub async fn approve_pending_for_account(
        &self,
        account_id: &str,
        tier: PlanTier,
        admin_note: &str,
    ) -> Result<Option<PlanRequestRecord>, String> {
        let mut guard = self.inner.write().await;
        let idx = guard.requests.iter().position(|r| {
            r.status == RequestStatus::Pending
                && r.account_id == account_id
                && r.target_tier == tier
        });
        let Some(idx) = idx else {
            return Ok(None);
        };
        let mut new_file = guard.clone();
        let rec = &mut new_file.requests[idx];
        rec.status = RequestStatus::Approved;
        rec.reviewed_at = Some(Utc::now());
        rec.admin_note = admin_note.to_string();
        let updated = rec.clone();
        self.write_atomic(&new_file).await?;
        *guard = new_file;
        Ok(Some(updated))
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct SepayWebhookPayload {
    #[serde(default)]
    pub id: Option<Value>,
    #[serde(default, alias = "referenceCode", alias = "reference_code")]
    pub reference_code: Option<String>,
    #[serde(default, alias = "transferType", alias = "transfer_type")]
    pub transfer_type: Option<String>,
    #[serde(default, alias = "transferAmount", alias = "transfer_amount")]
    pub transfer_amount: Option<Value>,
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
}

impl SepayWebhookPayload {
    pub fn tx_id(&self) -> Option<String> {
        match &self.id {
            Some(Value::Number(n)) => return Some(n.to_string()),
            Some(Value::String(s)) if !s.trim().is_empty() => return Some(s.trim().to_string()),
            _ => {}
        }
        self.reference_code
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    }

    pub fn is_incoming(&self) -> bool {
        self.transfer_type
            .as_deref()
            .map(str::trim)
            .is_some_and(|t| t.eq_ignore_ascii_case("in"))
    }

    pub fn amount_vnd(&self) -> Option<u64> {
        match self.transfer_amount.as_ref()? {
            Value::Number(n) => n.as_u64().or_else(|| {
                n.as_f64()
                    .filter(|v| v.is_finite() && *v >= 0.0)
                    .map(|v| v.floor() as u64)
            }),
            Value::String(s) => {
                let t = s.trim();
                t.parse::<u64>().ok().or_else(|| {
                    t.parse::<f64>()
                        .ok()
                        .filter(|v| v.is_finite() && *v >= 0.0)
                        .map(|v| v.floor() as u64)
                })
            }
            _ => None,
        }
    }

    pub fn combined_text(&self) -> String {
        let mut parts = Vec::with_capacity(3);
        for field in [&self.code, &self.content, &self.description] {
            if let Some(s) = field.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                parts.push(s);
            }
        }
        parts.join(" ")
    }
}

pub fn verify_payment_webhook_auth(headers: &HeaderMap, expected_secret: &str) -> bool {
    let Some(raw) = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    let Some((scheme, token)) = raw.trim().split_once(char::is_whitespace) else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("apikey") && !scheme.eq_ignore_ascii_case("bearer") {
        return false;
    }
    let token = token.trim();
    !token.is_empty() && crate::ops::constant_time_eq(token.as_bytes(), expected_secret.as_bytes())
}

pub fn extract_transfer_tail_codes(text: &str, note_prefix: &str) -> Vec<String> {
    let prefix = normalize_note_prefix(note_prefix).to_ascii_uppercase();
    let upper = text.to_ascii_uppercase();
    let bytes = upper.as_bytes();
    let p_bytes = prefix.as_bytes();
    if p_bytes.is_empty() || bytes.len() < p_bytes.len() + 6 {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos + p_bytes.len() <= bytes.len() {
        let Some(rel) = upper[pos..].find(&prefix) else {
            break;
        };
        let start = pos + rel;
        let preceded_by_alnum = start > 0 && bytes[start - 1].is_ascii_alphanumeric();
        let mut cursor = start + p_bytes.len();
        if !preceded_by_alnum {
            while cursor < bytes.len()
                && matches!(bytes[cursor], b' ' | b'-' | b'_' | b':' | b'.' | b'\t')
            {
                cursor += 1;
            }
            if cursor + 6 <= bytes.len() {
                let cand = &bytes[cursor..cursor + 6];
                if cand.iter().all(|b| b.is_ascii_hexdigit()) {
                    let tail = String::from_utf8_lossy(cand).into_owned();
                    if !out.contains(&tail) {
                        out.push(tail);
                    }
                }
            }
        }
        pos = start + p_bytes.len();
    }
    out
}

pub fn account_transfer_tail(account_id: &str) -> String {
    account_tail_upper(account_id)
}

fn compact_transfer_str(raw: &str) -> String {
    raw.trim()
        .chars()
        .filter(|c| !matches!(c, ' ' | '-' | '_' | '.' | ':' | '\t'))
        .collect::<String>()
        .to_ascii_uppercase()
}

pub fn matches_non_hex_account_tail(text: &str, note_prefix: &str, tail: &str) -> bool {
    let prefix = compact_transfer_str(note_prefix);
    let norm_tail = compact_transfer_str(tail);
    if prefix.is_empty() || norm_tail.is_empty() {
        return false;
    }
    compact_transfer_str(text).contains(&format!("{prefix}{norm_tail}"))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProcessedPaymentRecord {
    pub tx_id: String,
    pub account_id: String,
    pub tier: PlanTier,
    pub amount_vnd: u64,
    pub days_added: i64,
    pub processed_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct ProcessedPaymentsFile {
    #[serde(default)]
    transactions: BTreeMap<String, ProcessedPaymentRecord>,
}

pub struct PaymentTxGuard {
    tx_id: String,
    inflight: Arc<std::sync::Mutex<HashSet<String>>>,
}

impl Drop for PaymentTxGuard {
    fn drop(&mut self) {
        let mut set = self.inflight.lock().unwrap_or_else(|e| e.into_inner());
        set.remove(&self.tx_id);
    }
}

pub struct ProcessedPaymentsStore {
    path: PathBuf,
    inner: Arc<RwLock<ProcessedPaymentsFile>>,
    inflight: Arc<std::sync::Mutex<HashSet<String>>>,
    io_lock: Arc<Mutex<()>>,
}

impl ProcessedPaymentsStore {
    pub fn load_or_empty(path: PathBuf) -> Self {
        let data = match std::fs::read_to_string(&path) {
            Ok(raw) => match serde_json::from_str::<ProcessedPaymentsFile>(&raw) {
                Ok(file) => file,
                Err(e) => {
                    tracing::warn!(
                        "Failed to parse processed payments file {}: {e}",
                        path.display()
                    );
                    quarantine_corrupt(&path);
                    ProcessedPaymentsFile::default()
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => ProcessedPaymentsFile::default(),
            Err(e) => {
                tracing::warn!(
                    "Failed to read processed payments file {}: {e}",
                    path.display()
                );
                ProcessedPaymentsFile::default()
            }
        };
        Self {
            path,
            inner: Arc::new(RwLock::new(data)),
            inflight: Arc::new(std::sync::Mutex::new(HashSet::new())),
            io_lock: Arc::new(Mutex::new(())),
        }
    }

    pub async fn try_begin(&self, tx_id: &str) -> Option<PaymentTxGuard> {
        if self.inner.read().await.transactions.contains_key(tx_id) {
            return None;
        }
        {
            let mut inflight = self.inflight.lock().unwrap_or_else(|e| e.into_inner());
            if !inflight.insert(tx_id.to_string()) {
                return None;
            }
        }
        if self.inner.read().await.transactions.contains_key(tx_id) {
            let mut inflight = self.inflight.lock().unwrap_or_else(|e| e.into_inner());
            inflight.remove(tx_id);
            return None;
        }
        Some(PaymentTxGuard {
            tx_id: tx_id.to_string(),
            inflight: Arc::clone(&self.inflight),
        })
    }

    async fn write_atomic(&self, data: &ProcessedPaymentsFile) -> Result<(), String> {
        let _io = self.io_lock.lock().await;
        if let Some(parent) = self.path.parent() {
            if !parent.as_os_str().is_empty() {
                tokio::fs::create_dir_all(parent)
                    .await
                    .map_err(|e| format!("Failed to create processed payments directory: {e}"))?;
            }
        }
        let tmp = PathBuf::from(format!("{}.tmp", self.path.display()));
        let json = serde_json::to_string_pretty(data)
            .map_err(|e| format!("Failed to serialize processed payments: {e}"))?;
        let write_result = async {
            let mut file = tokio::fs::File::create(&tmp)
                .await
                .map_err(|e| format!("Failed to write processed payments temp file: {e}"))?;
            tokio::io::AsyncWriteExt::write_all(&mut file, json.as_bytes())
                .await
                .map_err(|e| format!("Failed to write processed payments temp file: {e}"))?;
            file.sync_all()
                .await
                .map_err(|e| format!("Failed to sync processed payments temp file: {e}"))
        }
        .await;
        if let Err(e) = write_result {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(e);
        }
        if std::fs::rename(&tmp, &self.path).is_err() {
            if self.path.exists() {
                let _ = std::fs::remove_file(&self.path);
            }
            if let Err(e) = std::fs::rename(&tmp, &self.path) {
                let _ = std::fs::remove_file(&tmp);
                return Err(format!("Failed to replace processed payments file: {e}"));
            }
        }
        Ok(())
    }

    pub async fn record(
        &self,
        _guard: PaymentTxGuard,
        record: ProcessedPaymentRecord,
    ) -> Result<(), String> {
        let mut guard = self.inner.write().await;
        let mut new_file = guard.clone();
        new_file.transactions.insert(record.tx_id.clone(), record);
        *guard = new_file.clone();
        self.write_atomic(&new_file).await
    }
}

fn tier_label(tier: PlanTier) -> &'static str {
    match tier {
        PlanTier::Free => "Free",
        PlanTier::Donation => "Donation",
        PlanTier::Premium => "Pro",
        PlanTier::Developer => "Developer",
    }
}

fn webhook_value(raw: &str) -> String {
    let clean = crate::report::neutralize_backticks(raw);
    if clean.is_empty() {
        "-".to_string()
    } else {
        clean
    }
}

pub fn build_request_webhook_payload(rec: &PlanRequestRecord) -> Value {
    json!({
        "allowed_mentions": { "parse": [] },
        "embeds": [{
            "title": "New Plan Request",
            "color": 0xf59e0b,
            "fields": [
                { "name": "Request", "value": webhook_value(&rec.request_id), "inline": true },
                { "name": "Tier", "value": tier_label(rec.target_tier), "inline": true },
                { "name": "Account", "value": webhook_value(&rec.account_id), "inline": true },
                { "name": "Name", "value": webhook_value(&rec.display_name), "inline": true },
                { "name": "Transfer Code", "value": webhook_value(&rec.transfer_code), "inline": true },
                { "name": "Amount", "value": webhook_value(&rec.amount_note), "inline": false },
                { "name": "Transfer Note", "value": webhook_value(&rec.transfer_note), "inline": false }
            ],
            "timestamp": rec.created_at.to_rfc3339()
        }]
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_store(name: &str) -> (RequestsStore, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "cernia_requests_{name}_{}",
            Uuid::new_v4()
        ));
        let path = dir.join("requests.json");
        (RequestsStore::load_or_empty(path.clone()), path)
    }

    #[tokio::test]
    async fn test_create_pending_duplicate_and_double_approve() {
        let (store, _) = temp_store("flow");
        let rec = store
            .create_pending(
                "acc_1",
                "User",
                PlanTier::Donation,
                "CERNIA 000001",
                "50k",
                "",
            )
            .await
            .unwrap();
        assert!(rec.request_id.starts_with("req_"));
        assert_eq!(rec.status, RequestStatus::Pending);
        assert!(rec.reviewed_at.is_none());

        let dup = store
            .create_pending(
                "acc_1",
                "User",
                PlanTier::Donation,
                "CERNIA 000001",
                "50k",
                "",
            )
            .await
            .unwrap_err();
        assert!(matches!(dup, RequestCreateError::DuplicatePending));

        let other_tier = store
            .create_pending(
                "acc_1",
                "User",
                PlanTier::Premium,
                "CERNIA 000001",
                "100k",
                "",
            )
            .await
            .unwrap();
        assert_eq!(other_tier.target_tier, PlanTier::Premium);

        let invalid = store
            .create_pending("acc_1", "User", PlanTier::Free, "CERNIA 000001", "1", "")
            .await
            .unwrap_err();
        assert!(matches!(invalid, RequestCreateError::InvalidTier));

        let approved = store.mark_approved(&rec.request_id, "verified").await.unwrap();
        assert_eq!(approved.status, RequestStatus::Approved);
        assert_eq!(approved.admin_note, "verified");
        assert!(approved.reviewed_at.is_some());

        let again = store.mark_approved(&rec.request_id, "again").await.unwrap_err();
        assert_eq!(again, ERR_ALREADY_REVIEWED);
        let reject_after = store.mark_rejected(&rec.request_id, "late").await.unwrap_err();
        assert_eq!(reject_after, ERR_ALREADY_REVIEWED);

        store
            .create_pending(
                "acc_1",
                "User",
                PlanTier::Donation,
                "CERNIA 000001",
                "50k",
                "",
            )
            .await
            .unwrap();

        let rejected = store
            .mark_rejected(&other_tier.request_id, "no transfer")
            .await
            .unwrap();
        assert_eq!(rejected.status, RequestStatus::Rejected);
        assert_eq!(rejected.admin_note, "no transfer");

        let all = store.list_all().await;
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].status, RequestStatus::Pending, "pending sorts first");
        let mine = store.list_by_account("acc_1").await;
        assert_eq!(mine.len(), 3);
        assert_eq!(store.list_by_account("someone_else").await.len(), 0);
    }

    #[tokio::test]
    async fn test_corrupt_requests_file_is_quarantined_and_not_overwritten() {
        let dir = std::env::temp_dir().join(format!(
            "cernia_requests_corrupt_{}",
            Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("requests.json");
        fs::write(&path, "{not json").unwrap();

        let store = RequestsStore::load_or_empty(path.clone());
        assert!(store.list_all().await.is_empty());
        let corrupt = PathBuf::from(format!("{}.corrupt", path.display()));
        assert_eq!(fs::read_to_string(&corrupt).unwrap(), "{not json");

        let rec = store
            .create_pending("acc_1", "User", PlanTier::Donation, "CERNIA 000001", "50k", "")
            .await
            .unwrap();
        assert_eq!(fs::read_to_string(&corrupt).unwrap(), "{not json");
        assert!(path.exists());

        fs::write(&path, "{broken").unwrap();
        assert!(store.reload().await.is_err());
        assert_eq!(store.list_all().await.len(), 1);

        let refused = store
            .create_pending("acc_2", "Other", PlanTier::Premium, "CERNIA 000002", "100k", "")
            .await;
        assert!(refused.is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "{broken");
        assert_eq!(store.get(&rec.request_id).await.unwrap().status, RequestStatus::Pending);
        assert_eq!(fs::read_to_string(&corrupt).unwrap(), "{not json");
    }

    #[test]
    fn test_catalog_placeholder_has_no_payment_data() {
        let catalog = PlanCatalog::placeholder(800, 1500);
        assert!(!catalog.enabled);
        assert!(catalog.payment.bank_name.is_empty());
        assert!(catalog.payment.account_number.is_empty());
        assert!(catalog.payment.account_holder.is_empty());
        assert!(catalog.payment.qr_image_url.is_empty());
        assert_eq!(catalog.payment.note_prefix, "CERNIA");
        assert_eq!(catalog.tiers.donation.price_display, "TBD");
        assert_eq!(catalog.tiers.donation.duration_days, 15);
        assert_eq!(catalog.tiers.premium.price_display, "TBD");
        assert_eq!(catalog.tiers.premium.duration_days, 30);
        assert_eq!(
            catalog.tiers.premium.daily_downloads,
            PlanTier::Premium.limits().daily_downloads
        );
        assert_eq!(catalog.tiers.donation.max_download_mb, 800);
        assert_eq!(catalog.tiers.premium.max_download_mb, 1500);
        assert!(catalog.transfer_code.is_none());
        assert_eq!(
            catalog.with_transfer_code(Some("acc_9f2a1b")).transfer_code.as_deref(),
            Some("CERNIA 9F2A1B")
        );
        assert!(catalog.with_transfer_code(None).transfer_code.is_none());
    }

    #[test]
    fn test_catalog_missing_or_nonpositive_duration_falls_back() {
        let raw = json!({
            "enabled": true,
            "tiers": {
                "donation": { "price_display": "Từ 10.000đ" },
                "premium": { "price_display": "39.000đ / tháng", "duration_days": 0 }
            }
        })
        .to_string();
        let catalog = PlanCatalog::from_json(&raw, 800, 1500).unwrap();
        assert_eq!(catalog.tiers.donation.duration_days, 15);
        assert_eq!(catalog.tiers.premium.duration_days, 30);
        assert_eq!(catalog.days_for(PlanTier::Donation), 15);
        assert_eq!(catalog.days_for(PlanTier::Premium), 30);
        assert_eq!(catalog.tiers.donation.max_download_mb, 800);
        assert_eq!(catalog.tiers.premium.max_download_mb, 1500);
    }

    #[test]
    fn test_webhook_payload_uses_pro_label() {
        let rec = PlanRequestRecord {
            request_id: "req_123456789abc".to_string(),
            account_id: "acc_1".to_string(),
            display_name: "User".to_string(),
            target_tier: PlanTier::Premium,
            transfer_code: "CERNIA 000001".to_string(),
            amount_note: "39.000đ".to_string(),
            transfer_note: "`note`".to_string(),
            status: RequestStatus::Pending,
            created_at: Utc::now(),
            reviewed_at: None,
            admin_note: String::new(),
        };
        let payload = build_request_webhook_payload(&rec);
        assert_eq!(payload["allowed_mentions"]["parse"], json!([]));
        let fields = payload["embeds"][0]["fields"].as_array().unwrap();
        let tier = fields.iter().find(|f| f["name"] == "Tier").unwrap();
        assert_eq!(tier["value"], "Pro");
        let note = fields
            .iter()
            .find(|f| f["name"] == "Transfer Note")
            .unwrap();
        assert_eq!(note["value"], "'note'");
    }

    #[tokio::test]
    async fn test_catalog_store_missing_parse_and_reload() {
        let dir = std::env::temp_dir().join(format!(
            "cernia_catalog_{}",
            Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("plan_catalog.json");

        let store = PlanCatalogStore::load_or_placeholder(
            path.clone(),
            800,
            1500,
            PlanCatalogPayment::default(),
            10_000,
            39_000,
        );
        assert!(!store.get().await.enabled);
        assert!(
            !store.reload(800, 1500).await.unwrap(),
            "missing file stays disabled"
        );

        fs::write(
            &path,
            serde_json::to_string(&json!({
                "enabled": true,
                "currency": "VND",
                "payment": {
                    "bank_name": "Test Bank",
                    "account_number": "123",
                    "account_holder": "Owner",
                    "qr_image_url": "",
                    "note_prefix": "CERNIA"
                },
                "tiers": {
                    "donation": { "price_display": "10k", "duration_days": 30 },
                    "premium": { "price_display": "20k", "duration_days": 60 }
                }
            }))
            .unwrap(),
        )
        .unwrap();
        assert!(store.reload(800, 1500).await.unwrap());
        let catalog = store.get().await;
        assert!(catalog.enabled);
        assert_eq!(catalog.tiers.donation.price_display, "10k");
        assert_eq!(catalog.days_for(PlanTier::Premium), 60);
        assert_eq!(catalog.days_for(PlanTier::Donation), 30);
        assert_eq!(catalog.tiers.donation.max_download_mb, 800);
        assert_eq!(catalog.tiers.premium.max_download_mb, 1500);

        fs::write(&path, "{broken").unwrap();
        assert!(store.reload(800, 1500).await.is_err());
        assert!(store.get().await.enabled, "parse failure keeps last known catalog");
    }

    #[tokio::test]
    async fn test_extract_transfer_tail_codes_and_processed_store() {
        assert_eq!(
            extract_transfer_tail_codes("MBVCB CERNIA 9f2a1b thanh toan", "CERNIA"),
            vec!["9F2A1B".to_string()]
        );
        assert_eq!(
            extract_transfer_tail_codes("CERNIA9F2A1BFT123", "CERNIA"),
            vec!["9F2A1B".to_string()]
        );
        assert_eq!(
            extract_transfer_tail_codes("CERNIA 9f2a1bMBVCB8899", "CERNIA"),
            vec!["9F2A1B".to_string()]
        );
        assert_eq!(
            extract_transfer_tail_codes("cernia-ab12cd", "CERNIA"),
            vec!["AB12CD".to_string()]
        );
        assert_eq!(
            extract_transfer_tail_codes("CT CERNIA-12AB34", "CERNIA"),
            vec!["12AB34".to_string()]
        );
        assert_eq!(
            extract_transfer_tail_codes("CERNIAABCDEF", "CERNIA"),
            vec!["ABCDEF".to_string()]
        );
        assert!(extract_transfer_tail_codes("chuyen tien an trua", "CERNIA").is_empty());
        assert!(extract_transfer_tail_codes("CERNIA ZZZZZZ", "CERNIA").is_empty());

        let dir = std::env::temp_dir().join(format!("cernia_sepay_store_{}", Uuid::new_v4()));
        let path = dir.join("sepay_processed.json");
        let store = ProcessedPaymentsStore::load_or_empty(path.clone());
        let guard = store.try_begin("tx1").await.expect("first acquire");
        assert!(store.try_begin("tx1").await.is_none(), "inflight blocks concurrent duplicate");
        store
            .record(
                guard,
                ProcessedPaymentRecord {
                    tx_id: "tx1".into(),
                    account_id: "acc_123456".into(),
                    tier: PlanTier::Premium,
                    amount_vnd: 39_000,
                    days_added: 30,
                    processed_at: Utc::now(),
                },
            )
            .await
            .unwrap();
        assert!(store.try_begin("tx1").await.is_none());

        let reloaded = ProcessedPaymentsStore::load_or_empty(path);
        assert!(reloaded.try_begin("tx1").await.is_none());
        assert!(reloaded.try_begin("tx2").await.is_some());
    }

    #[test]
    fn test_is_incoming_is_fail_closed() {
        let payload = |transfer_type: Option<&str>| SepayWebhookPayload {
            id: Some(json!(1)),
            reference_code: None,
            transfer_type: transfer_type.map(str::to_string),
            transfer_amount: None,
            content: None,
            code: None,
            description: None,
        };
        assert!(payload(Some("in")).is_incoming());
        assert!(payload(Some(" IN ")).is_incoming());
        assert!(!payload(None).is_incoming());
        assert!(!payload(Some("")).is_incoming());
        assert!(!payload(Some("   ")).is_incoming());
        assert!(!payload(Some("out")).is_incoming());
    }

    #[test]
    fn test_matches_non_hex_account_tail_normalizes_and_rejects_empty() {
        assert!(matches_non_hex_account_tail(
            "MBVCB cernia ab-12_cd thanh toan",
            "CERNIA",
            "AB_12.CD"
        ));
        assert!(!matches_non_hex_account_tail("CERNIA AB12CD", "", "AB12CD"));
        assert!(!matches_non_hex_account_tail("CERNIA AB12CD", "CERNIA", ""));
        assert!(!matches_non_hex_account_tail("CERNIA ZZZZZZ", "CERNIA", "AB12CD"));
    }

    #[tokio::test]
    async fn test_approve_pending_requires_matching_tier() {
        let (store, _) = temp_store("tier");
        let premium = store
            .create_pending(
                "acc_1",
                "User",
                PlanTier::Premium,
                "CERNIA 000001",
                "39.000đ",
                "",
            )
            .await
            .unwrap();

        let wrong_tier = store
            .approve_pending_for_account("acc_1", PlanTier::Donation, "wrong")
            .await
            .unwrap();
        assert!(wrong_tier.is_none());
        assert_eq!(
            store.get(&premium.request_id).await.unwrap().status,
            RequestStatus::Pending
        );

        let approved = store
            .approve_pending_for_account("acc_1", PlanTier::Premium, "right")
            .await
            .unwrap()
            .expect("matching pending request");
        assert_eq!(approved.request_id, premium.request_id);
        assert_eq!(approved.status, RequestStatus::Approved);
    }

    #[tokio::test]
    async fn test_catalog_env_fallback_and_bank_info_requirement() {
        let env_payment = PlanCatalogPayment {
            bank_name: "Env Bank".into(),
            account_number: "123456".into(),
            account_holder: "Env Owner".into(),
            qr_image_url: String::new(),
            note_prefix: String::new(),
        };
        let raw = json!({
            "enabled": true,
            "tiers": {
                "donation": {},
                "premium": {}
            }
        })
        .to_string();
        let catalog = PlanCatalog::from_json_with_fallback(
            &raw,
            800,
            1500,
            &env_payment,
            10_000,
            39_000,
        )
        .unwrap();
        assert!(catalog.enabled);
        assert_eq!(catalog.payment.bank_name, "Env Bank");
        assert_eq!(catalog.payment.account_number, "123456");
        assert_eq!(catalog.payment.account_holder, "Env Owner");
        assert_eq!(catalog.payment.note_prefix, "CERNIA");
        assert_eq!(catalog.tiers.donation.amount_vnd, 10_000);
        assert_eq!(catalog.tiers.donation.price_display, "10.000đ");
        assert_eq!(catalog.tiers.premium.amount_vnd, 39_000);
        assert_eq!(catalog.tiers.premium.price_display, "39.000đ");

        let raw_file = json!({
            "enabled": true,
            "payment": {
                "bank_name": "File Bank",
                "account_number": "",
                "account_holder": "File Owner"
            },
            "tiers": {
                "donation": { "price_display": "Từ 10.000đ", "amount_vnd": 12000 },
                "premium": { "price_display": "", "amount_vnd": 45000 }
            }
        })
        .to_string();
        let catalog = PlanCatalog::from_json_with_fallback(
            &raw_file,
            800,
            1500,
            &env_payment,
            10_000,
            39_000,
        )
        .unwrap();
        assert!(catalog.enabled);
        assert_eq!(catalog.payment.bank_name, "File Bank");
        assert_eq!(catalog.payment.account_number, "123456");
        assert_eq!(catalog.payment.account_holder, "File Owner");
        assert_eq!(catalog.tiers.donation.price_display, "Từ 10.000đ");
        assert_eq!(catalog.tiers.donation.amount_vnd, 12000);
        assert_eq!(catalog.tiers.premium.price_display, "45.000đ");
        assert_eq!(catalog.tiers.premium.amount_vnd, 45000);

        let incomplete = PlanCatalogPayment {
            account_holder: String::new(),
            ..env_payment.clone()
        };
        let catalog = PlanCatalog::from_json_with_fallback(
            &raw,
            800,
            1500,
            &incomplete,
            10_000,
            39_000,
        )
        .unwrap();
        assert!(!catalog.enabled);
        assert_eq!(catalog.tiers.donation.price_display, "TBD");
    }

    #[tokio::test]
    async fn test_catalog_store_env_fallback_when_file_missing() {
        let dir = std::env::temp_dir().join(format!("cernia_catalog_env_{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("plan_catalog.json");
        let env_payment = PlanCatalogPayment {
            bank_name: "Env Bank".into(),
            account_number: "123456".into(),
            account_holder: "Env Owner".into(),
            qr_image_url: String::new(),
            note_prefix: "CERNIA".into(),
        };
        let store = PlanCatalogStore::load_or_placeholder(
            path,
            800,
            1500,
            env_payment,
            10_000,
            39_000,
        );
        let catalog = store.get().await;
        assert!(catalog.enabled);
        assert_eq!(catalog.tiers.donation.price_display, "10.000đ");
        assert_eq!(catalog.tiers.premium.amount_vnd, 39_000);
        assert!(store.reload(800, 1500).await.unwrap());
    }
}
