import { useCallback, useEffect, useState } from "react";
import {
  checkForAppUpdate,
  checkRelay,
  createRoom,
  diagnoseMinecraftLogs,
  discoverWorlds,
  downloadAndInstallAppUpdate,
  endSession,
  getAppUpdateEnvironment,
  getCloudflaredStatus,
  installCloudflared,
  joinRoom,
  onMinecraftDiagnosis,
  onSessionEvent,
  respondJoinRequest,
  relocateAppForUpdates,
  relaunchAfterAppUpdate,
  startQuickTunnel,
  stopQuickTunnel,
} from "./api";
import { AppShell, type NavigationPage } from "./components/AppShell";
import {
  ConnectionRail,
  type ConnectionStage,
} from "./components/ConnectionRail";
import { CreateView } from "./components/CreateView";
import { HistoryView } from "./components/HistoryView";
import { JoinedView } from "./components/JoinedView";
import { JoinView } from "./components/JoinView";
import { RoomReadyView } from "./components/RoomReadyView";
import { SettingsView } from "./components/SettingsView";
import { UpdatePrompt } from "./components/UpdatePrompt";
import type {
  AppUpdateEnvironment,
  AppUpdateInfo,
  AppUpdateProgress,
  AppUpdateState,
  ConnectedGuest,
  CloudflaredStatus,
  ConnectionMode,
  HistoryItem,
  LocalWorld,
  MinecraftDiagnosis,
  PendingGuest,
  RoomCreated,
  RoomJoined,
  RelayConnectionState,
  RemoteRelayMode,
  SessionEvent,
} from "./types";

type ConnectMode = "create" | "join" | "room" | "joined";
const LOCAL_RELAY_URL = "ws://127.0.0.1:8787";
const CONNECTION_MODE_KEY = "fangqiao.connectionMode:v2";
const REMOTE_RELAY_URL_KEY = "fangqiao.remoteRelayUrl:v2";
const REMOTE_RELAY_MODE_KEY = "fangqiao.remoteRelayMode:v3";
const STRICT_DIRECT_KEY = "fangqiao.strictDirect:v1";
const QUICK_RELAY_RETRY_DELAYS = [0, 800, 1_400, 2_400, 3_600];

const wait = (milliseconds: number) =>
  new Promise<void>((resolve) => window.setTimeout(resolve, milliseconds));

const readSetting = (key: string) => {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
};

const writeSetting = (key: string, value: string) => {
  try {
    localStorage.setItem(key, value);
  } catch {
    // The app still works for this session if storage is unavailable.
  }
};

const loadConnectionMode = (): ConnectionMode => {
  const savedMode =
    readSetting(CONNECTION_MODE_KEY) ||
    readSetting("fangqiao.connectionMode");
  if (savedMode === "remote") return "remote";
  const legacyRelay = readSetting("fangqiao.relayUrl") || "";
  return legacyRelay.startsWith("wss://") ? "remote" : "lan";
};

const loadRelayUrl = (mode: ConnectionMode) => {
  if (mode === "remote") {
    const saved =
      readSetting(REMOTE_RELAY_URL_KEY) ||
      readSetting("fangqiao.remoteRelayUrl") ||
      readSetting("fangqiao.relayUrl") ||
      "";
    return saved.startsWith("wss://") ? saved : "";
  }
  return LOCAL_RELAY_URL;
};

const loadRemoteRelayMode = (): RemoteRelayMode =>
  readSetting(REMOTE_RELAY_MODE_KEY) === "custom" ? "custom" : "quick";

const loadInitialRelayUrl = () => {
  const mode = loadConnectionMode();
  if (mode === "remote" && loadRemoteRelayMode() === "quick") return "";
  return loadRelayUrl(mode);
};

const loadHistory = (): HistoryItem[] => {
  try {
    return JSON.parse(localStorage.getItem("fangqiao.history") || "[]");
  } catch {
    return [];
  }
};

function App() {
  const [page, setPage] = useState<NavigationPage>("connect");
  const [mode, setMode] = useState<ConnectMode>("create");
  const [worlds, setWorlds] = useState<LocalWorld[]>([]);
  const [selectedWorld, setSelectedWorld] = useState<LocalWorld>();
  const [loadingWorlds, setLoadingWorlds] = useState(true);
  const [discoveryMessage, setDiscoveryMessage] = useState<string>();
  const [nickname, setNickname] = useState(
    () => localStorage.getItem("fangqiao.nickname") || "Lucky",
  );
  const [ttlMinutes, setTtlMinutes] = useState(180);
  const [connectionMode, setConnectionMode] =
    useState<ConnectionMode>(loadConnectionMode);
  const [remoteRelayMode, setRemoteRelayMode] =
    useState<RemoteRelayMode>(loadRemoteRelayMode);
  const [strictDirect, setStrictDirect] = useState(
    () => readSetting(STRICT_DIRECT_KEY) === "true",
  );
  const [relayUrl, setRelayUrl] = useState(loadInitialRelayUrl);
  const [cloudflaredStatus, setCloudflaredStatus] =
    useState<CloudflaredStatus>();
  const [checkingCloudflared, setCheckingCloudflared] = useState(true);
  const [installingCloudflared, setInstallingCloudflared] = useState(false);
  const [termsAccepted, setTermsAccepted] = useState(false);
  const [startingTunnel, setStartingTunnel] = useState(false);
  const [roomCode, setRoomCode] = useState("");
  const [manualPort, setManualPort] = useState("53021");
  const [room, setRoom] = useState<RoomCreated>();
  const [joined, setJoined] = useState<RoomJoined>();
  const [pendingGuests, setPendingGuests] = useState<PendingGuest[]>([]);
  const [connectedGuests, setConnectedGuests] = useState<ConnectedGuest[]>([]);
  const [creating, setCreating] = useState(false);
  const [joining, setJoining] = useState(false);
  const [waiting, setWaiting] = useState(false);
  const [ending, setEnding] = useState(false);
  const [copied, setCopied] = useState(false);
  const [gameConnecting, setGameConnecting] = useState(false);
  const [gameConnected, setGameConnected] = useState(false);
  const [minecraftDiagnosis, setMinecraftDiagnosis] =
    useState<MinecraftDiagnosis>();
  const [analyzingMinecraft, setAnalyzingMinecraft] = useState(false);
  const [error, setError] = useState<string>();
  const [relayState, setRelayState] =
    useState<RelayConnectionState>("checking");
  const [relayMessage, setRelayMessage] = useState("正在启动内置中继…");
  const [embeddedRelay, setEmbeddedRelay] = useState(true);
  const [relayLatencyMs, setRelayLatencyMs] = useState<number>();
  const [history, setHistory] = useState<HistoryItem[]>(loadHistory);
  const [updateState, setUpdateState] =
    useState<AppUpdateState>("checking");
  const [updateInfo, setUpdateInfo] = useState<AppUpdateInfo>();
  const [updateEnvironment, setUpdateEnvironment] =
    useState<AppUpdateEnvironment>();
  const [updateProgress, setUpdateProgress] =
    useState<AppUpdateProgress>();
  const [updateMessage, setUpdateMessage] = useState(
    "方桥启动后会自动检查新版本。",
  );

  const handleCheckUpdate = useCallback(async () => {
    setUpdateState("checking");
    setUpdateProgress(undefined);
    setUpdateMessage("正在连接方桥安全更新服务…");
    try {
      const [info, environment] = await Promise.all([
        checkForAppUpdate(),
        getAppUpdateEnvironment(),
      ]);
      setUpdateInfo(info);
      setUpdateEnvironment(environment);
      setUpdateState(
        environment.requiresRelocation
          ? "relocation-required"
          : info.available
            ? "available"
            : "latest",
      );
      const connectionMessage =
        info.connectionMode === "system-proxy"
          ? "已通过系统代理完成检查。"
          : "";
      setUpdateMessage(
        environment.requiresRelocation
          ? environment.reason ||
            "请先将方桥安装到“应用程序”文件夹，后续才能自动更新。"
          : info.available
            ? `${connectionMessage}当前版本 v${info.currentVersion}，建议升级后再与朋友联机。`
          : `${connectionMessage}你和朋友使用这一版本即可继续联机。`,
      );
    } catch (reason) {
      setUpdateState("error");
      setUpdateMessage(String(reason).replace(/^Error:\s*/, ""));
    }
  }, []);

  useEffect(() => {
    const timer = window.setTimeout(() => void handleCheckUpdate(), 1_200);
    return () => window.clearTimeout(timer);
  }, [handleCheckUpdate]);

  const addHistory = useCallback((item: Omit<HistoryItem, "id" | "timestamp">) => {
    setHistory((current) => {
      const next = [
        {
          ...item,
          id: crypto.randomUUID(),
          timestamp: Date.now(),
        },
        ...current,
      ].slice(0, 30);
      localStorage.setItem("fangqiao.history", JSON.stringify(next));
      return next;
    });
  }, []);

  const scan = useCallback(async () => {
    setLoadingWorlds(true);
    setDiscoveryMessage(undefined);
    try {
      const result = await discoverWorlds();
      setWorlds(result.worlds);
      setDiscoveryMessage(result.message);
      setSelectedWorld((current) => {
        if (
          current &&
          result.worlds.some((world) => world.endpoint === current.endpoint)
        ) {
          return current;
        }
        return result.worlds[0];
      });
    } catch (reason) {
      setWorlds([]);
      setSelectedWorld(undefined);
      setDiscoveryMessage(String(reason));
    } finally {
      setLoadingWorlds(false);
    }
  }, []);

  useEffect(() => {
    void scan();
  }, [scan]);

  const verifyRelayAt = useCallback(async (url: string) => {
    setRelayState("checking");
    setRelayLatencyMs(undefined);
    setRelayMessage("正在检查中继连接…");
    try {
      const health = await checkRelay(url);
      setRelayState(health.online ? "online" : "offline");
      setRelayMessage(health.message);
      setEmbeddedRelay(health.embedded);
      setRelayLatencyMs(health.latencyMs);
      return health.online;
    } catch (reason) {
      setRelayState("offline");
      setRelayLatencyMs(undefined);
      setRelayMessage(String(reason));
      setEmbeddedRelay(
        url.includes("127.0.0.1") || url.includes("localhost"),
      );
      return false;
    }
  }, []);

  const verifyRelay = useCallback(
    async () => verifyRelayAt(relayUrl),
    [relayUrl, verifyRelayAt],
  );

  const waitForQuickRelayAt = useCallback(async (url: string) => {
    let lastMessage = "Cloudflare 公网入口尚未响应。";
    for (let index = 0; index < QUICK_RELAY_RETRY_DELAYS.length; index += 1) {
      const delay = QUICK_RELAY_RETRY_DELAYS[index];
      if (delay > 0) await wait(delay);
      const attempt = index + 1;
      setRelayState("checking");
      setRelayLatencyMs(undefined);
      setRelayMessage(
        `公网地址已生成，正在等待 Cloudflare 就绪（${attempt}/${QUICK_RELAY_RETRY_DELAYS.length}）…`,
      );
      try {
        const health = await checkRelay(url);
        lastMessage = health.message;
        setEmbeddedRelay(health.embedded);
        setRelayLatencyMs(health.latencyMs);
        if (health.online) {
          setRelayState("online");
          setRelayMessage(health.message);
          return true;
        }
      } catch (reason) {
        lastMessage = String(reason);
      }
    }
    setRelayState("offline");
    setRelayLatencyMs(undefined);
    setRelayMessage(lastMessage);
    setEmbeddedRelay(false);
    return false;
  }, []);

  useEffect(() => {
    if (connectionMode === "remote" && remoteRelayMode === "quick") {
      if (checkingCloudflared || startingTunnel) {
        setRelayState("checking");
        setRelayLatencyMs(undefined);
        setRelayMessage(
          startingTunnel
            ? "正在等待 Cloudflare 公网隧道完全就绪…"
            : "正在检查免费隧道组件…",
        );
      } else if (cloudflaredStatus?.installed) {
        setRelayState(cloudflaredStatus.tunnelActive ? "online" : "ready");
        if (!cloudflaredStatus.tunnelActive) setRelayLatencyMs(undefined);
        setRelayMessage(cloudflaredStatus.tunnelActive
          ? "免费公网隧道正在运行。"
          : "免费隧道组件已安装；点击创建房间后才会连接公网。");
        setEmbeddedRelay(false);
      } else {
        setRelayState("offline");
        setRelayLatencyMs(undefined);
        setRelayMessage("请先完成上方的一键安装，再创建免费远程房间。");
        setEmbeddedRelay(false);
      }
      return;
    }
    const timer = window.setTimeout(() => void verifyRelay(), 180);
    return () => window.clearTimeout(timer);
  }, [
    checkingCloudflared,
    cloudflaredStatus?.installed,
    cloudflaredStatus?.tunnelActive,
    connectionMode,
    remoteRelayMode,
    startingTunnel,
    verifyRelay,
  ]);

  useEffect(() => {
    let active = true;
    void getCloudflaredStatus()
      .then((status) => {
        if (!active) return;
        setCloudflaredStatus(status);
        if (status.relayUrl) setRelayUrl(status.relayUrl);
      })
      .catch((reason) => {
        if (active) setError(`无法检查免费隧道组件：${String(reason)}`);
      })
      .finally(() => {
        if (active) setCheckingCloudflared(false);
      });
    return () => {
      active = false;
    };
  }, []);

  useEffect(() => {
    localStorage.setItem("fangqiao.nickname", nickname);
  }, [nickname]);

  useEffect(() => {
    writeSetting("fangqiao.relayUrl", relayUrl);
    if (connectionMode === "remote" && remoteRelayMode === "custom") {
      writeSetting(REMOTE_RELAY_URL_KEY, relayUrl);
    }
  }, [connectionMode, relayUrl, remoteRelayMode]);

  useEffect(() => {
    writeSetting(CONNECTION_MODE_KEY, connectionMode);
  }, [connectionMode]);

  useEffect(() => {
    writeSetting(REMOTE_RELAY_MODE_KEY, remoteRelayMode);
  }, [remoteRelayMode]);

  useEffect(() => {
    writeSetting(STRICT_DIRECT_KEY, String(strictDirect));
  }, [strictDirect]);

  const handleConnectionModeChange = (nextMode: ConnectionMode) => {
    if (nextMode === connectionMode) return;
    if (nextMode === "remote") {
      setConnectionMode("remote");
      if (remoteRelayMode === "custom") {
        setRelayUrl(readSetting(REMOTE_RELAY_URL_KEY) || "");
      } else {
        setRelayUrl(cloudflaredStatus?.relayUrl || "");
      }
      setEmbeddedRelay(false);
      return;
    }
    if (remoteRelayMode === "custom" && relayUrl.startsWith("wss://")) {
      writeSetting(REMOTE_RELAY_URL_KEY, relayUrl);
    }
    if (cloudflaredStatus?.tunnelActive) {
      void stopQuickTunnel().finally(() => {
        setCloudflaredStatus((current) =>
          current
            ? { ...current, tunnelActive: false, relayUrl: undefined }
            : current,
        );
      });
    }
    setConnectionMode("lan");
    setRelayUrl(LOCAL_RELAY_URL);
    setEmbeddedRelay(true);
  };

  const handleRemoteRelayModeChange = (nextMode: RemoteRelayMode) => {
    if (nextMode === remoteRelayMode) return;
    if (nextMode === "custom") {
      if (cloudflaredStatus?.tunnelActive) {
        void stopQuickTunnel().finally(() => {
          setCloudflaredStatus((current) =>
            current
              ? { ...current, tunnelActive: false, relayUrl: undefined }
              : current,
          );
        });
      }
      setRelayUrl(readSetting(REMOTE_RELAY_URL_KEY) || "");
    } else {
      if (relayUrl.startsWith("wss://")) {
        writeSetting(REMOTE_RELAY_URL_KEY, relayUrl);
      }
      setRelayUrl(cloudflaredStatus?.relayUrl || "");
    }
    setRemoteRelayMode(nextMode);
  };

  const handleRelayUrlChange = (value: string) => {
    setRelayUrl(value);
    if (value.startsWith("wss://")) {
      setConnectionMode("remote");
      setRemoteRelayMode("custom");
    } else if (
      value === LOCAL_RELAY_URL ||
      value.startsWith("ws://localhost:")
    ) {
      setConnectionMode("lan");
    }
  };

  const handleInstallCloudflared = async () => {
    if (!termsAccepted || installingCloudflared) return;
    setInstallingCloudflared(true);
    setError(undefined);
    try {
      const status = await installCloudflared(termsAccepted);
      setCloudflaredStatus(status);
      setRelayState("ready");
      setRelayMessage("安装完成。创建房间时将自动申请免费公网地址。");
    } catch (reason) {
      setError(`安装 cloudflared 失败：${String(reason)}`);
    } finally {
      setInstallingCloudflared(false);
    }
  };

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    void onSessionEvent((event: SessionEvent) => {
      if (event.kind === "join-request" && event.requestId && event.nickname) {
        setPendingGuests((current) => [
          ...current.filter((item) => item.requestId !== event.requestId),
          { requestId: event.requestId!, nickname: event.nickname! },
        ]);
      }
      if (event.kind === "guest-joined" && event.requestId && event.nickname) {
        setPendingGuests((current) =>
          current.filter((item) => item.requestId !== event.requestId),
        );
        setConnectedGuests((current) => [
          ...current.filter((item) => item.requestId !== event.requestId),
          { requestId: event.requestId!, nickname: event.nickname! },
        ]);
      }
      if (event.kind === "guest-left" && event.requestId) {
        setConnectedGuests((current) =>
          current.filter((item) => item.requestId !== event.requestId),
        );
      }
      if (event.kind === "join-pending") setWaiting(true);
      if (event.kind === "game-connecting") {
        setGameConnecting(true);
        setGameConnected(false);
        setMinecraftDiagnosis(undefined);
        setError(undefined);
        setRelayMessage(
          event.message || "Minecraft 已连接本地端口，正在配对远端数据流。",
        );
      }
      if (event.kind === "game-connected") {
        setGameConnecting(false);
        setGameConnected(true);
        setMinecraftDiagnosis(undefined);
        setRelayMessage(event.message || "Minecraft 数据流已接通。");
      }
      if (
        event.kind === "transport-fallback" ||
        event.kind === "transport-changed"
      ) {
        setRelayMessage(event.message || "方桥正在自动选择更稳定的传输路径。");
      }
      if (event.kind === "game-disconnected") {
        setGameConnecting(false);
        setGameConnected(false);
      }
      if (
        event.kind === "error" ||
        event.kind === "room-closed" ||
        event.kind === "room-expired" ||
        event.kind === "session-ended"
      ) {
        setGameConnecting(false);
        setGameConnected(false);
        setError(event.message || "连接发生错误。");
      }
      if (event.kind === "session-ended") {
        setRelayState("offline");
        setRelayLatencyMs(undefined);
        setRelayMessage("房间控制通道已断开，请重新连接。");
      }
    }).then((dispose) => {
      unlisten = dispose;
    });
    return () => unlisten?.();
  }, []);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    void onMinecraftDiagnosis((diagnosis) => {
      setMinecraftDiagnosis(diagnosis);
      if (diagnosis.status === "error") {
        setGameConnecting(false);
        setGameConnected(false);
        setError(`${diagnosis.title}：${diagnosis.summary}`);
      }
    }).then((dispose) => {
      unlisten = dispose;
    });
    return () => unlisten?.();
  }, []);

  const handleMinecraftDiagnosis = async () => {
    setAnalyzingMinecraft(true);
    try {
      setMinecraftDiagnosis(await diagnoseMinecraftLogs());
    } catch (reason) {
      setError(`无法分析 Minecraft 日志：${String(reason)}`);
    } finally {
      setAnalyzingMinecraft(false);
    }
  };

  const handleCreate = async () => {
    if (!selectedWorld) return;
    setCreating(true);
    setError(undefined);
    let quickTunnelStarted = false;
    const isQuickRemote =
      connectionMode === "remote" && remoteRelayMode === "quick";
    try {
      let activeRelayUrl = relayUrl;
      if (isQuickRemote) {
        if (!cloudflaredStatus?.installed) {
          setError("请先完成 cloudflared 的一键安装。");
          return;
        }
        setStartingTunnel(true);
        setRelayState("checking");
        setRelayMessage("正在向 Cloudflare 申请临时免费地址…");
        const tunnel = await startQuickTunnel();
        quickTunnelStarted = true;
        activeRelayUrl = tunnel.relayUrl;
        setRelayUrl(tunnel.relayUrl);
        setCloudflaredStatus((current) => ({
          installed: true,
          version: current?.version,
          path: current?.path,
          tunnelActive: true,
          relayUrl: tunnel.relayUrl,
        }));
      }

      const relayOnline = isQuickRemote
        ? await waitForQuickRelayAt(activeRelayUrl)
        : await verifyRelayAt(activeRelayUrl);
      if (!relayOnline) {
        if (isQuickRemote) {
          await stopQuickTunnel().catch(() => undefined);
          setCloudflaredStatus((current) =>
            current
              ? { ...current, tunnelActive: false, relayUrl: undefined }
              : current,
          );
          setRelayUrl("");
          setRelayState("ready");
          setRelayMessage(
            "免费隧道组件已就绪；上一个临时地址已关闭，可稍后重新创建。",
          );
          setError(
            "免费公网地址已生成，但 Cloudflare 未能及时完成连接。方桥已关闭这个临时地址，请稍后重试；无需更换设置中的中继地址。",
          );
        } else {
          setError(
            "中继服务尚未就绪。请点击“重新检查”或在设置中更换中继地址。",
          );
        }
        return;
      }
      setStartingTunnel(false);
      const created = await createRoom({
        nickname: nickname.trim(),
        targetPort: selectedWorld.port,
        ttlMinutes,
        relayUrl: activeRelayUrl,
        hostRelayUrl: isQuickRemote ? LOCAL_RELAY_URL : undefined,
      });
      setRoom(created);
      setPendingGuests([]);
      setConnectedGuests([]);
      setMinecraftDiagnosis(undefined);
      setMode("room");
      addHistory({
        kind: "host",
        title: `创建房间 ${created.code}`,
        detail: selectedWorld.endpoint,
      });
    } catch (reason) {
      if (isQuickRemote) {
        await stopQuickTunnel().catch(() => undefined);
        setCloudflaredStatus((current) =>
          current
            ? { ...current, tunnelActive: false, relayUrl: undefined }
            : current,
        );
        setRelayUrl("");
        setRelayState(cloudflaredStatus?.installed ? "ready" : "offline");
        setRelayMessage(
          quickTunnelStarted
            ? "临时公网地址已关闭，可重新创建房间。"
            : "免费隧道启动失败，请稍后重试。",
        );
      }
      setError(String(reason));
    } finally {
      setStartingTunnel(false);
      setCreating(false);
    }
  };

  const handleJoin = async () => {
    setJoining(true);
    setWaiting(false);
    setError(undefined);
    try {
      const hasInviteRelay = roomCode.includes("@");
      if (!hasInviteRelay && !(await verifyRelay())) {
        setError("中继服务尚未就绪。请点击“重新检查”或在设置中更换中继地址。");
        return;
      }
      const result = await joinRoom({
        nickname: nickname.trim(),
        code: roomCode.trim(),
        relayUrl,
        strictDirect,
      });
      setJoined(result);
      setMode("joined");
      setGameConnecting(false);
      setGameConnected(false);
      setMinecraftDiagnosis(undefined);
      if (result.usedInviteRelay) {
        setRelayState("online");
        setRelayMessage(`已通过连接码连接 ${result.relayUrl}`);
        setEmbeddedRelay(false);
        setRelayLatencyMs(undefined);
        void checkRelay(result.relayUrl).then((health) => {
          if (!health.online) return;
          setRelayMessage(health.message);
          setRelayLatencyMs(health.latencyMs);
        });
      }
      addHistory({
        kind: "join",
        title: `加入 ${result.hostNickname} 的世界`,
        detail: `本地端口 127.0.0.1:${result.localPort}`,
      });
    } catch (reason) {
      const message = String(reason);
      if (
        !roomCode.includes("@") &&
        (relayUrl.includes("127.0.0.1") || relayUrl.includes("localhost")) &&
        message.includes("找不到")
      ) {
        setError(
          "这是旧版短房间码，另一台电脑无法知道房主中继的位置。请让房主使用 v0.1.2 复制包含“@地址”的完整跨设备连接码。",
        );
      } else {
        setError(message);
      }
    } finally {
      setJoining(false);
      setWaiting(false);
    }
  };

  const handleDecision = async (requestId: string, approved: boolean) => {
    try {
      await respondJoinRequest(requestId, approved);
      if (!approved) {
        setPendingGuests((current) =>
          current.filter((item) => item.requestId !== requestId),
        );
      }
    } catch (reason) {
      setError(String(reason));
    }
  };

  const handleEnd = async () => {
    setEnding(true);
    try {
      await endSession();
      setMode("create");
      setRoom(undefined);
      setJoined(undefined);
      setPendingGuests([]);
      setConnectedGuests([]);
      setGameConnecting(false);
      setGameConnected(false);
      setMinecraftDiagnosis(undefined);
      setCloudflaredStatus((current) =>
        current
          ? { ...current, tunnelActive: false, relayUrl: undefined }
          : current,
      );
      if (connectionMode === "remote" && remoteRelayMode === "quick") {
        setRelayUrl("");
        setRelayState(cloudflaredStatus?.installed ? "ready" : "offline");
        setRelayMessage("房间已结束；下次创建时会生成新的免费公网地址。");
      } else {
        void verifyRelay();
      }
    } catch (reason) {
      setError(String(reason));
    } finally {
      setEnding(false);
    }
  };

  const handleRestartAfterUpdate = async () => {
    setUpdateState("restarting");
    setUpdateMessage("新版已安装，正在关闭旧进程并重新打开方桥…");
    try {
      await wait(450);
      await relaunchAfterAppUpdate();
    } catch (reason) {
      setUpdateState("restart-required");
      setUpdateMessage(String(reason).replace(/^Error:\s*/, ""));
    }
  };

  const handleInstallUpdate = async () => {
    if (mode === "room" || mode === "joined") {
      setUpdateMessage("请先结束当前房间，避免更新重启时中断朋友的游戏。");
      return;
    }

    if (updateEnvironment?.requiresRelocation) {
      setUpdateState("relocating");
      setUpdateMessage(
        `正在把方桥安全安装到 ${updateEnvironment.recommendedAppPath || "用户应用程序文件夹"}；完成后会自动重新打开。`,
      );
      try {
        await relocateAppForUpdates();
        setUpdateState(updateInfo?.available ? "available" : "latest");
        setUpdateMessage(
          "方桥已安装到用户应用程序文件夹，请从那里重新打开。",
        );
      } catch (reason) {
        setUpdateState("error");
        setUpdateMessage(String(reason).replace(/^Error:\s*/, ""));
      }
      return;
    }

    setUpdateState("downloading");
    setUpdateProgress({ downloadedBytes: 0, percent: 0 });
    setUpdateMessage("正在下载更新包；随后会依次验签、安装并重新启动。");
    try {
      await downloadAndInstallAppUpdate(setUpdateProgress, (stage) => {
        setUpdateState(stage);
        setUpdateMessage(
          stage === "verifying"
            ? "下载完成，正在验证更新签名与文件完整性…"
            : "签名验证通过，正在替换应用文件；请不要强制退出方桥…",
        );
      });
      await handleRestartAfterUpdate();
    } catch (reason) {
      setUpdateState("error");
      setUpdateMessage(
        `更新未完成：${String(reason).replace(/^Error:\s*/, "")}`,
      );
    }
  };

  const copyText = async (value: string) => {
    try {
      await navigator.clipboard.writeText(value);
    } catch {
      const area = document.createElement("textarea");
      area.value = value;
      document.body.appendChild(area);
      area.select();
      document.execCommand("copy");
      area.remove();
    }
    setCopied(true);
    window.setTimeout(() => setCopied(false), 1800);
  };

  const stage: ConnectionStage =
    mode === "joined" ? "joined" : mode === "room" ? "hosting" : "idle";
  const railEndpoint =
    mode === "joined" && joined
      ? `127.0.0.1:${joined.localPort}`
      : selectedWorld?.endpoint;
  const activeRelayUrl =
    mode === "joined" && joined
      ? joined.relayUrl
      : mode === "room" && room
        ? room.relayUrl
        : relayUrl;
  const relayLabel = activeRelayUrl
    .replace(/^wss?:\/\//, "")
    .replace(/\/+$/, "") || "创建时自动生成";

  let content: React.ReactNode;
  if (page === "history") {
    content = <HistoryView history={history} />;
  } else if (page === "settings") {
    content = (
      <SettingsView
        relayUrl={relayUrl}
        onRelayUrlChange={handleRelayUrlChange}
        relayState={relayState}
        relayMessage={relayMessage}
        embeddedRelay={embeddedRelay}
        strictDirect={strictDirect}
        onStrictDirectChange={setStrictDirect}
        updateState={updateState}
        updateInfo={updateInfo}
        updateEnvironment={updateEnvironment}
        updateProgress={updateProgress}
        updateMessage={updateMessage}
        canInstallUpdate={mode !== "room" && mode !== "joined"}
        onRetryRelay={() => void verifyRelay()}
        onCheckUpdate={() => void handleCheckUpdate()}
        onInstallUpdate={() => void handleInstallUpdate()}
        onRestartUpdate={() => void handleRestartAfterUpdate()}
      />
    );
  } else if (mode === "join") {
    content = (
      <JoinView
        nickname={nickname}
        code={roomCode}
        relayUrl={relayUrl}
        joining={joining}
        waiting={waiting}
        relayState={relayState}
        relayMessage={relayMessage}
        relayLatencyMs={relayLatencyMs}
        embeddedRelay={embeddedRelay}
        onNicknameChange={setNickname}
        onCodeChange={setRoomCode}
        onSubmit={() => void handleJoin()}
        onBack={() => setMode("create")}
        onRetryRelay={() => void verifyRelay()}
      />
    );
  } else if (mode === "room" && room) {
    content = (
      <RoomReadyView
        room={room}
        nickname={nickname}
        pendingGuests={pendingGuests}
        connectedGuests={connectedGuests}
        ending={ending}
        copied={copied}
        relayState={relayState}
        relayLatencyMs={relayLatencyMs}
        minecraftDiagnosis={minecraftDiagnosis}
        analyzingMinecraft={analyzingMinecraft}
        onCopy={() => void copyText(room.shareCode)}
        onEnd={() => void handleEnd()}
        onJoinOther={() => {
          void handleEnd().then(() => setMode("join"));
        }}
        onDecision={(requestId, approved) =>
          void handleDecision(requestId, approved)
        }
        onAnalyzeMinecraft={() => void handleMinecraftDiagnosis()}
      />
    );
  } else if (mode === "joined" && joined) {
    content = (
      <JoinedView
        joined={joined}
        relayUrl={joined.relayUrl}
        copied={copied}
        ending={ending}
        gameConnecting={gameConnecting}
        gameConnected={gameConnected}
        gameStatusMessage={relayMessage}
        relayState={relayState}
        relayLatencyMs={relayLatencyMs}
        minecraftDiagnosis={minecraftDiagnosis}
        analyzingMinecraft={analyzingMinecraft}
        onCopy={() => void copyText(`127.0.0.1:${joined.localPort}`)}
        onEnd={() => void handleEnd()}
        onAnalyzeMinecraft={() => void handleMinecraftDiagnosis()}
      />
    );
  } else {
    content = (
      <CreateView
        worlds={worlds}
        selectedWorld={selectedWorld}
        nickname={nickname}
        ttlMinutes={ttlMinutes}
        relayUrl={relayUrl}
        connectionMode={connectionMode}
        remoteRelayMode={remoteRelayMode}
        cloudflaredStatus={cloudflaredStatus}
        checkingCloudflared={checkingCloudflared}
        installingCloudflared={installingCloudflared}
        termsAccepted={termsAccepted}
        startingTunnel={startingTunnel}
        loadingWorlds={loadingWorlds}
        creating={creating}
        discoveryMessage={discoveryMessage}
        manualPort={manualPort}
        relayState={relayState}
        relayMessage={relayMessage}
        relayLatencyMs={relayLatencyMs}
        embeddedRelay={embeddedRelay}
        onNicknameChange={setNickname}
        onConnectionModeChange={handleConnectionModeChange}
        onRemoteRelayModeChange={handleRemoteRelayModeChange}
        onRelayUrlChange={handleRelayUrlChange}
        onTermsAcceptedChange={setTermsAccepted}
        onInstallCloudflared={() => void handleInstallCloudflared()}
        onManualPortChange={setManualPort}
        onTtlChange={setTtlMinutes}
        onSelectWorld={setSelectedWorld}
        onUseManualPort={() => {
          const port = Number(manualPort);
          if (port < 1 || port > 65535) return;
          const manualWorld: LocalWorld = {
            motd: "手动指定的世界",
            host: "127.0.0.1",
            port,
            endpoint: `127.0.0.1:${port}`,
            source: "manual",
          };
          setWorlds([manualWorld]);
          setSelectedWorld(manualWorld);
          setDiscoveryMessage(
            `已使用手动端口 ${port}；创建房间前请保持 Minecraft 世界开放。`,
          );
        }}
        onRefresh={() => void scan()}
        onRetryRelay={() => void verifyRelay()}
        onCreate={() => void handleCreate()}
        onJoin={() => setMode("join")}
      />
    );
  }

  return (
    <>
      <AppShell
        page={page}
        contentKey={mode}
        onPageChange={setPage}
        availableUpdateVersion={
          updateState === "available" ? updateInfo?.latestVersion : undefined
        }
        rail={
          <ConnectionRail
            stage={stage}
            endpoint={railEndpoint}
            relayLabel={relayLabel}
            guestCount={connectedGuests.length}
            relayState={relayState}
          />
        }
      >
        <UpdatePrompt
          state={updateState}
          info={updateInfo}
          environment={updateEnvironment}
          progress={updateProgress}
          canInstall={mode !== "room" && mode !== "joined"}
          onInstall={() => void handleInstallUpdate()}
          onRestart={() => void handleRestartAfterUpdate()}
          onOpenSettings={() => setPage("settings")}
        />
        {content}
      </AppShell>
      {error && (
        <div className="toast" role="alert">
          <span>{error}</span>
          <button type="button" onClick={() => setError(undefined)}>
            关闭
          </button>
        </div>
      )}
    </>
  );
}

export default App;
