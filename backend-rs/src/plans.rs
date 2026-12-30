use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::{Mutex, RwLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlanTier {
    Free,
    Donation,
    Premium,
    Developer,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct TierLimits {
    pub daily_downloads: u32,
    pub daily_process: u32,
    pub max_upload_mb: u64,
    pub label: &'static str,
}

impl PlanTier {
    pub fn limits(self) -> TierLimits {
        match self {
            PlanTier::Free => TierLimits {
                daily_downloads: 10,
                daily_process: 5,
                max_upload_mb: 100,
                label: "Free Plan",
            },
            PlanTier::Donation => TierLimits {
                daily_downloads: 25,
                daily_process: 10,
                max_upload_mb: 300,
                label: "Donation Plan",
            },
            PlanTier::Premium => TierLimits {
                daily_downloads: 100,
                daily_process: 50,
                max_upload_mb: 800,
                label: "Pro Plan",
            },
            PlanTier::Developer => TierLimits {
                daily_downloads: 9999,
                daily_process: 9999,
                max_upload_mb: 15_360,
                label: "Developer Plan",
            },
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlanEntry {
    pub tier: PlanTier,
    pub expires_at: Option<DateTime<Utc>>,
    pub note: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_hash: Option<String>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PlanView {
    pub id: String,
    pub tier: PlanTier,
    pub expires_at: Option<DateTime<Utc>>,
    pub note: String,
    pub updated_at: DateTime<Utc>,
}

impl PlanView {
    fn from_entry(id: &str, e: &PlanEntry) -> Self {
        Self {
            id: id.to_string(),
            tier: e.tier,
            expires_at: e.expires_at,
            note: e.note.clone(),
            updated_at: e.updated_at,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PlansFile {
    #[serde(default)]
    pub plans: BTreeMap<String, PlanEntry>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpsertPlanReq {
    pub tier: PlanTier,
    pub days: Option<i64>,
    pub add_days: Option<i64>,
    pub permanent: Option<bool>,
    pub note: Option<String>,
}

fn not_expired(entry: &PlanEntry, now: DateTime<Utc>) -> bool {
    entry.expires_at.is_none_or(|t| t > now)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaymentGrantInput {
    pub incoming_tier: PlanTier,
    pub incoming_days: i64,
    pub transfer_amount_vnd: u64,
    pub pro_min_vnd: u64,
    pub pro_duration_days: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaymentGrantOutcome {
    pub final_tier: PlanTier,
    pub final_expires_at: Option<DateTime<Utc>>,
    pub added_seconds: i64,
    pub unchanged: bool,
}

pub fn compute_payment_grant(
    existing: Option<&PlanEntry>,
    input: PaymentGrantInput,
    now: DateTime<Utc>,
) -> PaymentGrantOutcome {
    if let Some(e) = existing {
        let is_active = not_expired(e, now);
        if e.tier == PlanTier::Developer && is_active {
            return PaymentGrantOutcome {
                final_tier: PlanTier::Developer,
                final_expires_at: e.expires_at,
                added_seconds: 0,
                unchanged: true,
            };
        }
        if e.tier != PlanTier::Free && e.expires_at.is_none() {
            return PaymentGrantOutcome {
                final_tier: e.tier,
                final_expires_at: None,
                added_seconds: 0,
                unchanged: true,
            };
        }
    }

    let incoming_secs: i64 = input.incoming_days.max(0).saturating_mul(86_400);
    let Some(active) = existing.filter(|e| e.tier != PlanTier::Free && not_expired(e, now)) else {
        return PaymentGrantOutcome {
            final_tier: input.incoming_tier,
            final_expires_at: Some(now + Duration::seconds(incoming_secs)),
            added_seconds: incoming_secs,
            unchanged: false,
        };
    };
    let Some(current_exp) = active.expires_at else {
        return PaymentGrantOutcome {
            final_tier: active.tier,
            final_expires_at: None,
            added_seconds: 0,
            unchanged: true,
        };
    };

    if active.tier == input.incoming_tier {
        return PaymentGrantOutcome {
            final_tier: active.tier,
            final_expires_at: Some(current_exp + Duration::seconds(incoming_secs)),
            added_seconds: incoming_secs,
            unchanged: false,
        };
    }

    if active.tier == PlanTier::Premium && input.incoming_tier == PlanTier::Donation {
        let pro_duration_secs: u128 =
            (input.pro_duration_days.max(0) as u128).saturating_mul(86_400u128);
        let extra_secs_u128: u128 = if input.pro_min_vnd == 0 {
            0
        } else {
            (input.transfer_amount_vnd as u128)
                .saturating_mul(pro_duration_secs)
                / (input.pro_min_vnd as u128)
        };
        let extra_secs: i64 = extra_secs_u128.min(i64::MAX as u128) as i64;
        return PaymentGrantOutcome {
            final_tier: PlanTier::Premium,
            final_expires_at: Some(current_exp + Duration::seconds(extra_secs)),
            added_seconds: extra_secs,
            unchanged: false,
        };
    }

    PaymentGrantOutcome {
        final_tier: input.incoming_tier,
        final_expires_at: Some(now + Duration::seconds(incoming_secs)),
        added_seconds: incoming_secs,
        unchanged: false,
    }
}

pub struct PlansStore {
    path: PathBuf,
    inner: Arc<RwLock<PlansFile>>,
    io_lock: Arc<Mutex<()>>,
}

impl PlansStore {
    pub fn validate_id(id: &str) -> bool {
        !id.is_empty()
            && id.len() <= 128
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b':' | b'.' | b'-'))
    }

    pub fn load_or_empty(path: PathBuf) -> Self {
        let data = match std::fs::read_to_string(&path) {
            Ok(raw) => match serde_json::from_str::<PlansFile>(&raw) {
                Ok(file) => file,
                Err(e) => {
                    tracing::warn!("Failed to parse plans file {}: {e}", path.display());
                    PlansFile::default()
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => PlansFile::default(),
            Err(e) => {
                tracing::warn!("Failed to read plans file {}: {e}", path.display());
                PlansFile::default()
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
        let raw = tokio::fs::read_to_string(&self.path)
            .await
            .map_err(|e| format!("Failed to read plans file: {e}"))?;
        let parsed: PlansFile =
            serde_json::from_str(&raw).map_err(|e| format!("Failed to parse plans file: {e}"))?;
        let count = parsed.plans.len();
        *guard = parsed;
        Ok(count)
    }

    async fn write_atomic(&self, data: &PlansFile) -> Result<(), String> {
        let _io = self.io_lock.lock().await;
        if let Some(parent) = self.path.parent() {
            if !parent.as_os_str().is_empty() {
                tokio::fs::create_dir_all(parent)
                    .await
                    .map_err(|e| format!("Failed to create plans directory: {e}"))?;
            }
        }
        let tmp = PathBuf::from(format!("{}.tmp", self.path.display()));
        let json = serde_json::to_string_pretty(data)
            .map_err(|e| format!("Failed to serialize plans: {e}"))?;
        let write_result = async {
            let mut file = tokio::fs::File::create(&tmp)
                .await
                .map_err(|e| format!("Failed to write plans temp file: {e}"))?;
            tokio::io::AsyncWriteExt::write_all(&mut file, json.as_bytes())
                .await
                .map_err(|e| format!("Failed to write plans temp file: {e}"))?;
            file.sync_all()
                .await
                .map_err(|e| format!("Failed to sync plans temp file: {e}"))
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
                return Err(format!("Failed to replace plans file: {e}"));
            }
        }
        Ok(())
    }

    pub async fn list(&self) -> Vec<PlanView> {
        let file = self.inner.read().await;
        file.plans
            .iter()
            .map(|(id, entry)| PlanView::from_entry(id, entry))
            .collect()
    }

    pub async fn resolve_tier(&self, uid: &str) -> PlanTier {
        let file = self.inner.read().await;
        let now = Utc::now();
        file.plans
            .get(uid)
            .filter(|e| not_expired(e, now))
            .map(|e| e.tier)
            .unwrap_or(PlanTier::Free)
    }

    pub async fn get_entry(&self, id: &str) -> Option<PlanView> {
        self.inner
            .read()
            .await
            .plans
            .get(id)
            .map(|entry| PlanView::from_entry(id, entry))
    }

    pub async fn upsert(&self, id: &str, req: UpsertPlanReq) -> Result<PlanView, String> {
        if id.starts_with("key:") {
            return Err("Access keys are no longer supported.".to_string());
        }
        if !Self::validate_id(id) {
            return Err("Invalid plan id.".to_string());
        }
        let mut guard = self.inner.write().await;
        let now = Utc::now();
        let existing = guard.plans.get(id).cloned();
        let mut new_file = guard.clone();

        let expires_at = if req.permanent == Some(true) {
            None
        } else if let Some(add) = req.add_days.filter(|d| *d > 0) {
            match &existing {
                Some(e) if e.expires_at.is_none() => None,
                Some(e) => Some(
                    e.expires_at.filter(|t| *t > now).unwrap_or(now) + Duration::days(add),
                ),
                None => Some(now + Duration::days(add)),
            }
        } else if let Some(days) = req.days.filter(|d| *d > 0) {
            Some(now + Duration::days(days))
        } else if let Some(e) = &existing {
            e.expires_at
        } else {
            None
        };

        let note = req
            .note
            .clone()
            .or_else(|| existing.as_ref().map(|e| e.note.clone()))
            .unwrap_or_default();

        let entry = PlanEntry {
            tier: req.tier,
            expires_at,
            note,
            key_hash: None,
            updated_at: now,
        };
        new_file.plans.insert(id.to_string(), entry.clone());
        self.write_atomic(&new_file).await?;
        *guard = new_file;
        Ok(PlanView::from_entry(id, &entry))
    }

    pub async fn apply_payment_grant(
        &self,
        id: &str,
        input: PaymentGrantInput,
        note: String,
    ) -> Result<(PlanView, PaymentGrantOutcome), String> {
        if id.starts_with("key:") {
            return Err("Access keys are no longer supported.".to_string());
        }
        if !Self::validate_id(id) {
            return Err("Invalid plan id.".to_string());
        }
        let mut guard = self.inner.write().await;
        let now = Utc::now();
        let existing = guard.plans.get(id).cloned();
        let outcome = compute_payment_grant(existing.as_ref(), input, now);
        if outcome.unchanged {
            if let Some(entry) = existing {
                return Ok((PlanView::from_entry(id, &entry), outcome));
            }
        }
        let entry = PlanEntry {
            tier: outcome.final_tier,
            expires_at: outcome.final_expires_at,
            note,
            key_hash: None,
            updated_at: now,
        };
        let mut new_file = guard.clone();
        new_file.plans.insert(id.to_string(), entry.clone());
        self.write_atomic(&new_file).await?;
        *guard = new_file;
        Ok((PlanView::from_entry(id, &entry), outcome))
    }

    pub async fn delete(&self, id: &str) -> Result<bool, String> {
        if !Self::validate_id(id) {
            return Err("Invalid plan id.".to_string());
        }
        let mut guard = self.inner.write().await;
        if !guard.plans.contains_key(id) {
            return Ok(false);
        }
        let mut new_file = guard.clone();
        new_file.plans.remove(id);
        self.write_atomic(&new_file).await?;
        *guard = new_file;
        Ok(true)
    }

    pub async fn migrate_key(&self, from_id: &str, to_id: &str) -> Result<bool, String> {
        if from_id == to_id || !Self::validate_id(from_id) || !Self::validate_id(to_id) {
            return Ok(false);
        }
        let mut guard = self.inner.write().await;
        let now = Utc::now();
        let Some(from) = guard.plans.get(from_id).cloned() else {
            return Ok(false);
        };
        if let Some(existing_to) = guard.plans.get(to_id) {
            let replaceable = existing_to.tier == PlanTier::Free
                && existing_to.expires_at.is_some_and(|t| t <= now);
            if !replaceable {
                return Ok(false);
            }
        }
        let mut new_file = guard.clone();
        new_file.plans.remove(from_id);
        new_file.plans.insert(to_id.to_string(), from);
        self.write_atomic(&new_file).await?;
        *guard = new_file;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn req(tier: PlanTier) -> UpsertPlanReq {
        UpsertPlanReq {
            tier,
            days: None,
            add_days: None,
            permanent: None,
            note: None,
        }
    }

    fn temp_store(name: &str) -> (PlansStore, PathBuf) {
        let dir = std::env::temp_dir().join(format!("cernia_plans_{name}_{}", uuid::Uuid::new_v4()));
        let path = dir.join("plans.json");
        (PlansStore::load_or_empty(path.clone()), path)
    }

    #[tokio::test]
    async fn test_plans_validate_id_and_corrupt_reload_safe() {
        assert!(!PlansStore::validate_id("../etc"));
        assert!(!PlansStore::validate_id("id co space"));
        assert!(!PlansStore::validate_id(""));
        assert!(PlansStore::validate_id("discord:123"));
        assert!(PlansStore::validate_id("key_vip-1.0"));

        let (store, path) = temp_store("corrupt");
        let view = store
            .upsert("discord:1", req(PlanTier::Donation))
            .await
            .unwrap();
        assert_eq!(view.id, "discord:1");

        fs::write(&path, "{not json").unwrap();
        let loaded = PlansStore::load_or_empty(path.clone());
        assert!(loaded.list().await.is_empty());
        assert_eq!(fs::read_to_string(&path).unwrap(), "{not json");

        let res = store.reload().await;
        assert!(res.is_err());
        assert_eq!(store.resolve_tier("discord:1").await, PlanTier::Donation);
        assert_eq!(fs::read_to_string(&path).unwrap(), "{not json");
    }

    #[tokio::test]
    async fn test_plans_add_days_preserves_permanent() {
        let (store, _) = temp_store("add_days");

        let mut r = req(PlanTier::Developer);
        r.permanent = Some(true);
        store.upsert("discord:perm", r).await.unwrap();

        let mut add = req(PlanTier::Developer);
        add.add_days = Some(30);
        let view = store.upsert("discord:perm", add.clone()).await.unwrap();
        assert!(view.expires_at.is_none());

        let before = Utc::now();
        let view = store
            .upsert(
                "discord:temp",
                UpsertPlanReq {
                    days: Some(10),
                    ..req(PlanTier::Donation)
                },
            )
            .await
            .unwrap();
        let first_exp = view.expires_at.unwrap();
        assert!(first_exp > before + Duration::days(9));

        let view = store.upsert("discord:temp", add.clone()).await.unwrap();
        assert_eq!(view.expires_at.unwrap(), first_exp + Duration::days(30));

        {
            let mut guard = store.inner.write().await;
            guard.plans.get_mut("discord:temp").unwrap().expires_at =
                Some(Utc::now() - Duration::days(5));
        }
        let view = store.upsert("discord:temp", add).await.unwrap();
        let now = Utc::now();
        let exp = view.expires_at.unwrap();
        assert!(exp > now + Duration::days(29));
        assert!(exp <= now + Duration::days(31));
    }

    #[tokio::test]
    async fn test_plans_access_keys_rejected_and_migrate_key() {
        let (store, _) = temp_store("migrate");
        let err = store
            .upsert(
                "key:vip1",
                UpsertPlanReq {
                    days: Some(30),
                    note: Some("VIP".into()),
                    ..req(PlanTier::Premium)
                },
            )
            .await
            .unwrap_err();
        assert_eq!(err, "Access keys are no longer supported.");

        store
            .upsert(
                "discord:123",
                UpsertPlanReq {
                    days: Some(10),
                    note: Some("Legacy".into()),
                    ..req(PlanTier::Donation)
                },
            )
            .await
            .unwrap();
        assert!(store.migrate_key("discord:123", "acc_abc").await.unwrap());
        assert_eq!(store.resolve_tier("discord:123").await, PlanTier::Free);
        assert_eq!(store.resolve_tier("acc_abc").await, PlanTier::Donation);
        assert_eq!(
            store.get_entry("acc_abc").await.unwrap().note,
            "Legacy".to_string()
        );
        assert!(store.get_entry("discord:123").await.is_none());

        store
            .upsert("discord:456", req(PlanTier::Premium))
            .await
            .unwrap();
        store
            .upsert("acc_existing", req(PlanTier::Developer))
            .await
            .unwrap();
        assert!(!store.migrate_key("discord:456", "acc_existing").await.unwrap());
        assert_eq!(
            store.resolve_tier("acc_existing").await,
            PlanTier::Developer
        );
    }

    #[test]
    fn test_compute_payment_grant_all_cases() {
        let now = Utc::now();
        let mk_entry = |tier: PlanTier, expires_at: Option<DateTime<Utc>>| PlanEntry {
            tier,
            expires_at,
            note: "existing".into(),
            key_hash: None,
            updated_at: now,
        };
        let pro_input = PaymentGrantInput {
            incoming_tier: PlanTier::Premium,
            incoming_days: 30,
            transfer_amount_vnd: 39_000,
            pro_min_vnd: 39_000,
            pro_duration_days: 30,
        };
        let donate_input = PaymentGrantInput {
            incoming_tier: PlanTier::Donation,
            incoming_days: 15,
            transfer_amount_vnd: 10_000,
            pro_min_vnd: 39_000,
            pro_duration_days: 30,
        };

        let cur_pro = now + Duration::days(10);
        let e = mk_entry(PlanTier::Premium, Some(cur_pro));
        let out = compute_payment_grant(Some(&e), pro_input, now);
        assert_eq!(out.final_tier, PlanTier::Premium);
        assert_eq!(out.final_expires_at, Some(cur_pro + Duration::days(30)));
        assert_eq!(out.added_seconds, 30 * 86_400);
        assert!(!out.unchanged);

        let exp_pro = now - Duration::days(2);
        let e = mk_entry(PlanTier::Premium, Some(exp_pro));
        let out = compute_payment_grant(Some(&e), pro_input, now);
        assert_eq!(out.final_tier, PlanTier::Premium);
        assert_eq!(out.final_expires_at, Some(now + Duration::days(30)));
        assert_eq!(out.added_seconds, 30 * 86_400);
        assert!(!out.unchanged);

        let e = mk_entry(PlanTier::Premium, Some(cur_pro));
        let out = compute_payment_grant(Some(&e), donate_input, now);
        assert_eq!(out.final_tier, PlanTier::Premium);
        assert_eq!(out.added_seconds, 664_615);
        assert_eq!(out.final_expires_at, Some(cur_pro + Duration::seconds(664_615)));
        assert!(!out.unchanged);

        let mut zero_min = donate_input;
        zero_min.pro_min_vnd = 0;
        let out = compute_payment_grant(Some(&e), zero_min, now);
        assert_eq!(out.final_tier, PlanTier::Premium);
        assert_eq!(out.added_seconds, 0);
        assert_eq!(out.final_expires_at, Some(cur_pro));

        let cur_don = now + Duration::days(5);
        let e = mk_entry(PlanTier::Donation, Some(cur_don));
        let out = compute_payment_grant(Some(&e), donate_input, now);
        assert_eq!(out.final_tier, PlanTier::Donation);
        assert_eq!(out.final_expires_at, Some(cur_don + Duration::days(15)));
        assert_eq!(out.added_seconds, 15 * 86_400);
        assert!(!out.unchanged);

        let e = mk_entry(PlanTier::Donation, Some(cur_don));
        let out = compute_payment_grant(Some(&e), pro_input, now);
        assert_eq!(out.final_tier, PlanTier::Premium);
        assert_eq!(out.final_expires_at, Some(now + Duration::days(30)));
        assert_eq!(out.added_seconds, 30 * 86_400);
        assert!(!out.unchanged);

        for dev_exp in [None, Some(now + Duration::days(20))] {
            let e = mk_entry(PlanTier::Developer, dev_exp);
            for inp in [donate_input, pro_input] {
                let out = compute_payment_grant(Some(&e), inp, now);
                assert_eq!(out.final_tier, PlanTier::Developer);
                assert_eq!(out.final_expires_at, dev_exp);
                assert_eq!(out.added_seconds, 0);
                assert!(out.unchanged);
            }
        }

        let e = mk_entry(PlanTier::Premium, None);
        for inp in [donate_input, pro_input] {
            let out = compute_payment_grant(Some(&e), inp, now);
            assert_eq!(out.final_tier, PlanTier::Premium);
            assert_eq!(out.final_expires_at, None);
            assert_eq!(out.added_seconds, 0);
            assert!(out.unchanged);
        }

        let e = mk_entry(PlanTier::Free, None);
        let out = compute_payment_grant(Some(&e), donate_input, now);
        assert_eq!(out.final_tier, PlanTier::Donation);
        assert_eq!(out.final_expires_at, Some(now + Duration::days(15)));
        assert!(!out.unchanged);
    }
}
