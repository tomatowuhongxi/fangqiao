import {
  ArrowLeft,
  KeyRound,
  LoaderCircle,
  LockKeyhole,
} from "lucide-react";
import { Diagnostics } from "./Diagnostics";
import { RelayNotice } from "./RelayNotice";
import type { RelayConnectionState } from "../types";

type JoinViewProps = {
  nickname: string;
  code: string;
  relayUrl: string;
  joining: boolean;
  waiting: boolean;
  relayState: RelayConnectionState;
  relayMessage: string;
  relayLatencyMs?: number;
  embeddedRelay: boolean;
  onNicknameChange: (value: string) => void;
  onCodeChange: (value: string) => void;
  onSubmit: () => void;
  onBack: () => void;
  onRetryRelay: () => void;
};

export function JoinView({
  nickname,
  code,
  relayUrl,
  joining,
  waiting,
  relayState,
  relayMessage,
  relayLatencyMs,
  embeddedRelay,
  onNicknameChange,
  onCodeChange,
  onSubmit,
  onBack,
  onRetryRelay,
}: JoinViewProps) {
  return (
    <div className="screen screen--join">
      <button type="button" className="back-button" onClick={onBack}>
        <ArrowLeft size={18} />
        返回创建房间
      </button>

      <header className="screen-heading">
        <h1>加入朋友的世界</h1>
        <p>输入房主发给你的房间码，方桥会在本机创建安全连接。</p>
      </header>

      <div className="join-symbol" aria-hidden="true">
        <KeyRound size={31} />
      </div>

      <div className="join-form">
        <label className="field">
          <span>跨设备连接码</span>
          <input
            className="code-input"
            value={code}
            onChange={(event) =>
              onCodeChange(event.target.value.replace(/\s/g, "").slice(0, 240))
            }
            maxLength={240}
            autoFocus
            placeholder="ABCD-EFGH@192.168.1.23:8787"
          />
          <small className="field-hint">
            请粘贴房主复制的完整连接码；其中包含房间和中继地址。
          </small>
        </label>
        <label className="field">
          <span>你的昵称</span>
          <input
            value={nickname}
            onChange={(event) => onNicknameChange(event.target.value)}
            maxLength={32}
            placeholder="输入昵称"
          />
        </label>
      </div>

      <RelayNotice
        state={relayState}
        message={relayMessage}
        embedded={embeddedRelay}
        onRetry={onRetryRelay}
      />

      <button
        type="button"
        className="primary-button"
        onClick={onSubmit}
        disabled={
          code.trim().length < 5 ||
          !nickname.trim() ||
          joining ||
          (!code.includes("@") && relayState !== "online")
        }
      >
        {joining && <LoaderCircle className="is-spinning" size={20} />}
        {waiting ? "等待房主批准…" : joining ? "正在请求加入…" : "请求加入"}
      </button>

      <div className="privacy-note">
        <LockKeyhole size={17} />
        密钥只在双方设备间协商，中继节点无法读取游戏内容。
      </div>

      <Diagnostics
        relayUrl={relayUrl}
        relayState={relayState}
        relayLatencyMs={relayLatencyMs}
      />
    </div>
  );
}
