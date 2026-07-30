import { CircleAlert, LoaderCircle, RadioTower } from "lucide-react";
import type { RelayConnectionState } from "../types";

type RelayNoticeProps = {
  state: RelayConnectionState;
  message: string;
  embedded: boolean;
  onRetry: () => void;
};

export function RelayNotice({
  state,
  message,
  embedded,
  onRetry,
}: RelayNoticeProps) {
  if (state === "online") {
    return (
      <div className="relay-notice relay-notice--online" role="status">
        <RadioTower size={17} />
        <span>
          <strong>{embedded ? "内置中继已就绪" : "中继服务在线"}</strong>
          <small>{message}</small>
        </span>
      </div>
    );
  }

  if (state === "checking") {
    return (
      <div className="relay-notice relay-notice--checking" role="status">
        <LoaderCircle className="is-spinning" size={17} />
        <span>
          <strong>正在检查中继</strong>
          <small>{message || "确认房间服务可以连接…"}</small>
        </span>
      </div>
    );
  }

  if (state === "ready") {
    return (
      <div className="relay-notice relay-notice--ready" role="status">
        <RadioTower size={17} />
        <span>
          <strong>免费隧道待启动</strong>
          <small>{message}</small>
        </span>
      </div>
    );
  }

  return (
    <div className="relay-notice relay-notice--offline" role="alert">
      <CircleAlert size={18} />
      <span>
        <strong>中继服务离线</strong>
        <small>{message}</small>
      </span>
      <button type="button" onClick={onRetry}>
        重新检查
      </button>
    </div>
  );
}
