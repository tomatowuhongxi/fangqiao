import {
  AlertCircle,
  CheckCircle2,
  DownloadCloud,
  FolderInput,
  RefreshCw,
  RotateCcw,
  ShieldCheck,
} from "lucide-react";
import type {
  AppUpdateEnvironment,
  AppUpdateInfo,
  AppUpdateProgress,
  AppUpdateState,
} from "../types";

type UpdatePanelProps = {
  state: AppUpdateState;
  info?: AppUpdateInfo;
  environment?: AppUpdateEnvironment;
  progress?: AppUpdateProgress;
  message?: string;
  canInstall: boolean;
  onCheck: () => void;
  onInstall: () => void;
  onRestart: () => void;
};

const formatMegabytes = (bytes: number) => `${(bytes / 1_000_000).toFixed(1)} MB`;

export function UpdatePanel({
  state,
  info,
  environment,
  progress,
  message,
  canInstall,
  onCheck,
  onInstall,
  onRestart,
}: UpdatePanelProps) {
  const checking = state === "checking";
  const downloading = state === "downloading";
  const processing = state === "verifying" || state === "installing";
  const busy =
    checking ||
    downloading ||
    processing ||
    state === "relocating" ||
    state === "restarting";
  const percent = progress?.percent ?? 0;
  const requiresRelocation = environment?.requiresRelocation === true;

  return (
    <section className="settings-section update-panel">
      <div className="settings-section__heading">
        <span>
          <RefreshCw
            size={20}
            className={busy ? "is-spinning" : undefined}
          />
        </span>
        <div>
          <h2>应用更新</h2>
          <p>自动从方桥发布源获取签名更新，安装前会验证文件完整性。</p>
        </div>
      </div>

      <div className={`update-status update-status--${state}`}>
        {state === "available" ? (
          <DownloadCloud size={21} />
        ) : state === "error" ? (
          <AlertCircle size={21} />
        ) : (
          <CheckCircle2 size={21} />
        )}
        <div>
          <strong>
            {state === "checking" && "正在检查新版本…"}
            {state === "relocation-required" &&
              "需要先安装到应用程序文件夹"}
            {state === "available" &&
              `发现方桥 v${info?.latestVersion || "新版"}`}
            {state === "latest" &&
              `当前已是最新版本 v${info?.currentVersion || "0.3.0"}`}
            {state === "downloading" && "正在下载安全更新…"}
            {state === "verifying" && "正在验证更新签名…"}
            {state === "installing" && "正在安装新版方桥…"}
            {state === "relocating" && "正在安装到应用程序文件夹…"}
            {state === "restarting" && "更新已安装，正在重新启动方桥…"}
            {state === "restart-required" && "更新已安装，需要重新启动"}
            {state === "error" && "更新未完成"}
          </strong>
          {state === "available" && info?.notes && !requiresRelocation ? (
            <p>{info.notes}</p>
          ) : (
            <p>{message || "更新服务会在方桥启动后自动检查一次。"}</p>
          )}
        </div>
      </div>

      {(downloading || processing) && (
        <div className="update-progress" aria-label="更新下载进度">
          <span>
            <i style={{ width: `${percent}%` }} />
          </span>
          <small>
            {state === "verifying"
              ? "下载完成 · 正在校验签名"
              : state === "installing"
                ? "签名有效 · 正在替换应用文件"
                : `${
                    progress?.totalBytes
                      ? `${formatMegabytes(progress.downloadedBytes)} / ${formatMegabytes(progress.totalBytes)}`
                      : `${formatMegabytes(progress?.downloadedBytes || 0)} 已下载`
                  }${progress?.percent !== undefined ? ` · ${progress.percent}%` : ""}`}
          </small>
        </div>
      )}

      <div className="update-actions">
        <button
          type="button"
          className="settings-secondary"
          disabled={busy}
          onClick={onCheck}
        >
          <RefreshCw size={15} />
          重新检查
        </button>
        {(state === "available" || state === "relocation-required") && (
          <button
            type="button"
            className="settings-save update-install"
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
                ? "安装到应用程序并继续"
                : "下载并重启升级"
              : "请先结束当前房间"}
          </button>
        )}
        {state === "restart-required" && (
          <button
            type="button"
            className="settings-save update-install"
            onClick={onRestart}
          >
            <RotateCcw size={16} />
            立即重新启动
          </button>
        )}
      </div>

      <div className="update-trust">
        <ShieldCheck size={15} />
        <span>
          更新包必须通过方桥内置公钥校验；签名不一致时应用会拒绝安装。
        </span>
      </div>
    </section>
  );
}
