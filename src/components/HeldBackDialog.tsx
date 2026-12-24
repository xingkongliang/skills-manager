import { useEffect } from "react";
import { AlertTriangle, Loader2, X } from "lucide-react";
import { useTranslation } from "react-i18next";

interface Props {
  /** Skills a batch update left alone. The dialog is open while there are any. */
  skills: { id: string; name: string }[];
  updatingId: string | null;
  /** A confirmation is open on top, so Escape belongs to that one. */
  covered: boolean;
  /** Starts this skill's update, which asks about the files involved. */
  onUpdate: (skillId: string) => void;
  onClose: () => void;
}

/** What a batch update left alone, all of it, each with the way to go on (#787). */
export function HeldBackDialog({ skills, updatingId, covered, onUpdate, onClose }: Props) {
  const { t } = useTranslation();
  const open = skills.length > 0;

  useEffect(() => {
    if (!open || covered) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [open, covered, onClose]);

  if (!open) return null;

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center">
      <div className="absolute inset-0 bg-black/70 backdrop-blur-sm" onClick={onClose} />
      <div className="relative flex max-h-[calc(85vh/var(--app-scale))] w-full max-w-[440px] flex-col rounded-xl border border-border bg-surface p-5 shadow-2xl">
        <div className="mb-4 flex items-center justify-between">
          <h2 className="flex items-center gap-2 text-[13px] font-semibold tabular-nums text-primary">
            <AlertTriangle className="h-4 w-4 text-amber-600 dark:text-amber-400" />
            {t("mySkills.heldBack.title", { count: skills.length })}
          </h2>
          <button
            onClick={onClose}
            aria-label={t("common.close")}
            className="rounded-md p-1 text-muted outline-none transition-colors hover:text-secondary"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <p className="mb-3 text-[13px] text-tertiary">{t("mySkills.heldBack.description")}</p>

        <ul className="min-h-0 divide-y divide-border-faint overflow-y-auto">
          {skills.map((skill) => (
            <li key={skill.id} className="flex items-center gap-3 py-2">
              <span className="min-w-0 flex-1 truncate text-[13px] text-secondary" title={skill.name}>
                {skill.name}
              </span>
              <button
                onClick={() => onUpdate(skill.id)}
                disabled={updatingId !== null}
                className="inline-flex shrink-0 items-center gap-1.5 rounded-lg border border-border-subtle bg-surface px-2.5 py-1 text-[13px] font-medium text-secondary transition-colors hover:bg-surface-hover disabled:cursor-not-allowed disabled:opacity-50"
              >
                {updatingId === skill.id && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
                {t("mySkills.heldBack.update")}
              </button>
            </li>
          ))}
        </ul>

        <div className="flex justify-end pt-5">
          <button
            onClick={onClose}
            className="rounded-lg px-3 py-1.5 text-[13px] font-medium text-tertiary outline-none transition-colors hover:bg-surface-hover hover:text-secondary"
          >
            {t("common.close")}
          </button>
        </div>
      </div>
    </div>
  );
}
