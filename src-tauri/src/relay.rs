use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        State,
    },
    response::IntoResponse,
    routing::get,
    Json, Router,
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    net::TcpListener,
    sync::{mpsc, oneshot, Mutex},
};
use uuid::Uuid;

const ROOM_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const MAX_TEXT_LENGTH: usize = 64 * 1024;

type SocketSender = mpsc::UnboundedSender<Message>;

#[derive(Clone)]
struct Room {
    host_id: Uuid,
    host_tx: SocketSender,
    host_nickname: String,
    host_public_key: String,
    host_p2p_addr: Option<String>,
    protocol_version: u64,
    expires_at: u64,
    join_requests: HashSet<String>,
    approved_requests: HashSet<String>,
}

#[derive(Clone)]
struct PendingJoin {
    guest_tx: SocketSender,
    code: String,
    nickname: String,
}

struct PendingStream {
    tx: SocketSender,
    role: String,
    code: String,
    pair_tx: oneshot::Sender<SocketSender>,
}

#[derive(Default)]
struct RelayInner {
    rooms: HashMap<String, Room>,
    pending_joins: HashMap<String, PendingJoin>,
    pending_streams: HashMap<String, PendingStream>,
}

#[derive(Clone, Default)]
struct RelayState {
    inner: Arc<Mutex<RelayInner>>,
}

enum ControlIdentity {
    Host { code: String },
    Guest { code: String, request_id: String },
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn room_code() -> String {
    let mut bytes = [0_u8; 8];
    if getrandom::fill(&mut bytes).is_err() {
        bytes.copy_from_slice(&Uuid::new_v4().as_bytes()[..8]);
    }
    let encoded: String = bytes
        .iter()
        .map(|byte| ROOM_ALPHABET[*byte as usize % ROOM_ALPHABET.len()] as char)
        .collect();
    format!("{}-{}", &encoded[..4], &encoded[4..])
}

fn send_json(tx: &SocketSender, value: Value) {
    let _ = tx.send(Message::Text(value.to_string().into()));
}

fn remove_room(inner: &mut RelayInner, code: &str, reason: &str) {
    let Some(room) = inner.rooms.remove(code) else {
        return;
    };

    for request_id in room.join_requests {
        if let Some(pending) = inner.pending_joins.remove(&request_id) {
            send_json(
                &pending.guest_tx,
                json!({ "type": "room_closed", "reason": reason }),
            );
        }
    }

    let stream_keys: Vec<_> = inner
        .pending_streams
        .iter()
        .filter_map(|(key, pending)| (pending.code == code).then_some(key.clone()))
        .collect();
    for key in stream_keys {
        if let Some(pending) = inner.pending_streams.remove(&key) {
            let _ = pending.tx.send(Message::Close(None));
        }
    }
}

async fn health(State(state): State<RelayState>) -> impl IntoResponse {
    let rooms = state.inner.lock().await.rooms.len();
    Json(json!({ "ok": true, "rooms": rooms, "embedded": true }))
}

async fn control_upgrade(
    ws: WebSocketUpgrade,
    State(state): State<RelayState>,
) -> impl IntoResponse {
    ws.max_message_size(2 * 1024 * 1024)
        .on_upgrade(move |socket| control_socket(socket, state))
}

async fn control_socket(socket: WebSocket, state: RelayState) {
    let client_id = Uuid::new_v4();
    let (mut socket_writer, mut socket_reader) = socket.split();
    let (tx, mut rx) = mpsc::unbounded_channel::<Message>();
    let writer = tokio::spawn(async move {
        while let Some(message) = rx.recv().await {
            if socket_writer.send(message).await.is_err() {
                break;
            }
        }
    });
    let mut identity: Option<ControlIdentity> = None;

    while let Some(Ok(message)) = socket_reader.next().await {
        let Message::Text(text) = message else {
            if matches!(message, Message::Binary(_)) {
                send_json(
                    &tx,
                    json!({ "type": "error", "message": "控制通道只接受 JSON。" }),
                );
            }
            if matches!(message, Message::Close(_)) {
                break;
            }
            continue;
        };

        if text.len() > MAX_TEXT_LENGTH {
            send_json(&tx, json!({ "type": "error", "message": "控制消息过大。" }));
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(&text) else {
            send_json(
                &tx,
                json!({ "type": "error", "message": "无效的 JSON 消息。" }),
            );
            continue;
        };

        match value["type"].as_str().unwrap_or_default() {
            "latency_probe" => {
                send_json(
                    &tx,
                    json!({
                        "type": "latency_probe_ack",
                        "id": value["id"]
                    }),
                );
            }
            "create_room" => {
                let mut inner = state.inner.lock().await;
                let mut code = room_code();
                while inner.rooms.contains_key(&code) {
                    code = room_code();
                }
                let ttl_minutes = value["ttlMinutes"].as_u64().unwrap_or(180).clamp(15, 720);
                let expires_at = now_millis() + ttl_minutes * 60_000;
                let host_nickname = value["nickname"]
                    .as_str()
                    .unwrap_or("房主")
                    .chars()
                    .take(32)
                    .collect();
                let host_public_key = value["hostPublicKey"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
                let host_p2p_addr = value["hostP2pAddr"].as_str().map(str::to_string);
                let protocol_version = value["protocolVersion"].as_u64().unwrap_or(1);

                identity = Some(ControlIdentity::Host { code: code.clone() });
                inner.rooms.insert(
                    code.clone(),
                    Room {
                        host_id: client_id,
                        host_tx: tx.clone(),
                        host_nickname,
                        host_public_key,
                        host_p2p_addr,
                        protocol_version,
                        expires_at,
                        join_requests: HashSet::new(),
                        approved_requests: HashSet::new(),
                    },
                );
                send_json(
                    &tx,
                    json!({ "type": "room_created", "code": code, "expiresAt": expires_at }),
                );
            }
            "join_room" => {
                let code = value["code"]
                    .as_str()
                    .unwrap_or_default()
                    .trim()
                    .to_uppercase();
                let nickname: String = value["nickname"]
                    .as_str()
                    .unwrap_or("好友")
                    .chars()
                    .take(32)
                    .collect();
                let client_public_key = value["clientPublicKey"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
                let client_p2p_addr = value["clientP2pAddr"].as_str().map(str::to_string);
                let request_id = Uuid::new_v4().simple().to_string();
                let mut inner = state.inner.lock().await;
                let Some(room) = inner.rooms.get_mut(&code) else {
                    send_json(
                        &tx,
                        json!({
                            "type": "join_rejected",
                            "reason": "找不到这个房间，或房间已经过期。"
                        }),
                    );
                    continue;
                };
                let guest_protocol = value["protocolVersion"].as_u64().unwrap_or(1);
                if guest_protocol != room.protocol_version {
                    send_json(
                        &tx,
                        json!({
                            "type": "join_rejected",
                            "reason": format!(
                                "方桥联机协议不一致（房主 {}，好友 {}）。请双方更新到同一版本后，由房主重新创建房间。",
                                room.protocol_version,
                                guest_protocol
                            )
                        }),
                    );
                    continue;
                }
                if room.expires_at <= now_millis() {
                    send_json(
                        &tx,
                        json!({
                            "type": "join_rejected",
                            "reason": "找不到这个房间，或房间已经过期。"
                        }),
                    );
                    continue;
                }
                room.join_requests.insert(request_id.clone());
                let host_tx = room.host_tx.clone();
                let host_nickname = room.host_nickname.clone();

                identity = Some(ControlIdentity::Guest {
                    code: code.clone(),
                    request_id: request_id.clone(),
                });
                inner.pending_joins.insert(
                    request_id.clone(),
                    PendingJoin {
                        guest_tx: tx.clone(),
                        code,
                        nickname: nickname.clone(),
                    },
                );
                send_json(
                    &tx,
                    json!({
                        "type": "join_pending",
                        "requestId": request_id,
                        "hostNickname": host_nickname
                    }),
                );
                send_json(
                    &host_tx,
                    json!({
                        "type": "join_request",
                        "requestId": request_id,
                        "nickname": nickname,
                        "clientPublicKey": client_public_key,
                        "clientP2pAddr": client_p2p_addr
                    }),
                );
            }
            "join_decision" => {
                let Some(ControlIdentity::Host { code }) = identity.as_ref() else {
                    continue;
                };
                let request_id = value["requestId"].as_str().unwrap_or_default().to_string();
                let approved = value["approved"].as_bool().unwrap_or(false);
                let mut inner = state.inner.lock().await;
                let Some(pending) = inner.pending_joins.get(&request_id).cloned() else {
                    continue;
                };
                if pending.code != *code {
                    continue;
                }
                let Some(room) = inner.rooms.get_mut(code) else {
                    continue;
                };
                if approved {
                    room.approved_requests.insert(request_id.clone());
                    send_json(
                        &pending.guest_tx,
                        json!({
                            "type": "join_approved",
                            "requestId": request_id,
                            "code": code,
                            "hostNickname": room.host_nickname,
                            "hostPublicKey": room.host_public_key,
                            "hostP2pAddr": room.host_p2p_addr,
                            "protocolVersion": room.protocol_version,
                            "expiresAt": room.expires_at
                        }),
                    );
                    send_json(
                        &room.host_tx,
                        json!({
                            "type": "guest_joined",
                            "requestId": request_id,
                            "nickname": pending.nickname
                        }),
                    );
                } else {
                    send_json(
                        &pending.guest_tx,
                        json!({
                            "type": "join_rejected",
                            "requestId": request_id,
                            "reason": "房主没有批准这次加入请求。"
                        }),
                    );
                    inner.pending_joins.remove(&request_id);
                    if let Some(room) = inner.rooms.get_mut(code) {
                        room.join_requests.remove(&request_id);
                    }
                }
            }
            "leave_room" => break,
            _ => send_json(
                &tx,
                json!({ "type": "error", "message": "不支持的控制消息。" }),
            ),
        }
    }

    let mut inner = state.inner.lock().await;
    match identity {
        Some(ControlIdentity::Host { code }) => {
            if inner
                .rooms
                .get(&code)
                .is_some_and(|room| room.host_id == client_id)
            {
                remove_room(&mut inner, &code, "房主已离开房间。");
            }
        }
        Some(ControlIdentity::Guest { code, request_id }) => {
            let pending = inner.pending_joins.remove(&request_id);
            if let Some(room) = inner.rooms.get_mut(&code) {
                room.join_requests.remove(&request_id);
                room.approved_requests.remove(&request_id);
                if let Some(pending) = pending {
                    send_json(
                        &room.host_tx,
                        json!({
                            "type": "guest_left",
                            "requestId": request_id,
                            "nickname": pending.nickname
                        }),
                    );
                }
            }
        }
        None => {}
    }
    drop(inner);
    drop(tx);
    writer.abort();
}

async fn stream_upgrade(
    ws: WebSocketUpgrade,
    State(state): State<RelayState>,
) -> impl IntoResponse {
    ws.max_message_size(2 * 1024 * 1024)
        .on_upgrade(move |socket| stream_socket(socket, state))
}

async fn stream_socket(socket: WebSocket, state: RelayState) {
    let (mut socket_writer, mut socket_reader) = socket.split();
    let (tx, mut rx) = mpsc::unbounded_channel::<Message>();
    let writer = tokio::spawn(async move {
        while let Some(message) = rx.recv().await {
            if socket_writer.send(message).await.is_err() {
                break;
            }
        }
    });

    let handshake = tokio::time::timeout(Duration::from_secs(10), socket_reader.next()).await;
    let Ok(Some(Ok(Message::Text(text)))) = handshake else {
        let _ = tx.send(Message::Close(None));
        writer.abort();
        return;
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        let _ = tx.send(Message::Close(None));
        writer.abort();
        return;
    };
    if value["type"] != "open_stream" {
        let _ = tx.send(Message::Close(None));
        writer.abort();
        return;
    }

    let code = value["code"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_uppercase();
    let request_id = value["requestId"].as_str().unwrap_or_default().to_string();
    let connection_id = value["connectionId"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let role = if value["role"] == "host" {
        "host".to_string()
    } else {
        "guest".to_string()
    };
    let key = format!("{code}:{request_id}:{connection_id}");

    let pair_result = {
        let mut inner = state.inner.lock().await;
        let authorized = inner
            .rooms
            .get(&code)
            .is_some_and(|room| room.approved_requests.contains(&request_id));
        if !authorized || connection_id.is_empty() {
            None
        } else if let Some(pending) = inner.pending_streams.remove(&key) {
            if pending.role == role {
                inner.pending_streams.insert(key.clone(), pending);
                None
            } else {
                let peer_tx = pending.tx.clone();
                let _ = pending.pair_tx.send(tx.clone());
                Some((peer_tx, None))
            }
        } else {
            let (pair_tx, pair_rx) = oneshot::channel();
            inner.pending_streams.insert(
                key.clone(),
                PendingStream {
                    tx: tx.clone(),
                    role: role.clone(),
                    code: code.clone(),
                    pair_tx,
                },
            );
            if role == "guest" {
                if let Some(room) = inner.rooms.get(&code) {
                    send_json(
                        &room.host_tx,
                        json!({
                            "type": "stream_requested",
                            "requestId": request_id,
                            "connectionId": connection_id
                        }),
                    );
                }
            }
            Some((tx.clone(), Some(pair_rx)))
        }
    };

    let Some((mut peer_tx, pair_rx)) = pair_result else {
        let _ = tx.send(Message::Close(None));
        writer.abort();
        return;
    };

    if let Some(mut pair_rx) = pair_rx {
        loop {
            tokio::select! {
                result = &mut pair_rx => {
                    match result {
                        Ok(paired) => {
                            peer_tx = paired;
                            break;
                        }
                        Err(_) => {
                            writer.abort();
                            return;
                        }
                    }
                }
                message = socket_reader.next() => {
                    if !matches!(message, Some(Ok(Message::Ping(_))) | Some(Ok(Message::Pong(_)))) {
                        let mut inner = state.inner.lock().await;
                        inner.pending_streams.remove(&key);
                        writer.abort();
                        return;
                    }
                }
            }
        }
    }

    send_json(&tx, json!({ "type": "stream_ready" }));
    while let Some(Ok(message)) = socket_reader.next().await {
        match message {
            Message::Binary(data) => {
                if peer_tx.send(Message::Binary(data)).is_err() {
                    break;
                }
            }
            Message::Close(_) => break,
            Message::Ping(data) => {
                let _ = tx.send(Message::Pong(data));
            }
            _ => {}
        }
    }
    let _ = peer_tx.send(Message::Close(None));
    writer.abort();
}

async fn expire_rooms(state: RelayState) {
    let mut interval = tokio::time::interval(Duration::from_secs(30));
    loop {
        interval.tick().await;
        let mut inner = state.inner.lock().await;
        let expired: Vec<_> = inner
            .rooms
            .iter()
            .filter_map(|(code, room)| (room.expires_at <= now_millis()).then_some(code.clone()))
            .collect();
        for code in expired {
            if let Some(room) = inner.rooms.get(&code) {
                send_json(&room.host_tx, json!({ "type": "room_expired" }));
            }
            remove_room(&mut inner, &code, "房间已过期。");
        }
    }
}

pub async fn serve(listener: std::net::TcpListener) -> Result<(), String> {
    listener
        .set_nonblocking(true)
        .map_err(|error| format!("无法配置内置中继：{error}"))?;
    let listener =
        TcpListener::from_std(listener).map_err(|error| format!("无法启动内置中继：{error}"))?;
    let state = RelayState::default();
    tokio::spawn(expire_rooms(state.clone()));
    let app = Router::new()
        .route("/health", get(health))
        .route("/control", get(control_upgrade))
        .route("/stream", get(stream_upgrade))
        .with_state(state);
    axum::serve(listener, app)
        .await
        .map_err(|error| format!("内置中继已停止：{error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio_tungstenite::{
        connect_async, tungstenite::Message as ClientMessage, MaybeTlsStream, WebSocketStream,
    };

    type ClientSocket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

    async fn send_client_json(socket: &mut ClientSocket, value: Value) {
        socket
            .send(ClientMessage::Text(value.to_string().into()))
            .await
            .unwrap();
    }

    async fn next_client_json(socket: &mut ClientSocket) -> Value {
        loop {
            match socket.next().await {
                Some(Ok(ClientMessage::Text(text))) => {
                    return serde_json::from_str(&text).unwrap();
                }
                Some(Ok(_)) => continue,
                other => panic!("expected JSON message, got {other:?}"),
            }
        }
    }

    #[tokio::test]
    async fn embedded_relay_handles_room_approval_and_binary_streams() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(serve(listener));
        let url = format!("ws://127.0.0.1:{port}/control");

        let (mut host, _) = connect_async(&url).await.unwrap();
        send_client_json(
            &mut host,
            json!({
                "type": "create_room",
                "nickname": "房主",
                "hostPublicKey": "host-key",
                "hostP2pAddr": "host-p2p-address",
                "ttlMinutes": 180
            }),
        )
        .await;
        let created = next_client_json(&mut host).await;
        assert_eq!(created["type"], "room_created");
        let code = created["code"].as_str().unwrap().to_string();

        let (mut guest, _) = connect_async(&url).await.unwrap();
        send_client_json(
            &mut guest,
            json!({
                "type": "join_room",
                "code": code,
                "nickname": "好友",
                "clientPublicKey": "guest-key",
                "clientP2pAddr": "guest-p2p-address"
            }),
        )
        .await;
        let pending = next_client_json(&mut guest).await;
        let requested = next_client_json(&mut host).await;
        assert_eq!(pending["type"], "join_pending");
        assert_eq!(requested["type"], "join_request");
        assert_eq!(requested["clientP2pAddr"], "guest-p2p-address");

        send_client_json(
            &mut host,
            json!({
                "type": "join_decision",
                "requestId": requested["requestId"],
                "approved": true
            }),
        )
        .await;
        let approved = next_client_json(&mut guest).await;
        let joined = next_client_json(&mut host).await;
        assert_eq!(approved["type"], "join_approved");
        assert_eq!(approved["hostPublicKey"], "host-key");
        assert_eq!(approved["hostP2pAddr"], "host-p2p-address");
        assert_eq!(joined["type"], "guest_joined");

        let request_id = requested["requestId"].as_str().unwrap();
        let connection_id = "test-connection";
        let stream_url = format!("ws://127.0.0.1:{port}/stream");
        let (mut guest_stream, _) = connect_async(&stream_url).await.unwrap();
        send_client_json(
            &mut guest_stream,
            json!({
                "type": "open_stream",
                "role": "guest",
                "code": code,
                "requestId": request_id,
                "connectionId": connection_id
            }),
        )
        .await;
        let stream_requested = next_client_json(&mut host).await;
        assert_eq!(stream_requested["type"], "stream_requested");

        let (mut host_stream, _) = connect_async(&stream_url).await.unwrap();
        send_client_json(
            &mut host_stream,
            json!({
                "type": "open_stream",
                "role": "host",
                "code": code,
                "requestId": request_id,
                "connectionId": connection_id
            }),
        )
        .await;
        assert_eq!(
            next_client_json(&mut guest_stream).await["type"],
            "stream_ready"
        );
        assert_eq!(
            next_client_json(&mut host_stream).await["type"],
            "stream_ready"
        );

        let frame = vec![1_u8, 4, 9, 16, 25];
        guest_stream
            .send(ClientMessage::Binary(frame.clone().into()))
            .await
            .unwrap();
        match host_stream.next().await {
            Some(Ok(ClientMessage::Binary(received))) => assert_eq!(received.as_ref(), frame),
            other => panic!("expected relayed binary frame, got {other:?}"),
        }

        server.abort();
    }
}
