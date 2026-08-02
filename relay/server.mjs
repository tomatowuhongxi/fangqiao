import { createServer } from "node:http";
import { randomBytes } from "node:crypto";
import { WebSocket, WebSocketServer } from "ws";

const DEFAULT_PORT = 8787;
const ROOM_ALPHABET = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

function sendJson(socket, payload) {
  if (socket.readyState === WebSocket.OPEN) {
    socket.send(JSON.stringify(payload));
  }
}

function roomCode() {
  const bytes = randomBytes(8);
  const left = Array.from(bytes.subarray(0, 4), (value) => ROOM_ALPHABET[value % ROOM_ALPHABET.length]).join("");
  const right = Array.from(bytes.subarray(4), (value) => ROOM_ALPHABET[value % ROOM_ALPHABET.length]).join("");
  return `${left}-${right}`;
}

export function createRelayServer({ port = DEFAULT_PORT, host = "127.0.0.1", now = () => Date.now() } = {}) {
  const rooms = new Map();
  const pendingJoins = new Map();
  const pendingStreams = new Map();
  const httpServer = createServer((request, response) => {
    if (request.url === "/health") {
      response.writeHead(200, { "content-type": "application/json" });
      response.end(JSON.stringify({ ok: true, rooms: rooms.size }));
      return;
    }

    response.writeHead(404);
    response.end();
  });

  const websocketServer = new WebSocketServer({ noServer: true, maxPayload: 2 * 1024 * 1024 });

  function deleteRoom(code, reason = "房主已离开房间") {
    const room = rooms.get(code);
    if (!room) return;

    for (const requestId of room.joinRequests) {
      const pending = pendingJoins.get(requestId);
      if (pending) {
        sendJson(pending.socket, { type: "room_closed", reason });
        pending.socket.close(4004, reason);
        pendingJoins.delete(requestId);
      }
    }

    for (const [streamKey, pending] of pendingStreams) {
      if (pending.code === code) {
        pending.socket.close(4004, reason);
        pendingStreams.delete(streamKey);
      }
    }

    rooms.delete(code);
  }

  function expireRooms() {
    const timestamp = now();
    for (const [code, room] of rooms) {
      if (room.expiresAt <= timestamp) {
        sendJson(room.hostSocket, { type: "room_expired" });
        room.hostSocket.close(4003, "房间已过期");
        deleteRoom(code, "房间已过期");
      }
    }
  }

  const expiryTimer = setInterval(expireRooms, 30_000);
  expiryTimer.unref?.();

  function handleControl(socket) {
    let identity = null;

    socket.on("message", (raw, isBinary) => {
      if (isBinary) {
        socket.close(4000, "控制通道只接受 JSON");
        return;
      }

      let message;
      try {
        message = JSON.parse(raw.toString());
      } catch {
        sendJson(socket, { type: "error", message: "无效的 JSON 消息" });
        return;
      }

      if (message.type === "latency_probe") {
        sendJson(socket, {
          type: "latency_probe_ack",
          id: message.id,
        });
        return;
      }

      if (message.type === "create_room") {
        let code = roomCode();
        while (rooms.has(code)) code = roomCode();

        const ttlMinutes = Math.min(Math.max(Number(message.ttlMinutes) || 180, 15), 720);
        const expiresAt = now() + ttlMinutes * 60_000;
        identity = { role: "host", code };
        rooms.set(code, {
          code,
          hostSocket: socket,
          hostNickname: String(message.nickname || "房主").slice(0, 32),
          hostPublicKey: String(message.hostPublicKey || ""),
          hostP2pAddr: typeof message.hostP2pAddr === "string" ? message.hostP2pAddr : null,
          protocolVersion: Number(message.protocolVersion) || 1,
          expiresAt,
          joinRequests: new Set(),
          approvedRequests: new Set(),
        });

        sendJson(socket, { type: "room_created", code, expiresAt });
        return;
      }

      if (message.type === "join_room") {
        const code = String(message.code || "").trim().toUpperCase();
        const room = rooms.get(code);
        if (!room || room.expiresAt <= now()) {
          sendJson(socket, { type: "join_rejected", reason: "找不到这个房间，或房间已经过期。" });
          return;
        }
        const guestProtocol = Number(message.protocolVersion) || 1;
        if (guestProtocol !== room.protocolVersion) {
          sendJson(socket, {
            type: "join_rejected",
            reason: `方桥联机协议不一致（房主 ${room.protocolVersion}，好友 ${guestProtocol}）。请双方更新到同一版本后，由房主重新创建房间。`,
          });
          return;
        }

        const requestId = randomBytes(12).toString("hex");
        identity = { role: "guest", code, requestId };
        room.joinRequests.add(requestId);
        pendingJoins.set(requestId, {
          socket,
          code,
          nickname: String(message.nickname || "好友").slice(0, 32),
          clientPublicKey: String(message.clientPublicKey || ""),
          clientP2pAddr: typeof message.clientP2pAddr === "string" ? message.clientP2pAddr : null,
        });

        sendJson(socket, { type: "join_pending", requestId, hostNickname: room.hostNickname });
        sendJson(room.hostSocket, {
          type: "join_request",
          requestId,
          nickname: String(message.nickname || "好友").slice(0, 32),
          clientPublicKey: String(message.clientPublicKey || ""),
          clientP2pAddr: typeof message.clientP2pAddr === "string" ? message.clientP2pAddr : null,
        });
        return;
      }

      if (message.type === "join_decision" && identity?.role === "host") {
        const requestId = String(message.requestId || "");
        const pending = pendingJoins.get(requestId);
        const room = rooms.get(identity.code);
        if (!pending || !room || pending.code !== room.code) return;

        if (message.approved === true) {
          room.approvedRequests.add(requestId);
          sendJson(pending.socket, {
            type: "join_approved",
            requestId,
            code: room.code,
            hostNickname: room.hostNickname,
            hostPublicKey: room.hostPublicKey,
            hostP2pAddr: room.hostP2pAddr,
            protocolVersion: room.protocolVersion,
            expiresAt: room.expiresAt,
          });
          sendJson(room.hostSocket, {
            type: "guest_joined",
            requestId,
            nickname: pending.nickname,
          });
        } else {
          sendJson(pending.socket, {
            type: "join_rejected",
            requestId,
            reason: "房主没有批准这次加入请求。",
          });
          pendingJoins.delete(requestId);
          room.joinRequests.delete(requestId);
        }
        return;
      }

      if (message.type === "leave_room") {
        socket.close(1000, "主动离开");
      }
    });

    socket.on("close", () => {
      if (identity?.role === "host") {
        deleteRoom(identity.code);
      } else if (identity?.role === "guest") {
        const pending = pendingJoins.get(identity.requestId);
        pendingJoins.delete(identity.requestId);
        const room = rooms.get(identity.code);
        room?.joinRequests.delete(identity.requestId);
        room?.approvedRequests.delete(identity.requestId);
        if (room && pending) {
          sendJson(room.hostSocket, {
            type: "guest_left",
            requestId: identity.requestId,
            nickname: pending.nickname,
          });
        }
      }
    });
  }

  function handleStream(socket) {
    let streamIdentity = null;
    let pairedSocket = null;

    const setupHandler = (raw, isBinary) => {
      if (isBinary) {
        socket.close(4000, "流通道需要先发送握手消息");
        return;
      }

      let message;
      try {
        message = JSON.parse(raw.toString());
      } catch {
        socket.close(4000, "无效的流握手");
        return;
      }

      if (message.type !== "open_stream") {
        socket.close(4000, "缺少 open_stream 握手");
        return;
      }

      const code = String(message.code || "").trim().toUpperCase();
      const requestId = String(message.requestId || "");
      const connectionId = String(message.connectionId || "");
      const role = message.role === "host" ? "host" : "guest";
      const room = rooms.get(code);
      if (!room || !room.approvedRequests.has(requestId) || !connectionId) {
        socket.close(4001, "未授权的数据流");
        return;
      }

      streamIdentity = { code, requestId, connectionId, role };
      const key = `${code}:${requestId}:${connectionId}`;
      const pending = pendingStreams.get(key);

      if (pending && pending.role !== role) {
        pendingStreams.delete(key);
        pairedSocket = pending.socket;
        pending.pairedSocket = socket;
        socket.off("message", setupHandler);
        pairedSocket.off("message", pending.setupHandler);
        sendJson(socket, { type: "stream_ready" });
        sendJson(pairedSocket, { type: "stream_ready" });

        socket.on("message", (payload, binary) => {
          if (pairedSocket?.readyState === WebSocket.OPEN) pairedSocket.send(payload, { binary });
        });
        pairedSocket.on("message", (payload, binary) => {
          if (socket.readyState === WebSocket.OPEN) socket.send(payload, { binary });
        });
      } else {
        pendingStreams.set(key, {
          socket,
          role,
          code,
          requestId,
          connectionId,
          setupHandler,
          pairedSocket: null,
        });
        if (role === "guest") {
          sendJson(room.hostSocket, {
            type: "stream_requested",
            requestId,
            connectionId,
          });
        }
      }
    };

    socket.on("message", setupHandler);
    socket.on("close", () => {
      if (streamIdentity) {
        const key = `${streamIdentity.code}:${streamIdentity.requestId}:${streamIdentity.connectionId}`;
        const pending = pendingStreams.get(key);
        if (pending?.socket === socket) pendingStreams.delete(key);
      }
      if (pairedSocket?.readyState === WebSocket.OPEN) pairedSocket.close(1000, "对端断开");
    });
  }

  httpServer.on("upgrade", (request, socket, head) => {
    const path = new URL(request.url || "/", `http://${request.headers.host || "localhost"}`).pathname;
    if (path !== "/control" && path !== "/stream") {
      socket.destroy();
      return;
    }

    websocketServer.handleUpgrade(request, socket, head, (websocket) => {
      if (path === "/control") handleControl(websocket);
      else handleStream(websocket);
    });
  });

  return {
    rooms,
    httpServer,
    async start() {
      await new Promise((resolve) => httpServer.listen(port, host, resolve));
      return httpServer.address();
    },
    async stop() {
      clearInterval(expiryTimer);
      for (const client of websocketServer.clients) client.close(1001, "服务停止");
      await new Promise((resolve, reject) => {
        httpServer.close((error) => (error ? reject(error) : resolve()));
      });
    },
  };
}

const isDirectRun = process.argv[1] && new URL(import.meta.url).pathname === process.argv[1];
if (isDirectRun) {
  const port = Number(process.env.FANGQIAO_RELAY_PORT || DEFAULT_PORT);
  const host = process.env.FANGQIAO_RELAY_HOST || "0.0.0.0";
  const relay = createRelayServer({ port, host });
  relay.start().then(() => {
    console.log(`方桥中继正在 ws://${host}:${port} 运行`);
  });

  const shutdown = async () => {
    await relay.stop();
    process.exit(0);
  };
  process.on("SIGINT", shutdown);
  process.on("SIGTERM", shutdown);
}
