use std::fs;
use std::path::PathBuf;

use tracing::{info, warn};

const SERVICE_NAME: &str = "com.aria01.player";
const ACCOUNT_NAME: &str = "netease_cookie";

#[derive(Clone)]
pub struct AuthStore;

impl AuthStore {
    pub fn new(app_data_dir: PathBuf) -> Self {
        // Remove any legacy insecure fallback file from older versions
        let legacy_path = app_data_dir.join("credentials.enc");
        if legacy_path.exists() {
            if let Err(err) = fs::remove_file(&legacy_path) {
                warn!("Failed to remove legacy credentials file: {err}");
            } else {
                info!("Removed legacy credentials.enc file");
            }
        }
        Self
    }

    pub fn save_cookie(&self, cookie: &str) -> Result<(), String> {
        let entry = keyring::Entry::new(SERVICE_NAME, ACCOUNT_NAME)
            .map_err(|e| format!("无法初始化系统密钥链: {e}"))?;
        entry
            .set_password(cookie)
            .map_err(|e| format!("写入系统密钥链失败: {e}"))?;
        info!("Saved credentials in OS keychain");
        Ok(())
    }

    pub fn load_cookie(&self) -> Option<String> {
        let entry = match keyring::Entry::new(SERVICE_NAME, ACCOUNT_NAME) {
            Ok(e) => e,
            Err(err) => {
                warn!("OS keychain unavailable during load: {err}");
                return None;
            }
        };
        match entry.get_password() {
            Ok(secret) if !secret.trim().is_empty() => Some(secret),
            Ok(_) => None,
            Err(keyring::Error::NoEntry) => None,
            Err(err) => {
                warn!("Failed to read credentials from OS keychain: {err}");
                None
            }
        }
    }

    pub fn clear_cookie(&self) -> Result<(), String> {
        let entry = keyring::Entry::new(SERVICE_NAME, ACCOUNT_NAME)
            .map_err(|e| format!("无法初始化系统密钥链: {e}"))?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(format!("清除系统密钥链凭证失败: {err}")),
        }
    }
}
