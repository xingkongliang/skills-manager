import { useEffect, useState } from "react";
import { AlertTriangle, History } from "lucide-react";
import { useTranslation } from "react-i18next";
import { getSkillLatestChange, type SkillLatestChange } from "../lib/tauri";
import { getErrorMessage } from "../lib/error";
import { DetailEmptyPaper } from "./DetailPaper";
import { SkillSourceDiffViewer } from "./SkillSourceDiffViewer";

type Loaded = { change: SkillLatestChange | null } | { error: unknown };

/** What the latest update of a skill changed. Mount it with a key that changes
 * when the skill does: it loads once. */
export function SkillLatestChangePanel({ skillId }: { skillId: string }) {
  const { t, i18n } = useTranslation();
  const [loaded, setLoaded] = useState<Loaded | null>(null);

  useEffect(() => {
    let current = true;
    getSkillLatestChange(skillId).then(
      (change) => { if (current) setLoaded({ change }); },
      (error: unknown) => { if (current) setLoaded({ error }); }
    );
    return () => { current = false; };
  }, [skillId]);

  if (!loaded) return <DetailEmptyPaper loading text={t("common.loading")} />;
  if ("error" in loaded) {
    const error = getErrorMessage(loaded.error, t("common.error"));
    return <DetailEmptyPaper icon={AlertTriangle} text={t("mySkills.latestChange.loadFailed", { error })} />;
  }
  const { change } = loaded;
  if (!change) return <DetailEmptyPaper icon={History} text={t("mySkills.latestChange.none")} />;

  const date = new Date(change.changed_at).toLocaleString(i18n.language);
  if (change.record_error !== null) {
    return (
      <DetailEmptyPaper
        icon={AlertTriangle}
        text={t("mySkills.latestChange.notRecorded", { date, error: change.record_error })}
      />
    );
  }

  return (
    <div className="space-y-3">
      <div className="flex flex-wrap items-center gap-x-3 text-[12px] text-muted">
        <span>{t("mySkills.latestChange.updatedAt", { date })}</span>
        {change.old_revision && change.new_revision && (
          <span className="font-mono" title={`${change.old_revision} → ${change.new_revision}`}>
            {change.old_revision.slice(0, 7)} → {change.new_revision.slice(0, 7)}
          </span>
        )}
      </div>
      {change.changed_since !== false && (
        <p className="text-[12px] text-muted">
          {t(change.changed_since ? "mySkills.latestChange.changedSince" : "mySkills.latestChange.libraryUnreadable")}
        </p>
      )}
      <SkillSourceDiffViewer
        entries={change.entries}
        truncated={change.truncated}
        truncatedHint={t("mySkills.latestChange.truncated", { count: change.entries.length })}
      />
    </div>
  );
}
