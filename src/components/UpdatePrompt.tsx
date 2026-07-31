import {
  BellRing,
  DownloadCloud,
  LoaderCircle,
  Settings,
  ShieldCheck,
} from "lucide-react";
import type {
  AppUpdateInfo,
  AppUpdateProgress,
  AppUpdateState,
} from "../types";

type UpdatePromptProps = {
  state: AppUpdateState;
  info?: AppUpdateInfo;
  progress?: AppUpdateProgress;
  canInstall: boolean;
  onInstall: () => void;
  onOpenSettings: () => void;
};

export function UpdatePrompt({
  state,
  info,
  progress,
  canInstall,
  onInstall,
  onOpenSettings,
}: UpdatePromptProps) {
  if (
    state !== "available" &&
    state !== "downloading" &&
    state !== "restarting"
  ) {
    return null;
  }

  const busy = state === "downloading" || state === "restarting";
  const latestVersion = info?.latestVersion || "新版";

  return (
    <section className="update-prompt" role="status" aria-live="polite">
      <span className="update-prompt__icon">
        {busy ? (
          <LoaderCircle size={21} className="is-spinning" />
        ) : (
          <BellRing size={21} />
        )}
      </span>
      <div className="update-prompt__copy">
        <strong>
          {state === "available" &&
            `发现方桥 v${latestVersion}，请和朋友保持版本一致`}
          {state === "downloading" &&
            `正在下载方桥 v${latestVersion} 安全更新`}
          {state === "restarting" && "更新已安装，正在重新启动方桥"}
        </strong>
        <p>
          {state === "available"
            ? info?.notes ||
              "建议联机前完成更新，避免双方协议或连接行为不一致。"
            : state === "downloading"
              ? `已下载 ${progress?.percent ?? 0}% · 完成后会验证签名并自动重启`
              : "重启完成后即可使用新版本联机。"}
        </p>
      </div>
      <div className="update-prompt__actions">
        {state === "available" && (
          <button
            type="button"
            className="update-prompt__install"
            disabled={!canInstall}
            onClick={onInstall}
          >
            <DownloadCloud size={16} />
            {canInstall ? "立即更新" : "结束联机后更新"}
          </button>
        )}
        <button
          type="button"
          className="update-prompt__details"
          onClick={onOpenSettings}
        >
          {state === "available" ? (
            <Settings size={15} />
          ) : (
            <ShieldCheck size={15} />
          )}
          {state === "available" ? "查看详情" : "更新详情"}
        </button>
      </div>
    </section>
  );
}
