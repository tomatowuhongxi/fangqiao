export type LocalWorld = {
  motd: string;
  host: string;
  port: number;
  endpoint: string;
  source: "multicast" | "log" | "manual";
};

export type DiscoveryResult = {
  worlds: LocalWorld[];
  status:
    | "found-log"
    | "found-multicast"
    | "closed"
    | "not-open"
    | "no-log";
  message: string;
};

export type RoomCreated = {
  code: string;
  shareCode: string;
  shareRelayUrl: string;
  hostRelayUrl: string;
  relayScope: "lan" | "local" | "public";
  expiresAt: number;
  targetPort: number;
  relayUrl: string;
  p2pAvailable: boolean;
};

export type RoomJoined = {
  code: string;
  requestId: string;
  hostNickname: string;
  localPort: number;
  expiresAt: number;
  relayUrl: string;
  usedInviteRelay: boolean;
  p2pAvailable: boolean;
};

export type RelayHealth = {
  online: boolean;
  embedded: boolean;
  latencyMs?: number;
  message: string;
};

export type RelayConnectionState = "checking" | "ready" | "online" | "offline";

export type ConnectionMode = "lan" | "remote";

export type RemoteRelayMode = "quick" | "custom";

export type CloudflaredStatus = {
  installed: boolean;
  version?: string;
  path?: string;
  tunnelActive: boolean;
  relayUrl?: string;
};

export type QuickTunnelStarted = {
  relayUrl: string;
  hostname: string;
};

export type AppUpdateInfo = {
  currentVersion: string;
  latestVersion: string;
  available: boolean;
  connectionMode?: "direct" | "system-proxy";
  notes?: string;
  publishedAt?: string;
};

export type AppUpdateProgress = {
  downloadedBytes: number;
  totalBytes?: number;
  percent?: number;
};

export type AppUpdateEnvironment = {
  canSelfUpdate: boolean;
  requiresRelocation: boolean;
  currentAppPath?: string;
  recommendedAppPath?: string;
  reason?: string;
};

export type AppUpdateInstallStage = "verifying" | "installing";

export type AppUpdateState =
  | "checking"
  | "relocation-required"
  | "available"
  | "latest"
  | "downloading"
  | "verifying"
  | "installing"
  | "relocating"
  | "restarting"
  | "restart-required"
  | "error";

export type MinecraftDiagnosis = {
  status: "error" | "warning" | "info";
  code: string;
  title: string;
  summary: string;
  action: string;
  instanceName: string;
  environment?: string;
  evidence?: string;
};

export type SessionEvent = {
  kind:
    | "join-request"
    | "guest-joined"
    | "guest-left"
    | "join-pending"
    | "game-connecting"
    | "game-connected"
    | "transport-fallback"
    | "transport-changed"
    | "game-disconnected"
    | "room-expired"
    | "room-closed"
    | "session-ended"
    | "error";
  requestId?: string;
  nickname?: string;
  message?: string;
  connectionId?: string;
};

export type PendingGuest = {
  requestId: string;
  nickname: string;
};

export type ConnectedGuest = {
  requestId: string;
  nickname: string;
};

export type HistoryItem = {
  id: string;
  kind: "host" | "join";
  title: string;
  detail: string;
  timestamp: number;
};
