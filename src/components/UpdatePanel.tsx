import {
  AlertCircle,
  CheckCircle2,
  DownloadCloud,
  RefreshCw,
  ShieldCheck,
} from "lucide-react";
import type {
  AppUpdateInfo,
  AppUpdateProgress,
  AppUpdateState,
} from "../types";

type UpdatePanelProps = {
  state: AppUpdateState;
  info?: AppUpdateInfo;
  progress?: AppUpdateProgress;
  message?: string;
  canInstall: boolean;
  onCheck: () => void;
  onInstall: () => void;
};

const formatMegabytes = (bytes: number) => `${(bytes / 1_000_000).toFixed(1)} MB`;

export function UpdatePanel({
  state,
  info,
  progress,
  message,
  canInstall,
  onCheck,
  onInstall,
}: UpdatePanelProps) {
  const checking = state === "checking";
  const downloading = state === "downloading";
  const busy = checking || downloading || state === "restarting";
  const percent = progress?.percent ?? 0;

  return (
    <section className="settings-section update-panel">
      <div className="settings-section__heading">
        <span>
          <RefreshCw
            size={20}
            className={checking || downloading ? "is-spinning" : undefined}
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
            {state === "available" &&
              `发现方桥 v${info?.latestVersion || "新版"}`}
            {state === "latest" &&
              `当前已是最新版本 v${info?.currentVersion || "0.3.0"}`}
            {state === "downloading" && "正在安全下载并安装更新…"}
            {state === "restarting" && "更新已安装，正在重新启动方桥…"}
            {state === "error" && "暂时无法检查更新"}
          </strong>
          {state === "available" && info?.notes ? (
            <p>{info.notes}</p>
          ) : (
            <p>{message || "更新服务会在方桥启动后自动检查一次。"}</p>
          )}
        </div>
      </div>

      {downloading && (
        <div className="update-progress" aria-label="更新下载进度">
          <span>
            <i style={{ width: `${percent}%` }} />
          </span>
          <small>
            {progress?.totalBytes
              ? `${formatMegabytes(progress.downloadedBytes)} / ${formatMegabytes(progress.totalBytes)}`
              : `${formatMegabytes(progress?.downloadedBytes || 0)} 已下载`}
            {progress?.percent !== undefined ? ` · ${progress.percent}%` : ""}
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
        {state === "available" && (
          <button
            type="button"
            className="settings-save update-install"
            disabled={!canInstall}
            onClick={onInstall}
          >
            <DownloadCloud size={16} />
            {canInstall ? "下载并重启升级" : "请先结束当前房间"}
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
