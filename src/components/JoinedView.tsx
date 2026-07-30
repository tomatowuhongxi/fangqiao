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
  gameConnected: boolean;
  relayState: RelayConnectionState;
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
  gameConnected,
  relayState,
  minecraftDiagnosis,
  analyzingMinecraft,
  onCopy,
  onEnd,
  onAnalyzeMinecraft,
}: JoinedViewProps) {
  const endpoint = `127.0.0.1:${joined.localPort}`;
  const handshakeFailed = minecraftDiagnosis?.status === "error";
  return (
    <div className="screen screen--joined">
      <header className="ready-heading">
        <span className="ready-heading__check">
          <Check size={34} strokeWidth={2.7} />
        </span>
        <span>
          <h1>安全通道已建立</h1>
          <p>在 Minecraft 的多人游戏中添加下面的本地服务器地址。</p>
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
        className={`game-wait ${
          handshakeFailed
            ? "game-wait--error"
            : gameConnected
              ? "game-wait--connected"
              : ""
        }`}
      >
        <span>
          {handshakeFailed ? (
            <AlertTriangle size={25} />
          ) : gameConnected ? (
            <CircleCheck size={25} />
          ) : (
            <MonitorUp size={25} />
          )}
        </span>
        <div>
          <strong>
            {handshakeFailed
              ? "Minecraft 握手已失败"
              : gameConnected
                ? "Minecraft 已连接"
                : "正在等待 Minecraft 连接"}
          </strong>
          <p>
            {handshakeFailed
              ? "网络已到达房主世界，但 Forge 拒绝了另一端的客户端环境。请按下方建议同步完整实例。"
              : gameConnected
              ? `游戏流量正通过加密中继发送到 ${joined.hostNickname} 的世界。`
              : "保持方桥运行，然后使用上面的地址进入服务器。"}
          </p>
        </div>
      </div>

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
      />
    </div>
  );
}
