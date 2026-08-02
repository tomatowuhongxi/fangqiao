import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { relaunch } from "@tauri-apps/plugin-process";
import {
  check,
  type DownloadEvent,
  type Update,
} from "@tauri-apps/plugin-updater";
import packageMetadata from "../package.json";
import type {
  AppUpdateEnvironment,
  AppUpdateInfo,
  AppUpdateInstallStage,
  AppUpdateProgress,
  CloudflaredStatus,
  DiscoveryResult,
  LocalWorld,
  MinecraftDiagnosis,
  QuickTunnelStarted,
  RelayHealth,
  RoomCreated,
  RoomJoined,
  SessionEvent,
} from "./types";

export const isTauri = "__TAURI_INTERNALS__" in window;

export async function getDiagnosticLogPath(): Promise<string | undefined> {
  if (!isTauri) return "~/Library/Logs/app.fangqiao.desktop/transport.jsonl";
  return (await invoke<string | null>("diagnostic_log_path")) || undefined;
}

const delay = (milliseconds: number) =>
  new Promise((resolve) => window.setTimeout(resolve, milliseconds));

let mockCloudflaredInstalled =
  !isTauri &&
  new URLSearchParams(window.location.search).get("qa") === "cloudflared";
const mockQuickTunnelAlwaysFails =
  !isTauri &&
  new URLSearchParams(window.location.search).get("qaRelay") === "fail";
let mockQuickTunnelActive = false;
let mockQuickTunnelRelayChecks = 0;
let pendingAppUpdate: Update | null = null;
const MOCK_QUICK_TUNNEL_URL =
  "wss://gentle-bridge-demo.trycloudflare.com";

type NativeUpdateCheck = {
  update: Update | null;
  connectionMode: "direct" | "system-proxy";
};

async function checkNativeAppUpdate(): Promise<NativeUpdateCheck> {
  const systemProxy = await invoke<string | null>("system_proxy_url").catch(
    () => null,
  );
  if (systemProxy) {
    try {
      return {
        update: await check({ timeout: 15_000, proxy: systemProxy }),
        connectionMode: "system-proxy",
      };
    } catch {
      try {
        return {
          update: await check({ timeout: 8_000 }),
          connectionMode: "direct",
        };
      } catch {
        throw new Error(
          "无法连接方桥更新服务：系统代理和直连均不可用。请确认代理软件正在运行；若仍失败，请开启 TUN/虚拟网卡模式后重试。",
        );
      }
    }
  }

  try {
    return {
      update: await check({ timeout: 15_000 }),
      connectionMode: "direct",
    };
  } catch {
    throw new Error(
      "无法连接方桥更新服务，且未检测到可用的系统 HTTP/HTTPS 代理。请检查网络，或在代理软件中开启系统代理/TUN 模式后重试。",
    );
  }
}

export async function checkForAppUpdate(): Promise<AppUpdateInfo> {
  if (!isTauri) {
    await delay(420);
    const mockState = new URLSearchParams(window.location.search).get(
      "qaUpdate",
    );
    if (mockState === "error") {
      throw new Error(
        "无法连接方桥更新服务，且未检测到可用的系统 HTTP/HTTPS 代理。请检查网络，或在代理软件中开启系统代理/TUN 模式后重试。",
      );
    }
    const available = mockState === "available";
    return {
      currentVersion: packageMetadata.version,
      latestVersion: available ? "0.4.4" : packageMetadata.version,
      available,
      connectionMode: mockState === "proxy" ? "system-proxy" : "direct",
      notes: available
        ? "继续改善点对点连接与网络路径诊断。"
        : undefined,
      publishedAt: available ? "2026-07-30T13:30:00.000Z" : undefined,
    };
  }

  if (pendingAppUpdate) {
    await pendingAppUpdate.close().catch(() => undefined);
    pendingAppUpdate = null;
  }
  const { update, connectionMode } = await checkNativeAppUpdate();
  if (!update) {
    return {
      currentVersion: packageMetadata.version,
      latestVersion: packageMetadata.version,
      available: false,
      connectionMode,
    };
  }
  pendingAppUpdate = update;
  return {
    currentVersion: update.currentVersion,
    latestVersion: update.version,
    available: true,
    connectionMode,
    notes: update.body,
    publishedAt: update.date,
  };
}

export async function downloadAndInstallAppUpdate(
  onProgress: (progress: AppUpdateProgress) => void,
  onStage: (stage: AppUpdateInstallStage) => void,
): Promise<void> {
  if (!isTauri) {
    const totalBytes = 5_000_000;
    for (let step = 1; step <= 5; step += 1) {
      await delay(180);
      const downloadedBytes = (totalBytes / 5) * step;
      onProgress({
        downloadedBytes,
        totalBytes,
        percent: step * 20,
      });
    }
    onStage("verifying");
    await delay(300);
    onStage("installing");
    await delay(420);
    return;
  }

  if (!pendingAppUpdate) {
    throw new Error("更新信息已过期，请重新检查更新。");
  }
  let downloadedBytes = 0;
  let totalBytes: number | undefined;
  const reportProgress = (event: DownloadEvent) => {
    if (event.event === "Started") {
      totalBytes = event.data.contentLength;
      onProgress({ downloadedBytes, totalBytes, percent: 0 });
      return;
    }
    if (event.event === "Progress") {
      downloadedBytes += event.data.chunkLength;
      const percent = totalBytes
        ? Math.min(100, Math.round((downloadedBytes / totalBytes) * 100))
        : undefined;
      onProgress({ downloadedBytes, totalBytes, percent });
      return;
    }
    if (event.event === "Finished") {
      onProgress({
        downloadedBytes: totalBytes || downloadedBytes,
        totalBytes,
        percent: 100,
      });
      onStage("verifying");
    }
  };

  await pendingAppUpdate.download(reportProgress, {
    timeout: 120_000,
  });
  onStage("installing");
  await pendingAppUpdate.install();
}

export async function getAppUpdateEnvironment(): Promise<AppUpdateEnvironment> {
  if (!isTauri) {
    const translocated =
      new URLSearchParams(window.location.search).get("qaUpdateLocation") ===
      "translocated";
    return {
      canSelfUpdate: !translocated,
      requiresRelocation: translocated,
      currentAppPath: translocated
        ? "/private/var/folders/.../AppTranslocation/.../方桥.app"
        : "/Applications/方桥.app",
      recommendedAppPath: "~/Applications/方桥.app",
      reason: translocated
        ? "方桥正从 macOS 的只读安全隔离位置运行，无法替换自身。请先将方桥安装到“应用程序”文件夹。"
        : undefined,
    };
  }
  return invoke<AppUpdateEnvironment>("app_update_environment");
}

export async function relocateAppForUpdates(): Promise<void> {
  if (!isTauri) {
    await delay(650);
    return;
  }
  await invoke("relocate_app_for_updates");
}

export async function relaunchAfterAppUpdate(): Promise<void> {
  if (!isTauri) {
    await delay(250);
    return;
  }
  await Promise.race([
    relaunch(),
    new Promise<never>((_, reject) =>
      window.setTimeout(
        () => reject(new Error("自动重启未响应，请手动退出方桥后重新打开。")),
        10_000,
      ),
    ),
  ]);
}

export async function discoverWorlds(): Promise<DiscoveryResult> {
  if (isTauri) {
    return invoke<DiscoveryResult>("discover_worlds", { timeoutMs: 6000 });
  }

  await delay(520);
  const noWorld =
    new URLSearchParams(window.location.search).get("qaWorld") === "closed";
  if (noWorld) {
    return {
      worlds: [],
      status: "closed",
      message:
        "找到了 Minecraft 日志和上次开放的端口，但该端口目前没有监听。请进入世界后重新“对局域网开放”，再点击重新扫描。",
    };
  }
  return {
    worlds: [
      {
        motd: "1.20.1-Forge（日志自动识别）",
        host: "127.0.0.1",
        port: 53021,
        endpoint: "127.0.0.1:53021",
        source: "log",
      },
    ],
    status: "found-log",
    message:
      "已从 Minecraft latest.log 自动识别正在监听的本地端口，无需依赖局域网广播。",
  };
}

export async function checkRelay(relayUrl: string): Promise<RelayHealth> {
  if (isTauri) {
    return invoke<RelayHealth>("check_relay", { relayUrl });
  }

  await delay(240);
  if (!/^wss?:\/\/[^/\s]+/i.test(relayUrl)) {
    return {
      online: false,
      embedded: false,
      latencyMs: undefined,
      message: "请输入有效的 ws:// 或 wss:// 中继地址。",
    };
  }
  if (
    relayUrl === MOCK_QUICK_TUNNEL_URL &&
    mockQuickTunnelActive &&
    (mockQuickTunnelAlwaysFails || mockQuickTunnelRelayChecks < 2)
  ) {
    mockQuickTunnelRelayChecks += 1;
    return {
      online: false,
      embedded: false,
      latencyMs: undefined,
      message: "Cloudflare 正在同步新的临时地址。",
    };
  }
  const latencyMs = relayUrl.startsWith("wss://") ? 86 : 2;
  return {
    online: true,
    embedded: relayUrl.includes("127.0.0.1") || relayUrl.includes("localhost"),
    latencyMs,
    message: `${
      relayUrl.startsWith("wss://") ? "公网加密中继可用" : "内置中继已就绪"
    }；实测小包往返 ${latencyMs} ms（${
      latencyMs <= 60 ? "优秀" : "良好"
    }），方桥写缓冲为 0 ms。`,
  };
}

export async function getCloudflaredStatus(): Promise<CloudflaredStatus> {
  if (isTauri) {
    return invoke<CloudflaredStatus>("cloudflared_status");
  }

  await delay(260);
  return {
    installed: mockCloudflaredInstalled,
    version: mockCloudflaredInstalled ? "cloudflared version 2026.7.3" : undefined,
    path: mockCloudflaredInstalled
      ? "/方桥/应用数据/bin/cloudflared"
      : undefined,
    tunnelActive: mockQuickTunnelActive,
    relayUrl: mockQuickTunnelActive ? MOCK_QUICK_TUNNEL_URL : undefined,
  };
}

export async function installCloudflared(
  acceptedTerms: boolean,
): Promise<CloudflaredStatus> {
  if (!acceptedTerms) {
    throw new Error("请先阅读并勾选同意 Cloudflare 相关条款。");
  }
  if (isTauri) {
    return invoke<CloudflaredStatus>("install_cloudflared", {
      input: { acceptedTerms },
    });
  }

  await delay(1000);
  mockCloudflaredInstalled = true;
  return getCloudflaredStatus();
}

export async function startQuickTunnel(): Promise<QuickTunnelStarted> {
  if (isTauri) {
    return invoke<QuickTunnelStarted>("start_quick_tunnel");
  }

  await delay(850);
  if (!mockCloudflaredInstalled) {
    throw new Error("尚未安装 cloudflared。");
  }
  mockQuickTunnelActive = true;
  mockQuickTunnelRelayChecks = 0;
  return {
    relayUrl: MOCK_QUICK_TUNNEL_URL,
    hostname: "gentle-bridge-demo.trycloudflare.com",
  };
}

export async function stopQuickTunnel(): Promise<void> {
  if (isTauri) {
    await invoke("stop_quick_tunnel");
    return;
  }
  mockQuickTunnelActive = false;
  await delay(120);
}

export async function diagnoseMinecraftLogs(): Promise<MinecraftDiagnosis> {
  if (isTauri) {
    return invoke<MinecraftDiagnosis>("diagnose_minecraft_logs");
  }

  await delay(520);
  return {
    status: "error",
    code: "forge-empty-handshake",
    title: "另一端的 Forge 环境不匹配",
    summary:
      "方桥网络和加密隧道已经接通，但朋友没有正确回答房主的 fml:handshake。房主当前环境是 Minecraft 1.20.1 · Forge 47.4.21。",
    action:
      "让朋友直接导入房主的完整启动器实例，并确认 Minecraft、Forge、mods、config、defaultconfigs、kubejs/scripts 完全一致；不要只零散补单个模组或依赖。",
    instanceName: "1.20.1-Forge(机械乐事TaCZ)",
    environment: "Minecraft 1.20.1 · Forge 47.4.21",
    evidence: "Received empty payload on channel fml:handshake",
  };
}

export async function createRoom(input: {
  nickname: string;
  targetPort: number;
  ttlMinutes: number;
  relayUrl: string;
  hostRelayUrl?: string;
}): Promise<RoomCreated> {
  if (isTauri) {
    return invoke<RoomCreated>("create_room", { input });
  }

  await delay(780);
  return {
    code: "BRIDGE-7K4M",
    shareCode: input.relayUrl.startsWith("wss://")
      ? `BRIDGE-7K4M@${input.relayUrl}`
      : "BRIDGE-7K4M@192.168.1.23:8787",
    shareRelayUrl: input.relayUrl.startsWith("wss://")
      ? input.relayUrl
      : "ws://192.168.1.23:8787",
    hostRelayUrl: input.hostRelayUrl || input.relayUrl,
    relayScope: input.relayUrl.startsWith("wss://") ? "public" : "lan",
    expiresAt: Date.now() + input.ttlMinutes * 60_000,
    targetPort: input.targetPort,
    relayUrl: input.relayUrl,
    p2pAvailable: true,
  };
}

export async function joinRoom(input: {
  nickname: string;
  code: string;
  relayUrl: string;
  strictDirect: boolean;
}): Promise<RoomJoined> {
  if (isTauri) {
    return invoke<RoomJoined>("join_room", { input });
  }

  await delay(1200);
  const encodedRelay = input.code.includes("@")
    ? input.code.slice(input.code.indexOf("@") + 1)
    : "";
  const inviteRelayUrl = /^wss?:\/\//.test(encodedRelay)
    ? encodedRelay
    : `ws://${encodedRelay}`;
  return {
    code: input.code.split("@")[0].toUpperCase(),
    requestId: "demo-request",
    hostNickname: "Lucky",
    localPort: 25566,
    expiresAt: Date.now() + 2 * 60 * 60_000,
    relayUrl: encodedRelay ? inviteRelayUrl : input.relayUrl,
    usedInviteRelay: input.code.includes("@"),
    p2pAvailable: true,
  };
}

export async function respondJoinRequest(
  requestId: string,
  approved: boolean,
): Promise<void> {
  if (isTauri) {
    await invoke("respond_join_request", { requestId, approved });
    return;
  }
  await delay(240);
}

export async function endSession(): Promise<void> {
  if (isTauri) {
    await invoke("end_session");
    return;
  }
  mockQuickTunnelActive = false;
  await delay(180);
}

export async function onSessionEvent(
  callback: (event: SessionEvent) => void,
): Promise<UnlistenFn> {
  if (!isTauri) return () => undefined;
  return listen<SessionEvent>("session-event", ({ payload }) => callback(payload));
}

export async function onMinecraftDiagnosis(
  callback: (diagnosis: MinecraftDiagnosis) => void,
): Promise<UnlistenFn> {
  if (!isTauri) return () => undefined;
  return listen<MinecraftDiagnosis>("minecraft-diagnosis", ({ payload }) =>
    callback(payload),
  );
}
