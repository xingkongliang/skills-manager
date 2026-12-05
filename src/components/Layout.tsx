import { useEffect, useId } from "react";
import { Outlet, useNavigate } from "react-router-dom";
import { Sidebar } from "./Sidebar";
import { SidebarResizeHandle } from "./SidebarResizeHandle";
import { StatusBanner } from "./StatusBanner";
import { CommandPalette } from "./CommandPalette";
import { useApp } from "../context/AppContext";
import { DEFAULT_APP_SIDEBAR_WIDTH, SidebarWidthContext } from "../context/SidebarWidthContext";
import { useTranslation } from "react-i18next";
import { useDragWindow } from "../hooks/useDragWindow";
import { useSidebarWidth, useWindowWidth } from "../hooks/useSidebarWidth";
import { IS_MACOS } from "../lib/platform";
import { cn } from "../utils";

export function Layout() {
  const { t } = useTranslation();
  const { appError, refreshAppData } = useApp();
  const onDrag = useDragWindow();
  const navigate = useNavigate();
  const sidebarId = useId();
  const windowWidth = useWindowWidth();
  const [preferredWidth, setWidth, saveWidth] = useSidebarWidth("app", DEFAULT_APP_SIDEBAR_WIDTH);
  const minWidth = 176;
  const maxWidth = Math.max(minWidth, Math.min(440, windowWidth - 720));
  const sidebarWidth = Math.min(maxWidth, Math.max(minWidth, preferredWidth));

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
          onMouseDown={onDrag}
          className="absolute inset-x-0 top-0 z-50 h-[28px] border-b border-border-subtle bg-bg-secondary"
        />
      )}
      <Sidebar id={sidebarId} width={sidebarWidth} />
      <SidebarResizeHandle
        label={t("sidebar.resizeApp")}
        controls={sidebarId}
        edge="right"
        width={sidebarWidth}
        minWidth={minWidth}
        maxWidth={maxWidth}
        defaultWidth={DEFAULT_APP_SIDEBAR_WIDTH}
        onResize={setWidth}
        onCommit={saveWidth}
        style={{ left: sidebarWidth }}
        className={cn("right-auto z-[41] -translate-x-1/2", IS_MACOS && "top-[28px]")}
      />
      <SidebarWidthContext.Provider value={sidebarWidth}>
        <div className="relative flex min-w-[600px] flex-1 flex-col overflow-hidden">
          <div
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
      </SidebarWidthContext.Provider>
      <CommandPalette />
    </div>
  );
}
