import { Clock3, Network, Radio } from "lucide-react";
import type { HistoryItem } from "../types";

type HistoryViewProps = {
  history: HistoryItem[];
};

const dateFormatter = new Intl.DateTimeFormat("zh-CN", {
  month: "short",
  day: "numeric",
  hour: "2-digit",
  minute: "2-digit",
});

export function HistoryView({ history }: HistoryViewProps) {
  return (
    <div className="screen utility-screen">
      <header className="screen-heading">
        <h1>连接记录</h1>
        <p>仅保存在这台设备上，不会上传到中继服务。</p>
      </header>

      {history.length === 0 ? (
        <div className="utility-empty">
          <Clock3 size={31} />
          <strong>还没有连接记录</strong>
          <p>创建或加入一个房间后，记录会显示在这里。</p>
        </div>
      ) : (
        <div className="history-list">
          {history.map((item) => (
            <div className="history-row" key={item.id}>
              <span className="history-row__icon">
                {item.kind === "host" ? (
                  <Radio size={20} />
                ) : (
                  <Network size={20} />
                )}
              </span>
              <span>
                <strong>{item.title}</strong>
                <small>{item.detail}</small>
              </span>
              <time>{dateFormatter.format(item.timestamp)}</time>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}

