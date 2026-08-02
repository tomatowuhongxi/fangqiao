use futures_util::StreamExt;
use iroh::{
    endpoint::{presets, Connection, QuicTransportConfig, RecvStream, SendStream},
    Endpoint, EndpointAddr, Watcher,
};
use serde::{Deserialize, Serialize};
use std::{
    net::IpAddr,
    time::{Duration, Instant},
};
use tokio::{io::AsyncWriteExt, net::TcpStream};

pub(crate) const ALPN: &[u8] = b"fangqiao/minecraft/1";
// Iroh recommends allowing roughly one network-report interval before deciding
// that its relay and NAT discovery services are unavailable.
pub(crate) const ONLINE_TIMEOUT: Duration = Duration::from_secs(12);
pub(crate) const CONNECT_TIMEOUT: Duration = Duration::from_secs(4);
pub(crate) const ACK_TIMEOUT: Duration = Duration::from_secs(2);
pub(crate) const FALLBACK_BUDGET: Duration = Duration::from_secs(6);
// Give simultaneous UDP hole punching time to validate a direct path before
// forwarding Minecraft's login burst. This is still far below MC's timeout.
const DIRECT_PATH_WAIT: Duration = Duration::from_millis(2500);
const DIRECT_VALIDATION_WINDOW: Duration = Duration::from_millis(750);
// A relay handshake can complete before reflexive/port-mapped addresses have
// reached watch_addr(). For remote rooms, wait a bounded amount of time so the
// invitation contains the richest available direct-address set.
const WAN_ADDRESS_DISCOVERY_TIMEOUT: Duration = Duration::from_secs(4);
const GRACEFUL_FINISH_TIMEOUT: Duration = Duration::from_secs(2);
// Minecraft disconnects an unresponsive peer after roughly 30 seconds. Keep
// every candidate path warm and abandon a black-holed direct path early enough
// for iroh to select its relay path before the game reaches that deadline.
const PATH_KEEP_ALIVE_INTERVAL: Duration = Duration::from_secs(2);
const DEAD_PATH_TIMEOUT: Duration = Duration::from_secs(8);
const CONNECTION_IDLE_TIMEOUT: Duration = Duration::from_secs(60);
const HANDSHAKE_LIMIT: usize = 4096;
pub(crate) const READY_BYTE: u8 = 0x51;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StreamHandshake {
    pub code: String,
    pub request_id: String,
    pub connection_id: String,
}

#[derive(Debug, Clone)]
pub(crate) struct TransportStatus {
    pub direct: bool,
    pub rtt_ms: Option<u64>,
}

pub(crate) async fn create_endpoint(wait_for_wan_candidates: bool) -> Result<Endpoint, String> {
    let idle_timeout = CONNECTION_IDLE_TIMEOUT
        .try_into()
        .expect("60 seconds is a valid QUIC idle timeout");
    let transport = QuicTransportConfig::builder()
        .keep_alive_interval(PATH_KEEP_ALIVE_INTERVAL)
        .default_path_keep_alive_interval(PATH_KEEP_ALIVE_INTERVAL)
        .default_path_max_idle_timeout(DEAD_PATH_TIMEOUT)
        .max_idle_timeout(Some(idle_timeout))
        // A conservative fixed MTU avoids PMTU black holes seen with some VPN,
        // CGNAT and campus-network paths. Minecraft prefers stability over the
        // small throughput gain of larger UDP packets.
        .initial_mtu(1200)
        .min_mtu(1200)
        .mtu_discovery_config(None)
        // Driver/VPN implementations occasionally mishandle UDP GSO bursts.
        .enable_segmentation_offload(false)
        // Let both peers report the source address they observe for one another.
        // This adds useful candidates behind CGNAT/double NAT; QUIC still
        // validates every reported path before it can carry game traffic.
        .send_observed_address_reports(true)
        .receive_observed_address_reports(true)
        .build();
    let endpoint = Endpoint::builder(presets::N0)
        .alpns(vec![ALPN.to_vec()])
        .transport_config(transport)
        .bind()
        .await
        .map_err(|error| format!("无法启动 UDP/QUIC 端点：{error}"))?;

    if tokio::time::timeout(ONLINE_TIMEOUT, endpoint.online())
        .await
        .is_err()
    {
        endpoint.close().await;
        return Err("UDP/QUIC 端点在 12 秒内未能连接打洞服务。".to_string());
    }

    if wait_for_wan_candidates {
        wait_for_wan_candidate(&endpoint).await;
    }
    Ok(endpoint)
}

async fn wait_for_wan_candidate(endpoint: &Endpoint) {
    let deadline = Instant::now() + WAN_ADDRESS_DISCOVERY_TIMEOUT;
    let mut addresses = endpoint.watch_addr();
    loop {
        if endpoint_addr_has_wan_candidate(&addresses.get()) {
            return;
        }

        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return;
        }
        match tokio::time::timeout(remaining, addresses.updated()).await {
            Ok(Ok(_)) => {}
            Ok(Err(_)) | Err(_) => return,
        }
    }
}

fn endpoint_addr_has_wan_candidate(address: &EndpointAddr) -> bool {
    address.ip_addrs().any(|address| is_wan_ip(address.ip()))
}

fn is_wan_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            !(ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_unspecified()
                || ip.is_broadcast()
                || ip.is_multicast())
        }
        IpAddr::V6(ip) => {
            !(ip.is_loopback()
                || ip.is_unspecified()
                || ip.is_multicast()
                || ip.is_unique_local()
                || ip.is_unicast_link_local())
        }
    }
}

pub(crate) fn endpoint_addr_json(endpoint: &Endpoint) -> Result<String, String> {
    serde_json::to_string(&endpoint.addr())
        .map_err(|error| format!("无法编码 UDP/QUIC 地址：{error}"))
}

pub(crate) fn parse_endpoint_addr(value: &str) -> Result<EndpointAddr, String> {
    serde_json::from_str(value).map_err(|error| format!("无法解析 UDP/QUIC 地址：{error}"))
}

pub(crate) async fn open_stream(
    endpoint: &Endpoint,
    remote: EndpointAddr,
    handshake: &StreamHandshake,
) -> Result<(Connection, SendStream, RecvStream, TransportStatus), String> {
    let connection = tokio::time::timeout(CONNECT_TIMEOUT, endpoint.connect(remote, ALPN))
        .await
        .map_err(|_| "UDP/QUIC 点对点连接在 4 秒内没有响应。".to_string())?
        .map_err(|error| format!("UDP/QUIC 点对点连接失败：{error}"))?;
    // Do not forward Minecraft's login burst onto a path merely because it won
    // the first race. Give the selected direct path a short validation window;
    // Iroh's sticky selector then keeps it until it is genuinely unhealthy.
    let status = wait_for_preferred_path(&connection).await;
    if !status.direct {
        // The N0 endpoint still helps both peers discover and punch through NAT,
        // but Fangqiao deliberately does not open a Minecraft data stream on
        // its relay path. The existing WebSocket tunnel remains the only
        // non-direct carrier, which keeps the architecture and privacy model
        // explicit for users.
        connection.close(0_u32.into(), b"direct path required");
        return Err(
            "UDP/QUIC 只建立了外部中继路径，未验证到端到端直连；已停止打开游戏流。"
                .to_string(),
        );
    }
    let (mut send, mut recv) = connection
        .open_bi()
        .await
        .map_err(|error| format!("无法打开 UDP/QUIC 游戏流：{error}"))?;
    write_handshake(&mut send, handshake).await?;

    let mut ready = [0_u8; 1];
    tokio::time::timeout(ACK_TIMEOUT, recv.read_exact(&mut ready))
        .await
        .map_err(|_| "房主没有及时确认 UDP/QUIC 游戏流。".to_string())?
        .map_err(|error| format!("读取 UDP/QUIC 游戏流确认失败：{error}"))?;
    if ready[0] != READY_BYTE {
        return Err("房主拒绝了 UDP/QUIC 游戏流。".to_string());
    }

    Ok((connection, send, recv, status))
}

pub(crate) async fn write_handshake(
    send: &mut SendStream,
    handshake: &StreamHandshake,
) -> Result<(), String> {
    let payload = serde_json::to_vec(handshake)
        .map_err(|error| format!("无法编码 UDP/QUIC 握手：{error}"))?;
    if payload.len() > HANDSHAKE_LIMIT {
        return Err("UDP/QUIC 握手数据过大。".to_string());
    }
    send.write_all(&(payload.len() as u32).to_be_bytes())
        .await
        .map_err(|error| format!("发送 UDP/QUIC 握手长度失败：{error}"))?;
    send.write_all(&payload)
        .await
        .map_err(|error| format!("发送 UDP/QUIC 握手失败：{error}"))
}

pub(crate) async fn read_handshake(recv: &mut RecvStream) -> Result<StreamHandshake, String> {
    let mut length = [0_u8; 4];
    recv.read_exact(&mut length)
        .await
        .map_err(|error| format!("读取 UDP/QUIC 握手长度失败：{error}"))?;
    let length = u32::from_be_bytes(length) as usize;
    if length == 0 || length > HANDSHAKE_LIMIT {
        return Err("UDP/QUIC 握手长度无效。".to_string());
    }
    let mut payload = vec![0_u8; length];
    recv.read_exact(&mut payload)
        .await
        .map_err(|error| format!("读取 UDP/QUIC 握手失败：{error}"))?;
    serde_json::from_slice(&payload).map_err(|error| format!("UDP/QUIC 握手格式无效：{error}"))
}

pub(crate) async fn bridge_tcp(
    tcp: TcpStream,
    mut send: SendStream,
    mut recv: RecvStream,
) -> Result<(), String> {
    tcp.set_nodelay(true)
        .map_err(|error| format!("无法启用 Minecraft TCP 低延迟模式：{error}"))?;
    let (mut tcp_read, mut tcp_write) = tcp.into_split();

    let upload = async {
        tokio::io::copy(&mut tcp_read, &mut send)
            .await
            .map_err(|error| format!("向 UDP/QUIC 通道发送游戏数据失败：{error}"))?;
        finish_send_stream(&mut send).await
    };
    let download = async {
        tokio::io::copy(&mut recv, &mut tcp_write)
            .await
            .map_err(|error| format!("从 UDP/QUIC 通道接收游戏数据失败：{error}"))?;
        tcp_write
            .shutdown()
            .await
            .map_err(|error| format!("关闭本地 Minecraft 写入流失败：{error}"))
    };

    tokio::try_join!(upload, download)?;
    Ok(())
}

async fn finish_send_stream(send: &mut SendStream) -> Result<(), String> {
    send.finish()
        .map_err(|error| format!("结束 UDP/QUIC 发送流失败：{error}"))?;
    // finish() only queues the QUIC FIN. Keep the connection alive briefly so
    // the peer can acknowledge every buffered byte before Connection::close.
    let _ = tokio::time::timeout(GRACEFUL_FINISH_TIMEOUT, send.stopped()).await;
    Ok(())
}

pub(crate) fn transport_status(connection: &Connection) -> TransportStatus {
    let paths = connection.paths();
    let selected = paths.iter().find(|path| path.is_selected());
    TransportStatus {
        direct: selected.as_ref().is_some_and(|path| path.is_ip()),
        rtt_ms: selected.map(|path| path.rtt().as_millis() as u64),
    }
}

async fn wait_for_preferred_path(connection: &Connection) -> TransportStatus {
    let initial = transport_status(connection);
    if initial.direct {
        tokio::time::sleep(DIRECT_VALIDATION_WINDOW).await;
        return transport_status(connection);
    }

    let deadline = Instant::now() + DIRECT_PATH_WAIT;
    let mut paths = connection.paths_stream();
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return transport_status(connection);
        }
        match tokio::time::timeout(remaining, paths.next()).await {
            Ok(Some(snapshot)) => {
                if let Some(selected) = snapshot.iter().find(|path| path.is_selected()) {
                    let status = TransportStatus {
                        direct: selected.is_ip(),
                        rtt_ms: Some(selected.rtt().as_millis() as u64),
                    };
                    if status.direct {
                        return status;
                    }
                }
            }
            _ => return transport_status(connection),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dead_path_recovery_precedes_minecraft_timeout() {
        assert!(PATH_KEEP_ALIVE_INTERVAL < DEAD_PATH_TIMEOUT);
        assert!(DEAD_PATH_TIMEOUT < Duration::from_secs(30));
        assert!(DEAD_PATH_TIMEOUT < CONNECTION_IDLE_TIMEOUT);
    }

    #[test]
    fn wan_candidate_filter_keeps_reflexive_and_cgnat_addresses() {
        assert!(is_wan_ip("8.8.8.8".parse().unwrap()));
        assert!(is_wan_ip("100.64.1.2".parse().unwrap()));
        assert!(is_wan_ip("2606:4700:4700::1111".parse().unwrap()));
        assert!(!is_wan_ip("127.0.0.1".parse().unwrap()));
        assert!(!is_wan_ip("192.168.1.20".parse().unwrap()));
        assert!(!is_wan_ip("169.254.1.2".parse().unwrap()));
        assert!(!is_wan_ip("fd00::1".parse().unwrap()));
        assert!(!is_wan_ip("fe80::1".parse().unwrap()));
    }

    #[test]
    fn handshake_uses_camel_case_and_round_trips() {
        let handshake = StreamHandshake {
            code: "ABCD-EFGH".into(),
            request_id: "request-1".into(),
            connection_id: "connection-1".into(),
        };
        let encoded = serde_json::to_string(&handshake).unwrap();
        assert!(encoded.contains("requestId"));
        assert!(encoded.contains("connectionId"));
        assert_eq!(
            serde_json::from_str::<StreamHandshake>(&encoded)
                .unwrap()
                .request_id,
            "request-1"
        );
    }

    #[tokio::test]
    #[ignore = "requires unrestricted OS network monitor access"]
    async fn local_quic_stream_authenticates_and_moves_bytes_both_ways() {
        let host = Endpoint::builder(presets::Minimal)
            .alpns(vec![ALPN.to_vec()])
            .bind()
            .await
            .unwrap();
        let guest = Endpoint::builder(presets::Minimal)
            .alpns(vec![ALPN.to_vec()])
            .bind()
            .await
            .unwrap();
        let host_addr = host.addr();
        assert!(host_addr.ip_addrs().next().is_some());

        let host_task = tokio::spawn({
            let host = host.clone();
            async move {
                let connection = host.accept().await.unwrap().await.unwrap();
                let (mut send, mut recv) = connection.accept_bi().await.unwrap();
                let handshake = read_handshake(&mut recv).await.unwrap();
                assert_eq!(handshake.code, "TEST-ROOM");
                assert_eq!(handshake.request_id, "request-1");
                send.write_all(&[READY_BYTE]).await.unwrap();
                let mut payload = [0_u8; 4];
                recv.read_exact(&mut payload).await.unwrap();
                assert_eq!(&payload, b"ping");
                send.write_all(b"pong").await.unwrap();
                finish_send_stream(&mut send).await.unwrap();
                connection.closed().await;
            }
        });

        let handshake = StreamHandshake {
            code: "TEST-ROOM".into(),
            request_id: "request-1".into(),
            connection_id: "connection-1".into(),
        };
        let (connection, mut send, mut recv, status) =
            open_stream(&guest, host_addr, &handshake).await.unwrap();
        assert!(status.direct);
        send.write_all(b"ping").await.unwrap();
        send.finish().unwrap();
        assert_eq!(recv.read_to_end(4).await.unwrap(), b"pong");
        connection.close(0_u32.into(), b"test complete");
        host_task.await.unwrap();
        host.close().await;
        guest.close().await;
    }
}
