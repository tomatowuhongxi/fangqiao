import assert from "node:assert/strict";
import test from "node:test";
import { WebSocket } from "ws";
import { createRelayServer } from "./server.mjs";

function connect(url) {
  return new Promise((resolve, reject) => {
    const socket = new WebSocket(url);
    socket.once("open", () => resolve(socket));
    socket.once("error", reject);
  });
}

function nextJson(socket) {
  return new Promise((resolve, reject) => {
    const onMessage = (raw) => {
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
    socket.once("message", onMessage);
    socket.once("error", onError);
  });
}

test("echoes small latency probes on the control channel", async (context) => {
  const relay = createRelayServer({ port: 0 });
  const address = await relay.start();
  context.after(() => relay.stop());
  const socket = await connect(`ws://127.0.0.1:${address.port}/control`);
  context.after(() => socket.close());

  socket.send(JSON.stringify({ type: "latency_probe", id: "probe-1" }));
  const reply = await nextJson(socket);
  assert.deepEqual(reply, {
    type: "latency_probe_ack",
    id: "probe-1",
  });
});

test("creates a room and completes an approved join", async (context) => {
  const relay = createRelayServer({ port: 0 });
  const address = await relay.start();
  context.after(() => relay.stop());
  const base = `ws://127.0.0.1:${address.port}`;

  const host = await connect(`${base}/control`);
  context.after(() => host.close());
  host.send(JSON.stringify({
    type: "create_room",
    nickname: "Lucky",
    hostPublicKey: "host-key",
    hostP2pAddr: "host-p2p-address",
    protocolVersion: 2,
    ttlMinutes: 60,
  }));
  const created = await nextJson(host);
  assert.equal(created.type, "room_created");
  assert.match(created.code, /^[A-Z2-9]{4}-[A-Z2-9]{4}$/);

  const guest = await connect(`${base}/control`);
  context.after(() => guest.close());
  const hostRequestPromise = nextJson(host);
  guest.send(JSON.stringify({
    type: "join_room",
    code: created.code,
    nickname: "Alex",
    clientPublicKey: "guest-key",
    clientP2pAddr: "guest-p2p-address",
    protocolVersion: 2,
  }));
  const pending = await nextJson(guest);
  const request = await hostRequestPromise;
  assert.equal(pending.type, "join_pending");
  assert.equal(request.type, "join_request");
  assert.equal(request.clientP2pAddr, "guest-p2p-address");

  const approvalPromise = nextJson(guest);
  host.send(JSON.stringify({
    type: "join_decision",
    requestId: request.requestId,
    approved: true,
  }));
  const approval = await approvalPromise;
  assert.equal(approval.type, "join_approved");
  assert.equal(approval.hostPublicKey, "host-key");
  assert.equal(approval.hostP2pAddr, "host-p2p-address");
  assert.equal(approval.protocolVersion, 2);
});

test("rejects peers using different reliable-session protocols", async (context) => {
  const relay = createRelayServer({ port: 0 });
  const address = await relay.start();
  context.after(() => relay.stop());
  const base = `ws://127.0.0.1:${address.port}`;

  const host = await connect(`${base}/control`);
  context.after(() => host.close());
  host.send(JSON.stringify({
    type: "create_room",
    nickname: "Host",
    hostPublicKey: "host-key",
    protocolVersion: 2,
  }));
  const room = await nextJson(host);

  const guest = await connect(`${base}/control`);
  context.after(() => guest.close());
  guest.send(JSON.stringify({
    type: "join_room",
    code: room.code,
    nickname: "Old Guest",
    clientPublicKey: "guest-key",
    protocolVersion: 1,
  }));
  const rejection = await nextJson(guest);
  assert.equal(rejection.type, "join_rejected");
  assert.match(rejection.reason, /协议不一致/);
});

test("pairs two stream sockets and forwards binary frames unchanged", async (context) => {
  const relay = createRelayServer({ port: 0 });
  const address = await relay.start();
  context.after(() => relay.stop());
  const base = `ws://127.0.0.1:${address.port}`;

  const hostControl = await connect(`${base}/control`);
  context.after(() => hostControl.close());
  hostControl.send(JSON.stringify({
    type: "create_room",
    nickname: "Host",
    hostPublicKey: "host-key",
    ttlMinutes: 60,
  }));
  const room = await nextJson(hostControl);

  const guestControl = await connect(`${base}/control`);
  context.after(() => guestControl.close());
  const joinRequestPromise = nextJson(hostControl);
  guestControl.send(JSON.stringify({
    type: "join_room",
    code: room.code,
    nickname: "Guest",
    clientPublicKey: "guest-key",
  }));
  await nextJson(guestControl);
  const joinRequest = await joinRequestPromise;
  const approvalPromise = nextJson(guestControl);
  hostControl.send(JSON.stringify({
    type: "join_decision",
    requestId: joinRequest.requestId,
    approved: true,
  }));
  await approvalPromise;

  const guestStream = await connect(`${base}/stream`);
  const streamRequestedPromise = nextJson(hostControl);
  guestStream.send(JSON.stringify({
    type: "open_stream",
    role: "guest",
    code: room.code,
    requestId: joinRequest.requestId,
    connectionId: "connection-1",
  }));
  await streamRequestedPromise;

  const hostStream = await connect(`${base}/stream`);
  const guestReadyPromise = nextJson(guestStream);
  const hostReadyPromise = nextJson(hostStream);
  hostStream.send(JSON.stringify({
    type: "open_stream",
    role: "host",
    code: room.code,
    requestId: joinRequest.requestId,
    connectionId: "connection-1",
  }));
  await Promise.all([guestReadyPromise, hostReadyPromise]);

  const received = new Promise((resolve) => hostStream.once("message", resolve));
  guestStream.send(Buffer.from([7, 4, 2, 9]));
  const payload = await received;
  assert.deepEqual(Buffer.from(payload), Buffer.from([7, 4, 2, 9]));

  guestStream.close();
  hostStream.close();
});
