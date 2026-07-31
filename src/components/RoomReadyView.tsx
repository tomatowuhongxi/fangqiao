import {
  Check,
  CheckCircle2,
  Clock3,
  Copy,
  LoaderCircle,
  Network,
  UserRoundCheck,
  UserRoundPlus,
  X,
} from "lucide-react";
import type {
  ConnectedGuest,
  MinecraftDiagnosis,
  PendingGuest,
  RelayConnectionState,
  RoomCreated,
} from "../types";
import { Diagnostics } from "./Diagnostics";
import { MinecraftTroubleshooter } from "./MinecraftTroubleshooter";

type RoomReadyViewProps = {
  room: RoomCreated;
  nickname: string;
  pendingGuests: PendingGuest[];
  connectedGuests: ConnectedGuest[];
  ending: boolean;
  copied: boolean;
  relayState: RelayConnectionState;
  relayLatencyMs?: number;
  minecraftDiagnosis?: MinecraftDiagnosis;
  analyzingMinecraft: boolean;
  onCopy: () => void;
  onEnd: () => void;
  onJoinOther: () => void;
  onDecision: (requestId: string, approved: boolean) => void;
  onAnalyzeMinecraft: () => void;
};

function expiryLabel(expiresAt: number) {
  const minutes = Math.max(0, Math.floor((expiresAt - Date.now()) / 60_000));
  const hours = Math.floor(minutes / 60);
  const remainder = minutes % 60;
  return `${hours} 小时 ${remainder} 分钟后失效`;
}

export function RoomReadyView({
  room,
  nickname,
  pendingGuests,
  connectedGuests,
  ending,
  copied,
  relayState,
  relayLatencyMs,
  minecraftDiagnosis,
  analyzingMinecraft,
  onCopy,
  onEnd,
  onJoinOther,
  onDecision,
  onAnalyzeMinecraft,
}: RoomReadyViewProps) {
  const usesLocalHostReturn =
    /^ws:\/\/(?:127\.0\.0\.1|localhost|\[::1\]):\d+\/?$/i.test(
      room.hostRelayUrl,
    );
  return (
    <div className="screen screen--ready">
      <header className="ready-heading">
        <span className="ready-heading__check">
          <Check size={34} strokeWidth={2.7} />
        </span>
        <span>
          <h1>房间已准备好</h1>
          <p>把邀请码发给朋友，保持方桥和游戏运行。</p>
        </span>
      </header>

      <section className="invite-section">
        <h2>跨设备连接码</h2>
        <div className="invite-code invite-code--share">
          <strong>{room.shareCode}</strong>
          <button type="button" onClick={onCopy}>
            {copied ? <CheckCircle2 size={18} /> : <Copy size={18} />}
            {copied ? "已复制" : "复制连接码"}
          </button>
        </div>
        <div className={`share-scope share-scope--${room.relayScope}`}>
          <Network size={15} />
          {room.relayScope === "lan"
            ? `已包含房主局域网地址 ${room.shareRelayUrl}，朋友无需修改设置。`
            : room.relayScope === "public"
              ? usesLocalHostReturn
                ? room.p2pAvailable
                  ? `已包含公网入口 ${room.shareRelayUrl}；游戏数据将优先使用 UDP/QUIC 点对点直连。`
                  : `已包含公网入口 ${room.shareRelayUrl}；房主已启用本机回程，避免重复绕行公网。`
                : `已包含公网中继 ${room.shareRelayUrl}。`
              : "没有找到可分享的局域网地址；请配置公网中继后重新创建房间。"}
        </div>
        <div className="expiry">
          <Clock3 size={16} />
          {expiryLabel(room.expiresAt)}
        </div>
      </section>

      {pendingGuests.length > 0 && (
        <section className="pending-section" aria-live="polite">
          <h2>等待你的批准</h2>
          {pendingGuests.map((guest) => (
            <div className="pending-row" key={guest.requestId}>
              <span className="participant-icon participant-icon--pending">
                <UserRoundPlus size={20} />
              </span>
              <span className="participant-name">
                <strong>{guest.nickname}</strong>
                <small>请求加入这个世界</small>
              </span>
              <button
                type="button"
                className="decision-button decision-button--reject"
                onClick={() => onDecision(guest.requestId, false)}
                aria-label={`拒绝 ${guest.nickname}`}
              >
                <X size={17} />
              </button>
              <button
                type="button"
                className="decision-button decision-button--accept"
                onClick={() => onDecision(guest.requestId, true)}
              >
                <Check size={17} strokeWidth={3} />
                允许
              </button>
            </div>
          ))}
        </section>
      )}

      <section className="participants">
        <h2>已加入 {connectedGuests.length + 1} 人</h2>
        <div className="participant-row">
          <span className="participant-icon">
            <UserRoundCheck size={20} />
          </span>
          <span className="participant-name">
            <strong>
              {nickname} <em>（房主）</em>
            </strong>
          </span>
          <span className="participant-status">
            <i />
            房间在线
          </span>
        </div>
        {connectedGuests.map((guest) => (
          <div className="participant-row" key={guest.requestId}>
            <span className="participant-icon participant-icon--guest">
              <UserRoundCheck size={20} />
            </span>
            <span className="participant-name">
              <strong>{guest.nickname}</strong>
            </span>
            <span className="participant-status">
              <i />
              已获准
            </span>
          </div>
        ))}
      </section>

      <MinecraftTroubleshooter
        diagnosis={minecraftDiagnosis}
        analyzing={analyzingMinecraft}
        onAnalyze={onAnalyzeMinecraft}
      />

      <div className="room-actions">
        <button
          type="button"
          className="secondary-button"
          onClick={onEnd}
          disabled={ending}
        >
          {ending && <LoaderCircle size={17} className="is-spinning" />}
          结束房间
        </button>
        <button type="button" className="primary-button" onClick={onJoinOther}>
          输入房间码加入其他世界
        </button>
      </div>

      <Diagnostics
        localPort={room.targetPort}
        relayUrl={room.relayUrl}
        relayState={relayState}
        relayLatencyMs={relayLatencyMs}
      />
    </div>
  );
}
