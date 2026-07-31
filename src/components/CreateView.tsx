import {
  Box,
  Check,
  CheckCircle2,
  ChevronDown,
  Cloud,
  Download,
  ExternalLink,
  Globe2,
  LoaderCircle,
  RefreshCw,
  ShieldCheck,
  Wifi,
} from "lucide-react";
import type {
  CloudflaredStatus,
  ConnectionMode,
  LocalWorld,
  RelayConnectionState,
  RemoteRelayMode,
} from "../types";
import { Diagnostics } from "./Diagnostics";
import { RelayNotice } from "./RelayNotice";

type CreateViewProps = {
  worlds: LocalWorld[];
  selectedWorld?: LocalWorld;
  nickname: string;
  ttlMinutes: number;
  relayUrl: string;
  connectionMode: ConnectionMode;
  remoteRelayMode: RemoteRelayMode;
  cloudflaredStatus?: CloudflaredStatus;
  checkingCloudflared: boolean;
  installingCloudflared: boolean;
  termsAccepted: boolean;
  startingTunnel: boolean;
  loadingWorlds: boolean;
  creating: boolean;
  discoveryMessage?: string;
  manualPort: string;
  relayState: RelayConnectionState;
  relayMessage: string;
  relayLatencyMs?: number;
  embeddedRelay: boolean;
  onNicknameChange: (value: string) => void;
  onConnectionModeChange: (mode: ConnectionMode) => void;
  onRemoteRelayModeChange: (mode: RemoteRelayMode) => void;
  onRelayUrlChange: (value: string) => void;
  onTermsAcceptedChange: (accepted: boolean) => void;
  onInstallCloudflared: () => void;
  onManualPortChange: (value: string) => void;
  onTtlChange: (value: number) => void;
  onSelectWorld: (world: LocalWorld) => void;
  onUseManualPort: () => void;
  onRefresh: () => void;
  onRetryRelay: () => void;
  onCreate: () => void;
  onJoin: () => void;
};

export function CreateView({
  worlds,
  selectedWorld,
  nickname,
  ttlMinutes,
  relayUrl,
  connectionMode,
  remoteRelayMode,
  cloudflaredStatus,
  checkingCloudflared,
  installingCloudflared,
  termsAccepted,
  startingTunnel,
  loadingWorlds,
  creating,
  discoveryMessage,
  manualPort,
  relayState,
  relayMessage,
  relayLatencyMs,
  embeddedRelay,
  onNicknameChange,
  onConnectionModeChange,
  onRemoteRelayModeChange,
  onRelayUrlChange,
  onTermsAcceptedChange,
  onInstallCloudflared,
  onManualPortChange,
  onTtlChange,
  onSelectWorld,
  onUseManualPort,
  onRefresh,
  onRetryRelay,
  onCreate,
  onJoin,
}: CreateViewProps) {
  const quickTunnelCanStart =
    connectionMode === "remote" &&
    remoteRelayMode === "quick" &&
    Boolean(cloudflaredStatus?.installed);
  const relayCanCreate =
    relayState === "online" ||
    (relayState === "ready" && quickTunnelCanStart);

  return (
    <div className="screen screen--create">
      <header className="screen-heading">
        <h1>和朋友一起进入世界</h1>
        <p>无需端口映射，让不同系统的 Java 版玩家轻松联机。</p>
      </header>

      <section className="connection-mode-card">
        <div className="connection-mode-card__heading">
          <div>
            <h2>选择联机范围</h2>
            <p>
              {connectionMode === "remote"
                ? "朋友可以从其他网络加入，双方无需公网 IP。"
                : "适合连接同一个 Wi-Fi 或路由器的朋友。"}
            </p>
          </div>
          <span className={`connection-mode-badge connection-mode-badge--${connectionMode}`}>
            {connectionMode === "remote" ? "跨网络" : "低延迟"}
          </span>
        </div>
        <div className="connection-mode-tabs" role="group" aria-label="联机范围">
          <button
            type="button"
            className={connectionMode === "lan" ? "is-active" : ""}
            aria-pressed={connectionMode === "lan"}
            onClick={() => onConnectionModeChange("lan")}
          >
            <Wifi size={17} />
            <span>
              <strong>同一局域网</strong>
              <small>同一 Wi-Fi / 路由器</small>
            </span>
          </button>
          <button
            type="button"
            className={connectionMode === "remote" ? "is-active" : ""}
            aria-pressed={connectionMode === "remote"}
            onClick={() => onConnectionModeChange("remote")}
          >
            <Globe2 size={17} />
            <span>
              <strong>远程联机</strong>
              <small>不同城市或不同网络</small>
            </span>
          </button>
        </div>

        {connectionMode === "remote" && (
          <div className="remote-setup">
            <div
              className="remote-provider-tabs"
              role="group"
              aria-label="公网连接方式"
            >
              <button
                type="button"
                className={remoteRelayMode === "quick" ? "is-active" : ""}
                aria-pressed={remoteRelayMode === "quick"}
                onClick={() => onRemoteRelayModeChange("quick")}
              >
                <Cloud size={16} />
                <span>
                  <strong>免费一键隧道</strong>
                  <small>推荐 · 无需部署服务器</small>
                </span>
              </button>
              <button
                type="button"
                className={remoteRelayMode === "custom" ? "is-active" : ""}
                aria-pressed={remoteRelayMode === "custom"}
                onClick={() => onRemoteRelayModeChange("custom")}
              >
                <ShieldCheck size={16} />
                <span>
                  <strong>自定义中继</strong>
                  <small>适合已有 wss:// 地址</small>
                </span>
              </button>
            </div>

            {remoteRelayMode === "quick" ? (
              <div className="quick-tunnel-card">
                {checkingCloudflared ? (
                  <div className="quick-tunnel-loading">
                    <LoaderCircle className="is-spinning" size={18} />
                    正在检查免费隧道组件…
                  </div>
                ) : cloudflaredStatus?.installed ? (
                  <div className="quick-tunnel-ready">
                    <CheckCircle2 size={21} />
                    <span>
                      <strong>免费隧道组件已就绪</strong>
                      <small>
                        {cloudflaredStatus.version || "cloudflared"}
                        {cloudflaredStatus.tunnelActive
                          ? startingTunnel
                            ? " · 正在连接 Cloudflare"
                            : " · 临时地址运行中"
                          : " · 创建房间时自动启动"}
                      </small>
                    </span>
                  </div>
                ) : (
                  <>
                    <div className="quick-tunnel-intro">
                      <span className="quick-tunnel-intro__icon">
                        <Download size={19} />
                      </span>
                      <span>
                        <strong>安装免费隧道组件</strong>
                        <small>
                          从 Cloudflare 官方下载并校验，只保存到方桥数据目录；无需
                          Homebrew、管理员密码或修改 PATH。
                        </small>
                      </span>
                    </div>
                    <label className="cloudflare-consent">
                      <input
                        type="checkbox"
                        checked={termsAccepted}
                        onChange={(event) =>
                          onTermsAcceptedChange(event.target.checked)
                        }
                      />
                      <span>
                        我已阅读并同意 Cloudflare 的许可、服务条款和隐私政策，并了解
                        Quick Tunnel 是无 SLA 的临时免费服务。
                      </span>
                    </label>
                    <div className="cloudflare-links">
                      <a
                        href="https://developers.cloudflare.com/cloudflare-one/networks/connectors/cloudflare-tunnel/downloads/license/"
                        target="_blank"
                        rel="noreferrer"
                      >
                        许可 <ExternalLink size={11} />
                      </a>
                      <a
                        href="https://www.cloudflare.com/website-terms/"
                        target="_blank"
                        rel="noreferrer"
                      >
                        服务条款 <ExternalLink size={11} />
                      </a>
                      <a
                        href="https://www.cloudflare.com/privacypolicy/"
                        target="_blank"
                        rel="noreferrer"
                      >
                        隐私政策 <ExternalLink size={11} />
                      </a>
                      <a
                        href="https://developers.cloudflare.com/cloudflare-one/networks/connectors/cloudflare-tunnel/do-more-with-tunnels/trycloudflare/"
                        target="_blank"
                        rel="noreferrer"
                      >
                        Quick Tunnel 说明 <ExternalLink size={11} />
                      </a>
                    </div>
                    <button
                      type="button"
                      className="install-cloudflared-button"
                      onClick={onInstallCloudflared}
                      disabled={!termsAccepted || installingCloudflared}
                    >
                      {installingCloudflared ? (
                        <LoaderCircle className="is-spinning" size={16} />
                      ) : (
                        <Download size={16} />
                      )}
                      {installingCloudflared
                        ? "正在下载、校验并安装…"
                        : "下载并安装 cloudflared"}
                    </button>
                    <p className="quick-tunnel-limit">
                      约 20–40 MB。仅房主需要安装；好友输入完整邀请码即可加入。
                    </p>
                  </>
                )}
              </div>
            ) : (
              <label className="field remote-relay-field">
                <span>公网中继地址</span>
                <input
                  value={relayUrl}
                  onChange={(event) => onRelayUrlChange(event.target.value)}
                  placeholder="wss://relay.example.com"
                  spellCheck={false}
                  inputMode="url"
                />
                <small>
                  适合自建方桥 WebSocket 中继；房间邀请码会自动携带此地址。
                </small>
              </label>
            )}
          </div>
        )}
      </section>

      <section className="world-section">
        <div className="section-title-row">
          <h2>发现的本地世界</h2>
          <button
            type="button"
            className="icon-button"
            onClick={onRefresh}
            disabled={loadingWorlds}
            aria-label="重新扫描"
          >
            <RefreshCw
              size={17}
              className={loadingWorlds ? "is-spinning" : ""}
            />
          </button>
        </div>

        {loadingWorlds ? (
          <div className="world-empty">
            <LoaderCircle className="is-spinning" size={21} />
            正在监听局域网公告…
          </div>
        ) : worlds.length > 0 ? (
          <>
            <div className="world-list" role="radiogroup">
              {worlds.map((world) => {
                const selected = world.endpoint === selectedWorld?.endpoint;
                const sourceLabel =
                  world.source === "log"
                    ? "日志识别"
                    : world.source === "manual"
                      ? "手动端口"
                      : "局域网广播";
                return (
                  <button
                    type="button"
                    role="radio"
                    aria-checked={selected}
                    key={world.endpoint}
                    className={`world-row ${selected ? "world-row--selected" : ""}`}
                    onClick={() => onSelectWorld(world)}
                  >
                    <span className="world-row__cube">
                      <Box size={22} strokeWidth={1.9} />
                    </span>
                    <span className="world-row__identity">
                      <strong>{world.motd}</strong>
                      <small>
                        {world.endpoint} · {sourceLabel}
                      </small>
                    </span>
                    <span className="world-row__status">
                      {selected && <Check size={15} strokeWidth={3} />}
                      可连接
                    </span>
                  </button>
                );
              })}
            </div>
            {discoveryMessage && (
              <p className="world-discovery-note">{discoveryMessage}</p>
            )}
          </>
        ) : (
          <div className="world-empty world-empty--error">
            <span>
              {discoveryMessage ||
                "还没有发现世界。请确认 Minecraft 已“对局域网开放”，并允许方桥访问本地网络。"}
            </span>
            <div className="manual-port">
              <label>
                <span>本地端口</span>
                <input
                  value={manualPort}
                  inputMode="numeric"
                  onChange={(event) =>
                    onManualPortChange(
                      event.target.value.replace(/\D/g, "").slice(0, 5),
                    )
                  }
                  placeholder="例如 53021"
                  aria-label="本地端口"
                />
              </label>
              <button
                type="button"
                className="manual-port__use"
                onClick={onUseManualPort}
                disabled={
                  Number(manualPort) < 1 || Number(manualPort) > 65535
                }
              >
                使用此端口
              </button>
              <button type="button" onClick={onRefresh}>
                重新扫描
              </button>
            </div>
            <small className="manual-port-hint">
              输入 Minecraft 聊天栏显示的端口后，请点击“使用此端口”；右侧出现地址后才能创建。
            </small>
          </div>
        )}
      </section>

      <RelayNotice
        state={relayState}
        message={relayMessage}
        embedded={embeddedRelay}
        onRetry={onRetryRelay}
      />

      <div className="form-grid">
        <label className="field">
          <span>你的昵称</span>
          <input
            value={nickname}
            onChange={(event) => onNicknameChange(event.target.value)}
            maxLength={32}
            placeholder="输入昵称"
          />
        </label>

        <label className="field">
          <span>房间有效期</span>
          <span className="select-wrap">
            <select
              value={ttlMinutes}
              onChange={(event) => onTtlChange(Number(event.target.value))}
            >
              <option value={60}>1 小时</option>
              <option value={180}>3 小时</option>
              <option value={360}>6 小时</option>
            </select>
            <ChevronDown size={17} />
          </span>
        </label>
      </div>

      <button
        type="button"
        className="primary-button"
        onClick={onCreate}
        disabled={
          !selectedWorld ||
          !nickname.trim() ||
          creating ||
          startingTunnel ||
          !relayCanCreate ||
          (connectionMode === "remote" &&
            remoteRelayMode === "quick" &&
            !cloudflaredStatus?.installed)
        }
      >
        {(creating || startingTunnel) && (
          <LoaderCircle className="is-spinning" size={20} />
        )}
        {startingTunnel
          ? "正在申请免费公网地址…"
          : creating
            ? "正在创建安全房间…"
          : connectionMode === "remote"
            ? remoteRelayMode === "quick"
              ? "一键创建免费远程房间"
              : "创建远程房间"
            : "创建房间"}
      </button>

      <button type="button" className="text-divider" onClick={onJoin}>
        <span />
        <strong>或使用房间码加入</strong>
        <span />
      </button>

      <Diagnostics
        localPort={selectedWorld?.port}
        relayUrl={
          connectionMode === "remote" &&
          remoteRelayMode === "quick" &&
          !relayUrl
            ? "创建时自动生成"
            : relayUrl
        }
        relayState={relayState}
        relayLatencyMs={relayLatencyMs}
      />
    </div>
  );
}
