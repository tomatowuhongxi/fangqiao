import {
  ChevronDown,
  LockKeyhole,
  Network,
  Server,
  ShieldCheck,
} from "lucide-react";
import { useState } from "react";
import type { RelayConnectionState } from "../types";

type DiagnosticsProps = {
  localPort?: number;
  relayUrl: string;
  relayState: RelayConnectionState;
  relayLatencyMs?: number;
};

export function Diagnostics({
  localPort,
  relayUrl,
  relayState,
  relayLatencyMs,
}: DiagnosticsProps) {
  const [open, setOpen] = useState(true);
  const relayLabel = relayUrl
    .replace(/^wss?:\/\//, "")
    .replace(/\/+$/, "");

  return (
    <section className={`diagnostics ${open ? "diagnostics--open" : ""}`}>
      <button
        type="button"
        className="diagnostics__toggle"
        onClick={() => setOpen((value) => !value)}
        aria-expanded={open}
      >
        <span>
          <ShieldCheck size={17} />
          连接诊断
        </span>
        <ChevronDown size={17} />
      </button>
      {open && (
        <div className="diagnostics__content">
          <div>
            <Server size={19} />
            <span>
              <small>本地端口</small>
              <strong>{localPort || "等待发现"}</strong>
            </span>
          </div>
          <i />
          <div>
            <Network size={20} />
            <span>
              <small>中继节点</small>
              <strong>
                {relayLabel} ·{" "}
                {relayState === "online"
                  ? `在线${
                      relayLatencyMs === undefined
                        ? ""
                        : ` · ${relayLatencyMs} ms`
                    }`
                  : relayState === "checking"
                    ? "检查中"
                    : relayState === "ready"
                      ? "待启动"
                    : "离线"}
              </strong>
            </span>
          </div>
          <i />
          <div>
            <LockKeyhole size={19} />
            <span>
              <small>端到端加密</small>
              <strong>QUIC TLS 1.3 · AES 中继回退</strong>
            </span>
          </div>
        </div>
      )}
    </section>
  );
}
