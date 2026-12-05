import { BookOpen, FolderTree, Globe, Layers3, Map, RefreshCw, Settings2, Sparkles, X } from "lucide-react";
import { useTranslation } from "react-i18next";
import { useApp } from "../context/AppContext";

const GUIDE_ICONS = [Map, Layers3, BookOpen, Sparkles, Globe, FolderTree, RefreshCw, Settings2];

export function HelpDialog() {
  const { t } = useTranslation();
  const { helpOpen, closeHelp } = useApp();

  if (!helpOpen) return null;

  return (
    <div className="fixed inset-0 z-[60] flex items-center justify-center bg-black/40 px-6 dark:bg-black/70">
      <div className="absolute inset-0" onClick={closeHelp} />
      <div className="relative w-full max-w-[640px] overflow-hidden rounded-xl border border-border bg-surface shadow-overlay">
        <div className="border-b border-border-subtle px-6 py-5">
          <div className="flex items-start justify-between gap-4">
            <div>
              <p className="text-[13px] font-medium text-muted">
                {t("help.eyebrow")}
              </p>
              <h2 className="mt-1 text-[20px] font-medium leading-[26px] tracking-[-0.02em] text-primary">{t("help.title")}</h2>
              <p className="mt-1 text-[13px] text-muted">{t("help.description")}</p>
            </div>
            <button
              type="button"
              onClick={closeHelp}
              className="rounded-lg p-2 text-muted transition-colors hover:bg-surface-hover hover:text-primary"
            >
              <X className="h-4 w-4" />
            </button>
          </div>
        </div>

        <div className="max-h-[min(72vh,720px)] divide-y divide-border-subtle overflow-y-auto px-6">
          {(["workflows", "presets", "install", "sync", "global", "projects", "backup", "settings"] as const).map((key, index) => {
            const Icon = GUIDE_ICONS[index];
            return (
              <div
                key={key}
                className="flex items-start gap-3 py-4"
              >
                <div className="flex h-5 shrink-0 items-center text-muted">
                  <Icon className="h-4 w-4" />
                </div>
                <div>
                  <h3 className="text-[14px] font-medium text-primary">{t(`help.items.${key}.title`)}</h3>
                  <p className="mt-1 text-[13px] leading-5 text-muted">{t(`help.items.${key}.description`)}</p>
                </div>
              </div>
            );
          })}
        </div>
      </div>
    </div>
  );
}
