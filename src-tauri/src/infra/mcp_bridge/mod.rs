mod http;
mod rpc;
mod runtime_file;

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};
use tokio::net::TcpListener;
use tokio::sync::{oneshot, watch, Semaphore};
use tracing::{info, warn};

use crate::commands::AppState;
use crate::infra::hibernate::{ensure_main_window, MAIN_WINDOW_LABEL};
use crate::infra::mcp_bridge::http::{
    handle_connection, write_json_response, MAX_CONCURRENT_CONNECTIONS,
};
use crate::infra::mcp_bridge::runtime_file::{
    generate_token, now_unix_ms, remove_runtime_file, write_runtime_info_atomic, McpRuntimeInfo,
    RUNTIME_FILENAME,
};
use crate::infra::state_store::DjPickMeta;
use crate::netease::models::Track;

const COMMAND_TIMEOUT_NORMAL_SECS: u64 = 8;
const COMMAND_TIMEOUT_WAKEUP_SECS: u64 = 16;
const MAX_PENDING_COMMANDS: usize = 32;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpBridgeStatus {
    pub enabled: bool,
    pub running: bool,
    pub port: Option<u16>,
    pub runtime_file: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LivePlaybackState {
    pub is_playing: bool,
    pub is_fm_mode: bool,
    pub play_mode: String,
    pub volume: f32,
    pub muted: bool,
    pub eq_preset: String,
    pub current_index: i32,
    pub current_time_sec: f64,
    pub duration_sec: f64,
    pub current_track: Option<Track>,
    pub queue_length: usize,
    pub upcoming_tracks: Vec<Track>,
    pub next_is_dj_pick: bool,
    #[serde(default)]
    pub dj_picks: HashMap<String, DjPickMeta>,
    pub updated_at_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpCommandEnvelope {
    pub request_id: String,
    pub command: String,
    pub payload: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpCommandAck {
    pub request_id: String,
    pub ok: bool,
    #[serde(default)]
    pub data: Value,
    #[serde(default)]
    pub error: Option<String>,
}

struct ActiveServer {
    port: u16,
    shutdown_tx: watch::Sender<bool>,
}

struct BridgeInner {
    runtime_path: PathBuf,
    token: Mutex<String>,
    server: tokio::sync::Mutex<Option<ActiveServer>>,
    live_state: Mutex<Option<LivePlaybackState>>,
    pending_commands: Mutex<VecDeque<McpCommandEnvelope>>,
    pending_acks: Mutex<HashMap<String, oneshot::Sender<Result<Value, String>>>>,
    req_seq: AtomicU64,
}

#[derive(Clone)]
pub struct McpBridgeController {
    inner: Arc<BridgeInner>,
}

impl McpBridgeController {
    pub fn new(app_data_dir: PathBuf) -> Self {
        let runtime_path = app_data_dir.join(RUNTIME_FILENAME);
        Self {
            inner: Arc::new(BridgeInner {
                runtime_path,
                token: Mutex::new(generate_token()),
                server: tokio::sync::Mutex::new(None),
                live_state: Mutex::new(None),
                pending_commands: Mutex::new(VecDeque::new()),
                pending_acks: Mutex::new(HashMap::new()),
                req_seq: AtomicU64::new(1),
            }),
        }
    }

    pub fn runtime_file_string(&self) -> String {
        self.inner.runtime_path.to_string_lossy().to_string()
    }

    pub fn current_token(&self) -> String {
        self.inner
            .token
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn update_live_state(&self, state: LivePlaybackState) {
        if let Ok(mut guard) = self.inner.live_state.lock() {
            *guard = Some(state);
        }
    }

    pub fn get_live_state(&self) -> Option<LivePlaybackState> {
        self.inner.live_state.lock().ok().and_then(|g| g.clone())
    }

    pub async fn status(&self, enabled: bool) -> McpBridgeStatus {
        let port = self.inner.server.lock().await.as_ref().map(|s| s.port);
        McpBridgeStatus {
            enabled,
            running: port.is_some(),
            port,
            runtime_file: self.runtime_file_string(),
        }
    }

    pub async fn set_enabled(
        &self,
        app: AppHandle,
        enabled: bool,
    ) -> Result<McpBridgeStatus, String> {
        if enabled {
            self.start(app).await?;
        } else {
            self.stop().await;
        }
        Ok(self.status(enabled).await)
    }

    pub async fn start(&self, app: AppHandle) -> Result<u16, String> {
        let mut server_guard = self.inner.server.lock().await;
        if let Some(active) = server_guard.as_ref() {
            return Ok(active.port);
        }

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| format!("绑定本地 MCP 回环端口失败: {e}"))?;
        let port = listener
            .local_addr()
            .map_err(|e| format!("读取本地 MCP 端口失败: {e}"))?
            .port();

        let token = generate_token();
        let info = McpRuntimeInfo {
            port,
            token: token.clone(),
            pid: std::process::id(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            started_at: now_unix_ms(),
        };
        let path_for_write = self.inner.runtime_path.clone();
        tokio::task::spawn_blocking(move || write_runtime_info_atomic(&path_for_write, &info))
            .await
            .map_err(|e| format!("写入 MCP 运行时信息任务异常: {e}"))??;

        if let Ok(mut tok_guard) = self.inner.token.lock() {
            *tok_guard = token;
        }

        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
        let controller = self.clone();
        let conn_semaphore = Arc::new(Semaphore::new(MAX_CONCURRENT_CONNECTIONS));

        tauri::async_runtime::spawn(async move {
            info!("Aria01 local MCP bridge listening on 127.0.0.1:{port}");
            loop {
                tokio::select! {
                    changed = shutdown_rx.changed() => {
                        if changed.is_err() || *shutdown_rx.borrow() {
                            break;
                        }
                    }
                    accept_res = listener.accept() => {
                        match accept_res {
                            Ok((mut stream, addr)) => {
                                match Arc::clone(&conn_semaphore).try_acquire_owned() {
                                    Ok(permit) => {
                                        let app_clone = app.clone();
                                        let ctrl_clone = controller.clone();
                                        tauri::async_runtime::spawn(async move {
                                            let _permit = permit;
                                            handle_connection(stream, addr, port, app_clone, ctrl_clone).await;
                                        });
                                    }
                                    Err(_) => {
                                        tauri::async_runtime::spawn(async move {
                                            write_json_response(
                                                &mut stream,
                                                503,
                                                &json!({ "ok": false, "error": "Too many concurrent MCP requests" }),
                                            )
                                            .await;
                                        });
                                    }
                                }
                            }
                            Err(err) => {
                                warn!("Local MCP bridge accept error: {err}");
                                tokio::time::sleep(Duration::from_millis(50)).await;
                            }
                        }
                    }
                }
            }
            info!("Aria01 local MCP bridge stopped (port {port})");
        });

        *server_guard = Some(ActiveServer { port, shutdown_tx });
        Ok(port)
    }

    pub async fn stop(&self) {
        let mut guard = self.inner.server.lock().await;
        if let Some(active) = guard.take() {
            let _ = active.shutdown_tx.send(true);
        }
        let path = self.inner.runtime_path.clone();
        let _ = tokio::task::spawn_blocking(move || remove_runtime_file(&path)).await;
        drop(guard);
        self.fail_all_pending("MCP 桥接已停止");
    }

    pub fn shutdown_sync(&self) {
        if let Ok(mut guard) = self.inner.server.try_lock() {
            if let Some(active) = guard.take() {
                let _ = active.shutdown_tx.send(true);
            }
        }
        remove_runtime_file(&self.inner.runtime_path);
    }

    pub async fn rotate_token(&self) -> Result<McpBridgeStatus, String> {
        // Hold server lock across runtime-file write so stop() cannot race and lose cleanup,
        // and commit in-memory token strictly AFTER atomic disk persistence succeeds.
        let guard = self.inner.server.lock().await;
        let port = guard.as_ref().map(|s| s.port);
        let new_token = generate_token();
        if let Some(port) = port {
            let info = McpRuntimeInfo {
                port,
                token: new_token.clone(),
                pid: std::process::id(),
                version: env!("CARGO_PKG_VERSION").to_string(),
                started_at: now_unix_ms(),
            };
            let path = self.inner.runtime_path.clone();
            tokio::task::spawn_blocking(move || write_runtime_info_atomic(&path, &info))
                .await
                .map_err(|e| format!("写入 MCP 运行时信息任务异常: {e}"))??;
            info!("Rotated Aria01 local MCP bridge bearer token");
        }
        if let Ok(mut tok_guard) = self.inner.token.lock() {
            *tok_guard = new_token;
        }
        Ok(McpBridgeStatus {
            enabled: port.is_some(),
            running: port.is_some(),
            port,
            runtime_file: self.runtime_file_string(),
        })
    }

    fn fail_all_pending(&self, reason: &str) {
        if let Ok(mut q) = self.inner.pending_commands.lock() {
            q.clear();
        }
        if let Ok(mut map) = self.inner.pending_acks.lock() {
            for (_, tx) in map.drain() {
                let _ = tx.send(Err(reason.to_string()));
            }
        }
    }

    fn cancel_timed_out_request(&self, request_id: &str) {
        if let Ok(mut acks) = self.inner.pending_acks.lock() {
            acks.remove(request_id);
        }
        if let Ok(mut pending) = self.inner.pending_commands.lock() {
            pending.retain(|env| env.request_id != request_id);
        }
    }

    pub fn resolve_command_ack(&self, ack: McpCommandAck) {
        let sender = self
            .inner
            .pending_acks
            .lock()
            .ok()
            .and_then(|mut map| map.remove(&ack.request_id));
        if let Some(tx) = sender {
            if ack.ok {
                let _ = tx.send(Ok(ack.data));
            } else {
                let _ = tx.send(Err(ack
                    .error
                    .unwrap_or_else(|| "前端执行 MCP 指令失败".to_string())));
            }
        }
    }

    pub fn flush_pending_commands(&self, app: &AppHandle) {
        let commands: Vec<McpCommandEnvelope> = match self.inner.pending_commands.lock() {
            Ok(mut q) => q.drain(..).collect(),
            Err(_) => return,
        };
        for env in commands {
            if let Err(err) = app.emit("aria://mcp-command", &env) {
                warn!("Failed emitting queued MCP command {}: {err}", env.command);
                self.resolve_command_ack(McpCommandAck {
                    request_id: env.request_id,
                    ok: false,
                    data: Value::Null,
                    error: Some(format!("派发指令到前端失败: {err}")),
                });
            }
        }
    }

    pub async fn dispatch_to_frontend(
        &self,
        app: &AppHandle,
        command: &str,
        payload: Value,
    ) -> Result<Value, String> {
        let state = app
            .try_state::<AppState>()
            .ok_or_else(|| "Aria01 尚未初始化完成".to_string())?;

        let seq = self.inner.req_seq.fetch_add(1, Ordering::Relaxed);
        let request_id = format!("mcp-{}-{}", std::process::id(), seq);
        let envelope = McpCommandEnvelope {
            request_id: request_id.clone(),
            command: command.to_string(),
            payload,
        };

        let (tx, rx) = oneshot::channel::<Result<Value, String>>();
        {
            let mut acks = self
                .inner
                .pending_acks
                .lock()
                .map_err(|_| "pending_acks lock poisoned".to_string())?;
            acks.insert(request_id.clone(), tx);
        }

        // Re-check main_ready while holding pending_commands lock so a concurrent
        // handle_main_ready() -> mark_main_ready(true) -> flush_pending_commands()
        // can never miss an envelope pushed right after the flush drained an empty queue.
        let envelope_to_emit_now = {
            let mut pending = self
                .inner
                .pending_commands
                .lock()
                .map_err(|_| "pending_commands lock poisoned".to_string())?;
            if app.get_webview_window(MAIN_WINDOW_LABEL).is_some()
                && state.hibernate.is_main_ready()
            {
                Some(envelope)
            } else {
                if pending.len() >= MAX_PENDING_COMMANDS {
                    if let Some(dropped) = pending.pop_front() {
                        if let Ok(mut acks) = self.inner.pending_acks.lock() {
                            if let Some(old_tx) = acks.remove(&dropped.request_id) {
                                let _ = old_tx.send(Err("指令队列已满，旧指令被丢弃".to_string()));
                            }
                        }
                    }
                }
                pending.push_back(envelope);
                None
            }
        };

        let timeout_secs = if let Some(env) = envelope_to_emit_now {
            if let Err(err) = app.emit("aria://mcp-command", &env) {
                if let Ok(mut acks) = self.inner.pending_acks.lock() {
                    acks.remove(&request_id);
                }
                return Err(format!("派发指令到前端失败: {err}"));
            }
            COMMAND_TIMEOUT_NORMAL_SECS
        } else {
            // Silently rebuild hidden main WebView so playback can start without stealing focus
            ensure_main_window(app, false);
            COMMAND_TIMEOUT_WAKEUP_SECS
        };

        match tokio::time::timeout(Duration::from_secs(timeout_secs), rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => Err("前端指令通道已关闭".to_string()),
            Err(_) => {
                self.cancel_timed_out_request(&request_id);
                Err("等待 Aria01 前端响应超时".to_string())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeout_cleanup_removes_both_ack_and_pending_command() {
        let dir = std::env::temp_dir().join(format!("aria01_mcp_timeout_{}", std::process::id()));
        let ctrl = McpBridgeController::new(dir);

        let (tx1, _rx1) = oneshot::channel();
        let (tx2, _rx2) = oneshot::channel();
        {
            let mut acks = ctrl.inner.pending_acks.lock().unwrap();
            acks.insert("req-1".into(), tx1);
            acks.insert("req-2".into(), tx2);
        }
        {
            let mut q = ctrl.inner.pending_commands.lock().unwrap();
            q.push_back(McpCommandEnvelope {
                request_id: "req-1".into(),
                command: "play_tracks".into(),
                payload: json!({}),
            });
            q.push_back(McpCommandEnvelope {
                request_id: "req-2".into(),
                command: "playback_control".into(),
                payload: json!({}),
            });
        }

        ctrl.cancel_timed_out_request("req-1");

        let acks = ctrl.inner.pending_acks.lock().unwrap();
        assert!(!acks.contains_key("req-1"));
        assert!(acks.contains_key("req-2"));

        let q = ctrl.inner.pending_commands.lock().unwrap();
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].request_id, "req-2");
    }

    #[tokio::test]
    async fn rotate_token_failure_preserves_existing_in_memory_token() {
        let dir = std::env::temp_dir().join(format!("aria01_mcp_rotfail_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        // Make runtime_path point to a directory so atomic rename fails deterministically
        let bad_target = dir.join(RUNTIME_FILENAME);
        let _ = std::fs::create_dir_all(&bad_target);

        let ctrl = McpBridgeController::new(dir.clone());
        let original_token = ctrl.current_token();
        let (tx, _rx) = watch::channel(false);
        *ctrl.inner.server.lock().await = Some(ActiveServer {
            port: 49999,
            shutdown_tx: tx,
        });

        let err = ctrl.rotate_token().await;
        assert!(err.is_err());
        assert_eq!(
            ctrl.current_token(),
            original_token,
            "failed token rotation must never desync in-memory token from disk"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
