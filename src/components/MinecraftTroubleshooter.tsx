import {
  AlertTriangle,
  FileSearch,
  Info,
  LoaderCircle,
  ShieldCheck,
  Wrench,
} from "lucide-react";
import type { MinecraftDiagnosis } from "../types";

type MinecraftTroubleshooterProps = {
  diagnosis?: MinecraftDiagnosis;
  analyzing: boolean;
  onAnalyze: () => void;
};

export function MinecraftTroubleshooter({
  diagnosis,
  analyzing,
  onAnalyze,
}: MinecraftTroubleshooterProps) {
  const status = diagnosis?.status || "info";
  const StatusIcon =
    status === "error"
      ? AlertTriangle
      : status === "warning"
        ? Info
        : ShieldCheck;

  return (
    <section
      className={`minecraft-diagnosis minecraft-diagnosis--${status}`}
      aria-live="polite"
    >
      <header>
        <span className="minecraft-diagnosis__icon">
          <StatusIcon size={21} />
        </span>
        <span>
          <small>Minecraft 兼容性检查</small>
          <strong>{diagnosis?.title || "Forge / 模组服连接保护"}</strong>
        </span>
        {diagnosis && (
          <em>{diagnosis.status === "error" ? "需要修复" : "诊断结果"}</em>
        )}
      </header>

      <p>
        {diagnosis?.summary ||
          "如果使用 Forge 或整合包，朋友必须运行与房主相同的 Minecraft、加载器、mods 和配置。"}
      </p>

      {diagnosis && (
        <>
          <div className="minecraft-diagnosis__action">
            <Wrench size={17} />
            <span>
              <small>建议操作</small>
              <strong>{diagnosis.action}</strong>
            </span>
          </div>
          <div className="minecraft-diagnosis__meta">
            <span>实例：{diagnosis.instanceName}</span>
            {diagnosis.environment && <span>{diagnosis.environment}</span>}
            {diagnosis.evidence && <code>{diagnosis.evidence}</code>}
          </div>
        </>
      )}

      <button
        type="button"
        className="minecraft-diagnosis__button"
        onClick={onAnalyze}
        disabled={analyzing}
      >
        {analyzing ? (
          <LoaderCircle size={17} className="is-spinning" />
        ) : (
          <FileSearch size={17} />
        )}
        {analyzing ? "正在分析…" : "分析最近一次 Minecraft 日志"}
      </button>
    </section>
  );
}
