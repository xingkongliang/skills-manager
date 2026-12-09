import { useId, useState } from "react";
import { useTranslation } from "react-i18next";
import { getErrorMessage } from "../lib/error";
import type { ManagedSkill } from "../lib/tauri";

interface Props {
  skill: ManagedSkill;
  onClose: () => void;
  onSave: (description: string | null) => Promise<void>;
}

export function SkillDescriptionDialog({ skill, onClose, onSave }: Props) {
  const { t } = useTranslation();
  const titleId = useId();
  const [text, setText] = useState(skill.custom_description ?? "");
  const [saving, setSaving] = useState(false);
  const [errorMessage, setErrorMessage] = useState("");
  const description = text.trim();

  const save = async (value: string | null) => {
    setSaving(true);
    setErrorMessage("");
    try {
      await onSave(value);
      onClose();
    } catch (error) {
      setErrorMessage(getErrorMessage(error, t("common.error")));
    } finally {
      setSaving(false);
    }
  };

  const secondaryButton = "rounded-lg px-3 py-1.5 text-[13px] font-medium hover:bg-surface-hover disabled:opacity-50";

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center">
      <div className="absolute inset-0 bg-black/70 backdrop-blur-sm" onClick={() => { if (!saving) onClose(); }} />
      <form
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        className="relative w-full max-w-sm rounded-xl border border-border bg-surface p-5 text-primary shadow-2xl"
        onKeyDown={(event) => {
          if (event.key === "Escape") {
            event.stopPropagation();
            if (!saving) onClose();
          }
          if (event.key === "Tab") {
            const controls = event.currentTarget.querySelectorAll<HTMLElement>("textarea:enabled, button:enabled");
            const from = controls[event.shiftKey ? 0 : controls.length - 1];
            const to = controls[event.shiftKey ? controls.length - 1 : 0];
            if (event.target === from) {
              event.preventDefault();
              to?.focus();
            }
          }
        }}
        onSubmit={(event) => {
          event.preventDefault();
          if (!saving && description && description !== skill.custom_description) {
            void save(description);
          }
        }}
      >
        <h2 id={titleId} className="mb-1 text-[13px] font-semibold">{t("mySkills.editCustomDescription")}</h2>
        <p className="mb-3 break-words text-[13px] text-muted">{skill.name}</p>
        <textarea
          aria-labelledby={titleId}
          value={text}
          onChange={(event) => setText(event.target.value)}
          placeholder={skill.description ?? undefined}
          disabled={saving}
          rows={4}
          autoFocus
          className="w-full rounded-lg border border-border-subtle bg-background px-3 py-2 text-[13px] text-secondary placeholder-faint focus:border-border focus:outline-none"
        />
        {errorMessage && <p role="alert" className="mt-2 break-words text-[13px] text-red-500">{errorMessage}</p>}
        <div className="mt-3 flex flex-wrap justify-end gap-2">
          {skill.custom_description && (
            <button type="button" onClick={() => void save(null)} disabled={saving} className={secondaryButton + " mr-auto text-red-500"}>
              {t("mySkills.deleteCustomDescription")}
            </button>
          )}
          <button type="button" onClick={onClose} disabled={saving} className={secondaryButton + " text-tertiary"}>
            {t("common.cancel")}
          </button>
          <button
            type="submit"
            disabled={saving || !description || description === skill.custom_description}
            className="rounded-lg border border-accent-border bg-accent-dark px-3 py-1.5 text-[13px] font-medium text-white hover:bg-accent disabled:opacity-50"
          >
            {saving ? t("common.loading") : t("common.save")}
          </button>
        </div>
      </form>
    </div>
  );
}
