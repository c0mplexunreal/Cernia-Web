use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::{Mutex, RwLock};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OAuthProvider {
    Discord,
    Google,
}

impl OAuthProvider {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Discord => "discord",
            Self::Google => "google",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountRecord {
    pub account_id: String,
    #[serde(default)]
    pub discord: Option<String>,
    #[serde(default)]
    pub google: Option<String>,
    pub display_name: String,
    pub created_at: DateTime<Utc>,
    pub last_login_at: DateTime<Utc>,
}

impl AccountRecord {
    fn provider_uid(&self, provider: OAuthProvider) -> Option<&str> {
        match provider {
            OAuthProvider::Discord => self.discord.as_deref(),
            OAuthProvider::Google => self.google.as_deref(),
        }
    }

    fn set_provider(&mut self, provider: OAuthProvider, uid: Option<String>) {
        match provider {
            OAuthProvider::Discord => self.discord = uid,
            OAuthProvider::Google => self.google = uid,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AccountsFile {
    #[serde(default)]
    pub accounts: BTreeMap<String, AccountRecord>,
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
        Ok(()) => tracing::warn!("Moved corrupt accounts file to {}", backup.display()),
        Err(e) => tracing::warn!(
            "Could not move corrupt accounts file {}; writes will be refused: {e}",
            path.display()
        ),
    }
}

pub struct AccountsStore {
    path: PathBuf,
    inner: Arc<RwLock<AccountsFile>>,
    io_lock: Arc<Mutex<()>>,
}

impl AccountsStore {
    pub fn load_or_empty(path: PathBuf) -> Self {
        let data = match std::fs::read_to_string(&path) {
            Ok(raw) => match serde_json::from_str::<AccountsFile>(&raw) {
                Ok(file) => file,
                Err(e) => {
                    tracing::warn!("Failed to parse accounts file {}: {e}", path.display());
                    quarantine_corrupt(&path);
                    AccountsFile::default()
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => AccountsFile::default(),
            Err(e) => {
                tracing::warn!("Failed to read accounts file {}: {e}", path.display());
                AccountsFile::default()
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
        let parsed: AccountsFile = match tokio::fs::read_to_string(&self.path).await {
            Ok(raw) => serde_json::from_str(&raw)
                .map_err(|e| format!("Failed to parse accounts file: {e}"))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => AccountsFile::default(),
            Err(e) => return Err(format!("Failed to read accounts file: {e}")),
        };
        let count = parsed.accounts.len();
        *guard = parsed;
        Ok(count)
    }

    async fn write_atomic(&self, data: &AccountsFile) -> Result<(), String> {
        let _io = self.io_lock.lock().await;
        if self.path.is_file() {
            let raw = tokio::fs::read_to_string(&self.path)
                .await
                .map_err(|e| format!("Failed to read accounts file: {e}"))?;
            if serde_json::from_str::<AccountsFile>(&raw).is_err() {
                return Err(format!(
                    "Accounts file {} is corrupt; refusing to overwrite it.",
                    self.path.display()
                ));
            }
        }
        if let Some(parent) = self.path.parent() {
            if !parent.as_os_str().is_empty() {
                tokio::fs::create_dir_all(parent)
                    .await
                    .map_err(|e| format!("Failed to create accounts directory: {e}"))?;
            }
        }
        let tmp = PathBuf::from(format!("{}.tmp", self.path.display()));
        let json = serde_json::to_string_pretty(data)
            .map_err(|e| format!("Failed to serialize accounts: {e}"))?;
        let write_result = async {
            let mut file = tokio::fs::File::create(&tmp)
                .await
                .map_err(|e| format!("Failed to write accounts temp file: {e}"))?;
            tokio::io::AsyncWriteExt::write_all(&mut file, json.as_bytes())
                .await
                .map_err(|e| format!("Failed to write accounts temp file: {e}"))?;
            file.sync_all()
                .await
                .map_err(|e| format!("Failed to sync accounts temp file: {e}"))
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
                return Err(format!("Failed to replace accounts file: {e}"));
            }
        }
        Ok(())
    }

    pub async fn get(&self, account_id: &str) -> Option<AccountRecord> {
        self.inner.read().await.accounts.get(account_id).cloned()
    }

    pub async fn list(&self) -> Vec<AccountRecord> {
        let mut accounts: Vec<AccountRecord> = self.inner.read().await.accounts.values().cloned().collect();
        accounts.sort_by(|a, b| b.last_login_at.cmp(&a.last_login_at));
        accounts
    }

    pub async fn find_by_provider(
        &self,
        provider: OAuthProvider,
        provider_uid: &str,
    ) -> Option<AccountRecord> {
        self.inner
            .read()
            .await
            .accounts
            .values()
            .find(|rec| rec.provider_uid(provider) == Some(provider_uid))
            .cloned()
    }

    pub async fn login_or_create(
        &self,
        provider: OAuthProvider,
        provider_uid: &str,
        display_name: &str,
    ) -> Result<AccountRecord, String> {
        let mut guard = self.inner.write().await;
        let now = Utc::now();
        if let Some(existing) = guard
            .accounts
            .values()
            .find(|rec| rec.provider_uid(provider) == Some(provider_uid))
            .cloned()
        {
            let mut rec = existing;
            if !display_name.trim().is_empty() {
                rec.display_name = display_name.to_string();
            }
            rec.last_login_at = now;
            let mut new_file = guard.clone();
            new_file.accounts.insert(rec.account_id.clone(), rec.clone());
            self.write_atomic(&new_file).await?;
            *guard = new_file;
            return Ok(rec);
        }

        let account_id = format!("acc_{}", &Uuid::new_v4().simple().to_string()[..16]);
        let mut rec = AccountRecord {
            account_id: account_id.clone(),
            discord: None,
            google: None,
            display_name: display_name.to_string(),
            created_at: now,
            last_login_at: now,
        };
        rec.set_provider(provider, Some(provider_uid.to_string()));
        let mut new_file = guard.clone();
        new_file.accounts.insert(account_id, rec.clone());
        self.write_atomic(&new_file).await?;
        *guard = new_file;
        Ok(rec)
    }

    pub async fn link_provider(
        &self,
        account_id: &str,
        provider: OAuthProvider,
        provider_uid: &str,
    ) -> Result<AccountRecord, String> {
        let mut guard = self.inner.write().await;
        let mut current = match guard.accounts.get(account_id) {
            Some(rec) => rec.clone(),
            None => return Err("Account not found.".to_string()),
        };
        if let Some(existing) = current.provider_uid(provider) {
            if existing == provider_uid {
                return Ok(current);
            }
            return Err("Please unlink the existing account first.".to_string());
        }
        if guard
            .accounts
            .values()
            .any(|other| other.account_id != account_id && other.provider_uid(provider) == Some(provider_uid))
        {
            return Err("This account is already linked to another Cernia account.".to_string());
        }
        current.set_provider(provider, Some(provider_uid.to_string()));
        current.last_login_at = Utc::now();
        let mut new_file = guard.clone();
        new_file.accounts.insert(account_id.to_string(), current.clone());
        self.write_atomic(&new_file).await?;
        *guard = new_file;
        Ok(current)
    }

    pub async fn unlink_provider(
        &self,
        account_id: &str,
        provider: OAuthProvider,
    ) -> Result<AccountRecord, String> {
        let mut guard = self.inner.write().await;
        let mut rec = match guard.accounts.get(account_id) {
            Some(rec) => rec.clone(),
            None => return Err("Account not found.".to_string()),
        };
        if rec.provider_uid(provider).is_none() {
            return Ok(rec);
        }
        let linked_count = usize::from(rec.discord.is_some()) + usize::from(rec.google.is_some());
        if linked_count <= 1 {
            return Err("Cannot unlink the only remaining sign-in method.".to_string());
        }
        rec.set_provider(provider, None);
        let mut new_file = guard.clone();
        new_file.accounts.insert(account_id.to_string(), rec.clone());
        self.write_atomic(&new_file).await?;
        *guard = new_file;
        Ok(rec)
    }

    pub async fn delete(&self, account_id: &str) -> Result<Option<AccountRecord>, String> {
        let mut guard = self.inner.write().await;
        let Some(removed) = guard.accounts.get(account_id).cloned() else {
            return Ok(None);
        };
        let mut new_file = guard.clone();
        new_file.accounts.remove(account_id);
        self.write_atomic(&new_file).await?;
        *guard = new_file;
        Ok(Some(removed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_store(name: &str) -> (AccountsStore, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "cernia_accounts_{name}_{}",
            Uuid::new_v4()
        ));
        let path = dir.join("accounts.json");
        (AccountsStore::load_or_empty(path.clone()), path)
    }

    #[tokio::test]
    async fn test_login_or_create_keeps_providers_separate() {
        let (store, _) = temp_store("login");
        let discord = store
            .login_or_create(OAuthProvider::Discord, "111", "Discord User")
            .await
            .unwrap();
        let google = store
            .login_or_create(OAuthProvider::Google, "222", "Google User")
            .await
            .unwrap();
        assert!(discord.account_id.starts_with("acc_"));
        assert_ne!(discord.account_id, google.account_id);
        assert_eq!(discord.discord.as_deref(), Some("111"));
        assert_eq!(google.google.as_deref(), Some("222"));
        assert_eq!(store.list().await.len(), 2);
    }

    #[tokio::test]
    async fn test_link_provider_takeover_and_second_provider_id() {
        let (store, _) = temp_store("link");
        let first = store
            .login_or_create(OAuthProvider::Discord, "111", "First")
            .await
            .unwrap();
        let second = store
            .login_or_create(OAuthProvider::Discord, "222", "Second")
            .await
            .unwrap();

        let linked = store
            .link_provider(&first.account_id, OAuthProvider::Google, "g1")
            .await
            .unwrap();
        assert_eq!(linked.google.as_deref(), Some("g1"));

        let err = store
            .link_provider(&second.account_id, OAuthProvider::Google, "g1")
            .await
            .unwrap_err();
        assert_eq!(err, "This account is already linked to another Cernia account.");

        let before = store.get(&first.account_id).await.unwrap();
        let same = store
            .link_provider(&first.account_id, OAuthProvider::Google, "g1")
            .await
            .unwrap();
        assert_eq!(same.google.as_deref(), Some("g1"));
        assert_eq!(same.last_login_at, before.last_login_at);

        let err = store
            .link_provider(&first.account_id, OAuthProvider::Google, "g2")
            .await
            .unwrap_err();
        assert_eq!(err, "Please unlink the existing account first.");
        assert_eq!(
            store.get(&first.account_id).await.unwrap().google.as_deref(),
            Some("g1")
        );
    }

    #[tokio::test]
    async fn test_unlink_provider_keeps_last_sign_in_method() {
        let (store, _) = temp_store("unlink");
        let acc = store
            .login_or_create(OAuthProvider::Discord, "111", "User")
            .await
            .unwrap();
        store
            .link_provider(&acc.account_id, OAuthProvider::Google, "g1")
            .await
            .unwrap();

        let after_google = store
            .unlink_provider(&acc.account_id, OAuthProvider::Google)
            .await
            .unwrap();
        assert!(after_google.google.is_none());
        assert!(after_google.discord.is_some());

        let err = store
            .unlink_provider(&acc.account_id, OAuthProvider::Discord)
            .await
            .unwrap_err();
        assert_eq!(err, "Cannot unlink the only remaining sign-in method.");
    }

    #[tokio::test]
    async fn test_corrupt_file_is_quarantined_not_overwritten() {
        let (_store, path) = temp_store("corrupt");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "{not json").unwrap();

        let reloaded = AccountsStore::load_or_empty(path.clone());
        assert!(reloaded.list().await.is_empty());
        assert!(!path.exists());
        let corrupt = PathBuf::from(format!("{}.corrupt", path.display()));
        assert_eq!(fs::read_to_string(&corrupt).unwrap(), "{not json");

        let acc = reloaded
            .login_or_create(OAuthProvider::Discord, "111", "Fresh")
            .await
            .unwrap();
        assert!(acc.account_id.starts_with("acc_"));
        assert_eq!(fs::read_to_string(&corrupt).unwrap(), "{not json");

        fs::remove_file(&path).unwrap();
        fs::write(&path, "{broken").unwrap();
        let res = reloaded.reload().await;
        assert!(res.is_err());
        assert_eq!(reloaded.list().await.len(), 1);
        assert_eq!(fs::read_to_string(&path).unwrap(), "{broken");
    }

    #[tokio::test]
    async fn test_delete_returns_removed_account() {
        let (store, _) = temp_store("delete");
        let acc = store
            .login_or_create(OAuthProvider::Discord, "111", "User")
            .await
            .unwrap();
        let removed = store.delete(&acc.account_id).await.unwrap();
        assert_eq!(removed.map(|r| r.account_id), Some(acc.account_id.clone()));
        assert!(store.delete(&acc.account_id).await.unwrap().is_none());
    }
}
