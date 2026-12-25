import { useCallback, useEffect, useState } from "react";
import { Outlet, useLocation, useNavigate } from "react-router-dom";
import { Sidebar } from "./Sidebar";
import { StatusBanner } from "./StatusBanner";
import { CommandPalette } from "./CommandPalette";
import { useApp } from "../context/AppContext";
import { useTranslation } from "react-i18next";
import { rememberWorkspace } from "../lib/lastWorkspace";
import { IS_MACOS } from "../lib/platform";
import { cn } from "../utils";

export function Layout() {
  const { t } = useTranslation();
  const { appError, refreshAppData } = useApp();
  const navigate = useNavigate();
  const { pathname } = useLocation();
  useEffect(() => rememberWorkspace(pathname), [pathname]);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const openPalette = useCallback(() => setPaletteOpen(true), []);

  // Cmd+, to open Settings
  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key === ",") {
        const target = e.target as HTMLElement;
        if (target.tagName === "INPUT" || target.tagName === "TEXTAREA" || target.isContentEditable) return;
        e.preventDefault();
        navigate("/settings");
      }
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "r") {
        const target = e.target as HTMLElement;
        if (target.tagName === "INPUT" || target.tagName === "TEXTAREA" || target.isContentEditable) return;
        e.preventDefault();
        refreshAppData();
      }
    };
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [navigate, refreshAppData]);

  return (
    <div className="relative flex h-full w-full overflow-hidden bg-background text-primary">
      {/* Reserve the drag region for macOS overlay window controls. */}
      {IS_MACOS && (
        <div
          data-tauri-drag-region
          className="absolute inset-x-0 top-0 z-50 h-[28px] cursor-default select-none border-b border-border-subtle bg-bg-secondary"
        />
      )}
      <Sidebar onSearch={openPalette} />
      <div className="relative flex min-w-[600px] flex-1 flex-col overflow-hidden">
        <div
          data-page
          className={cn("flex-1 overflow-y-auto px-5 pb-5 scrollbar-hide", IS_MACOS ? "pt-[calc(28px+20px)]" : "pt-5")}
        >
          <div className="mx-auto flex min-h-full max-w-[1200px] flex-col gap-4">
            {appError ? (
              <StatusBanner
                compact
                title={t("common.dataOutOfDate")}
                description={appError}
                actionLabel={t("common.retry")}
                onAction={refreshAppData}
                tone="danger"
              />
            ) : null}
            <Outlet />
          </div>
        </div>
      </div>
      <CommandPalette open={paletteOpen} onOpenChange={setPaletteOpen} />
    </div>
  );
}
