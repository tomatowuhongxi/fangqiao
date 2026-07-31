import {
  Check,
  LockKeyhole,
  Monitor,
  UsersRound,
} from "lucide-react";
import type { RelayConnectionState } from "../types";

export type ConnectionStage = "idle" | "hosting" | "joined";

type ConnectionRailProps = {
  stage: ConnectionStage;
  endpoint?: string;
  relayLabel: string;
  guestCount?: number;
  relayState: RelayConnectionState;
};

const NodeConnector = ({ active }: { active: boolean }) => (
  <div className={`rail-connector ${active ? "rail-connector--active" : ""}`}>
    <span>
      <Check size={11} strokeWidth={3} />
    </span>
    <i />
  </div>
);

export function ConnectionRail({
  stage,
  endpoint,
  relayLabel,
  guestCount = 0,
  relayState,
}: ConnectionRailProps) {
  const active = stage !== "idle";

  return (
    <div className="rail-layout">
      <div className="rail-path">
        <div className={`rail-node ${active ? "rail-node--active" : ""}`}>
          <span className="rail-node__icon">
            <Monitor size={26} strokeWidth={1.8} />
          </span>
          <span>
            <strong>本地世界</strong>
            <small>{endpoint || "等待选择…"}</small>
          </span>
        </div>

        <NodeConnector active={active} />

        <div className={`rail-node ${active ? "rail-node--active" : ""}`}>
          <span className="rail-node__icon">
            <LockKeyhole size={25} strokeWidth={1.8} />
          </span>
          <span>
            <strong>加密中继</strong>
            <small>{relayLabel}</small>
          </span>
        </div>

        <NodeConnector active={stage === "joined" || guestCount > 0} />

        <div
          className={`rail-node ${
            stage === "joined" || guestCount > 0 ? "rail-node--active" : ""
          }`}
        >
          <span className="rail-node__icon">
            <UsersRound size={27} strokeWidth={1.8} />
          </span>
          <span>
            <strong>好友</strong>
            <small>
              {stage === "joined"
                ? "已获房主批准"
                : guestCount > 0
                  ? `${guestCount} 位好友已加入`
                  : "等待好友加入…"}
            </small>
          </span>
        </div>
      </div>

      <div className={`relay-status relay-status--${relayState}`}>
        <span />
        <strong>
          {relayState === "online"
            ? "中继服务在线"
            : relayState === "checking"
              ? "正在检查中继"
              : relayState === "ready"
                ? "免费隧道待启动"
              : "中继服务离线"}
        </strong>
      </div>
    </div>
  );
}
