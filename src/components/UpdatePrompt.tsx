import {
  BellRing,
  DownloadCloud,
  FolderInput,
  LoaderCircle,
  RotateCcw,
  Settings,
  ShieldCheck,
} from "lucide-react";
import type {
  AppUpdateEnvironment,
  AppUpdateInfo,
  AppUpdateProgress,
  AppUpdateState,
} from "../types";

type UpdatePromptProps = {
  state: AppUpdateState;
  info?: AppUpdateInfo;
  environment?: AppUpdateEnvironment;
  progress?: AppUpdateProgress;
  canInstall: boolean;
  onInstall: () => void;
  onRestart: () => void;
  onOpenSettings: () => void;
};

export function UpdatePrompt({
  state,
  info,
  environment,
  progress,
  canInstall,
  onInstall,
  onRestart,
  onOpenSettings,
}: UpdatePromptProps) {
  if (
    state !== "relocation-required" &&
    state !== "available" &&
    state !== "downloading" &&
    state !== "verifying" &&
    state !== "installing" &&
    state !== "relocating" &&
    state !== "restarting" &&
    state !== "restart-required"
  ) {
    return null;
  }

  const busy =
    state === "downloading" ||
    state === "verifying" ||
    state === "installing" ||
    state === "relocating" ||
    state === "restarting";
  const latestVersion = info?.latestVersion || "新版";
  const requiresRelocation = environment?.requiresRelocation === true;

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
          {(state === "available" || state === "relocation-required") &&
            (requiresRelocation
              ? "需要先把方桥安装到应用程序文件夹"
              : `发现方桥 v${latestVersion}，请和朋友保持版本一致`)}
          {state === "downloading" &&
            `正在下载方桥 v${latestVersion} 安全更新`}
          {state === "verifying" && "下载完成，正在验证更新签名"}
          {state === "installing" && "签名有效，正在安装新版方桥"}
          {state === "relocating" && "正在移出 macOS 只读安全隔离位置"}
          {state === "restarting" && "更新已安装，正在重新启动方桥"}
          {state === "restart-required" && "新版已安装，请重新启动方桥"}
        </strong>
        <p>
          {state === "available" || state === "relocation-required"
            ? requiresRelocation
              ? environment?.reason
              : info?.notes ||
                "建议联机前完成更新，避免双方协议或连接行为不一致。"
            : state === "downloading"
              ? `已下载 ${progress?.percent ?? 0}% · 完成后会验证签名并自动重启`
              : state === "verifying"
                ? "更新包已完整下载，正在确认它由方桥签名。"
                : state === "installing"
                  ? "正在替换应用文件，请不要强制退出。"
                  : state === "relocating"
                    ? "完成后方桥会从用户应用程序文件夹重新打开。"
                    : state === "restart-required"
                      ? "点击重新启动即可进入新版本。"
                      : "重启完成后即可使用新版本联机。"}
        </p>
      </div>
      <div className="update-prompt__actions">
        {(state === "available" || state === "relocation-required") && (
          <button
            type="button"
            className="update-prompt__install"
            disabled={!canInstall}
            onClick={onInstall}
          >
            {requiresRelocation ? (
              <FolderInput size={16} />
            ) : (
              <DownloadCloud size={16} />
            )}
            {canInstall
              ? requiresRelocation
                ? "安装并继续"
                : "立即更新"
              : "结束联机后更新"}
          </button>
        )}
        {state === "restart-required" && (
          <button
            type="button"
            className="update-prompt__install"
            onClick={onRestart}
          >
            <RotateCcw size={16} />
            重新启动
          </button>
        )}
        <button
          type="button"
          className="update-prompt__details"
          onClick={onOpenSettings}
        >
          {state === "available" || state === "relocation-required" ? (
            <Settings size={15} />
          ) : (
            <ShieldCheck size={15} />
          )}
          {state === "available" || state === "relocation-required"
            ? "查看详情"
            : "更新详情"}
        </button>
      </div>
    </section>
  );
}
