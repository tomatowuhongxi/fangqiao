import {
  Clock3,
  Network,
  Settings,
  type LucideIcon,
} from "lucide-react";
import packageMetadata from "../../package.json";
import { BrandMark } from "./BrandMark";

export type NavigationPage = "connect" | "history" | "settings";

type AppShellProps = {
  page: NavigationPage;
  contentKey: string;
  onPageChange: (page: NavigationPage) => void;
  children: React.ReactNode;
  rail: React.ReactNode;
  availableUpdateVersion?: string;
};

const navigation: Array<{
  id: NavigationPage;
  label: string;
  icon: LucideIcon;
}> = [
  { id: "connect", label: "联机", icon: Network },
  { id: "history", label: "连接记录", icon: Clock3 },
  { id: "settings", label: "设置", icon: Settings },
];

export function AppShell({
  page,
  contentKey,
  onPageChange,
  children,
  rail,
  availableUpdateVersion,
}: AppShellProps) {
  return (
    <div className="app-shell">
      <aside className="sidebar">
        <BrandMark />
        <nav className="sidebar__nav" aria-label="主要导航">
          {navigation.map(({ id, label, icon: Icon }) => (
            <button
              type="button"
              key={id}
              className={`nav-item ${page === id ? "nav-item--active" : ""}`}
              onClick={() => onPageChange(id)}
              aria-current={page === id ? "page" : undefined}
            >
              <Icon size={21} strokeWidth={1.8} />
              <span>{label}</span>
            </button>
          ))}
        </nav>
        <div className="sidebar__motif" aria-hidden="true">
          <span />
          <span />
          <span />
          <span />
          <span />
          <span />
        </div>
        <button
          type="button"
          className={`sidebar__version ${
            availableUpdateVersion ? "sidebar__version--update" : ""
          }`}
          onClick={() => onPageChange("settings")}
        >
          {availableUpdateVersion
            ? `v${packageMetadata.version} → v${availableUpdateVersion}`
            : `v${packageMetadata.version} · 安全更新`}
        </button>
      </aside>

      <main className="workspace" key={`${page}:${contentKey}`}>
        {children}
      </main>
      <aside className="connection-rail">{rail}</aside>

      <footer className="legal-footer">
        <span className="legal-footer__shield" aria-hidden="true">
          ◇
        </span>
        非 Minecraft 官方产品，与 Mojang 或 Microsoft 无关联。
      </footer>
    </div>
  );
}
