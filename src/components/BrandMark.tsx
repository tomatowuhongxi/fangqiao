type BrandMarkProps = {
  compact?: boolean;
};

export function BrandMark({ compact = false }: BrandMarkProps) {
  return (
    <div className={`brand ${compact ? "brand--compact" : ""}`}>
      <svg
        className="brand__mark"
        viewBox="0 0 48 48"
        aria-hidden="true"
        focusable="false"
      >
        <rect width="48" height="48" rx="11" fill="currentColor" opacity=".12" />
        <path d="M8 30h32M12 30V20m24 10V20" />
        <path className="brand__bridge" d="M12 24c6-8 18-8 24 0" />
        <circle className="brand__bridge-dot" cx="12" cy="24" r="2.5" />
        <circle className="brand__bridge-dot" cx="36" cy="24" r="2.5" />
      </svg>
      <span>方桥</span>
    </div>
  );
}

