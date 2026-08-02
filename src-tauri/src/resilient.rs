use crate::{decrypt_frame, encrypt_frame, RelaySocket};
use futures_util::{stream::SplitSink, stream::SplitStream, SinkExt, StreamExt};
use iroh::endpoint::{Connection, RecvStream, SendStream};
use std::{collections::VecDeque, io::ErrorKind, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    sync::mpsc,
    time::Instant,
};
use tokio_tungstenite::tungstenite::Message;

const FRAME_MAGIC: [u8; 2] = [0x46, 0x51];
const FRAME_VERSION: u8 = 1;
const KIND_DATA: u8 = 1;
const KIND_ACK: u8 = 2;
const KIND_HEARTBEAT: u8 = 3;
const DATA_CHUNK: usize = 16 * 1024;
const MAX_UNACKED_BYTES: usize = 4 * 1024 * 1024;
const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(1);
const CARRIER_STALL_TIMEOUT: Duration = Duration::from_secs(4);
const REPLACEMENT_TIMEOUT: Duration = Duration::from_secs(8);
const MAX_WIRE_FRAME: usize = DATA_CHUNK + 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CarrierKind {
    QuicDirect,
    QuicRelay,
    WebSocket,
}

impl CarrierKind {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::QuicDirect => "quic-direct",
            Self::QuicRelay => "quic-relay",
            Self::WebSocket => "websocket",
        }
    }
}

pub(crate) enum Carrier {
    Quic {
        connection: Connection,
        send: SendStream,
        recv: RecvStream,
        direct: bool,
    },
    WebSocket(RelaySocket),
}

impl Carrier {
    pub(crate) fn quic(
        connection: Connection,
        send: SendStream,
        recv: RecvStream,
        direct: bool,
    ) -> Self {
        Self::Quic {
            connection,
            send,
            recv,
            direct,
        }
    }

    pub(crate) fn websocket(socket: RelaySocket) -> Self {
        Self::WebSocket(socket)
    }

    fn into_parts(self) -> CarrierParts {
        match self {
            Self::Quic {
                connection,
                send,
                recv,
                direct,
            } => CarrierParts {
                kind: if direct {
                    CarrierKind::QuicDirect
                } else {
                    CarrierKind::QuicRelay
                },
                writer: CarrierWriter::Quic(send),
                reader: CarrierReader::Quic(recv),
                connection: Some(connection),
            },
            Self::WebSocket(socket) => {
                let (writer, reader) = socket.split();
                CarrierParts {
                    kind: CarrierKind::WebSocket,
                    writer: CarrierWriter::WebSocket(writer),
                    reader: CarrierReader::WebSocket(reader),
                    connection: None,
                }
            }
        }
    }
}

enum CarrierWriter {
    Quic(SendStream),
    WebSocket(SplitSink<RelaySocket, Message>),
}

enum CarrierReader {
    Quic(RecvStream),
    WebSocket(SplitStream<RelaySocket>),
}

struct CarrierParts {
    kind: CarrierKind,
    writer: CarrierWriter,
    reader: CarrierReader,
    // A QUIC connection must remain alive for as long as its streams are used.
    connection: Option<Connection>,
}

impl CarrierParts {
    fn close(&self, reason: &'static [u8]) {
        if let Some(connection) = &self.connection {
            connection.close(0_u32.into(), reason);
        }
    }

    fn direct_path_is_still_selected(&self) -> bool {
        if self.kind != CarrierKind::QuicDirect {
            return true;
        }
        self.connection.as_ref().is_some_and(|connection| {
            connection
                .paths()
                .iter()
                .find(|path| path.is_selected())
                .is_some_and(|path| path.is_ip())
        })
    }
}

#[derive(Debug, Clone)]
pub(crate) enum BridgeEvent {
    CarrierActive(CarrierKind),
    CarrierLost {
        kind: CarrierKind,
        reason: String,
    },
    Recovered(CarrierKind),
    Stats {
        sent_bytes: u64,
        received_bytes: u64,
        unacked_bytes: usize,
    },
}

#[derive(Debug)]
struct PendingData {
    seq: u64,
    payload: Vec<u8>,
}

#[derive(Debug)]
enum SessionPacket {
    Data { seq: u64, ack: u64, payload: Vec<u8> },
    Ack { ack: u64 },
    Heartbeat { ack: u64 },
}

impl SessionPacket {
    fn ack(&self) -> u64 {
        match self {
            Self::Data { ack, .. } | Self::Ack { ack } | Self::Heartbeat { ack } => *ack,
        }
    }
}

fn encode_packet(packet: &SessionPacket) -> Vec<u8> {
    let (kind, seq, ack, payload): (u8, u64, u64, &[u8]) = match packet {
        SessionPacket::Data { seq, ack, payload } => (KIND_DATA, *seq, *ack, payload),
        SessionPacket::Ack { ack } => (KIND_ACK, 0, *ack, &[]),
        SessionPacket::Heartbeat { ack } => (KIND_HEARTBEAT, 0, *ack, &[]),
    };
    let mut encoded = Vec::with_capacity(20 + payload.len());
    encoded.extend_from_slice(&FRAME_MAGIC);
    encoded.push(FRAME_VERSION);
    encoded.push(kind);
    encoded.extend_from_slice(&seq.to_be_bytes());
    encoded.extend_from_slice(&ack.to_be_bytes());
    encoded.extend_from_slice(payload);
    encoded
}

fn decode_packet(encoded: &[u8]) -> Result<SessionPacket, String> {
    if encoded.len() < 20 || encoded[..2] != FRAME_MAGIC || encoded[2] != FRAME_VERSION {
        return Err("收到无效的方桥可靠会话帧。".to_string());
    }
    let seq = u64::from_be_bytes(
        encoded[4..12]
            .try_into()
            .map_err(|_| "可靠会话序号无效。".to_string())?,
    );
    let ack = u64::from_be_bytes(
        encoded[12..20]
            .try_into()
            .map_err(|_| "可靠会话确认号无效。".to_string())?,
    );
    match encoded[3] {
        KIND_DATA if encoded.len() > 20 => Ok(SessionPacket::Data {
            seq,
            ack,
            payload: encoded[20..].to_vec(),
        }),
        KIND_ACK => Ok(SessionPacket::Ack { ack }),
        KIND_HEARTBEAT => Ok(SessionPacket::Heartbeat { ack }),
        _ => Err("收到未知的方桥可靠会话帧类型。".to_string()),
    }
}

async fn send_packet(
    writer: &mut CarrierWriter,
    key: &[u8; 32],
    packet: &SessionPacket,
) -> Result<(), String> {
    let wire = encrypt_frame(key, &encode_packet(packet))?;
    if wire.len() > MAX_WIRE_FRAME {
        return Err("可靠会话帧超过安全上限。".to_string());
    }
    match writer {
        CarrierWriter::Quic(send) => {
            send.write_all(&(wire.len() as u32).to_be_bytes())
                .await
                .map_err(|error| format!("发送 QUIC 会话帧长度失败：{error}"))?;
            send.write_all(&wire)
                .await
                .map_err(|error| format!("发送 QUIC 会话帧失败：{error}"))
        }
        CarrierWriter::WebSocket(write) => write
            .send(Message::Binary(wire.into()))
            .await
            .map_err(|error| format!("发送 WebSocket 会话帧失败：{error}")),
    }
}

async fn receive_packet(
    reader: &mut CarrierReader,
    key: &[u8; 32],
) -> Result<SessionPacket, String> {
    let wire = match reader {
        CarrierReader::Quic(recv) => {
            let mut length = [0_u8; 4];
            recv.read_exact(&mut length)
                .await
                .map_err(|error| format!("读取 QUIC 会话帧长度失败：{error}"))?;
            let length = u32::from_be_bytes(length) as usize;
            if !(28..=MAX_WIRE_FRAME).contains(&length) {
                return Err("QUIC 会话帧长度无效。".to_string());
            }
            let mut wire = vec![0_u8; length];
            recv.read_exact(&mut wire)
                .await
                .map_err(|error| format!("读取 QUIC 会话帧失败：{error}"))?;
            wire
        }
        CarrierReader::WebSocket(read) => loop {
            match read.next().await {
                Some(Ok(Message::Binary(wire))) => break wire.to_vec(),
                Some(Ok(Message::Ping(_))) | Some(Ok(Message::Pong(_))) => continue,
                Some(Ok(Message::Close(frame))) => {
                    let reason = frame
                        .map(|value| value.reason.to_string())
                        .filter(|value| !value.is_empty())
                        .unwrap_or_else(|| "对端关闭了备用通道".to_string());
                    return Err(format!("WebSocket 会话通道已关闭：{reason}"));
                }
                Some(Ok(Message::Text(_))) => {
                    return Err("WebSocket 会话通道收到意外文本。".to_string())
                }
                Some(Ok(_)) => continue,
                Some(Err(error)) => return Err(format!("WebSocket 会话通道错误：{error}")),
                None => return Err("WebSocket 会话通道意外结束。".to_string()),
            }
        },
    };
    let plaintext = decrypt_frame(key, &wire)?;
    decode_packet(&plaintext)
}

async fn activate_carrier(
    carrier: Carrier,
    key: &[u8; 32],
    pending: &VecDeque<PendingData>,
    received_next: u64,
) -> Result<CarrierParts, String> {
    let mut parts = carrier.into_parts();
    send_packet(
        &mut parts.writer,
        key,
        &SessionPacket::Heartbeat { ack: received_next },
    )
    .await?;
    for frame in pending {
        send_packet(
            &mut parts.writer,
            key,
            &SessionPacket::Data {
                seq: frame.seq,
                ack: received_next,
                payload: frame.payload.clone(),
            },
        )
        .await?;
    }
    Ok(parts)
}

fn acknowledge(pending: &mut VecDeque<PendingData>, ack: u64, pending_bytes: &mut usize) {
    while let Some(front) = pending.front() {
        let end = front.seq.saturating_add(front.payload.len() as u64);
        if end > ack {
            break;
        }
        if let Some(removed) = pending.pop_front() {
            *pending_bytes = pending_bytes.saturating_sub(removed.payload.len());
        }
    }
}

fn local_write_error(error: std::io::Error) -> String {
    match error.kind() {
        ErrorKind::BrokenPipe | ErrorKind::ConnectionReset | ErrorKind::NotConnected => {
            "本地 Minecraft 已关闭游戏连接；后续 Broken pipe 只是关闭结果。".to_string()
        }
        _ => format!("写入本地 Minecraft 连接失败：{error}"),
    }
}

pub(crate) async fn bridge(
    tcp: TcpStream,
    initial: Carrier,
    key: [u8; 32],
    mut replacements: mpsc::Receiver<Carrier>,
    reconnect_requests: mpsc::UnboundedSender<()>,
    events: mpsc::UnboundedSender<BridgeEvent>,
) -> Result<(), String> {
    tcp.set_nodelay(true)
        .map_err(|error| format!("无法启用 Minecraft TCP 低延迟模式：{error}"))?;
    let (mut tcp_read, mut tcp_write) = tcp.into_split();
    let mut buffer = vec![0_u8; DATA_CHUNK];
    let mut pending = VecDeque::new();
    let mut pending_bytes = 0_usize;
    let mut send_next = 0_u64;
    let mut received_next = 0_u64;
    let mut sent_bytes = 0_u64;
    let mut received_bytes = 0_u64;
    let mut carrier = Some(activate_carrier(initial, &key, &pending, received_next).await?);
    let mut last_receive = Instant::now();
    let mut replacement_deadline: Option<Instant> = None;
    let mut heartbeat = tokio::time::interval(HEARTBEAT_INTERVAL);
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    heartbeat.tick().await;

    if let Some(active) = &carrier {
        let _ = events.send(BridgeEvent::CarrierActive(active.kind));
    }

    loop {
        if carrier.is_none() {
            let deadline = replacement_deadline
                .get_or_insert_with(|| Instant::now() + REPLACEMENT_TIMEOUT);
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err("直连中断后未能在 8 秒内恢复；为避免 Minecraft 等到超时，已结束本次桥接。".to_string());
            }
            tokio::select! {
                replacement = replacements.recv() => {
                    let Some(replacement) = replacement else {
                        return Err("连接恢复通道已经关闭。".to_string());
                    };
                    match activate_carrier(replacement, &key, &pending, received_next).await {
                        Ok(parts) => {
                            let kind = parts.kind;
                            carrier = Some(parts);
                            replacement_deadline = None;
                            last_receive = Instant::now();
                            let _ = events.send(BridgeEvent::Recovered(kind));
                        }
                        Err(_) => {
                            let _ = reconnect_requests.send(());
                        }
                    }
                }
                read = tcp_read.read(&mut buffer), if pending_bytes < MAX_UNACKED_BYTES => {
                    let length = read.map_err(|error| format!("读取本地 Minecraft 连接失败：{error}"))?;
                    if length == 0 {
                        return Ok(());
                    }
                    let payload = buffer[..length].to_vec();
                    pending_bytes += payload.len();
                    pending.push_back(PendingData { seq: send_next, payload });
                    send_next = send_next.saturating_add(length as u64);
                    sent_bytes = sent_bytes.saturating_add(length as u64);
                }
                _ = tokio::time::sleep(remaining) => {
                    return Err("直连中断后未能及时恢复，Minecraft 连接即将超时。".to_string());
                }
            }
            continue;
        }

        if let Ok(replacement) = replacements.try_recv() {
            let old_kind = carrier.as_ref().map(|value| value.kind);
            if let Some(old) = carrier.take() {
                old.close(b"better path ready");
            }
            match activate_carrier(replacement, &key, &pending, received_next).await {
                Ok(parts) => {
                    let new_kind = parts.kind;
                    carrier = Some(parts);
                    last_receive = Instant::now();
                    if old_kind != Some(new_kind) {
                        let _ = events.send(BridgeEvent::Recovered(new_kind));
                    }
                    continue;
                }
                Err(_) => {
                    replacement_deadline = Some(Instant::now() + REPLACEMENT_TIMEOUT);
                    let _ = reconnect_requests.send(());
                    continue;
                }
            }
        }

        let active = carrier.as_mut().expect("carrier checked above");
        let direct_path_is_still_selected = active.direct_path_is_still_selected();
        let writer = &mut active.writer;
        let reader = &mut active.reader;
        let mut lost_reason = None;

        tokio::select! {
            read = tcp_read.read(&mut buffer), if pending_bytes < MAX_UNACKED_BYTES => {
                let length = read.map_err(|error| format!("读取本地 Minecraft 连接失败：{error}"))?;
                if length == 0 {
                    return Ok(());
                }
                let payload = buffer[..length].to_vec();
                let packet = SessionPacket::Data {
                    seq: send_next,
                    ack: received_next,
                    payload: payload.clone(),
                };
                pending_bytes += payload.len();
                pending.push_back(PendingData { seq: send_next, payload });
                send_next = send_next.saturating_add(length as u64);
                sent_bytes = sent_bytes.saturating_add(length as u64);
                if let Err(error) = send_packet(writer, &key, &packet).await {
                    lost_reason = Some(error);
                }
            }
            received = receive_packet(reader, &key) => {
                match received {
                    Ok(packet) => {
                        last_receive = Instant::now();
                        acknowledge(&mut pending, packet.ack(), &mut pending_bytes);
                        if let SessionPacket::Data { seq, payload, .. } = packet {
                            if seq == received_next {
                                tcp_write.write_all(&payload).await.map_err(local_write_error)?;
                                received_next = received_next.saturating_add(payload.len() as u64);
                                received_bytes = received_bytes.saturating_add(payload.len() as u64);
                            }
                            if let Err(error) = send_packet(
                                writer,
                                &key,
                                &SessionPacket::Ack { ack: received_next },
                            ).await {
                                lost_reason = Some(error);
                            }
                        }
                    }
                    Err(error) => lost_reason = Some(error),
                }
            }
            _ = heartbeat.tick() => {
                if !direct_path_is_still_selected {
                    lost_reason = Some(
                        "UDP/QUIC 直连已退化为外部中继路径；方桥拒绝继续发送游戏数据。"
                            .to_string(),
                    );
                } else if last_receive.elapsed() >= CARRIER_STALL_TIMEOUT {
                    lost_reason = Some("连续 4 秒没有收到通道心跳或游戏数据，判定当前路径为黑洞。".to_string());
                } else if let Err(error) = send_packet(
                    writer,
                    &key,
                    &SessionPacket::Heartbeat { ack: received_next },
                ).await {
                    lost_reason = Some(error);
                }
                let _ = events.send(BridgeEvent::Stats {
                    sent_bytes,
                    received_bytes,
                    unacked_bytes: pending_bytes,
                });
            }
        }

        if let Some(reason) = lost_reason {
            if let Some(failed) = carrier.take() {
                let kind = failed.kind;
                failed.close(b"path stalled");
                let _ = events.send(BridgeEvent::CarrierLost {
                    kind,
                    reason,
                });
            }
            replacement_deadline = Some(Instant::now() + REPLACEMENT_TIMEOUT);
            let _ = reconnect_requests.send(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_packets_round_trip() {
        let packets = [
            SessionPacket::Data {
                seq: 42,
                ack: 18,
                payload: b"minecraft".to_vec(),
            },
            SessionPacket::Ack { ack: 91 },
            SessionPacket::Heartbeat { ack: 107 },
        ];
        for packet in packets {
            let decoded = decode_packet(&encode_packet(&packet)).unwrap();
            assert_eq!(decoded.ack(), packet.ack());
        }
    }

    #[test]
    fn cumulative_ack_releases_only_complete_frames() {
        let mut pending = VecDeque::from([
            PendingData { seq: 0, payload: vec![1; 4] },
            PendingData { seq: 4, payload: vec![2; 5] },
        ]);
        let mut bytes = 9;
        acknowledge(&mut pending, 4, &mut bytes);
        assert_eq!(pending.len(), 1);
        assert_eq!(bytes, 5);
        acknowledge(&mut pending, 8, &mut bytes);
        assert_eq!(pending.len(), 1);
        acknowledge(&mut pending, 9, &mut bytes);
        assert!(pending.is_empty());
        assert_eq!(bytes, 0);
    }

    #[test]
    fn recovery_budget_finishes_before_minecraft_keepalive_timeout() {
        assert!(HEARTBEAT_INTERVAL < CARRIER_STALL_TIMEOUT);
        assert!(CARRIER_STALL_TIMEOUT + REPLACEMENT_TIMEOUT < Duration::from_secs(30));
    }

    #[test]
    fn malformed_session_packets_are_rejected() {
        assert!(decode_packet(&[]).is_err());
        assert!(decode_packet(&[0_u8; 20]).is_err());
        let mut unsupported = encode_packet(&SessionPacket::Ack { ack: 1 });
        unsupported[2] = FRAME_VERSION + 1;
        assert!(decode_packet(&unsupported).is_err());
    }
}
