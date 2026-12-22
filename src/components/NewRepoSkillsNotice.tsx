import { useEffect, useState } from "react";
import { PackagePlus, X } from "lucide-react";
import { useTranslation } from "react-i18next";
import { useNavigate } from "react-router-dom";
import { toast } from "sonner";
import { getErrorMessage } from "../lib/error";
import { gitRepoLabel } from "../lib/skillSource";
import * as api from "../lib/tauri";

/**
 * Skills that repositories in the library have added since (#349). Nothing is
 * installed from here: the button opens the repository's preview with the new
 * ones ticked. `library` is only what makes it ask again.
 */
export function NewRepoSkillsNotice({ library }: { library: unknown }) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const [repos, setRepos] = useState<api.NewRepoSkills[]>([]);

  useEffect(() => {
    let stale = false;
    api
      .getNewRepoSkills()
      .then((next) => {
        if (!stale) setRepos(next);
      })
      .catch((error) => console.warn("Cannot read new repository skills:", error));
    return () => {
      stale = true;
    };
  }, [library]);

  const dismiss = async (repo: api.NewRepoSkills) => {
    try {
      await api.dismissNewRepoSkills(repo);
      setRepos((prev) => prev.filter(({ url }) => url !== repo.url));
    } catch (error: unknown) {
      toast.error(getErrorMessage(error, t("common.error")));
    }
  };

  if (repos.length === 0) return null;
  return (
    <div className="app-panel max-h-40 shrink-0 divide-y divide-border-faint overflow-y-auto">
      {repos.map(({ url, paths }) => {
        const message = t("mySkills.newRepoSkills.message", {
          repo: gitRepoLabel(url),
          count: paths.length,
          names: paths.map((path) => path.split("/").pop()).join(", "),
        });
        return (
          <div key={url} className="flex items-center gap-3 px-3.5 py-2">
            <PackagePlus className="h-4 w-4 shrink-0 text-accent" />
            <span className="min-w-0 flex-1 truncate text-[13px] text-secondary" title={message}>
              {message}
            </span>
            <button
              type="button"
              className="app-button-secondary shrink-0 px-3 py-1.5"
              onClick={() =>
                navigate("/install?tab=git", { state: { gitPreview: { url, paths } } })
              }
            >
              {t("mySkills.newRepoSkills.choose")}
            </button>
            <button
              type="button"
              className="shrink-0 rounded-md p-1 text-muted transition-colors hover:text-secondary"
              aria-label={t("mySkills.newRepoSkills.dismiss")}
              title={t("mySkills.newRepoSkills.dismiss")}
              onClick={() => dismiss({ url, paths })}
            >
              <X className="h-4 w-4" />
            </button>
          </div>
        );
      })}
    </div>
  );
}
