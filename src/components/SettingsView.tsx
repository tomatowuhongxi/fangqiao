import { Check, Server, ShieldCheck } from "lucide-react";
import { useState } from "react";
import type {
  AppUpdateEnvironment,
  AppUpdateInfo,
  AppUpdateProgress,
  AppUpdateState,
  RelayConnectionState,
} from "../types";
import { RelayNotice } from "./RelayNotice";
import { UpdatePanel } from "./UpdatePanel";

type SettingsViewProps = {
  relayUrl: string;
  onRelayUrlChange: (value: string) => void;
  relayState: RelayConnectionState;
  relayMessage: string;
  embeddedRelay: boolean;
  updateState: AppUpdateState;
  updateInfo?: AppUpdateInfo;
  updateEnvironment?: AppUpdateEnvironment;
  updateProgress?: AppUpdateProgress;
  updateMessage?: string;
  canInstallUpdate: boolean;
  onRetryRelay: () => void;
  onCheckUpdate: () => void;
  onInstallUpdate: () => void;
  onRestartUpdate: () => void;
};

export function SettingsView({
  relayUrl,
  onRelayUrlChange,
  relayState,
  relayMessage,
  embeddedRelay,
  updateState,
  updateInfo,
  updateEnvironment,
  updateProgress,
  updateMessage,
  canInstallUpdate,
  onRetryRelay,
  onCheckUpdate,
  onInstallUpdate,
  onRestartUpdate,
}: SettingsViewProps) {
  const [draft, setDraft] = useState(relayUrl);
  const [saved, setSaved] = useState(false);

  const save = () => {
    const normalized = draft.trim().replace(/\/+$/, "");
    onRelayUrlChange(normalized);
    setDraft(normalized);
    setSaved(true);
    window.setTimeout(() => setSaved(false), 1800);
  };

  return (
    <div className="screen utility-screen">
      <header className="screen-heading">
        <h1>设置</h1>
        <p>配置方桥使用的中继节点和本机隐私选项。</p>
      </header>

      <section className="settings-section">
        <div className="settings-section__heading">
          <span>
            <Server size={20} />
          </span>
          <div>
            <h2>中继服务</h2>
            <p>默认自动启动本机中继；异地联机可改成公网 wss:// 地址。</p>
          </div>
        </div>
        <label className="field">
          <span>WebSocket 地址</span>
          <input
            value={draft}
            onChange={(event) => setDraft(event.target.value)}
            placeholder="ws://127.0.0.1:8787"
          />
        </label>
        <button type="button" className="settings-save" onClick={save}>
          {saved && <Check size={16} />}
          {saved ? "已保存" : "保存设置"}
        </button>
        <RelayNotice
          state={relayState}
          message={relayMessage}
          embedded={embeddedRelay}
          onRetry={onRetryRelay}
        />
      </section>

      <UpdatePanel
        state={updateState}
        info={updateInfo}
        environment={updateEnvironment}
        progress={updateProgress}
        message={updateMessage}
        canInstall={canInstallUpdate}
        onCheck={onCheckUpdate}
        onInstall={onInstallUpdate}
        onRestart={onRestartUpdate}
      />

      <section className="settings-security">
        <ShieldCheck size={23} />
        <div>
          <strong>端到端加密始终开启</strong>
          <p>
            UDP/QUIC 点对点通道使用 TLS 1.3 验证双方设备；回退到 WebSocket
            时仍使用 X25519 与 AES-256-GCM 加密每个游戏数据帧。
          </p>
        </div>
      </section>
    </div>
  );
}
