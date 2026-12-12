use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use rand::RngCore;
use serde::{Deserialize, Serialize};
use tracing::warn;

pub const RUNTIME_FILENAME: &str = "mcp-bridge.json";

static RUNTIME_WRITE_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpRuntimeInfo {
    pub port: u16,
    pub token: String,
    pub pid: u32,
    pub version: String,
    pub started_at: u64,
}

pub fn generate_token() -> String {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    hex::encode(bytes)
}

pub fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn create_private_file(path: &Path) -> std::io::Result<fs::File> {
    let mut opts = OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path)
}

pub fn write_runtime_info_atomic(path: &Path, info: &McpRuntimeInfo) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建配置目录失败: {e}"))?;
    }
    let json = serde_json::to_string_pretty(info).map_err(|e| e.to_string())?;
    let seq = RUNTIME_WRITE_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!("json.{}.{}.tmp", std::process::id(), seq));
    let write_res = (|| -> Result<(), String> {
        let mut file = create_private_file(&tmp).map_err(|e| e.to_string())?;
        file.write_all(json.as_bytes()).map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        drop(file);
        fs::rename(&tmp, path).map_err(|e| e.to_string())
    })();
    if write_res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    write_res.map_err(|e| format!("写入 MCP 运行时信息失败: {e}"))
}

pub fn remove_runtime_file(path: &Path) {
    if path.exists() {
        if let Err(err) = fs::remove_file(path) {
            warn!("Failed removing MCP bridge runtime file: {err}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generate_token_has_256_bit_hex_entropy() {
        let a = generate_token();
        let b = generate_token();
        assert_eq!(a.len(), 64);
        assert_eq!(b.len(), 64);
        assert_ne!(a, b);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn runtime_info_roundtrips_atomically() {
        let dir = std::env::temp_dir().join(format!("aria01_mcp_test_{}", std::process::id()));
        let path = dir.join(RUNTIME_FILENAME);
        let info = McpRuntimeInfo {
            port: 55123,
            token: generate_token(),
            pid: std::process::id(),
            version: env!("CARGO_PKG_VERSION").into(),
            started_at: 1_700_000_000_000,
        };
        write_runtime_info_atomic(&path, &info).expect("write runtime info");
        let raw = fs::read_to_string(&path).expect("read runtime info");
        let parsed: McpRuntimeInfo = serde_json::from_str(&raw).expect("parse runtime info");
        assert_eq!(parsed.port, 55123);
        assert_eq!(parsed.token, info.token);
        let _ = fs::remove_dir_all(&dir);
    }
}
