mod diagnostics;
mod p2p;
mod relay;
mod resilient;

use aes_gcm::{
    aead::{Aead, KeyInit},
    Aes256Gcm, Nonce,
};
use base64::{engine::general_purpose::STANDARD_NO_PAD, Engine as _};
use flate2::read::GzDecoder;
use futures_util::{SinkExt, StreamExt};
use hkdf::Hkdf;
use iroh::{Endpoint, EndpointId};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use socket2::{Domain, Protocol, Socket, Type};
use std::{
    collections::HashMap,
    env, fs,
    io::{BufRead, BufReader as StdBufReader, Cursor, Read, Seek, SeekFrom},
    net::{Ipv4Addr, SocketAddrV4},
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    process::{Child, Command},
    sync::{mpsc, oneshot, watch, Mutex},
};
use tokio_tungstenite::{
    connect_async_with_config,
    tungstenite::{protocol::WebSocketConfig, Message},
    MaybeTlsStream, WebSocketStream,
};
use uuid::Uuid;
use x25519_dalek::{PublicKey, StaticSecret};

type RelaySocket = WebSocketStream<MaybeTlsStream<TcpStream>>;
type SharedKeys = Arc<Mutex<HashMap<String, [u8; 32]>>>;
type P2pAuthorizations = Arc<Mutex<HashMap<EndpointId, String>>>;
type HostBridges = Arc<Mutex<HashMap<String, mpsc::Sender<resilient::Carrier>>>>;

const RELAY_MESSAGE_LIMIT: usize = 2 * 1024 * 1024;
const CONTROL_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(10);
// Vanilla/Forge 1.20.1 allows 600 server ticks (about 30 seconds at 20 TPS)
// for login. Keep Fangqiao's complete recovery window below that budget while
// making the normal first attempt immediate.
const STREAM_SETUP_TIMEOUT: Duration = Duration::from_secs(18);
const STREAM_PAIR_ATTEMPTS: usize = 3;
const STREAM_RETRY_DELAYS_MS: [u64; STREAM_PAIR_ATTEMPTS - 1] = [100, 250];
const ACTIVE_RECOVERY_BUDGET: Duration = Duration::from_secs(6);
// Once an active direct path fails, keep the existing WebSocket carrier stable
// for a full minute and a half before probing direct again. Any WebSocket loss
// resets this window, so an unstable network cannot make the session flap
// repeatedly between paths.
const DIRECT_RETRY_COOLDOWN: Duration = Duration::from_secs(90);
pub(crate) const TRANSPORT_PROTOCOL_VERSION: u64 = 2;

#[derive(Default)]
struct AppState {
    session: Mutex<Option<SessionHandle>>,
    quick_tunnel: Mutex<Option<QuickTunnelHandle>>,
}

struct SessionHandle {
    command_tx: mpsc::UnboundedSender<ControlCommand>,
    cancel_tx: watch::Sender<bool>,
}

struct QuickTunnelHandle {
    child: Child,
    relay_url: String,
}

enum ControlCommand {
    Decide { request_id: String, approved: bool },
    Leave,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct LocalWorld {
    motd: String,
    host: String,
    port: u16,
    endpoint: String,
    source: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct DiscoveryResult {
    worlds: Vec<LocalWorld>,
    status: String,
    message: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateRoomInput {
    nickname: String,
    target_port: u16,
    ttl_minutes: u32,
    relay_url: String,
    host_relay_url: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct RoomCreated {
    code: String,
    share_code: String,
    share_relay_url: String,
    host_relay_url: String,
    relay_scope: String,
    expires_at: u64,
    target_port: u16,
    relay_url: String,
    p2p_available: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct JoinRoomInput {
    nickname: String,
    code: String,
    relay_url: String,
    #[serde(default)]
    strict_direct: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct RoomJoined {
    code: String,
    request_id: String,
    host_nickname: String,
    local_port: u16,
    expires_at: u64,
    relay_url: String,
    used_invite_relay: bool,
    p2p_available: bool,
}

#[derive(Debug)]
enum StreamReady {
    P2p { rtt_ms: Option<u64> },
    WebSocket,
}

impl StreamReady {
    fn message(&self, setup_ms: u128) -> String {
        match self {
            Self::P2p { rtt_ms } => format!(
                "已在 {setup_ms} ms 内建立 UDP/QUIC 点对点直连{}；区块数据不再绕行 Cloudflare。",
                rtt_ms
                    .map(|value| format!("，当前往返延迟约 {value} ms"))
                    .unwrap_or_default()
            ),
            Self::WebSocket => format!(
                "点对点连接不可用，已在 {setup_ms} ms 内自动回退到加密 WebSocket 中继。"
            ),
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct RelayStatus {
    online: bool,
    embedded: bool,
    latency_ms: Option<u64>,
    message: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct InstallCloudflaredInput {
    accepted_terms: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct CloudflaredStatus {
    installed: bool,
    version: Option<String>,
    path: Option<String>,
    tunnel_active: bool,
    relay_url: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct QuickTunnelStarted {
    relay_url: String,
    hostname: String,
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    assets: Vec<GithubAsset>,
}

#[derive(Debug, Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
    digest: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct MinecraftDiagnosis {
    status: String,
    code: String,
    title: String,
    summary: String,
    action: String,
    instance_name: String,
    environment: Option<String>,
    evidence: Option<String>,
}

#[derive(Debug, Clone)]
struct MinecraftLogSnapshot {
    path: PathBuf,
    offset: u64,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct SessionEvent {
    kind: String,
    request_id: Option<String>,
    nickname: Option<String>,
    message: Option<String>,
    connection_id: Option<String>,
}

fn emit_session_event(app: &AppHandle, event: SessionEvent) {
    let _ = app.emit("session-event", event);
}

fn emit_minecraft_diagnosis(app: &AppHandle, diagnosis: MinecraftDiagnosis) {
    let _ = app.emit("minecraft-diagnosis", diagnosis);
}

fn relay_websocket_config() -> WebSocketConfig {
    WebSocketConfig::default()
        .read_buffer_size(64 * 1024)
        .write_buffer_size(0)
        .max_write_buffer_size(4 * 1024 * 1024)
        .max_message_size(Some(RELAY_MESSAGE_LIMIT))
        .max_frame_size(Some(RELAY_MESSAGE_LIMIT))
}

async fn connect_relay_socket(url: &str, timeout: Duration) -> Result<RelaySocket, String> {
    let connection = tokio::time::timeout(
        timeout,
        connect_async_with_config(url, Some(relay_websocket_config()), true),
    )
    .await
    .map_err(|_| format!("连接中继超时（{} 秒）。", timeout.as_secs()))?
    .map_err(|error| format!("连接中继失败：{error}"))?;
    Ok(connection.0)
}

async fn measure_relay_latency(socket: &mut RelaySocket) -> Option<u64> {
    let mut samples = Vec::with_capacity(3);
    for _ in 0..3 {
        let probe_id = Uuid::new_v4().simple().to_string();
        let started = Instant::now();
        if socket
            .send(Message::Text(
                json!({
                    "type": "latency_probe",
                    "id": probe_id
                })
                .to_string()
                .into(),
            ))
            .await
            .is_err()
        {
            break;
        }

        let acknowledged = tokio::time::timeout(Duration::from_secs(2), async {
            while let Some(message) = socket.next().await {
                match message {
                    Ok(Message::Text(text)) => {
                        let Ok(value) = serde_json::from_str::<Value>(&text) else {
                            continue;
                        };
                        if value["type"] == "latency_probe_ack"
                            && value["id"].as_str() == Some(probe_id.as_str())
                        {
                            return true;
                        }
                    }
                    Ok(Message::Ping(payload)) => {
                        if socket.send(Message::Pong(payload)).await.is_err() {
                            return false;
                        }
                    }
                    Ok(Message::Close(_)) | Err(_) => return false,
                    _ => {}
                }
            }
            false
        })
        .await
        .unwrap_or(false);

        if acknowledged {
            samples.push(started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64);
        } else {
            break;
        }
    }

    if samples.is_empty() {
        return None;
    }
    samples.sort_unstable();
    Some(samples[samples.len() / 2])
}

fn relay_latency_message(normalized: &str, embedded: bool, latency_ms: Option<u64>) -> String {
    let base = if embedded {
        "内置中继已就绪"
    } else if normalized.starts_with("wss://") {
        "公网加密中继可用"
    } else {
        "中继服务在线"
    };
    let Some(latency_ms) = latency_ms else {
        return format!("{base}；当前中继不支持小包延迟探测。方桥写缓冲为 0 ms。");
    };
    let quality = if latency_ms <= 60 {
        "优秀"
    } else if latency_ms <= 120 {
        "良好"
    } else if latency_ms <= 200 {
        "偏高"
    } else {
        "很高"
    };
    format!("{base}；实测小包往返 {latency_ms} ms（{quality}），方桥写缓冲为 0 ms。")
}

fn relay_endpoint(base: &str, path: &str) -> Result<String, String> {
    let normalized = base.trim().trim_end_matches('/');
    if !(normalized.starts_with("ws://") || normalized.starts_with("wss://")) {
        return Err("中继地址必须以 ws:// 或 wss:// 开头。".to_string());
    }
    Ok(format!("{normalized}{path}"))
}

fn is_loopback_relay(relay_url: &str) -> bool {
    let normalized = relay_url.trim().trim_end_matches('/').to_lowercase();
    let Some(authority) = normalized.strip_prefix("ws://") else {
        return false;
    };
    let authority = authority.split('/').next().unwrap_or_default();
    if authority.contains('@') {
        return false;
    }
    if let Some(ipv6) = authority.strip_prefix('[') {
        let Some((host, port)) = ipv6.split_once("]:") else {
            return false;
        };
        return host == "::1" && port.parse::<u16>().is_ok();
    }
    let Some((host, port)) = authority.rsplit_once(':') else {
        return false;
    };
    matches!(host, "127.0.0.1" | "localhost") && port.parse::<u16>().is_ok()
}

fn cloudflared_asset_name(os: &str, arch: &str) -> Result<&'static str, String> {
    match (os, arch) {
        ("macos", "aarch64") => Ok("cloudflared-darwin-arm64.tgz"),
        ("macos", "x86_64") => Ok("cloudflared-darwin-amd64.tgz"),
        ("linux", "aarch64") => Ok("cloudflared-linux-arm64"),
        ("linux", "x86_64") => Ok("cloudflared-linux-amd64"),
        ("windows", "x86_64") => Ok("cloudflared-windows-amd64.exe"),
        _ => Err(format!(
            "cloudflared 暂不支持当前组合：{os}/{arch}。你仍可切换为“自定义中继”。"
        )),
    }
}

fn cloudflared_binary_path(app: &AppHandle) -> Result<PathBuf, String> {
    let binary_name = if cfg!(windows) {
        "cloudflared.exe"
    } else {
        "cloudflared"
    };
    app.path()
        .app_data_dir()
        .map(|directory| directory.join("bin").join(binary_name))
        .map_err(|error| format!("无法确定方桥数据目录：{error}"))
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn extract_quick_tunnel_url(line: &str) -> Option<String> {
    line.split_whitespace().find_map(|token| {
        let candidate = token.trim_matches(|character: char| {
            matches!(
                character,
                '"' | '\'' | '`' | '(' | ')' | '[' | ']' | '<' | '>' | ',' | ';'
            )
        });
        let candidate = candidate.trim_end_matches(['.', ':']);
        if candidate.starts_with("https://") && candidate.ends_with(".trycloudflare.com") {
            Some(candidate.replacen("https://", "wss://", 1))
        } else {
            None
        }
    })
}

fn quick_tunnel_edge_connected(line: &str) -> bool {
    let normalized = line.to_ascii_lowercase();
    normalized.contains("registered tunnel connection")
        || normalized.contains("connection registered")
}

fn remember_cloudflared_log(recent_log: &mut Vec<String>, line: String) {
    if line.trim().is_empty() {
        return;
    }
    recent_log.push(line);
    if recent_log.len() > 6 {
        recent_log.remove(0);
    }
}

async fn installed_cloudflared_version(path: &Path) -> Option<String> {
    if !path.is_file() {
        return None;
    }
    let output = tokio::time::timeout(
        Duration::from_secs(5),
        Command::new(path).arg("--version").output(),
    )
    .await
    .ok()?
    .ok()?;
    if !output.status.success() {
        return None;
    }
    let version = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!version.is_empty()).then_some(version)
}

async fn cloudflared_status_value(
    app: &AppHandle,
    state: &State<'_, AppState>,
) -> Result<CloudflaredStatus, String> {
    let path = cloudflared_binary_path(app)?;
    let version = installed_cloudflared_version(&path).await;
    let mut tunnel = state.quick_tunnel.lock().await;
    if let Some(handle) = tunnel.as_mut() {
        if handle.child.try_wait().ok().flatten().is_some() {
            *tunnel = None;
        }
    }
    let relay_url = tunnel.as_ref().map(|handle| handle.relay_url.clone());
    Ok(CloudflaredStatus {
        installed: version.is_some(),
        version,
        path: path.to_str().map(str::to_string),
        tunnel_active: relay_url.is_some(),
        relay_url,
    })
}

#[tauri::command]
async fn cloudflared_status(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<CloudflaredStatus, String> {
    cloudflared_status_value(&app, &state).await
}

fn unpack_cloudflared_asset(
    asset_name: &str,
    bytes: &[u8],
    destination: &Path,
) -> Result<(), String> {
    if asset_name.ends_with(".tgz") {
        let decoder = GzDecoder::new(Cursor::new(bytes));
        let mut archive = tar::Archive::new(decoder);
        let mut found = false;
        for entry in archive
            .entries()
            .map_err(|error| format!("无法读取 cloudflared 压缩包：{error}"))?
        {
            let mut entry = entry.map_err(|error| format!("无法读取 cloudflared 文件：{error}"))?;
            let is_binary = entry
                .path()
                .ok()
                .and_then(|path| path.file_name().map(|name| name == "cloudflared"))
                .unwrap_or(false);
            if is_binary {
                let mut output = fs::File::create(destination)
                    .map_err(|error| format!("无法创建 cloudflared 临时文件：{error}"))?;
                std::io::copy(&mut entry, &mut output)
                    .map_err(|error| format!("无法解压 cloudflared：{error}"))?;
                found = true;
                break;
            }
        }
        if !found {
            return Err("官方压缩包中没有找到 cloudflared 可执行文件。".to_string());
        }
    } else {
        fs::write(destination, bytes)
            .map_err(|error| format!("无法保存 cloudflared 临时文件：{error}"))?;
    }
    Ok(())
}

#[tauri::command]
async fn install_cloudflared(
    app: AppHandle,
    state: State<'_, AppState>,
    input: InstallCloudflaredInput,
) -> Result<CloudflaredStatus, String> {
    if !input.accepted_terms {
        return Err("请先由你本人阅读并勾选同意 Cloudflare 许可、服务条款和隐私政策。".to_string());
    }

    let destination = cloudflared_binary_path(&app)?;
    if installed_cloudflared_version(&destination).await.is_some() {
        return cloudflared_status_value(&app, &state).await;
    }

    let asset_name = cloudflared_asset_name(std::env::consts::OS, std::env::consts::ARCH)?;
    let client = reqwest::Client::builder()
        .user_agent("Fangqiao/0.3.0")
        .build()
        .map_err(|error| format!("无法初始化下载器：{error}"))?;
    let release = client
        .get("https://api.github.com/repos/cloudflare/cloudflared/releases/latest")
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|error| format!("无法查询 cloudflared 最新版本：{error}"))?
        .error_for_status()
        .map_err(|error| format!("cloudflared 版本服务返回错误：{error}"))?
        .json::<GithubRelease>()
        .await
        .map_err(|error| format!("无法解析 cloudflared 发布信息：{error}"))?;
    let asset = release
        .assets
        .iter()
        .find(|asset| asset.name == asset_name)
        .ok_or_else(|| {
            format!(
                "Cloudflare {} 没有提供适用于当前系统的安装文件 {asset_name}。",
                release.tag_name
            )
        })?;
    let expected_digest = asset
        .digest
        .as_deref()
        .and_then(|value| value.strip_prefix("sha256:"))
        .ok_or_else(|| "Cloudflare 发布信息缺少 SHA-256，已为安全起见停止安装。".to_string())?;
    let bytes = client
        .get(&asset.browser_download_url)
        .send()
        .await
        .map_err(|error| format!("下载 cloudflared 失败：{error}"))?
        .error_for_status()
        .map_err(|error| format!("cloudflared 下载地址返回错误：{error}"))?
        .bytes()
        .await
        .map_err(|error| format!("读取 cloudflared 下载内容失败：{error}"))?;
    let actual_digest = sha256_hex(&bytes);
    if !actual_digest.eq_ignore_ascii_case(expected_digest) {
        return Err("cloudflared 的 SHA-256 校验失败，文件未安装。".to_string());
    }

    let parent = destination
        .parent()
        .ok_or_else(|| "无法确定 cloudflared 安装目录。".to_string())?;
    fs::create_dir_all(parent).map_err(|error| format!("无法创建方桥组件目录：{error}"))?;
    let temporary = destination.with_extension("download");
    if temporary.exists() {
        fs::remove_file(&temporary)
            .map_err(|error| format!("无法清理上次未完成的下载：{error}"))?;
    }
    unpack_cloudflared_asset(asset_name, &bytes, &temporary)?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&temporary, fs::Permissions::from_mode(0o755))
            .map_err(|error| format!("无法设置 cloudflared 执行权限：{error}"))?;
    }

    if destination.exists() {
        fs::remove_file(&destination)
            .map_err(|error| format!("无法替换旧版 cloudflared：{error}"))?;
    }
    fs::rename(&temporary, &destination)
        .map_err(|error| format!("无法完成 cloudflared 安装：{error}"))?;

    if installed_cloudflared_version(&destination).await.is_none() {
        let _ = fs::remove_file(&destination);
        return Err("cloudflared 安装后无法运行，已移除无效文件。".to_string());
    }
    cloudflared_status_value(&app, &state).await
}

#[tauri::command]
async fn start_quick_tunnel(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<QuickTunnelStarted, String> {
    {
        let mut tunnel = state.quick_tunnel.lock().await;
        if let Some(handle) = tunnel.as_mut() {
            if handle.child.try_wait().ok().flatten().is_none() {
                let relay_url = handle.relay_url.clone();
                let hostname = relay_url
                    .trim_start_matches("wss://")
                    .trim_end_matches('/')
                    .to_string();
                return Ok(QuickTunnelStarted {
                    relay_url,
                    hostname,
                });
            }
        }
        *tunnel = None;
    }

    let binary = cloudflared_binary_path(&app)?;
    if installed_cloudflared_version(&binary).await.is_none() {
        return Err("尚未安装 cloudflared，请先完成一次应用内安装。".to_string());
    }
    let mut command = Command::new(&binary);
    command
        .args([
            "tunnel",
            "--no-autoupdate",
            "--url",
            "http://127.0.0.1:8787",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = command
        .spawn()
        .map_err(|error| format!("无法启动免费隧道：{error}"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "无法读取 cloudflared 输出。".to_string())?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| "无法读取 cloudflared 日志。".to_string())?;
    let mut stdout_lines = BufReader::new(stdout).lines();
    let mut stderr_lines = BufReader::new(stderr).lines();
    let deadline = tokio::time::sleep(Duration::from_secs(45));
    tokio::pin!(deadline);
    let mut recent_log = Vec::new();
    let mut relay_url = None;
    let mut edge_connected = false;
    let mut stdout_open = true;
    let mut stderr_open = true;

    let relay_url = loop {
        tokio::select! {
            _ = &mut deadline => {
                let _ = child.kill().await;
                let detail = recent_log.last().cloned().unwrap_or_else(|| {
                    if relay_url.is_some() {
                        "已取得临时地址，但尚未连接到 Cloudflare 边缘节点".to_string()
                    } else {
                        "未收到临时地址".to_string()
                    }
                });
                return Err(format!("等待 Cloudflare 免费隧道就绪超时：{detail}"));
            }
            line = stdout_lines.next_line(), if stdout_open => {
                match line {
                    Ok(Some(line)) => {
                        if let Some(url) = extract_quick_tunnel_url(&line) {
                            relay_url = Some(url);
                        }
                        edge_connected |= quick_tunnel_edge_connected(&line);
                        remember_cloudflared_log(&mut recent_log, line);
                    }
                    Ok(None) => stdout_open = false,
                    Err(error) => {
                        stdout_open = false;
                        remember_cloudflared_log(&mut recent_log, format!("读取输出失败：{error}"));
                    }
                }
            }
            line = stderr_lines.next_line(), if stderr_open => {
                match line {
                    Ok(Some(line)) => {
                        if let Some(url) = extract_quick_tunnel_url(&line) {
                            relay_url = Some(url);
                        }
                        edge_connected |= quick_tunnel_edge_connected(&line);
                        remember_cloudflared_log(&mut recent_log, line);
                    }
                    Ok(None) => stderr_open = false,
                    Err(error) => {
                        stderr_open = false;
                        remember_cloudflared_log(&mut recent_log, format!("读取日志失败：{error}"));
                    }
                }
            }
        }
        if edge_connected {
            if let Some(url) = relay_url.take() {
                break url;
            }
        }
        if let Some(status) = child
            .try_wait()
            .map_err(|error| format!("无法检查 cloudflared 状态：{error}"))?
        {
            let detail = recent_log
                .last()
                .cloned()
                .unwrap_or_else(|| status.to_string());
            return Err(format!("免费隧道意外退出：{detail}"));
        }
    };

    tokio::spawn(async move { while let Ok(Some(_)) = stdout_lines.next_line().await {} });
    tokio::spawn(async move { while let Ok(Some(_)) = stderr_lines.next_line().await {} });

    let hostname = relay_url
        .trim_start_matches("wss://")
        .trim_end_matches('/')
        .to_string();
    *state.quick_tunnel.lock().await = Some(QuickTunnelHandle {
        child,
        relay_url: relay_url.clone(),
    });
    Ok(QuickTunnelStarted {
        relay_url,
        hostname,
    })
}

async fn stop_quick_tunnel_inner(state: &State<'_, AppState>) {
    if let Some(mut tunnel) = state.quick_tunnel.lock().await.take() {
        let _ = tunnel.child.kill().await;
        let _ = tunnel.child.wait().await;
    }
}

#[tauri::command]
async fn stop_quick_tunnel(state: State<'_, AppState>) -> Result<(), String> {
    stop_quick_tunnel_inner(&state).await;
    Ok(())
}

fn relay_port(relay_url: &str) -> u16 {
    relay_url
        .trim()
        .trim_end_matches('/')
        .rsplit_once(':')
        .and_then(|(_, port)| port.parse::<u16>().ok())
        .unwrap_or(8787)
}

fn preferred_lan_ipv4() -> Option<Ipv4Addr> {
    let mut candidates: Vec<(i32, Ipv4Addr)> = if_addrs::get_if_addrs()
        .ok()?
        .into_iter()
        .filter_map(|interface| {
            let std::net::IpAddr::V4(ip) = interface.ip() else {
                return None;
            };
            if interface.is_loopback()
                || interface.is_link_local()
                || !interface.is_oper_up()
                || ip.is_unspecified()
            {
                return None;
            }

            let name = interface.name.to_lowercase();
            let virtual_interface = [
                "utun", "tun", "tap", "awdl", "llw", "docker", "veth", "bridge", "vmnet",
            ]
            .iter()
            .any(|prefix| name.starts_with(prefix) || name.contains(prefix));
            let primary_interface = ["en0", "en1", "ethernet", "wi-fi", "wifi", "wlan", "eth"]
                .iter()
                .any(|marker| name == *marker || name.starts_with(marker));
            let score = if virtual_interface { -100 } else { 0 }
                + if primary_interface { 100 } else { 0 }
                + if ip.is_private() { 50 } else { 0 };
            Some((score, ip))
        })
        .collect();
    candidates.sort_by(|left, right| right.0.cmp(&left.0));
    candidates.first().map(|(_, ip)| *ip)
}

fn share_target(relay_url: &str, lan_ip: Option<Ipv4Addr>) -> (String, String) {
    let normalized = relay_url.trim().trim_end_matches('/').to_string();
    if is_loopback_relay(&normalized) {
        if let Some(ip) = lan_ip {
            return (
                format!("ws://{ip}:{}", relay_port(&normalized)),
                "lan".into(),
            );
        }
        return (normalized, "local".into());
    }
    (normalized, "public".into())
}

fn host_relay_target(relay_url: &str, host_relay_url: Option<&str>) -> Result<String, String> {
    let host_override = host_relay_url
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let normalized = host_override
        .unwrap_or(relay_url)
        .trim()
        .trim_end_matches('/')
        .to_string();
    relay_endpoint(&normalized, "/control")?;
    if host_override.is_some() && !is_loopback_relay(&normalized) {
        return Err("房主回程地址只能使用本机中继。".to_string());
    }
    Ok(normalized)
}

fn format_share_code(code: &str, share_relay_url: &str) -> String {
    let compact_relay = share_relay_url
        .strip_prefix("ws://")
        .unwrap_or(share_relay_url);
    format!("{code}@{compact_relay}")
}

fn parse_join_target(
    raw_code: &str,
    fallback_relay_url: &str,
) -> Result<(String, String, bool), String> {
    let trimmed = raw_code.trim();
    let (code, relay_url, used_invite_relay) =
        if let Some((code, encoded_relay)) = trimmed.split_once('@') {
            let encoded_relay = encoded_relay.trim();
            if encoded_relay.is_empty() {
                return Err("跨设备连接码缺少中继地址。".to_string());
            }
            let relay_url =
                if encoded_relay.starts_with("ws://") || encoded_relay.starts_with("wss://") {
                    encoded_relay.to_string()
                } else {
                    format!("ws://{encoded_relay}")
                };
            (code, relay_url, true)
        } else {
            (trimmed, fallback_relay_url.trim().to_string(), false)
        };

    let code = code.trim().to_uppercase();
    if code.len() < 5 {
        return Err("请输入有效的跨设备连接码。".to_string());
    }
    relay_endpoint(&relay_url, "/control")?;
    Ok((
        code,
        relay_url.trim_end_matches('/').to_string(),
        used_invite_relay,
    ))
}

fn push_log_if_present(candidates: &mut Vec<PathBuf>, path: PathBuf) {
    if path.is_file() {
        candidates.push(path);
    }
}

fn push_instance_logs(candidates: &mut Vec<PathBuf>, root: &Path) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let instance = entry.path();
        if !instance.is_dir() {
            continue;
        }
        push_log_if_present(candidates, instance.join("logs/latest.log"));
        push_log_if_present(candidates, instance.join(".minecraft/logs/latest.log"));
        push_log_if_present(candidates, instance.join("minecraft/logs/latest.log"));
    }
}

fn minecraft_log_candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    let mut minecraft_roots = Vec::new();
    let mut instance_roots = Vec::new();

    if let Some(home) = env::var_os("HOME").map(PathBuf::from) {
        minecraft_roots.push(home.join(".minecraft"));
        minecraft_roots.push(home.join("Library/Application Support/minecraft"));
        instance_roots.push(home.join("Library/Application Support/PrismLauncher/instances"));
        instance_roots.push(home.join("Library/Application Support/ModrinthApp/profiles"));
        instance_roots.push(home.join(".local/share/PrismLauncher/instances"));
        instance_roots.push(home.join("curseforge/minecraft/Instances"));
    }
    if let Some(app_data) = env::var_os("APPDATA").map(PathBuf::from) {
        minecraft_roots.push(app_data.join(".minecraft"));
        instance_roots.push(app_data.join("PrismLauncher/instances"));
    }
    if let Some(profile) = env::var_os("USERPROFILE").map(PathBuf::from) {
        instance_roots.push(profile.join("curseforge/minecraft/Instances"));
    }

    for root in minecraft_roots {
        push_log_if_present(&mut candidates, root.join("logs/latest.log"));
        push_instance_logs(&mut candidates, &root.join("versions"));
    }
    for root in instance_roots {
        push_instance_logs(&mut candidates, &root);
    }
    candidates
}

fn modified_millis(metadata: &fs::Metadata) -> u64 {
    metadata
        .modified()
        .unwrap_or(SystemTime::UNIX_EPOCH)
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn newest_minecraft_log() -> Option<PathBuf> {
    minecraft_log_candidates().into_iter().max_by_key(|path| {
        fs::metadata(path)
            .map(|metadata| modified_millis(&metadata))
            .unwrap_or_default()
    })
}

fn minecraft_instance_name(path: &Path) -> String {
    path.parent()
        .and_then(Path::parent)
        .and_then(Path::file_name)
        .and_then(|name| name.to_str())
        .unwrap_or("Minecraft")
        .to_string()
}

fn read_log_tail(path: &Path, start_offset: Option<u64>) -> Result<String, String> {
    const MAX_LOG_BYTES: u64 = 8 * 1024 * 1024;
    let mut file =
        fs::File::open(path).map_err(|error| format!("无法读取 Minecraft 日志：{error}"))?;
    let length = file
        .metadata()
        .map_err(|error| format!("无法读取 Minecraft 日志信息：{error}"))?
        .len();
    let offset = start_offset
        .map(|value| value.min(length))
        .unwrap_or_else(|| length.saturating_sub(MAX_LOG_BYTES));
    file.seek(SeekFrom::Start(offset))
        .map_err(|error| format!("无法定位 Minecraft 日志：{error}"))?;
    let mut bytes = Vec::with_capacity((length - offset).min(MAX_LOG_BYTES) as usize);
    file.take(MAX_LOG_BYTES)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("无法读取 Minecraft 日志内容：{error}"))?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn forge_environment(log: &str) -> Option<String> {
    for marker in ["fmlloader-", "forge-"] {
        let mut remaining = log;
        while let Some(start) = remaining.find(marker) {
            let value = &remaining[start + marker.len()..];
            let end = value.find("-universal.jar").or_else(|| value.find(".jar"));
            if let Some(end) = end {
                let version = &value[..end];
                if let Some((minecraft, forge)) = version.rsplit_once('-') {
                    if minecraft
                        .chars()
                        .all(|character| character.is_ascii_digit() || character == '.')
                        && forge
                            .chars()
                            .all(|character| character.is_ascii_digit() || character == '.')
                    {
                        return Some(format!("Minecraft {minecraft} · Forge {forge}"));
                    }
                }
            }
            remaining = &value[1.min(value.len())..];
        }
    }
    None
}

fn latest_log_marker(log: &str, markers: &[&str]) -> Option<usize> {
    markers.iter().filter_map(|marker| log.rfind(marker)).max()
}

fn diagnosis_for_log(log: &str, instance_name: String) -> Option<MinecraftDiagnosis> {
    let environment = forge_environment(log);
    let lowered = log.to_lowercase();
    enum DiagnosisKind {
        ForgeHandshake,
        Modpack,
        Version,
        Timeout,
    }

    let candidates = [
        latest_log_marker(
            &lowered,
            &[
                "received empty payload on channel fml:handshake",
                "从客户端收到未知的自定义数据",
                "unexpected custom data from client",
            ],
        )
        .map(|position| (position, DiagnosisKind::ForgeHandshake)),
        latest_log_marker(
            &lowered,
            &[
                "mismatched mod channel",
                "channel list is not compatible",
                "incompatible fml modded server",
                "failed to synchronize registry data",
                "incomplete set of tags",
            ],
        )
        .map(|position| (position, DiagnosisKind::Modpack)),
        latest_log_marker(
            &lowered,
            &["outdated client", "outdated server", "incompatible version"],
        )
        .map(|position| (position, DiagnosisKind::Version)),
        latest_log_marker(
            &lowered,
            &[
                "lost connection: timed out",
                "lost connection: 连接超时",
                "connection timed out",
                "连接超时",
            ],
        )
        .map(|position| (position, DiagnosisKind::Timeout)),
    ];

    let (_, latest) = candidates
        .into_iter()
        .flatten()
        .max_by_key(|(position, _)| *position)?;

    Some(match latest {
        DiagnosisKind::ForgeHandshake => {
            let environment_hint = environment
                .as_deref()
                .map(|value| format!("房主当前环境是 {value}。"))
                .unwrap_or_default();
            MinecraftDiagnosis {
                status: "error".into(),
                code: "forge-empty-handshake".into(),
                title: "另一端的 Forge 环境不匹配".into(),
                summary: format!(
                    "方桥网络和加密隧道已经接通，但朋友没有正确回答房主的 fml:handshake。{environment_hint}"
                ),
                action: "让朋友直接导入房主的完整启动器实例，并确认 Minecraft、Forge、mods、config、defaultconfigs、kubejs/scripts 完全一致；不要只零散补单个模组或依赖。".into(),
                instance_name,
                environment,
                evidence: Some("Received empty payload on channel fml:handshake".into()),
            }
        }
        DiagnosisKind::Modpack => MinecraftDiagnosis {
            status: "error".into(),
            code: "modpack-mismatch".into(),
            title: "两端模组环境不一致".into(),
            summary: "Minecraft 已连接到房主，但 Forge 检测到模组、网络通道或注册表不兼容。".into(),
            action: "从房主复制同一个整合包实例，至少同步 mods、config、defaultconfigs，并删除朋友端重复或不同版本的 jar。".into(),
            instance_name,
            environment,
            evidence: Some("Forge mod/channel registry mismatch".into()),
        },
        DiagnosisKind::Version => MinecraftDiagnosis {
            status: "error".into(),
            code: "minecraft-version-mismatch".into(),
            title: "Minecraft 版本不一致".into(),
            summary: "连接已经到达 Minecraft，但客户端和房主使用了不同的游戏协议版本。".into(),
            action: "让双方在启动器中选择完全相同的 Minecraft 版本和加载器版本后重新启动游戏。"
                .into(),
            instance_name,
            environment,
            evidence: Some("Minecraft protocol version mismatch".into()),
        },
        DiagnosisKind::Timeout => MinecraftDiagnosis {
            status: "warning".into(),
            code: "minecraft-timeout".into(),
            title: "Minecraft 游戏连接超时".into(),
            summary: "朋友已经进入世界，但游戏数据随后停止传输，并在约 30 秒后被 Minecraft 断开；这不是 Forge 握手不兼容。".into(),
            action: "双方升级到包含快速坏路径切换的最新版方桥；测试时暂时关闭 Clash/TUN、VPN 或游戏加速器，避免它们拦截点对点 UDP。".into(),
            instance_name,
            environment,
            evidence: Some("Player lost connection: timed out".into()),
        },
    })
}

fn minecraft_log_snapshot() -> Option<MinecraftLogSnapshot> {
    let path = newest_minecraft_log()?;
    let offset = fs::metadata(&path).ok()?.len();
    Some(MinecraftLogSnapshot { path, offset })
}

fn diagnosis_after_snapshot(snapshot: Option<MinecraftLogSnapshot>) -> Option<MinecraftDiagnosis> {
    let snapshot = snapshot?;
    let log = read_log_tail(&snapshot.path, Some(snapshot.offset)).ok()?;
    diagnosis_for_log(&log, minecraft_instance_name(&snapshot.path))
}

async fn diagnosis_after_snapshot_with_retry(
    snapshot: Option<MinecraftLogSnapshot>,
) -> Option<MinecraftDiagnosis> {
    for attempt in 0..8 {
        if let Some(diagnosis) = diagnosis_after_snapshot(snapshot.clone()) {
            return Some(diagnosis);
        }
        if attempt < 7 {
            tokio::time::sleep(Duration::from_millis(350)).await;
        }
    }
    None
}

#[tauri::command]
fn diagnose_minecraft_logs() -> MinecraftDiagnosis {
    let Some(path) = newest_minecraft_log() else {
        return MinecraftDiagnosis {
            status: "info".into(),
            code: "log-not-found".into(),
            title: "没有找到 Minecraft 日志".into(),
            summary: "方桥没有在常见启动器目录中找到最近的 latest.log。".into(),
            action: "确认 Minecraft 已启动；如果使用自定义游戏目录，请手动检查该实例的 logs/latest.log。".into(),
            instance_name: "Minecraft".into(),
            environment: None,
            evidence: None,
        };
    };
    let instance_name = minecraft_instance_name(&path);
    match read_log_tail(&path, None) {
        Ok(log) => diagnosis_for_log(&log, instance_name.clone()).unwrap_or(MinecraftDiagnosis {
            status: "info".into(),
            code: "no-known-error".into(),
            title: "没有检测到已知连接错误".into(),
            summary: "最近的 Minecraft 日志中没有出现方桥目前能够识别的握手、版本或端口错误。"
                .into(),
            action:
                "重现一次连接失败后立即再次分析；如仍无结果，请同时提供房主和朋友的 latest.log。"
                    .into(),
            instance_name,
            environment: forge_environment(&log),
            evidence: None,
        }),
        Err(message) => MinecraftDiagnosis {
            status: "warning".into(),
            code: "log-read-failed".into(),
            title: "无法读取 Minecraft 日志".into(),
            summary: message,
            action: "检查游戏目录权限后重试。".into(),
            instance_name,
            environment: None,
            evidence: None,
        },
    }
}

fn random_secret() -> Result<[u8; 32], String> {
    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes).map_err(|error| format!("无法生成安全随机数：{error}"))?;
    Ok(bytes)
}

fn public_key_base64(secret_bytes: [u8; 32]) -> String {
    let secret = StaticSecret::from(secret_bytes);
    let public = PublicKey::from(&secret);
    STANDARD_NO_PAD.encode(public.as_bytes())
}

fn decode_public_key(encoded: &str) -> Result<PublicKey, String> {
    let bytes = STANDARD_NO_PAD
        .decode(encoded)
        .map_err(|_| "对端公钥格式无效。".to_string())?;
    let key: [u8; 32] = bytes
        .try_into()
        .map_err(|_| "对端公钥长度无效。".to_string())?;
    Ok(PublicKey::from(key))
}

fn derive_shared_key(
    secret_bytes: [u8; 32],
    peer_public_key: &str,
    room_code: &str,
) -> Result<[u8; 32], String> {
    let secret = StaticSecret::from(secret_bytes);
    let peer = decode_public_key(peer_public_key)?;
    let shared = secret.diffie_hellman(&peer);
    let hkdf = Hkdf::<Sha256>::new(Some(room_code.as_bytes()), shared.as_bytes());
    let mut key = [0_u8; 32];
    hkdf.expand(b"fangqiao-stream-v1", &mut key)
        .map_err(|_| "无法派生会话密钥。".to_string())?;
    Ok(key)
}

fn encrypt_frame(key: &[u8; 32], plaintext: &[u8]) -> Result<Vec<u8>, String> {
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|_| "无法初始化加密器。".to_string())?;
    let mut nonce_bytes = [0_u8; 12];
    getrandom::fill(&mut nonce_bytes).map_err(|error| format!("无法生成加密随机数：{error}"))?;
    let ciphertext = cipher
        .encrypt(Nonce::from_slice(&nonce_bytes), plaintext)
        .map_err(|_| "数据加密失败。".to_string())?;
    let mut frame = Vec::with_capacity(nonce_bytes.len() + ciphertext.len());
    frame.extend_from_slice(&nonce_bytes);
    frame.extend_from_slice(&ciphertext);
    Ok(frame)
}

fn decrypt_frame(key: &[u8; 32], frame: &[u8]) -> Result<Vec<u8>, String> {
    if frame.len() < 28 {
        return Err("收到过短的加密数据帧。".to_string());
    }
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|_| "无法初始化解密器。".to_string())?;
    cipher
        .decrypt(Nonce::from_slice(&frame[..12]), &frame[12..])
        .map_err(|_| "数据认证失败，连接已关闭。".to_string())
}

async fn send_json(socket: &mut RelaySocket, payload: Value) -> Result<(), String> {
    socket
        .send(Message::Text(payload.to_string().into()))
        .await
        .map_err(|error| format!("发送中继消息失败：{error}"))
}

async fn next_json(socket: &mut RelaySocket) -> Result<Value, String> {
    loop {
        match socket.next().await {
            Some(Ok(Message::Text(text))) => {
                return serde_json::from_str(&text)
                    .map_err(|error| format!("中继返回了无效消息：{error}"));
            }
            Some(Ok(Message::Close(frame))) => {
                let reason = frame
                    .map(|value| value.reason.to_string())
                    .unwrap_or_else(|| "中继连接已关闭".to_string());
                return Err(reason);
            }
            Some(Ok(_)) => continue,
            Some(Err(error)) => return Err(format!("中继连接错误：{error}")),
            None => return Err("中继连接意外结束。".to_string()),
        }
    }
}

fn parse_lan_announcement(message: &str, source_ip: &str) -> Option<LocalWorld> {
    let motd_start = message.find("[MOTD]")? + "[MOTD]".len();
    let motd_end = message[motd_start..].find("[/MOTD]")? + motd_start;
    let port_start = message.find("[AD]")? + "[AD]".len();
    let port_end = message[port_start..].find("[/AD]")? + port_start;
    let port = message[port_start..port_end].parse::<u16>().ok()?;
    let motd = message[motd_start..motd_end].trim().to_string();
    let host = source_ip.to_string();
    Some(LocalWorld {
        motd: if motd.is_empty() {
            "本地世界".to_string()
        } else {
            motd
        },
        endpoint: format!("{host}:{port}"),
        host,
        port,
        source: "multicast".to_string(),
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum LanLogEvent {
    Opened(u16),
    Closed,
}

#[derive(Default)]
struct LogDiscovery {
    worlds: Vec<LocalWorld>,
    logs_checked: usize,
    saw_open_record: bool,
    saw_closed_or_stale: bool,
}

fn parse_port_after_marker(line: &str, marker: &str) -> Option<u16> {
    let remainder = line.split_once(marker)?.1;
    let digits: String = remainder
        .chars()
        .skip_while(|character| !character.is_ascii_digit())
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse::<u16>().ok().filter(|port| *port > 0)
}

fn lan_log_event(line: &str) -> Option<LanLogEvent> {
    if line.contains("Stopping server") {
        return Some(LanLogEvent::Closed);
    }
    [
        "Started serving on",
        "Local game hosted on port",
        "本地游戏已在端口",
    ]
    .iter()
    .find_map(|marker| parse_port_after_marker(line, marker))
    .map(LanLogEvent::Opened)
}

fn active_lan_port_from_log(path: &Path) -> Result<(Option<u16>, bool, bool), String> {
    let file = fs::File::open(path)
        .map_err(|error| format!("无法读取 Minecraft 日志 {}：{error}", path.display()))?;
    let mut last_event = None;
    let mut saw_open_record = false;
    let mut saw_closed_record = false;
    for line in StdBufReader::new(file).lines().map_while(Result::ok) {
        if let Some(event) = lan_log_event(&line) {
            saw_open_record |= matches!(event, LanLogEvent::Opened(_));
            saw_closed_record |= matches!(event, LanLogEvent::Closed);
            last_event = Some(event);
        }
    }
    let port = match last_event {
        Some(LanLogEvent::Opened(port)) => Some(port),
        _ => None,
    };
    Ok((port, saw_open_record, saw_closed_record))
}

fn local_tcp_port_open(port: u16) -> bool {
    let address = std::net::SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port));
    std::net::TcpStream::connect_timeout(&address, Duration::from_millis(350)).is_ok()
}

fn discover_worlds_from_logs() -> LogDiscovery {
    let mut discovery = LogDiscovery::default();
    let mut worlds = HashMap::new();
    for path in minecraft_log_candidates() {
        discovery.logs_checked += 1;
        let Ok((port, saw_open_record, saw_closed_record)) = active_lan_port_from_log(&path) else {
            continue;
        };
        discovery.saw_open_record |= saw_open_record;
        discovery.saw_closed_or_stale |= saw_closed_record;
        let Some(port) = port else {
            continue;
        };
        if !local_tcp_port_open(port) {
            discovery.saw_closed_or_stale = true;
            continue;
        }
        let instance = minecraft_instance_name(&path);
        let endpoint = format!("127.0.0.1:{port}");
        worlds.insert(
            endpoint.clone(),
            LocalWorld {
                motd: format!("{instance}（日志自动识别）"),
                host: "127.0.0.1".to_string(),
                port,
                endpoint,
                source: "log".to_string(),
            },
        );
    }
    discovery.worlds = worlds.into_values().collect();
    discovery
        .worlds
        .sort_by(|left, right| left.endpoint.cmp(&right.endpoint));
    discovery
}

fn discover_worlds_from_multicast(timeout_ms: u64) -> Result<Vec<LocalWorld>, String> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))
        .map_err(|error| format!("无法创建局域网监听器：{error}"))?;
    socket
        .set_reuse_address(true)
        .map_err(|error| format!("无法设置端口复用：{error}"))?;
    #[cfg(unix)]
    socket
        .set_reuse_port(true)
        .map_err(|error| format!("无法设置端口复用：{error}"))?;
    socket
        .bind(&SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 4445).into())
        .map_err(|error| format!("无法监听 Minecraft 局域网公告：{error}"))?;
    let multicast_group = Ipv4Addr::new(224, 0, 2, 60);
    let mut joined_interface = false;
    if let Ok(interfaces) = if_addrs::get_if_addrs() {
        for interface in interfaces {
            if interface.is_loopback() || !interface.is_oper_up() {
                continue;
            }
            if let std::net::IpAddr::V4(ip) = interface.ip() {
                if socket.join_multicast_v4(&multicast_group, &ip).is_ok() {
                    joined_interface = true;
                }
            }
        }
    }
    if !joined_interface {
        socket
            .join_multicast_v4(&multicast_group, &Ipv4Addr::UNSPECIFIED)
            .map_err(|error| format!("无法加入局域网公告组：{error}"))?;
    }
    socket
        .set_read_timeout(Some(Duration::from_millis(250)))
        .map_err(|error| format!("无法设置监听超时：{error}"))?;

    let udp: std::net::UdpSocket = socket.into();
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let mut buffer = [0_u8; 2_048];
    let mut worlds: HashMap<String, LocalWorld> = HashMap::new();

    while Instant::now() < deadline {
        match udp.recv_from(&mut buffer) {
            Ok((length, source)) => {
                let message = String::from_utf8_lossy(&buffer[..length]);
                if let Some(world) = parse_lan_announcement(&message, &source.ip().to_string()) {
                    worlds.insert(world.endpoint.clone(), world);
                }
            }
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(error) => return Err(format!("读取局域网公告失败：{error}")),
        }
    }

    let mut results: Vec<_> = worlds.into_values().collect();
    results.sort_by(|left, right| left.endpoint.cmp(&right.endpoint));
    Ok(results)
}

fn empty_discovery_result(logs: &LogDiscovery) -> DiscoveryResult {
    if logs.saw_closed_or_stale {
        DiscoveryResult {
            worlds: Vec::new(),
            status: "closed".to_string(),
            message: "找到了 Minecraft 日志和上次开放的端口，但该端口目前没有监听。请进入世界后重新“对局域网开放”，再点击重新扫描。".to_string(),
        }
    } else if logs.logs_checked > 0 {
        DiscoveryResult {
            worlds: Vec::new(),
            status: "not-open".to_string(),
            message: "已经找到 Minecraft 日志，但还没有检测到“对局域网开放”的端口记录。请先在游戏中开放世界。".to_string(),
        }
    } else {
        DiscoveryResult {
            worlds: Vec::new(),
            status: "no-log".to_string(),
            message: "没有收到局域网广播，也没有在常见启动器目录中找到 Minecraft 日志。你仍可手动输入聊天栏显示的端口。".to_string(),
        }
    }
}

#[tauri::command]
async fn discover_worlds(timeout_ms: Option<u64>) -> Result<DiscoveryResult, String> {
    let initial_logs = tokio::task::spawn_blocking(discover_worlds_from_logs)
        .await
        .map_err(|error| format!("Minecraft 日志发现任务失败：{error}"))?;
    if !initial_logs.worlds.is_empty() {
        return Ok(DiscoveryResult {
            worlds: initial_logs.worlds,
            status: "found-log".to_string(),
            message: "已从 Minecraft latest.log 自动识别正在监听的本地端口，无需依赖局域网广播。"
                .to_string(),
        });
    }

    let timeout_ms = timeout_ms.unwrap_or(6_000).clamp(1_500, 12_000);
    let multicast_worlds =
        tokio::task::spawn_blocking(move || discover_worlds_from_multicast(timeout_ms))
            .await
            .map_err(|error| format!("局域网发现任务失败：{error}"))??;
    if !multicast_worlds.is_empty() {
        return Ok(DiscoveryResult {
            worlds: multicast_worlds,
            status: "found-multicast".to_string(),
            message: "已通过 Minecraft 局域网广播发现世界。".to_string(),
        });
    }

    let final_logs = tokio::task::spawn_blocking(discover_worlds_from_logs)
        .await
        .map_err(|error| format!("Minecraft 日志发现任务失败：{error}"))?;
    Ok(empty_discovery_result(&final_logs))
}

#[tauri::command]
async fn check_relay(relay_url: String) -> RelayStatus {
    let normalized = relay_url.trim().trim_end_matches('/');
    let embedded = normalized == "ws://127.0.0.1:8787"
        || normalized == "ws://localhost:8787"
        || normalized == "ws://[::1]:8787";
    let Ok(control_url) = relay_endpoint(normalized, "/control") else {
        return RelayStatus {
            online: false,
            embedded,
            latency_ms: None,
            message: "中继地址必须以 ws:// 或 wss:// 开头。".to_string(),
        };
    };

    match connect_relay_socket(&control_url, Duration::from_secs(3)).await {
        Ok(mut socket) => {
            let latency_ms = measure_relay_latency(&mut socket).await;
            let _ = socket.close(None).await;
            RelayStatus {
                online: true,
                embedded,
                latency_ms,
                message: relay_latency_message(normalized, embedded, latency_ms),
            }
        }
        Err(error) => RelayStatus {
            online: false,
            embedded,
            latency_ms: None,
            message: error,
        },
    }
}

#[tauri::command]
async fn create_room(
    app: AppHandle,
    state: State<'_, AppState>,
    input: CreateRoomInput,
) -> Result<RoomCreated, String> {
    if input.target_port == 0 {
        return Err("请选择有效的本地游戏端口。".to_string());
    }

    end_current_session(&state).await;
    let secret_bytes = random_secret()?;
    let public_key = public_key_base64(secret_bytes);
    let host_relay_url = host_relay_target(&input.relay_url, input.host_relay_url.as_deref())?;
    let p2p_endpoint = match p2p::create_endpoint(host_relay_url.starts_with("wss://")).await {
        Ok(endpoint) => Some(endpoint),
        Err(message) => {
            emit_session_event(
                &app,
                SessionEvent {
                    kind: "transport-fallback".into(),
                    request_id: None,
                    nickname: None,
                    message: Some(format!("{message} 房间仍可使用 WebSocket 中继。")),
                    connection_id: None,
                },
            );
            None
        }
    };
    let host_p2p_addr = p2p_endpoint
        .as_ref()
        .and_then(|endpoint| p2p::endpoint_addr_json(endpoint).ok());
    let control_url = relay_endpoint(&host_relay_url, "/control")?;
    let mut socket = connect_relay_socket(&control_url, Duration::from_secs(8))
        .await
        .map_err(|error| format!("无法连接中继服务：{error}"))?;

    send_json(
        &mut socket,
        json!({
            "type": "create_room",
            "nickname": input.nickname,
            "hostPublicKey": public_key,
            "hostP2pAddr": host_p2p_addr,
            "protocolVersion": TRANSPORT_PROTOCOL_VERSION,
            "ttlMinutes": input.ttl_minutes,
        }),
    )
    .await?;

    let response = tokio::time::timeout(Duration::from_secs(10), next_json(&mut socket))
        .await
        .map_err(|_| "创建房间超时。".to_string())??;
    if response["type"] != "room_created" {
        return Err(response["message"]
            .as_str()
            .unwrap_or("中继服务拒绝创建房间。")
            .to_string());
    }

    let code = response["code"]
        .as_str()
        .ok_or_else(|| "中继没有返回房间码。".to_string())?
        .to_string();
    let expires_at = response["expiresAt"]
        .as_u64()
        .ok_or_else(|| "中继没有返回房间有效期。".to_string())?;
    let (share_relay_url, relay_scope) = share_target(&input.relay_url, preferred_lan_ipv4());
    let share_code = format_share_code(&code, &share_relay_url);
    let keys: SharedKeys = Arc::new(Mutex::new(HashMap::new()));
    let p2p_authorizations: P2pAuthorizations = Arc::new(Mutex::new(HashMap::new()));
    let host_bridges: HostBridges = Arc::new(Mutex::new(HashMap::new()));
    let (command_tx, command_rx) = mpsc::unbounded_channel();
    let (cancel_tx, cancel_rx) = watch::channel(false);

    if let Some(endpoint) = p2p_endpoint.clone() {
        tokio::spawn(run_host_p2p_listener(
            app.clone(),
            endpoint,
            cancel_rx.clone(),
            code.clone(),
            input.target_port,
            p2p_authorizations.clone(),
            keys.clone(),
            host_bridges.clone(),
        ));
    }

    tokio::spawn(run_host_control(
        app,
        socket,
        command_rx,
        cancel_rx,
        host_relay_url.clone(),
        code.clone(),
        input.target_port,
        secret_bytes,
        keys,
        p2p_authorizations,
        host_bridges,
    ));

    *state.session.lock().await = Some(SessionHandle {
        command_tx,
        cancel_tx,
    });

    Ok(RoomCreated {
        code,
        share_code,
        share_relay_url,
        host_relay_url,
        relay_scope,
        expires_at,
        target_port: input.target_port,
        relay_url: input.relay_url,
        p2p_available: p2p_endpoint.is_some() && host_p2p_addr.is_some(),
    })
}

async fn run_host_control(
    app: AppHandle,
    socket: RelaySocket,
    mut commands: mpsc::UnboundedReceiver<ControlCommand>,
    mut cancel: watch::Receiver<bool>,
    relay_url: String,
    room_code: String,
    target_port: u16,
    secret_bytes: [u8; 32],
    keys: SharedKeys,
    p2p_authorizations: P2pAuthorizations,
    host_bridges: HostBridges,
) {
    let (mut writer, mut reader) = socket.split();
    let mut pending_public_keys: HashMap<String, String> = HashMap::new();
    let mut pending_p2p_ids: HashMap<String, EndpointId> = HashMap::new();
    let mut heartbeat = tokio::time::interval(CONTROL_HEARTBEAT_INTERVAL);
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    heartbeat.tick().await;
    let mut report_disconnect = true;

    loop {
        tokio::select! {
            _ = heartbeat.tick() => {
                if writer.send(Message::Ping(Vec::new().into())).await.is_err() {
                    break;
                }
            }
            _ = cancel.changed() => {
                report_disconnect = false;
                let _ = writer.send(Message::Text(json!({"type":"leave_room"}).to_string().into())).await;
                let _ = writer.close().await;
                break;
            }
            Some(command) = commands.recv() => {
                match command {
                    ControlCommand::Decide { request_id, approved } => {
                        if approved {
                            if let Some(peer_key) = pending_public_keys.get(&request_id) {
                                match derive_shared_key(secret_bytes, peer_key, &room_code) {
                                    Ok(key) => {
                                        keys.lock().await.insert(request_id.clone(), key);
                                    }
                                    Err(message) => {
                                        emit_session_event(&app, SessionEvent {
                                            kind: "error".into(),
                                            request_id: Some(request_id.clone()),
                                            nickname: None,
                                            message: Some(message),
                                            connection_id: None,
                                        });
                                        continue;
                                    }
                                }
                            }
                            if let Some(peer_id) = pending_p2p_ids.get(&request_id).copied() {
                                p2p_authorizations
                                    .lock()
                                    .await
                                    .insert(peer_id, request_id.clone());
                            }
                        } else if let Some(peer_id) = pending_p2p_ids.remove(&request_id) {
                            p2p_authorizations.lock().await.remove(&peer_id);
                        }
                        let payload = json!({
                            "type": "join_decision",
                            "requestId": request_id,
                            "approved": approved,
                        });
                        let _ = writer.send(Message::Text(payload.to_string().into())).await;
                    }
                    ControlCommand::Leave => {
                        report_disconnect = false;
                        let _ = writer.send(Message::Text(json!({"type":"leave_room"}).to_string().into())).await;
                        let _ = writer.close().await;
                        break;
                    }
                }
            }
            message = reader.next() => {
                let Some(message) = message else { break; };
                match message {
                    Ok(Message::Text(text)) => {
                        let Ok(value) = serde_json::from_str::<Value>(&text) else { continue; };
                        match value["type"].as_str().unwrap_or_default() {
                            "join_request" => {
                                let request_id = value["requestId"].as_str().unwrap_or_default().to_string();
                                let nickname = value["nickname"].as_str().unwrap_or("好友").to_string();
                                let public_key = value["clientPublicKey"].as_str().unwrap_or_default().to_string();
                                pending_public_keys.insert(request_id.clone(), public_key);
                                if let Some(peer_addr) = value["clientP2pAddr"].as_str() {
                                    if let Ok(peer_addr) = p2p::parse_endpoint_addr(peer_addr) {
                                        pending_p2p_ids.insert(request_id.clone(), peer_addr.id);
                                    }
                                }
                                emit_session_event(&app, SessionEvent {
                                    kind: "join-request".into(),
                                    request_id: Some(request_id),
                                    nickname: Some(nickname),
                                    message: None,
                                    connection_id: None,
                                });
                            }
                            "guest_joined" => {
                                emit_session_event(&app, SessionEvent {
                                    kind: "guest-joined".into(),
                                    request_id: value["requestId"].as_str().map(str::to_string),
                                    nickname: value["nickname"].as_str().map(str::to_string),
                                    message: None,
                                    connection_id: None,
                                });
                            }
                            "guest_left" => {
                                if let Some(request_id) = value["requestId"].as_str() {
                                    pending_public_keys.remove(request_id);
                                    if let Some(peer_id) = pending_p2p_ids.remove(request_id) {
                                        p2p_authorizations.lock().await.remove(&peer_id);
                                    } else {
                                        p2p_authorizations
                                            .lock()
                                            .await
                                            .retain(|_, authorized_request| authorized_request != request_id);
                                    }
                                }
                                emit_session_event(&app, SessionEvent {
                                    kind: "guest-left".into(),
                                    request_id: value["requestId"].as_str().map(str::to_string),
                                    nickname: value["nickname"].as_str().map(str::to_string),
                                    message: None,
                                    connection_id: None,
                                });
                            }
                            "stream_requested" => {
                                let request_id = value["requestId"].as_str().unwrap_or_default().to_string();
                                let connection_id = value["connectionId"].as_str().unwrap_or_default().to_string();
                                if let Some(key) = keys.lock().await.get(&request_id).copied() {
                                    let app_for_stream = app.clone();
                                    let relay_for_stream = relay_url.clone();
                                    let code_for_stream = room_code.clone();
                                    let bridges_for_stream = host_bridges.clone();
                                    tokio::spawn(async move {
                                        let log_snapshot = minecraft_log_snapshot();
                                        let result = run_host_stream(
                                            app_for_stream.clone(),
                                            &relay_for_stream,
                                            &code_for_stream,
                                            &request_id,
                                            &connection_id,
                                            target_port,
                                            key,
                                            bridges_for_stream,
                                        ).await;
                                        if let Some(diagnosis) =
                                            diagnosis_after_snapshot_with_retry(log_snapshot).await
                                        {
                                            emit_minecraft_diagnosis(&app_for_stream, diagnosis);
                                        }
                                        if let Err(message) = result {
                                            emit_session_event(&app_for_stream, SessionEvent {
                                                kind: "error".into(),
                                                request_id: Some(request_id),
                                                nickname: None,
                                                message: Some(message),
                                                connection_id: Some(connection_id),
                                            });
                                        }
                                    });
                                }
                            }
                            "room_expired" => {
                                emit_session_event(&app, SessionEvent {
                                    kind: "room-expired".into(),
                                    request_id: None,
                                    nickname: None,
                                    message: Some("房间已经过期。".into()),
                                    connection_id: None,
                                });
                                report_disconnect = false;
                                break;
                            }
                            "error" => {
                                emit_session_event(&app, SessionEvent {
                                    kind: "error".into(),
                                    request_id: None,
                                    nickname: None,
                                    message: value["message"].as_str().map(str::to_string),
                                    connection_id: None,
                                });
                            }
                            _ => {}
                        }
                    }
                    Ok(Message::Close(_)) | Err(_) => break,
                    _ => {}
                }
            }
        }
    }

    if report_disconnect {
        emit_session_event(
            &app,
            SessionEvent {
                kind: "session-ended".into(),
                request_id: None,
                nickname: None,
                message: Some(
                    "房间控制通道已断开。请重新创建房间，避免 Minecraft 一直等待到超时。".into(),
                ),
                connection_id: None,
            },
        );
    }
}

async fn run_host_stream(
    app: AppHandle,
    relay_url: &str,
    code: &str,
    request_id: &str,
    connection_id: &str,
    target_port: u16,
    key: [u8; 32],
    bridges: HostBridges,
) -> Result<(), String> {
    let websocket = open_paired_relay_stream(
        relay_url,
        code,
        request_id,
        connection_id,
        "host",
    )
    .await?;
    attach_host_carrier(
        app,
        bridges,
        request_id.to_string(),
        connection_id.to_string(),
        target_port,
        key,
        resilient::Carrier::websocket(websocket),
    )
    .await
}

fn host_bridge_key(request_id: &str, connection_id: &str) -> String {
    format!("{request_id}:{connection_id}")
}

async fn report_bridge_events(
    app: AppHandle,
    request_id: String,
    connection_id: String,
    mut events: mpsc::UnboundedReceiver<resilient::BridgeEvent>,
) {
    let mut stats_samples = 0_u32;
    while let Some(event) = events.recv().await {
        let message = match event {
            resilient::BridgeEvent::CarrierActive(kind) => {
                diagnostics::append(&app, "carrier-active", &request_id, &connection_id, json!({
                    "carrier": kind.label(),
                }));
                Some(format!("可靠会话已使用 {} 通道接通。", kind.label()))
            }
            resilient::BridgeEvent::CarrierLost { kind, reason } => {
                diagnostics::append(&app, "carrier-lost", &request_id, &connection_id, json!({
                    "carrier": kind.label(),
                    "reason": &reason,
                }));
                Some(format!(
                    "{} 通道停止传输：{reason} 正在保留 Minecraft 会话并恢复路径。",
                    kind.label()
                ))
            }
            resilient::BridgeEvent::Recovered(kind) => {
                diagnostics::append(&app, "carrier-recovered", &request_id, &connection_id, json!({
                    "carrier": kind.label(),
                }));
                Some(format!(
                    "Minecraft 会话未中断，已切换到 {} 通道继续传输。",
                    kind.label()
                ))
            }
            resilient::BridgeEvent::Stats {
                sent_bytes,
                received_bytes,
                unacked_bytes,
            } => {
                stats_samples = stats_samples.wrapping_add(1);
                if stats_samples % 10 == 0 {
                    diagnostics::append(&app, "traffic", &request_id, &connection_id, json!({
                        "sentBytes": sent_bytes,
                        "receivedBytes": received_bytes,
                        "unackedBytes": unacked_bytes,
                    }));
                }
                None
            }
        };
        if let Some(message) = message {
            emit_session_event(
                &app,
                SessionEvent {
                    kind: "transport-changed".into(),
                    request_id: Some(request_id.clone()),
                    nickname: None,
                    message: Some(message),
                    connection_id: Some(connection_id.clone()),
                },
            );
        }
    }
}

#[tauri::command]
fn diagnostic_log_path(app: AppHandle) -> Option<String> {
    diagnostics::current_path(&app)
}

#[allow(clippy::too_many_arguments)]
async fn attach_host_carrier(
    app: AppHandle,
    bridges: HostBridges,
    request_id: String,
    connection_id: String,
    target_port: u16,
    key: [u8; 32],
    carrier: resilient::Carrier,
) -> Result<(), String> {
    let map_key = host_bridge_key(&request_id, &connection_id);
    let existing = bridges.lock().await.get(&map_key).cloned();
    let carrier = if let Some(sender) = existing {
        match sender.send(carrier).await {
            Ok(()) => return Ok(()),
            Err(error) => {
                bridges.lock().await.remove(&map_key);
                error.0
            }
        }
    } else {
        carrier
    };

    let tcp = TcpStream::connect(("127.0.0.1", target_port))
        .await
        .map_err(|error| format!("无法连接本地世界 127.0.0.1:{target_port}：{error}"))?;
    tcp.set_nodelay(true)
        .map_err(|error| format!("无法启用本地世界低延迟模式：{error}"))?;
    let (replacement_tx, replacement_rx) = mpsc::channel(3);
    let (reconnect_tx, _reconnect_rx) = mpsc::unbounded_channel();
    let (event_tx, event_rx) = mpsc::unbounded_channel();
    bridges
        .lock()
        .await
        .insert(map_key.clone(), replacement_tx);
    tokio::spawn(report_bridge_events(
        app.clone(),
        request_id.clone(),
        connection_id.clone(),
        event_rx,
    ));
    tokio::spawn(async move {
        let result = resilient::bridge(
            tcp,
            carrier,
            key,
            replacement_rx,
            reconnect_tx,
            event_tx,
        )
        .await;
        bridges.lock().await.remove(&map_key);
        if let Err(message) = result {
            emit_session_event(
                &app,
                SessionEvent {
                    kind: "error".into(),
                    request_id: Some(request_id),
                    nickname: None,
                    message: Some(message),
                    connection_id: Some(connection_id),
                },
            );
        }
    });
    Ok(())
}

async fn run_host_p2p_listener(
    app: AppHandle,
    endpoint: Endpoint,
    mut cancel: watch::Receiver<bool>,
    room_code: String,
    target_port: u16,
    authorizations: P2pAuthorizations,
    keys: SharedKeys,
    bridges: HostBridges,
) {
    loop {
        tokio::select! {
            _ = cancel.changed() => break,
            incoming = endpoint.accept() => {
                let Some(incoming) = incoming else { break; };
                let app_for_connection = app.clone();
                let code_for_connection = room_code.clone();
                let authorizations_for_connection = authorizations.clone();
                let bridges_for_connection = bridges.clone();
                let keys_for_connection = keys.clone();
                tokio::spawn(async move {
                    let connection = match incoming.await {
                        Ok(connection) => connection,
                        Err(_) => return,
                    };
                    let peer_id = connection.remote_id();
                    let Some(authorized_request) = authorizations_for_connection
                        .lock()
                        .await
                        .get(&peer_id)
                        .cloned()
                    else {
                        connection.close(1_u32.into(), b"not authorized");
                        return;
                    };

                    let result = async {
                        let (mut send, mut recv) = tokio::time::timeout(
                            p2p::CONNECT_TIMEOUT,
                            connection.accept_bi(),
                        )
                        .await
                        .map_err(|_| "好友没有及时打开 UDP/QUIC 游戏流。".to_string())?
                        .map_err(|error| format!("接受 UDP/QUIC 游戏流失败：{error}"))?;
                        let handshake = tokio::time::timeout(
                            p2p::CONNECT_TIMEOUT,
                            p2p::read_handshake(&mut recv),
                        )
                        .await
                        .map_err(|_| "读取 UDP/QUIC 游戏流握手超时。".to_string())??;
                        if handshake.code != code_for_connection
                            || handshake.request_id != authorized_request
                        {
                            return Err("UDP/QUIC 游戏流授权信息不匹配。".to_string());
                        }

                        let direct = p2p::transport_status(&connection).direct;
                        if !direct {
                            connection.close(0_u32.into(), b"direct path required");
                            return Err(
                                "房主侧没有验证到端到端 UDP/QUIC 直连，已拒绝打开游戏流。"
                                    .to_string(),
                            );
                        }
                        send.write_all(&[p2p::READY_BYTE])
                            .await
                            .map_err(|error| format!("确认 UDP/QUIC 游戏流失败：{error}"))?;
                        let key = keys_for_connection
                            .lock()
                            .await
                            .get(&authorized_request)
                            .copied()
                            .ok_or_else(|| "UDP/QUIC 会话密钥尚未就绪。".to_string())?;
                        attach_host_carrier(
                            app_for_connection.clone(),
                            bridges_for_connection,
                            authorized_request.clone(),
                            handshake.connection_id,
                            target_port,
                            key,
                            resilient::Carrier::quic(connection.clone(), send, recv),
                        )
                        .await
                    }
                    .await;
                    if let Err(message) = result {
                        emit_session_event(&app_for_connection, SessionEvent {
                            kind: "error".into(),
                            request_id: Some(authorized_request),
                            nickname: None,
                            message: Some(message),
                            connection_id: None,
                        });
                    }
                });
            }
        }
    }
    endpoint.close().await;
}

#[tauri::command]
async fn respond_join_request(
    state: State<'_, AppState>,
    request_id: String,
    approved: bool,
) -> Result<(), String> {
    let guard = state.session.lock().await;
    let session = guard
        .as_ref()
        .ok_or_else(|| "当前没有正在运行的房间。".to_string())?;
    session
        .command_tx
        .send(ControlCommand::Decide {
            request_id,
            approved,
        })
        .map_err(|_| "房间控制通道已经关闭。".to_string())
}

#[tauri::command]
async fn join_room(
    app: AppHandle,
    state: State<'_, AppState>,
    input: JoinRoomInput,
) -> Result<RoomJoined, String> {
    end_current_session(&state).await;
    let (code, effective_relay_url, used_invite_relay) =
        parse_join_target(&input.code, &input.relay_url)?;

    let secret_bytes = random_secret()?;
    let public_key = public_key_base64(secret_bytes);
    let guest_p2p_endpoint =
        match p2p::create_endpoint(effective_relay_url.starts_with("wss://")).await {
            Ok(endpoint) => Some(endpoint),
            Err(message) => {
                emit_session_event(
                    &app,
                    SessionEvent {
                        kind: "transport-fallback".into(),
                        request_id: None,
                        nickname: None,
                        message: Some(format!("{message} 将使用兼容的 WebSocket 中继。")),
                        connection_id: None,
                    },
                );
                None
            }
        };
    let client_p2p_addr = guest_p2p_endpoint
        .as_ref()
        .and_then(|endpoint| p2p::endpoint_addr_json(endpoint).ok());
    let control_url = relay_endpoint(&effective_relay_url, "/control")?;
    let mut socket = connect_relay_socket(&control_url, Duration::from_secs(8))
        .await
        .map_err(|error| {
            if used_invite_relay {
                format!(
                    "无法连接房主的中继 {effective_relay_url}：{error}。请确认两台电脑在同一局域网，或使用公网 wss:// 中继。"
                )
            } else {
                format!("无法连接中继服务：{error}")
            }
        })?;
    send_json(
        &mut socket,
        json!({
            "type": "join_room",
            "code": code,
            "nickname": input.nickname,
            "clientPublicKey": public_key,
            "clientP2pAddr": client_p2p_addr,
            "protocolVersion": TRANSPORT_PROTOCOL_VERSION,
        }),
    )
    .await?;

    let mut request_id = String::new();
    let approval = tokio::time::timeout(Duration::from_secs(120), async {
        loop {
            let value = next_json(&mut socket).await?;
            match value["type"].as_str().unwrap_or_default() {
                "join_pending" => {
                    request_id = value["requestId"].as_str().unwrap_or_default().to_string();
                    emit_session_event(
                        &app,
                        SessionEvent {
                            kind: "join-pending".into(),
                            request_id: Some(request_id.clone()),
                            nickname: value["hostNickname"].as_str().map(str::to_string),
                            message: Some("正在等待房主批准。".into()),
                            connection_id: None,
                        },
                    );
                }
                "join_approved" => return Ok::<Value, String>(value),
                "join_rejected" => {
                    return Err(value["reason"]
                        .as_str()
                        .unwrap_or("加入请求被拒绝。")
                        .to_string())
                }
                "room_closed" => {
                    return Err(value["reason"]
                        .as_str()
                        .unwrap_or("房间已经关闭。")
                        .to_string())
                }
                _ => {}
            }
        }
    })
    .await
    .map_err(|_| "等待房主批准超时。".to_string())??;

    let host_public_key = approval["hostPublicKey"]
        .as_str()
        .ok_or_else(|| "房主没有提供加密公钥。".to_string())?;
    let host_protocol = approval["protocolVersion"].as_u64().unwrap_or(1);
    if host_protocol != TRANSPORT_PROTOCOL_VERSION {
        return Err(format!(
            "房主使用旧版方桥协议（{host_protocol}），本机需要协议 {}。请让双方都更新到 v0.5.0 后重新创建房间。",
            TRANSPORT_PROTOCOL_VERSION
        ));
    }
    let shared_key = derive_shared_key(secret_bytes, host_public_key, &code)?;
    let host_nickname = approval["hostNickname"]
        .as_str()
        .unwrap_or("房主")
        .to_string();
    let expires_at = approval["expiresAt"].as_u64().unwrap_or_default();
    if request_id.is_empty() {
        request_id = approval["requestId"]
            .as_str()
            .unwrap_or_default()
            .to_string();
    }
    let host_p2p_addr = approval["hostP2pAddr"]
        .as_str()
        .and_then(|value| p2p::parse_endpoint_addr(value).ok());
    let p2p_target = guest_p2p_endpoint.zip(host_p2p_addr);
    let p2p_available = p2p_target.is_some();

    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .map_err(|error| format!("无法创建本地连接端口：{error}"))?;
    let local_port = listener
        .local_addr()
        .map_err(|error| format!("无法读取本地连接端口：{error}"))?
        .port();

    let (command_tx, command_rx) = mpsc::unbounded_channel();
    let (cancel_tx, cancel_rx) = watch::channel(false);
    tokio::spawn(run_guest_control(
        app.clone(),
        socket,
        command_rx,
        cancel_rx.clone(),
    ));
    tokio::spawn(run_guest_listener(
        app,
        listener,
        cancel_rx,
        effective_relay_url.clone(),
        code.clone(),
        request_id.clone(),
        shared_key,
        p2p_target,
        input.strict_direct,
    ));

    *state.session.lock().await = Some(SessionHandle {
        command_tx,
        cancel_tx,
    });

    Ok(RoomJoined {
        code,
        request_id,
        host_nickname,
        local_port,
        expires_at,
        relay_url: effective_relay_url,
        used_invite_relay,
        p2p_available,
    })
}

async fn run_guest_control(
    app: AppHandle,
    socket: RelaySocket,
    mut commands: mpsc::UnboundedReceiver<ControlCommand>,
    mut cancel: watch::Receiver<bool>,
) {
    let (mut writer, mut reader) = socket.split();
    let mut heartbeat = tokio::time::interval(CONTROL_HEARTBEAT_INTERVAL);
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    heartbeat.tick().await;
    let mut report_disconnect = true;
    loop {
        tokio::select! {
            _ = heartbeat.tick() => {
                if writer.send(Message::Ping(Vec::new().into())).await.is_err() {
                    break;
                }
            }
            _ = cancel.changed() => {
                report_disconnect = false;
                let _ = writer.send(Message::Text(json!({"type":"leave_room"}).to_string().into())).await;
                let _ = writer.close().await;
                break;
            }
            Some(command) = commands.recv() => {
                if matches!(command, ControlCommand::Leave) {
                    report_disconnect = false;
                    let _ = writer.send(Message::Text(json!({"type":"leave_room"}).to_string().into())).await;
                    let _ = writer.close().await;
                    break;
                }
            }
            message = reader.next() => {
                match message {
                    Some(Ok(Message::Text(text))) => {
                        if let Ok(value) = serde_json::from_str::<Value>(&text) {
                            if value["type"] == "room_closed" {
                                emit_session_event(&app, SessionEvent {
                                    kind: "room-closed".into(),
                                    request_id: None,
                                    nickname: None,
                                    message: value["reason"].as_str().map(str::to_string),
                                    connection_id: None,
                                });
                                report_disconnect = false;
                                break;
                            }
                        }
                    }
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                    _ => {}
                }
            }
        }
    }

    if report_disconnect {
        emit_session_event(
            &app,
            SessionEvent {
                kind: "session-ended".into(),
                request_id: None,
                nickname: None,
                message: Some("与房主的控制通道已断开。请重新加入房间后再连接 Minecraft。".into()),
                connection_id: None,
            },
        );
    }
}

async fn run_guest_listener(
    app: AppHandle,
    listener: TcpListener,
    mut cancel: watch::Receiver<bool>,
    relay_url: String,
    code: String,
    request_id: String,
    key: [u8; 32],
    p2p_target: Option<(Endpoint, iroh::EndpointAddr)>,
    strict_direct: bool,
) {
    loop {
        tokio::select! {
            _ = cancel.changed() => break,
            accepted = listener.accept() => {
                match accepted {
                    Ok((tcp, _)) => {
                        if let Err(error) = tcp.set_nodelay(true) {
                            emit_session_event(&app, SessionEvent {
                                kind: "error".into(),
                                request_id: Some(request_id.clone()),
                                nickname: None,
                                message: Some(format!("无法启用本地连接低延迟模式：{error}")),
                                connection_id: None,
                            });
                        }
                        let connection_id = Uuid::new_v4().to_string();
                        let app_for_stream = app.clone();
                        let relay_for_stream = relay_url.clone();
                        let code_for_stream = code.clone();
                        let request_for_stream = request_id.clone();
                        let p2p_for_stream = p2p_target.clone();
                        tokio::spawn(async move {
                            emit_session_event(&app_for_stream, SessionEvent {
                                kind: "game-connecting".into(),
                                request_id: Some(request_for_stream.clone()),
                                nickname: None,
                                message: Some(
                                    "Minecraft 已连接本地端口，正在配对远端数据流。".into(),
                                ),
                                connection_id: Some(connection_id.clone()),
                            });
                            let setup_started = Instant::now();
                            let log_snapshot = minecraft_log_snapshot();
                            let (ready_tx, mut ready_rx) = oneshot::channel();
                            let stream = run_guest_stream(
                                app_for_stream.clone(),
                                &relay_for_stream,
                                &code_for_stream,
                                &request_for_stream,
                                &connection_id,
                                tcp,
                                key,
                                p2p_for_stream,
                                strict_direct,
                                Some(ready_tx),
                            );
                            tokio::pin!(stream);
                            let result = tokio::select! {
                                ready = &mut ready_rx => {
                                    if let Ok(ready) = ready {
                                        emit_session_event(&app_for_stream, SessionEvent {
                                            kind: "game-connected".into(),
                                            request_id: Some(request_for_stream.clone()),
                                            nickname: None,
                                            message: Some(ready.message(
                                                setup_started.elapsed().as_millis()
                                            )),
                                            connection_id: Some(connection_id.clone()),
                                        });
                                    }
                                    stream.await
                                }
                                result = &mut stream => result,
                            };
                            emit_session_event(&app_for_stream, SessionEvent {
                                kind: "game-disconnected".into(),
                                request_id: Some(request_for_stream.clone()),
                                nickname: None,
                                message: Some("Minecraft 已断开本地桥接端口。".into()),
                                connection_id: Some(connection_id.clone()),
                            });
                            if let Some(diagnosis) =
                                diagnosis_after_snapshot_with_retry(log_snapshot).await
                            {
                                emit_minecraft_diagnosis(&app_for_stream, diagnosis);
                            }
                            if let Err(message) = result {
                                emit_session_event(&app_for_stream, SessionEvent {
                                    kind: "error".into(),
                                    request_id: Some(request_for_stream.clone()),
                                    nickname: None,
                                    message: Some(message),
                                    connection_id: Some(connection_id.clone()),
                                });
                            }
                        });
                    }
                    Err(error) => {
                        emit_session_event(&app, SessionEvent {
                            kind: "error".into(),
                            request_id: None,
                            nickname: None,
                            message: Some(format!("本地桥接端口发生错误：{error}")),
                            connection_id: None,
                        });
                        break;
                    }
                }
            }
        }
    }
    if let Some((endpoint, _)) = p2p_target {
        endpoint.close().await;
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_guest_stream(
    app: AppHandle,
    relay_url: &str,
    code: &str,
    request_id: &str,
    connection_id: &str,
    tcp: TcpStream,
    key: [u8; 32],
    p2p_target: Option<(Endpoint, iroh::EndpointAddr)>,
    strict_direct: bool,
    mut ready_tx: Option<oneshot::Sender<StreamReady>>,
) -> Result<(), String> {
    let handshake = p2p::StreamHandshake {
        code: code.to_string(),
        request_id: request_id.to_string(),
        connection_id: connection_id.to_string(),
    };
    let mut initial_kind = resilient::CarrierKind::WebSocket;
    let initial = if let Some((endpoint, host_addr)) = p2p_target.as_ref() {
        match p2p::open_stream(endpoint, host_addr.clone(), &handshake).await {
            Ok((connection, send, recv, status)) => {
                if status.direct {
                    initial_kind = resilient::CarrierKind::QuicDirect;
                    if let Some(sender) = ready_tx.take() {
                        let _ = sender.send(StreamReady::P2p { rtt_ms: status.rtt_ms });
                    }
                    resilient::Carrier::quic(connection, send, recv)
                } else {
                    connection.close(0_u32.into(), b"external quic relay disabled");
                    if strict_direct {
                        return Err("严格直连已开启，但当前只建立了外部 QUIC 中继路径；方桥已拒绝传输游戏数据。".to_string());
                    }
                    emit_session_event(&app, SessionEvent {
                        kind: "transport-fallback".into(),
                        request_id: Some(request_id.to_string()),
                        nickname: None,
                        message: Some("没有验证到端到端 UDP 直连；按照轻依赖策略改用方桥现有 WebSocket 通道，不传输到外部免费 QUIC 中继。".into()),
                        connection_id: Some(connection_id.to_string()),
                    });
                    let websocket = open_paired_relay_stream(
                        relay_url,
                        code,
                        request_id,
                        connection_id,
                        "guest",
                    )
                    .await?;
                    if let Some(sender) = ready_tx.take() {
                        let _ = sender.send(StreamReady::WebSocket);
                    }
                    resilient::Carrier::websocket(websocket)
                }
            }
            Err(error) => {
                if strict_direct {
                    return Err(format!("严格直连已开启，UDP/QUIC 直连失败：{error}"));
                }
                emit_session_event(
                    &app,
                    SessionEvent {
                        kind: "transport-fallback".into(),
                        request_id: Some(request_id.to_string()),
                        nickname: None,
                        message: Some(format!("{error} 正在使用现有 WebSocket 紧急通道。")),
                        connection_id: Some(connection_id.to_string()),
                    },
                );
                let websocket = open_paired_relay_stream(
                    relay_url,
                    code,
                    request_id,
                    connection_id,
                    "guest",
                )
                .await?;
                if let Some(sender) = ready_tx.take() {
                    let _ = sender.send(StreamReady::WebSocket);
                }
                resilient::Carrier::websocket(websocket)
            }
        }
    } else {
        if strict_direct {
            return Err("严格直连已开启，但双方没有交换到可用的 UDP/QUIC 地址。".to_string());
        }
        let websocket = open_paired_relay_stream(
            relay_url,
            code,
            request_id,
            connection_id,
            "guest",
        )
        .await?;
        if let Some(sender) = ready_tx.take() {
            let _ = sender.send(StreamReady::WebSocket);
        }
        resilient::Carrier::websocket(websocket)
    };

    let (replacement_tx, replacement_rx) = mpsc::channel(3);
    let (reconnect_tx, reconnect_rx) = mpsc::unbounded_channel();
    let (event_tx, event_rx) = mpsc::unbounded_channel();
    tokio::spawn(report_bridge_events(
        app.clone(),
        request_id.to_string(),
        connection_id.to_string(),
        event_rx,
    ));
    let recovery = tokio::spawn(run_guest_recovery(
        app,
        relay_url.to_string(),
        code.to_string(),
        request_id.to_string(),
        connection_id.to_string(),
        handshake,
        p2p_target,
        initial_kind,
        strict_direct,
        replacement_tx,
        reconnect_rx,
    ));
    let result = resilient::bridge(
        tcp,
        initial,
        key,
        replacement_rx,
        reconnect_tx,
        event_tx,
    )
    .await;
    recovery.abort();
    result
}

#[allow(clippy::too_many_arguments)]
async fn run_guest_recovery(
    app: AppHandle,
    relay_url: String,
    code: String,
    request_id: String,
    connection_id: String,
    handshake: p2p::StreamHandshake,
    p2p_target: Option<(Endpoint, iroh::EndpointAddr)>,
    initial_kind: resilient::CarrierKind,
    strict_direct: bool,
    replacements: mpsc::Sender<resilient::Carrier>,
    mut reconnect_requests: mpsc::UnboundedReceiver<()>,
) {
    let mut current_kind = initial_kind;
    loop {
        let should_probe_direct = current_kind == resilient::CarrierKind::WebSocket
            && p2p_target.is_some();
        if should_probe_direct {
            tokio::select! {
                request = reconnect_requests.recv() => {
                    if request.is_none() { return; }
                }
                _ = tokio::time::sleep(DIRECT_RETRY_COOLDOWN) => {
                    if let Some((endpoint, host_addr)) = p2p_target.as_ref() {
                        if let Ok(Ok((connection, send, recv, status))) = tokio::time::timeout(
                            ACTIVE_RECOVERY_BUDGET,
                            p2p::open_stream(endpoint, host_addr.clone(), &handshake),
                        ).await {
                            if status.direct {
                                if replacements.send(resilient::Carrier::quic(
                                    connection,
                                    send,
                                    recv,
                                )).await.is_err() {
                                    return;
                                }
                                current_kind = resilient::CarrierKind::QuicDirect;
                                emit_session_event(&app, SessionEvent {
                                    kind: "transport-changed".into(),
                                    request_id: Some(request_id.clone()),
                                    nickname: None,
                                    message: Some("直连连续冷却后重新验证成功，准备恢复 UDP/QUIC 直连。".into()),
                                    connection_id: Some(connection_id.clone()),
                                });
                            } else {
                                connection.close(0_u32.into(), b"direct path required");
                            }
                            continue;
                        }
                    }
                    continue;
                }
            }
        } else if reconnect_requests.recv().await.is_none() {
            return;
        }

        if strict_direct {
            if let Some((endpoint, host_addr)) = p2p_target.as_ref() {
                if let Ok(Ok((connection, send, recv, status))) = tokio::time::timeout(
                    ACTIVE_RECOVERY_BUDGET,
                    p2p::open_stream(endpoint, host_addr.clone(), &handshake),
                ).await {
                    if status.direct {
                        if replacements.send(resilient::Carrier::quic(
                            connection,
                            send,
                            recv,
                        )).await.is_err() {
                            return;
                        }
                        current_kind = resilient::CarrierKind::QuicDirect;
                        continue;
                    }
                    connection.close(0_u32.into(), b"direct path required");
                }
            }
            emit_session_event(&app, SessionEvent {
                kind: "transport-fallback".into(),
                request_id: Some(request_id.clone()),
                nickname: None,
                message: Some("严格直连恢复失败；根据隐私设置，方桥没有启用 WebSocket 紧急通道。".into()),
                connection_id: Some(connection_id.clone()),
            });
            continue;
        }

        // During an active-session failure, prefer the already-existing relay
        // instead of waiting for another NAT attempt. This keeps recovery below
        // Minecraft's keepalive deadline without adding a new service.
        let recovered = tokio::time::timeout(
            ACTIVE_RECOVERY_BUDGET,
            open_paired_relay_stream(
                &relay_url,
                &code,
                &request_id,
                &connection_id,
                "guest",
            ),
        )
        .await;
        match recovered {
            Ok(Ok(websocket)) => {
                if replacements
                    .send(resilient::Carrier::websocket(websocket))
                    .await
                    .is_err()
                {
                    return;
                }
                current_kind = resilient::CarrierKind::WebSocket;
            }
            Ok(Err(error)) => {
                emit_session_event(&app, SessionEvent {
                    kind: "transport-fallback".into(),
                    request_id: Some(request_id.clone()),
                    nickname: None,
                    message: Some(format!("紧急 WebSocket 通道恢复失败：{error}")),
                    connection_id: Some(connection_id.clone()),
                });
            }
            Err(_) => {
                emit_session_event(&app, SessionEvent {
                    kind: "transport-fallback".into(),
                    request_id: Some(request_id.clone()),
                    nickname: None,
                    message: Some("紧急 WebSocket 通道未能在 6 秒内完成配对。".into()),
                    connection_id: Some(connection_id.clone()),
                });
            }
        }
    }
}

async fn monitor_p2p_path(
    app: AppHandle,
    connection: iroh::endpoint::Connection,
    request_id: String,
    connection_id: String,
    mut direct: bool,
) {
    let mut events = connection.path_events();
    while let Some(event) = events.next().await {
        if matches!(event, iroh::endpoint::PathEvent::Selected { .. }) {
            let status = p2p::transport_status(&connection);
            if status.direct == direct {
                continue;
            }
            direct = status.direct;
            let message = if direct {
                format!(
                    "UDP/QUIC 已自动切换为点对点直连{}，后续区块数据不再经过中继。",
                    status
                        .rtt_ms
                        .map(|value| format!("，往返延迟约 {value} ms"))
                        .unwrap_or_default()
                )
            } else {
                "点对点路径暂时不可用，UDP/QUIC 已无缝切回加密中继并继续尝试直连。".to_string()
            };
            emit_session_event(
                &app,
                SessionEvent {
                    kind: "transport-changed".into(),
                    request_id: Some(request_id.clone()),
                    nickname: None,
                    message: Some(message),
                    connection_id: Some(connection_id.clone()),
                },
            );
        }
    }
}

async fn open_paired_relay_stream(
    relay_url: &str,
    code: &str,
    request_id: &str,
    connection_id: &str,
    role: &str,
) -> Result<RelaySocket, String> {
    let stream_url = relay_endpoint(relay_url, "/stream")?;
    let deadline = Instant::now() + STREAM_SETUP_TIMEOUT;
    let mut last_error = "中继没有响应。".to_string();
    let mut attempts = 0;

    for attempt in 1..=STREAM_PAIR_ATTEMPTS {
        attempts = attempt;
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }

        let connect_timeout = remaining.min(Duration::from_secs(5));
        let mut websocket = match connect_relay_socket(&stream_url, connect_timeout).await {
            Ok(socket) => socket,
            Err(error) => {
                last_error = error;
                if attempt < STREAM_PAIR_ATTEMPTS {
                    tokio::time::sleep(Duration::from_millis(STREAM_RETRY_DELAYS_MS[attempt - 1]))
                        .await;
                }
                continue;
            }
        };

        let handshake = json!({
            "type": "open_stream",
            "role": role,
            "code": code,
            "requestId": request_id,
            "connectionId": connection_id,
        });
        if let Err(error) = send_json(&mut websocket, handshake).await {
            last_error = error;
            let _ = websocket.close(None).await;
            continue;
        }

        let remaining = deadline.saturating_duration_since(Instant::now());
        let pair_timeout = remaining.min(Duration::from_secs(7));
        if pair_timeout.is_zero() {
            let _ = websocket.close(None).await;
            break;
        }

        match tokio::time::timeout(pair_timeout, next_json(&mut websocket)).await {
            Ok(Ok(ready)) if ready["type"] == "stream_ready" => return Ok(websocket),
            Ok(Ok(ready)) => {
                last_error = ready["message"]
                    .as_str()
                    .unwrap_or("中继没有正确配对数据流。")
                    .to_string();
            }
            Ok(Err(error)) => {
                last_error = error;
            }
            Err(_) => {
                last_error = format!("第 {attempt} 次等待数据流配对超时。");
            }
        }
        let _ = websocket.close(None).await;

        if last_error.contains("未授权")
            || last_error.contains("房间已经")
            || last_error.contains("找不到这个房间")
        {
            break;
        }
        if attempt < STREAM_PAIR_ATTEMPTS {
            tokio::time::sleep(Duration::from_millis(STREAM_RETRY_DELAYS_MS[attempt - 1])).await;
        }
    }

    Err(format!(
        "无法建立 Minecraft 数据流，已在 {} 秒内自动尝试 {attempts} 次：{last_error}",
        STREAM_SETUP_TIMEOUT.as_secs()
    ))
}

async fn run_encrypted_stream(
    relay_url: &str,
    code: &str,
    request_id: &str,
    connection_id: &str,
    role: &str,
    tcp: TcpStream,
    key: [u8; 32],
    mut ready_tx: Option<oneshot::Sender<StreamReady>>,
) -> Result<(), String> {
    tcp.set_nodelay(true)
        .map_err(|error| format!("无法启用 Minecraft TCP 低延迟模式：{error}"))?;
    let websocket =
        open_paired_relay_stream(relay_url, code, request_id, connection_id, role).await?;
    if let Some(sender) = ready_tx.take() {
        let _ = sender.send(StreamReady::WebSocket);
    }

    let (mut tcp_read, mut tcp_write) = tcp.into_split();
    let (mut ws_write, mut ws_read) = websocket.split();
    let mut buffer = vec![0_u8; 64 * 1024];
    let mut heartbeat = tokio::time::interval(CONTROL_HEARTBEAT_INTERVAL);
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    heartbeat.tick().await;

    loop {
        tokio::select! {
            _ = heartbeat.tick() => {
                ws_write.send(Message::Ping(Vec::new().into())).await
                    .map_err(|error| format!("发送连接保活消息失败：{error}"))?;
            }
            read = tcp_read.read(&mut buffer) => {
                let length = read.map_err(|error| format!("读取本地连接失败：{error}"))?;
                if length == 0 {
                    let _ = ws_write.close().await;
                    return Ok(());
                }
                let frame = encrypt_frame(&key, &buffer[..length])?;
                ws_write.send(Message::Binary(frame.into())).await
                    .map_err(|error| format!("发送加密数据失败：{error}"))?;
            }
            message = ws_read.next() => {
                match message {
                    Some(Ok(Message::Binary(frame))) => {
                        let plaintext = decrypt_frame(&key, &frame)?;
                        tcp_write.write_all(&plaintext).await
                            .map_err(|error| format!("写入本地连接失败：{error}"))?;
                    }
                    Some(Ok(Message::Ping(data))) => {
                        ws_write.send(Message::Pong(data)).await
                            .map_err(|error| format!("回复中继保活消息失败：{error}"))?;
                    }
                    Some(Ok(Message::Pong(_))) => {}
                    Some(Ok(Message::Close(frame))) => {
                        let reason = frame
                            .map(|value| value.reason.to_string())
                            .filter(|value| !value.is_empty())
                            .unwrap_or_else(|| "对端已断开".to_string());
                        return Err(format!("Minecraft 数据流已关闭：{reason}"));
                    }
                    Some(Ok(Message::Text(text))) => {
                        return Err(format!("中继返回了意外的数据流消息：{text}"));
                    }
                    Some(Ok(_)) => {}
                    Some(Err(error)) => {
                        return Err(format!("Minecraft 数据流连接错误：{error}"));
                    }
                    None => {
                        return Err("Minecraft 数据流意外结束。".to_string());
                    }
                }
            }
        }
    }
}

async fn end_current_session(state: &State<'_, AppState>) {
    if let Some(session) = state.session.lock().await.take() {
        let _ = session.cancel_tx.send(true);
        let _ = session.command_tx.send(ControlCommand::Leave);
    }
}

#[tauri::command]
async fn end_session(state: State<'_, AppState>) -> Result<(), String> {
    end_current_session(&state).await;
    stop_quick_tunnel_inner(&state).await;
    Ok(())
}

fn normalize_proxy_url(value: &str) -> Option<String> {
    let value = value.trim().trim_matches(['\'', '"']);
    if value.is_empty() || value.eq_ignore_ascii_case("direct") {
        return None;
    }
    if value.contains("://") {
        Some(value.to_string())
    } else {
        Some(format!("http://{value}"))
    }
}

fn proxy_url_from_mapping(value: &str) -> Option<String> {
    if !value.contains('=') {
        return normalize_proxy_url(value);
    }

    let mut fallback = None;
    for item in value.split(';') {
        let Some((kind, address)) = item.split_once('=') else {
            continue;
        };
        let normalized = normalize_proxy_url(address);
        match kind.trim().to_ascii_lowercase().as_str() {
            "https" if normalized.is_some() => return normalized,
            "http" if fallback.is_none() => fallback = normalized,
            _ => {}
        }
    }
    fallback
}

fn proxy_url_from_host_port(host: &str, port: &str) -> Option<String> {
    let host = host.trim().trim_matches(['\'', '"']);
    let port = port.trim().trim_matches(['\'', '"']);
    if host.is_empty() || port.parse::<u16>().ok()? == 0 {
        return None;
    }
    if host.contains("://") {
        return normalize_proxy_url(host);
    }
    let host = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_string()
    };
    Some(format!("http://{host}:{port}"))
}

fn proxy_url_from_environment() -> Option<String> {
    ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"]
        .iter()
        .find_map(|key| {
            env::var(key)
                .ok()
                .and_then(|value| normalize_proxy_url(&value))
        })
}

fn parse_scutil_proxy(output: &str) -> Option<String> {
    let entries = output
        .lines()
        .filter_map(|line| line.trim().split_once(':'))
        .map(|(key, value)| (key.trim(), value.trim()))
        .collect::<HashMap<_, _>>();

    for (enabled_key, host_key, port_key) in [
        ("HTTPSEnable", "HTTPSProxy", "HTTPSPort"),
        ("HTTPEnable", "HTTPProxy", "HTTPPort"),
    ] {
        if entries.get(enabled_key).copied() != Some("1") {
            continue;
        }
        if let (Some(host), Some(port)) = (entries.get(host_key), entries.get(port_key)) {
            if let Some(proxy) = proxy_url_from_host_port(host, port) {
                return Some(proxy);
            }
        }
    }
    None
}

fn parse_windows_proxy(output: &str) -> Option<String> {
    let enabled = output
        .lines()
        .find(|line| line.contains("ProxyEnable"))
        .and_then(|line| line.split_whitespace().last())
        .is_some_and(|value| value == "0x1" || value == "1");
    if !enabled {
        return None;
    }

    output
        .lines()
        .find(|line| line.contains("ProxyServer"))
        .and_then(|line| line.split_once("REG_SZ"))
        .and_then(|(_, value)| proxy_url_from_mapping(value))
}

#[cfg(target_os = "macos")]
fn platform_system_proxy_url() -> Option<String> {
    let output = std::process::Command::new("/usr/sbin/scutil")
        .arg("--proxy")
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| parse_scutil_proxy(&String::from_utf8_lossy(&output.stdout)))
        .flatten()
}

#[cfg(target_os = "windows")]
fn platform_system_proxy_url() -> Option<String> {
    use std::os::windows::process::CommandExt;

    let output = std::process::Command::new("reg.exe")
        .args([
            "query",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings",
        ])
        .creation_flags(0x08000000)
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| parse_windows_proxy(&String::from_utf8_lossy(&output.stdout)))
        .flatten()
}

#[cfg(target_os = "linux")]
fn platform_system_proxy_url() -> Option<String> {
    let mode = std::process::Command::new("gsettings")
        .args(["get", "org.gnome.system.proxy", "mode"])
        .output()
        .ok()?;
    if !mode.status.success()
        || String::from_utf8_lossy(&mode.stdout)
            .trim()
            .trim_matches(['\'', '"'])
            != "manual"
    {
        return None;
    }

    for scheme in ["https", "http"] {
        let host = std::process::Command::new("gsettings")
            .args(["get", &format!("org.gnome.system.proxy.{scheme}"), "host"])
            .output()
            .ok()?;
        let port = std::process::Command::new("gsettings")
            .args(["get", &format!("org.gnome.system.proxy.{scheme}"), "port"])
            .output()
            .ok()?;
        if host.status.success() && port.status.success() {
            if let Some(proxy) = proxy_url_from_host_port(
                &String::from_utf8_lossy(&host.stdout),
                &String::from_utf8_lossy(&port.stdout),
            ) {
                return Some(proxy);
            }
        }
    }
    None
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
fn platform_system_proxy_url() -> Option<String> {
    None
}

#[tauri::command]
fn system_proxy_url() -> Option<String> {
    proxy_url_from_environment().or_else(platform_system_proxy_url)
}

#[tauri::command]
fn platform_name() -> &'static str {
    std::env::consts::OS
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AppUpdateEnvironment {
    can_self_update: bool,
    requires_relocation: bool,
    current_app_path: Option<String>,
    recommended_app_path: Option<String>,
    reason: Option<String>,
}

#[cfg(target_os = "macos")]
fn macos_bundle_from_executable(executable: &Path) -> Option<PathBuf> {
    executable
        .ancestors()
        .find(|path| path.extension().and_then(|value| value.to_str()) == Some("app"))
        .map(PathBuf::from)
}

#[cfg(target_os = "macos")]
fn macos_bundle_needs_relocation(bundle: &Path) -> bool {
    let path = bundle.to_string_lossy();
    path.contains("/AppTranslocation/") || bundle.starts_with("/Volumes")
}

#[cfg(target_os = "macos")]
fn current_macos_bundle() -> Result<PathBuf, String> {
    let executable = std::env::current_exe()
        .map_err(|error| format!("无法确定方桥当前运行位置：{error}"))?;
    macos_bundle_from_executable(&executable)
        .ok_or_else(|| format!("无法从 {} 找到方桥应用包。", executable.display()))
}

#[tauri::command]
fn app_update_environment() -> AppUpdateEnvironment {
    #[cfg(target_os = "macos")]
    {
        let recommended_app_path = env::var_os("HOME")
            .map(PathBuf::from)
            .map(|path| path.join("Applications").join("方桥.app"))
            .map(|path| path.display().to_string());

        return match current_macos_bundle() {
            Ok(bundle) => {
                let requires_relocation = macos_bundle_needs_relocation(&bundle);
                AppUpdateEnvironment {
                    can_self_update: !requires_relocation,
                    requires_relocation,
                    current_app_path: Some(bundle.display().to_string()),
                    recommended_app_path,
                    reason: requires_relocation.then(|| {
                        "方桥正从 macOS 的只读安全隔离位置运行，下载完成后无法替换自身。请先将方桥安装到“应用程序”文件夹。".to_string()
                    }),
                }
            }
            Err(reason) => AppUpdateEnvironment {
                can_self_update: false,
                requires_relocation: true,
                current_app_path: None,
                recommended_app_path,
                reason: Some(reason),
            },
        };
    }

    #[cfg(not(target_os = "macos"))]
    AppUpdateEnvironment {
        can_self_update: true,
        requires_relocation: false,
        current_app_path: None,
        recommended_app_path: None,
        reason: None,
    }
}

#[tauri::command]
async fn relocate_app_for_updates(app: AppHandle) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let source = current_macos_bundle()?;
        if !macos_bundle_needs_relocation(&source) {
            return Err("方桥已经位于可更新的位置，无需再次安装。".to_string());
        }

        let home = env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or_else(|| "无法确定当前用户目录。".to_string())?;
        let applications = home.join("Applications");
        let destination = applications.join("方桥.app");
        let temporary = applications.join(format!(".方桥-installing-{}.app", Uuid::new_v4()));
        let destination_for_work = destination.clone();

        let app_to_launch = tokio::task::spawn_blocking(move || -> Result<PathBuf, String> {
            fs::create_dir_all(&applications)
                .map_err(|error| format!("无法创建用户应用程序文件夹：{error}"))?;

            if destination_for_work.exists() {
                let metadata = fs::symlink_metadata(&destination_for_work)
                    .map_err(|error| format!("无法检查已安装的方桥：{error}"))?;
                if metadata.file_type().is_symlink() {
                    return Err(format!(
                        "{} 是符号链接，为避免覆盖错误位置，请先移除它。",
                        destination_for_work.display()
                    ));
                }
                let verify_status = std::process::Command::new("/usr/bin/codesign")
                    .args(["--verify", "--deep", "--strict"])
                    .arg(&destination_for_work)
                    .status()
                    .map_err(|error| format!("无法验证已安装的方桥：{error}"))?;
                if !verify_status.success() {
                    return Err(format!(
                        "{} 已存在但未通过完整性验证，请将它移走后重试。",
                        destination_for_work.display()
                    ));
                }
                let _ = std::process::Command::new("/usr/bin/xattr")
                    .args(["-dr", "com.apple.quarantine"])
                    .arg(&destination_for_work)
                    .status();
                return Ok(destination_for_work);
            }

            let copy_status = std::process::Command::new("/usr/bin/ditto")
                .args(["--rsrc", "--extattr"])
                .arg(&source)
                .arg(&temporary)
                .status()
                .map_err(|error| format!("无法复制方桥应用：{error}"))?;
            if !copy_status.success() {
                let _ = fs::remove_dir_all(&temporary);
                return Err(format!("复制方桥应用失败（状态 {copy_status}）。"));
            }

            let _ = std::process::Command::new("/usr/bin/xattr")
                .args(["-dr", "com.apple.quarantine"])
                .arg(&temporary)
                .status();

            let verify_status = std::process::Command::new("/usr/bin/codesign")
                .args(["--verify", "--deep", "--strict"])
                .arg(&temporary)
                .status()
                .map_err(|error| format!("无法验证复制后的方桥：{error}"))?;
            if !verify_status.success() {
                let _ = fs::remove_dir_all(&temporary);
                return Err("复制后的方桥未通过完整性验证，已取消安装。".to_string());
            }

            fs::rename(&temporary, &destination_for_work)
                .map_err(|error| format!("无法完成方桥安装：{error}"))?;
            Ok(destination_for_work)
        })
        .await
        .map_err(|error| format!("安装任务异常结束：{error}"))??;

        let launch_status = std::process::Command::new("/usr/bin/open")
            .arg("-n")
            .arg(&app_to_launch)
            .status()
            .map_err(|error| format!("方桥已复制，但无法重新打开：{error}"))?;
        if !launch_status.success() {
            return Err(format!(
                "方桥已复制到 {}，但启动失败（状态 {launch_status}）。请手动打开它。",
                app_to_launch.display()
            ));
        }

        app.exit(0);
        return Ok(());
    }

    #[cfg(not(target_os = "macos"))]
    {
        let _ = app;
        Err("当前系统不需要移动应用即可更新。".to_string())
    }
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|_| {
            match std::net::TcpListener::bind(("0.0.0.0", 8787)) {
                Ok(listener) => {
                    tauri::async_runtime::spawn(async move {
                        if let Err(message) = relay::serve(listener).await {
                            eprintln!("{message}");
                        }
                    });
                }
                Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => {
                    // An existing 方桥 instance or a separately deployed local relay owns the port.
                }
                Err(error) => eprintln!("无法监听内置中继端口 8787：{error}"),
            }
            Ok(())
        })
        .manage(AppState::default())
        .invoke_handler(tauri::generate_handler![
            discover_worlds,
            check_relay,
            cloudflared_status,
            install_cloudflared,
            start_quick_tunnel,
            stop_quick_tunnel,
            diagnose_minecraft_logs,
            create_room,
            respond_join_request,
            join_room,
            end_session,
            diagnostic_log_path,
            system_proxy_url,
            platform_name,
            app_update_environment,
            relocate_app_for_updates,
        ])
        .run(tauri::generate_context!())
        .expect("启动方桥失败");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_proxy_addresses() {
        assert_eq!(
            normalize_proxy_url("127.0.0.1:7897"),
            Some("http://127.0.0.1:7897".to_string())
        );
        assert_eq!(
            normalize_proxy_url(" http://proxy.example:8080 "),
            Some("http://proxy.example:8080".to_string())
        );
        assert_eq!(normalize_proxy_url("DIRECT"), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn detects_macos_update_locations() {
        let translocated = Path::new(
            "/private/var/folders/example/T/AppTranslocation/ABC/d/方桥.app/Contents/MacOS/fangqiao",
        );
        let bundle = macos_bundle_from_executable(translocated).expect("app bundle");
        assert_eq!(
            bundle,
            Path::new(
                "/private/var/folders/example/T/AppTranslocation/ABC/d/方桥.app"
            )
        );
        assert!(macos_bundle_needs_relocation(&bundle));
        assert!(macos_bundle_needs_relocation(Path::new(
            "/Volumes/方桥/方桥.app"
        )));
        assert!(!macos_bundle_needs_relocation(Path::new(
            "/Applications/方桥.app"
        )));
        assert!(!macos_bundle_needs_relocation(Path::new(
            "/Users/lucky/Applications/方桥.app"
        )));
    }

    #[test]
    fn parses_macos_https_system_proxy() {
        let output = r#"
<dictionary> {
  HTTPEnable : 1
  HTTPPort : 7890
  HTTPProxy : 127.0.0.1
  HTTPSEnable : 1
  HTTPSPort : 7897
  HTTPSProxy : 127.0.0.1
}
"#;
        assert_eq!(
            parse_scutil_proxy(output),
            Some("http://127.0.0.1:7897".to_string())
        );
    }

    #[test]
    fn ignores_disabled_macos_system_proxy() {
        let output = r#"
<dictionary> {
  HTTPEnable : 0
  HTTPPort : 7897
  HTTPProxy : 127.0.0.1
  HTTPSEnable : 0
  HTTPSPort : 7897
  HTTPSProxy : 127.0.0.1
}
"#;
        assert_eq!(parse_scutil_proxy(output), None);
    }

    #[test]
    fn parses_windows_protocol_proxy_mapping() {
        let output = r#"
HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Internet Settings
    ProxyEnable    REG_DWORD    0x1
    ProxyServer    REG_SZ    http=127.0.0.1:7890;https=127.0.0.1:7897
"#;
        assert_eq!(
            parse_windows_proxy(output),
            Some("http://127.0.0.1:7897".to_string())
        );
    }

    #[test]
    fn ignores_disabled_windows_system_proxy() {
        let output = r#"
HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Internet Settings
    ProxyEnable    REG_DWORD    0x0
    ProxyServer    REG_SZ    127.0.0.1:7897
"#;
        assert_eq!(parse_windows_proxy(output), None);
    }

    #[test]
    fn parses_minecraft_lan_announcement() {
        let world =
            parse_lan_announcement("[MOTD]Lucky 的世界[/MOTD][AD]53021[/AD]", "192.168.1.20")
                .expect("announcement should parse");
        assert_eq!(world.motd, "Lucky 的世界");
        assert_eq!(world.port, 53021);
        assert_eq!(world.endpoint, "192.168.1.20:53021");
    }

    #[test]
    fn rejects_incomplete_lan_announcement() {
        assert!(parse_lan_announcement("[MOTD]No port[/MOTD]", "127.0.0.1").is_none());
    }

    #[test]
    fn parses_english_and_chinese_lan_log_events() {
        assert_eq!(
            lan_log_event("[Render thread/INFO] [IntegratedServer/]: Started serving on 64513"),
            Some(LanLogEvent::Opened(64513))
        );
        assert_eq!(
            lan_log_event("[CHAT] Local game hosted on port 53021"),
            Some(LanLogEvent::Opened(53021))
        );
        assert_eq!(
            lan_log_event("[System] [CHAT] 本地游戏已在端口[25567]上开启"),
            Some(LanLogEvent::Opened(25567))
        );
        assert_eq!(
            lan_log_event("[MinecraftServer/]: Stopping server"),
            Some(LanLogEvent::Closed)
        );
    }

    #[test]
    fn validates_a_listening_local_port() {
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        assert!(local_tcp_port_open(port));
    }

    #[test]
    fn ignores_a_log_port_after_the_integrated_server_stops() {
        let path = std::env::temp_dir().join(format!("fangqiao-{}.log", Uuid::new_v4()));
        fs::write(
            &path,
            "[IntegratedServer/]: Started serving on 64513\n[MinecraftServer/]: Stopping server\n",
        )
        .unwrap();
        let (port, saw_open, saw_closed) = active_lan_port_from_log(&path).unwrap();
        let _ = fs::remove_file(path);
        assert_eq!(port, None);
        assert!(saw_open);
        assert!(saw_closed);
    }

    #[test]
    fn maps_supported_cloudflared_assets() {
        assert_eq!(
            cloudflared_asset_name("macos", "aarch64").unwrap(),
            "cloudflared-darwin-arm64.tgz"
        );
        assert_eq!(
            cloudflared_asset_name("windows", "x86_64").unwrap(),
            "cloudflared-windows-amd64.exe"
        );
        assert!(cloudflared_asset_name("windows", "aarch64").is_err());
    }

    #[test]
    fn extracts_and_converts_quick_tunnel_url() {
        assert_eq!(
            extract_quick_tunnel_url(
                "INF +----------------------------------------------------------------+ https://gentle-bridge.trycloudflare.com"
            )
            .as_deref(),
            Some("wss://gentle-bridge.trycloudflare.com")
        );
        assert!(extract_quick_tunnel_url("https://example.com").is_none());
    }

    #[test]
    fn waits_for_cloudflare_edge_registration_log() {
        assert!(quick_tunnel_edge_connected(
            "INF Registered tunnel connection connIndex=0 location=HKG protocol=quic"
        ));
        assert!(quick_tunnel_edge_connected(
            "INF Connection registered connIndex=0 protocol=http2"
        ));
        assert!(!quick_tunnel_edge_connected(
            "INF Requesting new quick Tunnel on trycloudflare.com"
        ));
    }

    #[test]
    fn x25519_key_derivation_matches_on_both_sides() {
        let host_secret = [7_u8; 32];
        let guest_secret = [19_u8; 32];
        let host_public = public_key_base64(host_secret);
        let guest_public = public_key_base64(guest_secret);
        let host_key = derive_shared_key(host_secret, &guest_public, "TEST-ROOM").unwrap();
        let guest_key = derive_shared_key(guest_secret, &host_public, "TEST-ROOM").unwrap();
        assert_eq!(host_key, guest_key);
    }

    #[test]
    fn encrypted_frames_round_trip_and_authenticate() {
        let key = [42_u8; 32];
        let encrypted = encrypt_frame(&key, b"hello world").unwrap();
        assert_ne!(&encrypted[12..], b"hello world");
        assert_eq!(decrypt_frame(&key, &encrypted).unwrap(), b"hello world");

        let mut tampered = encrypted;
        *tampered.last_mut().unwrap() ^= 1;
        assert!(decrypt_frame(&key, &tampered).is_err());
    }

    #[test]
    fn encrypted_chunking_preserves_forge_payload_bytes() {
        let key = [23_u8; 32];
        let payload: Vec<u8> = (0..180_000)
            .map(|index| ((index * 31) % 256) as u8)
            .collect();
        let mut restored = Vec::with_capacity(payload.len());
        for chunk in payload.chunks(997) {
            let encrypted = encrypt_frame(&key, chunk).unwrap();
            restored.extend_from_slice(&decrypt_frame(&key, &encrypted).unwrap());
        }
        assert_eq!(restored, payload);
    }

    #[test]
    fn relay_client_uses_eager_low_latency_writes() {
        let config = relay_websocket_config();
        assert_eq!(config.write_buffer_size, 0);
        assert_eq!(config.max_message_size, Some(RELAY_MESSAGE_LIMIT));
        assert_eq!(config.max_frame_size, Some(RELAY_MESSAGE_LIMIT));
    }

    #[test]
    fn stream_recovery_stays_inside_minecraft_login_budget() {
        let minecraft_login_budget = Duration::from_secs(30);
        assert!(STREAM_SETUP_TIMEOUT < minecraft_login_budget);
        assert!(p2p::FALLBACK_BUDGET + STREAM_SETUP_TIMEOUT < minecraft_login_budget);
        assert_eq!(STREAM_RETRY_DELAYS_MS, [100, 250]);
    }

    async fn connected_tcp_pair() -> (TcpStream, TcpStream) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let address = listener.local_addr().unwrap();
        let (client, accepted) = tokio::join!(TcpStream::connect(address), listener.accept());
        (client.unwrap(), accepted.unwrap().0)
    }

    #[tokio::test]
    async fn relay_health_reports_small_packet_round_trip() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let relay_task = tokio::spawn(relay::serve(listener));

        let status = check_relay(format!("ws://127.0.0.1:{port}")).await;
        assert!(status.online);
        assert!(status.latency_ms.is_some());
        assert!(status.message.contains("实测小包往返"));
        assert!(status.message.contains("写缓冲为 0 ms"));

        relay_task.abort();
    }

    #[tokio::test]
    async fn encrypted_bridge_pairs_host_and_guest_routes() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let relay_task = tokio::spawn(relay::serve(listener));
        let host_relay_url = format!("ws://127.0.0.1:{port}");
        // Keep the loopback family explicit: Windows may resolve `localhost`
        // to ::1 while this test relay intentionally listens on IPv4 only.
        let guest_relay_url = format!("ws://127.0.0.1:{port}");
        let host_control_url = format!("{host_relay_url}/control");
        let guest_control_url = format!("{guest_relay_url}/control");

        let mut host = connect_relay_socket(&host_control_url, Duration::from_secs(2))
            .await
            .unwrap();
        send_json(
            &mut host,
            json!({
                "type": "create_room",
                "nickname": "房主",
                "hostPublicKey": "host-key",
                "protocolVersion": TRANSPORT_PROTOCOL_VERSION,
                "ttlMinutes": 60
            }),
        )
        .await
        .unwrap();
        let created = next_json(&mut host).await.unwrap();
        let code = created["code"].as_str().unwrap().to_string();

        let mut guest = connect_relay_socket(&guest_control_url, Duration::from_secs(2))
            .await
            .unwrap();
        send_json(
            &mut guest,
            json!({
                "type": "join_room",
                "code": code,
                "nickname": "好友",
                "clientPublicKey": "guest-key",
                "protocolVersion": TRANSPORT_PROTOCOL_VERSION
            }),
        )
        .await
        .unwrap();
        let pending = next_json(&mut guest).await.unwrap();
        let requested = next_json(&mut host).await.unwrap();
        let request_id = requested["requestId"].as_str().unwrap().to_string();
        assert_eq!(pending["requestId"], request_id);

        send_json(
            &mut host,
            json!({
                "type": "join_decision",
                "requestId": request_id,
                "approved": true
            }),
        )
        .await
        .unwrap();
        let approval = next_json(&mut guest).await.unwrap();
        assert_eq!(approval["type"], "join_approved");
        assert_eq!(approval["protocolVersion"], TRANSPORT_PROTOCOL_VERSION);
        assert_eq!(next_json(&mut host).await.unwrap()["type"], "guest_joined");

        let (mut guest_minecraft, guest_bridge) = connected_tcp_pair().await;
        let (host_bridge, mut host_minecraft) = connected_tcp_pair().await;
        let key = [91_u8; 32];
        let connection_id = "bridge-round-trip".to_string();
        let (guest_ready_tx, guest_ready_rx) = oneshot::channel();

        let guest_relay = guest_relay_url.clone();
        let guest_code = code.clone();
        let guest_request = request_id.clone();
        let guest_connection = connection_id.clone();
        let guest_task = tokio::spawn(async move {
            run_encrypted_stream(
                &guest_relay,
                &guest_code,
                &guest_request,
                &guest_connection,
                "guest",
                guest_bridge,
                key,
                Some(guest_ready_tx),
            )
            .await
        });

        let stream_requested = tokio::time::timeout(Duration::from_secs(3), next_json(&mut host))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stream_requested["type"], "stream_requested");

        let host_relay = host_relay_url.clone();
        let host_code = code.clone();
        let host_request = request_id.clone();
        let host_connection = connection_id.clone();
        let host_task = tokio::spawn(async move {
            run_encrypted_stream(
                &host_relay,
                &host_code,
                &host_request,
                &host_connection,
                "host",
                host_bridge,
                key,
                None,
            )
            .await
        });

        tokio::time::timeout(Duration::from_secs(3), guest_ready_rx)
            .await
            .unwrap()
            .unwrap();

        let client_payload = b"minecraft-login-packet";
        guest_minecraft.write_all(client_payload).await.unwrap();
        let mut received_by_host = vec![0_u8; client_payload.len()];
        tokio::time::timeout(
            Duration::from_secs(2),
            host_minecraft.read_exact(&mut received_by_host),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(received_by_host, client_payload);

        let server_payload = b"forge-handshake-response";
        host_minecraft.write_all(server_payload).await.unwrap();
        let mut received_by_guest = vec![0_u8; server_payload.len()];
        tokio::time::timeout(
            Duration::from_secs(2),
            guest_minecraft.read_exact(&mut received_by_guest),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(received_by_guest, server_payload);

        guest_task.abort();
        host_task.abort();
        relay_task.abort();
    }

    #[test]
    fn diagnoses_empty_forge_handshake_from_minecraft_log() {
        let log = r#"
            forge-1.20.1-47.4.21-universal.jar
            [Netty Server IO #3/ERROR] Received empty payload on channel fml:handshake
            Disconnecting player: Unexpected custom data from client
        "#;
        let diagnosis = diagnosis_for_log(log, "1.20.1-Forge".into()).unwrap();
        assert_eq!(diagnosis.code, "forge-empty-handshake");
        assert_eq!(
            diagnosis.environment.as_deref(),
            Some("Minecraft 1.20.1 · Forge 47.4.21")
        );
        assert!(diagnosis.action.contains("mods"));
    }

    #[test]
    fn diagnosis_uses_latest_connection_failure_instead_of_stale_handshake() {
        let log = r#"
            [16:00:00/ERROR] Received empty payload on channel fml:handshake
            [17:03:12/INFO] Valhalla114 lost connection: 连接超时
        "#;
        let diagnosis = diagnosis_for_log(log, "1.20.1-Forge".into()).unwrap();
        assert_eq!(diagnosis.code, "minecraft-timeout");
        assert_eq!(diagnosis.status, "warning");
        assert!(diagnosis.summary.contains("不是 Forge 握手"));
    }

    #[test]
    fn unrelated_socks_proxy_refusal_is_not_a_world_port_failure() {
        let log = "Can't connect to SOCKS proxy: Connection refused";
        assert!(diagnosis_for_log(log, "1.20.1-Forge".into()).is_none());
    }

    #[test]
    fn formats_lan_share_code_for_another_computer() {
        let (relay, scope) =
            share_target("ws://127.0.0.1:8787", Some(Ipv4Addr::new(192, 168, 1, 23)));
        assert_eq!(relay, "ws://192.168.1.23:8787");
        assert_eq!(scope, "lan");
        assert_eq!(
            format_share_code("ABCD-EFGH", &relay),
            "ABCD-EFGH@192.168.1.23:8787"
        );
    }

    #[test]
    fn keeps_public_invite_while_host_uses_local_return() {
        let public_relay = "wss://gentle-bridge.trycloudflare.com";
        let host_relay = host_relay_target(public_relay, Some("ws://127.0.0.1:8787/"))
            .expect("local host return should be accepted");
        let (share_relay, scope) = share_target(public_relay, None);

        assert_eq!(host_relay, "ws://127.0.0.1:8787");
        assert_eq!(share_relay, public_relay);
        assert_eq!(scope, "public");
        assert_eq!(
            format_share_code("ABCD-EFGH", &share_relay),
            "ABCD-EFGH@wss://gentle-bridge.trycloudflare.com"
        );
    }

    #[test]
    fn rejects_non_local_host_return_override() {
        let error = host_relay_target(
            "wss://gentle-bridge.trycloudflare.com",
            Some("wss://another-relay.example.com"),
        )
        .unwrap_err();
        assert!(error.contains("只能使用本机中继"));

        assert!(host_relay_target(
            "wss://gentle-bridge.trycloudflare.com",
            Some("ws://localhost:8787@another-relay.example.com"),
        )
        .is_err());
    }

    #[test]
    fn preserves_existing_relay_route_without_override() {
        let relay = "wss://relay.example.com";
        assert_eq!(host_relay_target(relay, None).unwrap(), relay);
    }

    #[test]
    fn parses_lan_and_public_cross_device_codes() {
        let (code, relay, used_invite) =
            parse_join_target("abcd-efgh@192.168.1.23:8787", "ws://127.0.0.1:8787").unwrap();
        assert_eq!(code, "ABCD-EFGH");
        assert_eq!(relay, "ws://192.168.1.23:8787");
        assert!(used_invite);

        let (_, public_relay, _) =
            parse_join_target("ABCD-EFGH@wss://relay.example.com", "").unwrap();
        assert_eq!(public_relay, "wss://relay.example.com");
    }
}
