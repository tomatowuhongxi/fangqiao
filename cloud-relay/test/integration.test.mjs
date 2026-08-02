import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { tmpdir } from "node:os";
import { resolve } from "node:path";
import { after, before, test } from "node:test";
import { WebSocket } from "ws";

const PORT = 8790;
const HTTP_BASE = `http://127.0.0.1:${PORT}`;
const WS_BASE = `ws://127.0.0.1:${PORT}`;
const WRANGLER_ENTRY = resolve(
  "node_modules",
  "wrangler",
  "bin",
  "wrangler.js",
);
const WRANGLER_TEMP = resolve(tmpdir(), "fangqiao-wrangler-test");
let worker;
let workerLog = "";

function connect(url) {
  return new Promise((resolve, reject) => {
    const socket = new WebSocket(url);
    socket.once("open", () => resolve(socket));
    socket.once("error", reject);
  });
}

function nextJson(socket) {
  return new Promise((resolve, reject) => {
    const onMessage = (raw, binary) => {
      if (binary) return;
      cleanup();
      resolve(JSON.parse(raw.toString()));
    };
    const onError = (error) => {
      cleanup();
      reject(error);
    };
    const cleanup = () => {
      socket.off("message", onMessage);
      socket.off("error", onError);
    };
    socket.on("message", onMessage);
    socket.once("error", onError);
  });
}

async function waitForWorker() {
  const deadline = Date.now() + 30_000;
  while (Date.now() < deadline) {
    if (worker?.exitCode !== null) {
      throw new Error(`wrangler 提前退出：\n${workerLog}`);
    }
    try {
      const response = await fetch(`${HTTP_BASE}/health`);
      if (response.ok) return;
    } catch {
      // Wrangler is still starting.
    }
    await new Promise((resolve) => setTimeout(resolve, 160));
  }
  throw new Error(`等待本地 Cloudflare Worker 超时：\n${workerLog}`);
}

before(async () => {
  worker = spawn(
    process.execPath,
    [
      WRANGLER_ENTRY,
      "dev",
      "--config",
      "cloud-relay/wrangler.jsonc",
      "--local",
      "--ip",
      "127.0.0.1",
      "--port",
      String(PORT),
    ],
    {
      cwd: process.cwd(),
      env: {
        ...process.env,
        WRANGLER_SEND_METRICS: "false",
        XDG_CONFIG_HOME: resolve(WRANGLER_TEMP, "config"),
        XDG_CACHE_HOME: resolve(WRANGLER_TEMP, "cache"),
      },
      stdio: ["ignore", "pipe", "pipe"],
    },
  );
  worker.stdout.on("data", (chunk) => {
    workerLog += chunk.toString();
  });
  worker.stderr.on("data", (chunk) => {
    workerLog += chunk.toString();
  });
  await waitForWorker();
});

after(() => {
  if (worker && worker.exitCode === null) worker.kill("SIGTERM");
});

test("health endpoint identifies the public relay", async () => {
  const response = await fetch(`${HTTP_BASE}/health`);
  assert.equal(response.status, 200);
  const health = await response.json();
  assert.equal(health.ok, true);
  assert.equal(health.transport, "wss");
  assert.equal(health.encryption, "end-to-end");
});

test("echoes small latency probes on the control channel", async (context) => {
  const socket = await connect(`${WS_BASE}/control`);
  context.after(() => socket.close());

  socket.send(JSON.stringify({ type: "latency_probe", id: "probe-1" }));
  const reply = await nextJson(socket);
  assert.deepEqual(reply, {
    type: "latency_probe_ack",
    id: "probe-1",
  });
});

test("creates, approves, pairs, and forwards an encrypted frame", async (context) => {
  const sockets = [];
  context.after(() => sockets.forEach((socket) => socket.close()));

  const host = await connect(`${WS_BASE}/control`);
  sockets.push(host);
  host.send(
    JSON.stringify({
      type: "create_room",
      nickname: "Lucky",
      hostPublicKey: "host-key",
      hostP2pAddr: "host-p2p-address",
      protocolVersion: 2,
      ttlMinutes: 60,
    }),
  );
  const room = await nextJson(host);
  assert.equal(room.type, "room_created");
  assert.match(room.code, /^[A-Z2-9]{4}-[A-Z2-9]{4}$/);

  const guest = await connect(`${WS_BASE}/control`);
  sockets.push(guest);
  const requestPromise = nextJson(host);
  guest.send(
    JSON.stringify({
      type: "join_room",
      code: room.code,
      nickname: "Alex",
      clientPublicKey: "guest-key",
      clientP2pAddr: "guest-p2p-address",
      protocolVersion: 2,
    }),
  );
  const pending = await nextJson(guest);
  const request = await requestPromise;
  assert.equal(pending.type, "join_pending");
  assert.equal(request.type, "join_request");
  assert.equal(request.clientP2pAddr, "guest-p2p-address");

  const approvalPromise = nextJson(guest);
  const joinedPromise = nextJson(host);
  host.send(
    JSON.stringify({
      type: "join_decision",
      requestId: request.requestId,
      approved: true,
    }),
  );
  const [approval, joined] = await Promise.all([
    approvalPromise,
    joinedPromise,
  ]);
  assert.equal(approval.type, "join_approved");
  assert.equal(approval.hostPublicKey, "host-key");
  assert.equal(approval.hostP2pAddr, "host-p2p-address");
  assert.equal(approval.protocolVersion, 2);
  assert.equal(joined.type, "guest_joined");
  assert.equal(joined.requestId, request.requestId);

  const guestStream = await connect(`${WS_BASE}/stream`);
  sockets.push(guestStream);
  const streamRequestPromise = nextJson(host);
  guestStream.send(
    JSON.stringify({
      type: "open_stream",
      role: "guest",
      code: room.code,
      requestId: request.requestId,
      connectionId: "connection-remote-1",
    }),
  );
  const streamRequest = await streamRequestPromise;
  assert.equal(streamRequest.type, "stream_requested");

  const hostStream = await connect(`${WS_BASE}/stream`);
  sockets.push(hostStream);
  const guestReadyPromise = nextJson(guestStream);
  const hostReadyPromise = nextJson(hostStream);
  hostStream.send(
    JSON.stringify({
      type: "open_stream",
      role: "host",
      code: room.code,
      requestId: request.requestId,
      connectionId: "connection-remote-1",
    }),
  );
  const [guestReady, hostReady] = await Promise.all([
    guestReadyPromise,
    hostReadyPromise,
  ]);
  assert.equal(guestReady.type, "stream_ready");
  assert.equal(hostReady.type, "stream_ready");

  const encryptedFrame = Buffer.from([12, 44, 91, 7, 208, 39]);
  const received = new Promise((resolve) =>
    hostStream.once("message", (payload, binary) =>
      resolve({ payload, binary }),
    ),
  );
  guestStream.send(encryptedFrame);
  const forwarded = await received;
  assert.equal(forwarded.binary, true);
  assert.deepEqual(Buffer.from(forwarded.payload), encryptedFrame);
});
