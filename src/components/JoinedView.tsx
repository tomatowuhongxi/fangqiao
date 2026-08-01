import {
  AlertTriangle,
  Check,
  CircleCheck,
  Copy,
  LoaderCircle,
  MonitorUp,
} from "lucide-react";
import type {
  MinecraftDiagnosis,
  RelayConnectionState,
  RoomJoined,
} from "../types";
import { Diagnostics } from "./Diagnostics";
import { MinecraftTroubleshooter } from "./MinecraftTroubleshooter";

type JoinedViewProps = {
  joined: RoomJoined;
  relayUrl: string;
  copied: boolean;
  ending: boolean;
  gameConnecting: boolean;
  gameConnected: boolean;
  gameStatusMessage: string;
  relayState: RelayConnectionState;
  relayLatencyMs?: number;
  minecraftDiagnosis?: MinecraftDiagnosis;
  analyzingMinecraft: boolean;
  onCopy: () => void;
  onEnd: () => void;
  onAnalyzeMinecraft: () => void;
};

export function JoinedView({
  joined,
  relayUrl,
  copied,
  ending,
  gameConnecting,
  gameConnected,
  gameStatusMessage,
  relayState,
  relayLatencyMs,
  minecraftDiagnosis,
  analyzingMinecraft,
  onCopy,
  onEnd,
  onAnalyzeMinecraft,
}: JoinedViewProps) {
  const endpoint = `127.0.0.1:${joined.localPort}`;
  const minecraftError = minecraftDiagnosis?.status === "error";
  const usesQuickTunnel = joined.relayUrl.includes(".trycloudflare.com");
  return (
    <div className="screen screen--joined">
      <header className="ready-heading">
        <span className="ready-heading__check">
          <Check size={34} strokeWidth={2.7} />
        </span>
        <span>
          <h1>房间授权已完成</h1>
          <p>连接下面的地址后，方桥才会配对真正的游戏数据流。</p>
        </span>
      </header>

      <section className="invite-section local-endpoint">
        <h2>本地服务器地址</h2>
        <div className="invite-code">
          <strong>{endpoint}</strong>
          <button type="button" onClick={onCopy}>
            {copied ? <CircleCheck size={18} /> : <Copy size={18} />}
            {copied ? "已复制" : "复制地址"}
          </button>
        </div>
      </section>

      <div
        role="status"
        aria-live="polite"
        className={`game-wait ${
          minecraftError
            ? "game-wait--error"
            : gameConnected
              ? "game-wait--connected"
              : gameConnecting
                ? "game-wait--connecting"
              : ""
        }`}
      >
        <span>
          {minecraftError ? (
            <AlertTriangle size={25} />
          ) : gameConnected ? (
            <CircleCheck size={25} />
          ) : gameConnecting ? (
            <LoaderCircle size={25} className="is-spinning" />
          ) : (
            <MonitorUp size={25} />
          )}
        </span>
        <div>
          <strong>
            {minecraftError
              ? minecraftDiagnosis?.title || "Minecraft 连接失败"
              : gameConnected
                ? "Minecraft 数据流已接通"
                : gameConnecting
                  ? "正在配对远端游戏流"
                : "正在等待 Minecraft 连接"}
          </strong>
          <p>
            {minecraftError
              ? minecraftDiagnosis?.summary ||
                "请查看下方 Minecraft 日志诊断。"
              : gameConnected
                ? gameStatusMessage
                : gameConnecting
                  ? "方桥正在连接房主世界；正常目标为 1 秒内，网络波动时会在 18 秒内自动重试三次。"
              : "保持方桥运行，然后使用上面的地址进入服务器。"}
          </p>
        </div>
      </div>

      {joined.p2pAvailable ? (
        <div className="latency-notice" role="note">
          <CircleCheck size={20} />
          <span>
            <strong>已启用 UDP/QUIC 点对点优先</strong>
            <small>
              游戏数据会自动尝试直连，失败时才经加密中继；点对点直连时双方会互相看到公网 IP。
            </small>
          </span>
        </div>
      ) : usesQuickTunnel ? (
        <div className="latency-notice" role="note">
          <AlertTriangle size={20} />
          <span>
            <strong>免费公网隧道可能增加延迟</strong>
            <small>
              同机或同一 Wi-Fi 测试请使用“同一局域网”模式；远程模式会先绕行
              Cloudflare 节点。
            </small>
          </span>
        </div>
      ) : null}

      <MinecraftTroubleshooter
        diagnosis={minecraftDiagnosis}
        analyzing={analyzingMinecraft}
        onAnalyze={onAnalyzeMinecraft}
      />

      <button
        type="button"
        className="secondary-button joined-end-button"
        onClick={onEnd}
        disabled={ending}
      >
        {ending && <LoaderCircle className="is-spinning" size={17} />}
        断开连接
      </button>

      <Diagnostics
        localPort={joined.localPort}
        relayUrl={relayUrl}
        relayState={relayState}
        relayLatencyMs={relayLatencyMs}
      />
    </div>
  );
}
