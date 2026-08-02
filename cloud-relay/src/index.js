import { DurableObject } from "cloudflare:workers";

const ROOM_ALPHABET = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const MAX_CONTROL_MESSAGE = 64 * 1024;
const MAX_STREAM_MESSAGE = 2 * 1024 * 1024;

function jsonResponse(payload, status = 200) {
  return new Response(JSON.stringify(payload), {
    status,
    headers: {
      "content-type": "application/json; charset=utf-8",
      "cache-control": "no-store",
    },
  });
}

function randomRoomCode() {
  const bytes = new Uint8Array(8);
  crypto.getRandomValues(bytes);
  const characters = Array.from(
    bytes,
    (value) => ROOM_ALPHABET[value % ROOM_ALPHABET.length],
  );
  return `${characters.slice(0, 4).join("")}-${characters.slice(4).join("")}`;
}

function socketState(socket) {
  try {
    return socket.deserializeAttachment() || {};
  } catch {
    return {};
  }
}

function saveSocketState(socket, state) {
  socket.serializeAttachment(state);
}

function sendJson(socket, payload) {
  try {
    socket.send(JSON.stringify(payload));
    return true;
  } catch {
    return false;
  }
}

function closeSocket(socket, code, reason) {
  try {
    socket.close(code, reason);
  } catch {
    // The socket may already be closed.
  }
}

function normalizedText(message) {
  if (typeof message === "string") return message;
  if (message instanceof ArrayBuffer) {
    return new TextDecoder().decode(message);
  }
  return "";
}

function streamIdentity(state) {
  return `${state.code}:${state.requestId}:${state.connectionId}`;
}

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    if (url.pathname === "/" || url.pathname === "/health") {
      return jsonResponse({
        ok: true,
        service: "fangqiao-cloud-relay",
        version: "0.2.0",
        transport: "wss",
        encryption: "end-to-end",
      });
    }

    if (url.pathname !== "/control" && url.pathname !== "/stream") {
      return jsonResponse({ ok: false, error: "not_found" }, 404);
    }
    if (request.headers.get("Upgrade")?.toLowerCase() !== "websocket") {
      return jsonResponse(
        { ok: false, error: "websocket_upgrade_required" },
        426,
      );
    }

    const relay = env.FANGQIAO_RELAY.getByName("global-v1");
    return relay.fetch(request);
  },
};

export class FangqiaoRelay extends DurableObject {
  async fetch(request) {
    if (request.headers.get("Upgrade")?.toLowerCase() !== "websocket") {
      return jsonResponse(
        { ok: false, error: "websocket_upgrade_required" },
        426,
      );
    }

    const url = new URL(request.url);
    const kind =
      url.pathname === "/control"
        ? "control"
        : url.pathname === "/stream"
          ? "stream"
          : "";
    if (!kind) return jsonResponse({ ok: false, error: "not_found" }, 404);

    const pair = new WebSocketPair();
    const [client, server] = Object.values(pair);
    this.ctx.acceptWebSocket(server, [kind]);
    saveSocketState(server, {
      kind,
      role: "unassigned",
      acceptedAt: Date.now(),
    });
    return new Response(null, { status: 101, webSocket: client });
  }

  controlSockets() {
    return this.ctx.getWebSockets("control");
  }

  streamSockets() {
    return this.ctx.getWebSockets("stream");
  }

  findHost(code) {
    return this.controlSockets().find((socket) => {
      const state = socketState(socket);
      return state.role === "host" && state.code === code;
    });
  }

  findGuest(code, requestId) {
    return this.controlSockets().find((socket) => {
      const state = socketState(socket);
      return (
        state.role === "guest" &&
        state.code === code &&
        state.requestId === requestId
      );
    });
  }

  roomIsActive(host, timestamp = Date.now()) {
    return Boolean(host && Number(socketState(host).expiresAt) > timestamp);
  }

  roomStreams(code, requestId) {
    return this.streamSockets().filter((socket) => {
      const state = socketState(socket);
      return (
        state.code === code &&
        (!requestId || state.requestId === requestId)
      );
    });
  }

  closeRoom(code, reason = "房主已离开房间") {
    for (const socket of this.controlSockets()) {
      const state = socketState(socket);
      if (state.code === code && state.role === "guest") {
        sendJson(socket, { type: "room_closed", reason });
        closeSocket(socket, 4004, reason);
      }
    }
    for (const socket of this.roomStreams(code)) {
      closeSocket(socket, 4004, reason);
    }
  }

  async refreshExpiryAlarm() {
    const expirations = this.controlSockets()
      .map((socket) => socketState(socket))
      .filter((state) => state.role === "host" && state.expiresAt)
      .map((state) => Number(state.expiresAt))
      .filter((expiresAt) => expiresAt > Date.now())
      .sort((left, right) => left - right);

    if (expirations.length > 0) {
      await this.ctx.storage.setAlarm(expirations[0]);
    } else {
      await this.ctx.storage.deleteAlarm();
    }
  }

  async alarm() {
    const now = Date.now();
    for (const socket of this.controlSockets()) {
      const state = socketState(socket);
      if (
        state.role === "host" &&
        Number(state.expiresAt) > 0 &&
        Number(state.expiresAt) <= now
      ) {
        sendJson(socket, { type: "room_expired" });
        this.closeRoom(state.code, "房间已过期");
        closeSocket(socket, 4003, "房间已过期");
      }
    }
    await this.refreshExpiryAlarm();
  }

  async webSocketMessage(socket, message) {
    const state = socketState(socket);
    if (state.kind === "control") {
      await this.handleControlMessage(socket, state, message);
      return;
    }
    if (state.kind === "stream") {
      this.handleStreamMessage(socket, state, message);
    }
  }

  async handleControlMessage(socket, state, message) {
    if (
      typeof message !== "string" &&
      !(message instanceof ArrayBuffer)
    ) {
      closeSocket(socket, 4000, "控制通道只接受 JSON");
      return;
    }
    const text = normalizedText(message);
    if (text.length > MAX_CONTROL_MESSAGE) {
      closeSocket(socket, 4009, "控制消息过大");
      return;
    }

    let payload;
    try {
      payload = JSON.parse(text);
    } catch {
      sendJson(socket, { type: "error", message: "无效的 JSON 消息" });
      return;
    }

    if (payload.type === "latency_probe") {
      sendJson(socket, {
        type: "latency_probe_ack",
        id: payload.id,
      });
      return;
    }

    if (payload.type === "create_room") {
      if (state.role !== "unassigned") {
        sendJson(socket, { type: "error", message: "当前连接已绑定房间。" });
        return;
      }

      let code = randomRoomCode();
      while (this.findHost(code)) code = randomRoomCode();
      const ttlMinutes = Math.min(
        Math.max(Number(payload.ttlMinutes) || 180, 15),
        720,
      );
      const expiresAt = Date.now() + ttlMinutes * 60_000;
      saveSocketState(socket, {
        ...state,
        role: "host",
        code,
        nickname: String(payload.nickname || "房主").slice(0, 32),
        hostPublicKey: String(payload.hostPublicKey || ""),
        hostP2pAddr:
          typeof payload.hostP2pAddr === "string" ? payload.hostP2pAddr : null,
        protocolVersion: Number(payload.protocolVersion) || 1,
        expiresAt,
      });
      sendJson(socket, { type: "room_created", code, expiresAt });
      await this.refreshExpiryAlarm();
      return;
    }

    if (payload.type === "join_room") {
      if (state.role !== "unassigned") {
        sendJson(socket, { type: "error", message: "当前连接已提交申请。" });
        return;
      }
      const code = String(payload.code || "").trim().toUpperCase();
      const host = this.findHost(code);
      if (!this.roomIsActive(host)) {
        sendJson(socket, {
          type: "join_rejected",
          reason: "找不到这个房间，或房间已经过期。",
        });
        return;
      }
      const hostState = socketState(host);
      const guestProtocol = Number(payload.protocolVersion) || 1;
      if (guestProtocol !== hostState.protocolVersion) {
        sendJson(socket, {
          type: "join_rejected",
          reason: `方桥联机协议不一致（房主 ${hostState.protocolVersion}，好友 ${guestProtocol}）。请双方更新到同一版本后，由房主重新创建房间。`,
        });
        return;
      }

      const requestId = crypto.randomUUID();
      const nickname = String(payload.nickname || "好友").slice(0, 32);
      saveSocketState(socket, {
        ...state,
        role: "guest",
        status: "pending",
        code,
        requestId,
        nickname,
        clientPublicKey: String(payload.clientPublicKey || ""),
        clientP2pAddr:
          typeof payload.clientP2pAddr === "string" ? payload.clientP2pAddr : null,
      });
      sendJson(socket, {
        type: "join_pending",
        requestId,
        hostNickname: hostState.nickname,
      });
      sendJson(host, {
        type: "join_request",
        requestId,
        nickname,
        clientPublicKey: String(payload.clientPublicKey || ""),
        clientP2pAddr:
          typeof payload.clientP2pAddr === "string" ? payload.clientP2pAddr : null,
      });
      return;
    }

    if (payload.type === "join_decision" && state.role === "host") {
      const requestId = String(payload.requestId || "");
      const guest = this.findGuest(state.code, requestId);
      if (!guest || !this.roomIsActive(socket)) return;
      const guestState = socketState(guest);

      if (payload.approved === true) {
        saveSocketState(guest, { ...guestState, status: "approved" });
        sendJson(guest, {
          type: "join_approved",
          requestId,
          code: state.code,
          hostNickname: state.nickname,
          hostPublicKey: state.hostPublicKey,
          hostP2pAddr: state.hostP2pAddr,
          protocolVersion: state.protocolVersion,
          expiresAt: state.expiresAt,
        });
        sendJson(socket, {
          type: "guest_joined",
          requestId,
          nickname: guestState.nickname,
        });
      } else {
        sendJson(guest, {
          type: "join_rejected",
          requestId,
          reason: "房主没有批准这次加入请求。",
        });
        closeSocket(guest, 4005, "加入申请被拒绝");
      }
      return;
    }

    if (payload.type === "leave_room") {
      closeSocket(socket, 1000, "主动离开");
    }
  }

  handleStreamMessage(socket, state, message) {
    if (!state.opened) {
      if (typeof message !== "string") {
        closeSocket(socket, 4000, "流通道需要先发送握手消息");
        return;
      }
      if (message.length > MAX_CONTROL_MESSAGE) {
        closeSocket(socket, 4009, "流握手消息过大");
        return;
      }

      let payload;
      try {
        payload = JSON.parse(message);
      } catch {
        closeSocket(socket, 4000, "无效的流握手");
        return;
      }
      if (payload.type !== "open_stream") {
        closeSocket(socket, 4000, "缺少 open_stream 握手");
        return;
      }

      const code = String(payload.code || "").trim().toUpperCase();
      const requestId = String(payload.requestId || "");
      const connectionId = String(payload.connectionId || "");
      const role = payload.role === "host" ? "host" : "guest";
      const host = this.findHost(code);
      const guest = this.findGuest(code, requestId);
      const guestState = guest ? socketState(guest) : {};
      if (
        !connectionId ||
        !this.roomIsActive(host) ||
        !guest ||
        guestState.status !== "approved"
      ) {
        closeSocket(socket, 4001, "未授权的数据流");
        return;
      }

      const openedState = {
        ...state,
        opened: true,
        role,
        code,
        requestId,
        connectionId,
      };
      saveSocketState(socket, openedState);

      if (role === "guest") {
        sendJson(host, {
          type: "stream_requested",
          requestId,
          connectionId,
        });
      }

      const counterpart = this.streamSockets().find((candidate) => {
        if (candidate === socket) return false;
        const candidateState = socketState(candidate);
        return (
          candidateState.opened &&
          candidateState.role !== role &&
          streamIdentity(candidateState) === streamIdentity(openedState)
        );
      });
      if (counterpart) {
        sendJson(socket, { type: "stream_ready" });
        sendJson(counterpart, { type: "stream_ready" });
      }
      return;
    }

    const byteLength =
      typeof message === "string" ? message.length : message.byteLength;
    if (byteLength > MAX_STREAM_MESSAGE) {
      closeSocket(socket, 4009, "加密数据帧过大");
      return;
    }

    const counterpart = this.streamSockets().find((candidate) => {
      if (candidate === socket) return false;
      const candidateState = socketState(candidate);
      return (
        candidateState.opened &&
        candidateState.role !== state.role &&
        streamIdentity(candidateState) === streamIdentity(state)
      );
    });
    if (!counterpart) {
      closeSocket(socket, 4002, "数据流的另一端已断开");
      return;
    }
    try {
      counterpart.send(message);
    } catch {
      closeSocket(socket, 4002, "数据流的另一端已断开");
    }
  }

  async webSocketClose(socket) {
    const state = socketState(socket);
    if (state.role === "host" && state.code) {
      this.closeRoom(state.code);
      await this.refreshExpiryAlarm();
      return;
    }
    if (state.role === "guest" && state.code && state.requestId) {
      const host = this.findHost(state.code);
      if (host) {
        sendJson(host, {
          type: "guest_left",
          requestId: state.requestId,
          nickname: state.nickname,
        });
      }
      for (const stream of this.roomStreams(state.code, state.requestId)) {
        closeSocket(stream, 4002, "好友已离开房间");
      }
      return;
    }
    if (state.kind === "stream" && state.opened) {
      for (const counterpart of this.streamSockets()) {
        const counterpartState = socketState(counterpart);
        if (
          counterpart !== socket &&
          counterpartState.opened &&
          streamIdentity(counterpartState) === streamIdentity(state)
        ) {
          closeSocket(counterpart, 4002, "数据流的另一端已断开");
        }
      }
    }
  }

  async webSocketError(socket) {
    await this.webSocketClose(socket);
  }
}
