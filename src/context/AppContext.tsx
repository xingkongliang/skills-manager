/* eslint-disable react-refresh/only-export-components */
import { createContext, useContext, useState, useEffect, useCallback, useMemo, useRef, type Dispatch, type ReactNode, type SetStateAction } from "react";
import { listen } from "@tauri-apps/api/event";
import type { AppUpdateInfo, ManagedSkill, Project, Preset, ToolInfo } from "../lib/tauri";
import * as api from "../lib/tauri";
import i18n from "../i18n";
import { warnKeptCopies } from "../lib/keptCopies";
import { singleFlight } from "../lib/singleFlight";
import { applyTextSize } from "../lib/textScale";
import { forgetSessionState, LIBRARY_FILTERS } from "../hooks/useSessionState";
import { toast } from "sonner";

interface HeldBack {
  ids: string[];
  /** The preset page the batch was started on, which lists them; null is the library. */
  presetId: string | null;
}

interface AppState {
  presets: Preset[];
  tools: ToolInfo[];
  managedSkills: ManagedSkill[];
  projects: Project[];
  loading: boolean;
  appError: string | null;
  helpOpen: boolean;
  detailSkillId: string | null;
  /** Result of the last app-version check. Notification only: installing an
   *  update is always started by the user from Settings. */
  appUpdate: AppUpdateInfo | null;
  refreshAppUpdate: () => Promise<AppUpdateInfo>;
  /** Skills a batch update left alone, while the user is going through them. */
  heldBack: HeldBack;
  setHeldBack: Dispatch<SetStateAction<HeldBack>>;
  /** Installed skills the user is choosing agents for; empty is nobody asked. */
  skillsToDeploy: string[];
  setSkillsToDeploy: Dispatch<SetStateAction<string[]>>;
  refreshAppData: () => Promise<void>;
  refreshPresets: () => Promise<void>;
  refreshTools: () => Promise<void>;
  refreshManagedSkills: () => Promise<void>;
  refreshProjects: () => Promise<void>;
  applyPresetToDefault: (id: string) => Promise<void>;
  openHelp: () => void;
  closeHelp: () => void;
  openSkillDetailById: (skillId: string) => void;
  closeSkillDetail: () => void;
}

const AppContext = createContext<AppState | null>(null);

export function AppProvider({ children }: { children: ReactNode }) {
  const SKILL_UPDATE_TOAST_ID = "skill-update-available";
  const APP_UPDATE_TOAST_ID = "app-update-available";
  const AUTO_UPDATED_TOAST_ID = "skill-auto-updated";
  const AUTO_UPDATE_HELD_BACK_TOAST_ID = "skill-auto-update-held-back";
  const AUTO_UPDATE_FAILED_TOAST_ID = "skill-auto-update-failed";
  const [presets, setPresets] = useState<Preset[]>([]);
  const [tools, setTools] = useState<ToolInfo[]>([]);
  const [managedSkills, setManagedSkills] = useState<ManagedSkill[]>([]);
  const [projects, setProjects] = useState<Project[]>([]);
  const [loading, setLoading] = useState(true);
  // What failed to load, by its text key. Each load clears only itself: they run
  // side by side, and one that works says nothing about the others.
  const [failedLoads, setFailedLoads] = useState<string[]>([]);
  const appError = failedLoads.length > 0
    ? i18n.t("common.loadFailed", { item: failedLoads.map((key) => i18n.t(key)).join(", ") })
    : null;
  const [helpOpen, setHelpOpen] = useState(false);
  const [detailSkillId, setDetailSkillId] = useState<string | null>(null);
  const [appUpdate, setAppUpdate] = useState<AppUpdateInfo | null>(null);
  const [heldBack, setHeldBack] = useState<HeldBack>({ ids: [], presetId: null });
  const [skillsToDeploy, setSkillsToDeploy] = useState<string[]>([]);
  const skillUpdateCheckedRef = useRef(false);
  const appUpdateCheckedRef = useRef(false);
  const lastUpdateNotificationRef = useRef<string | null>(null);

  const noteLoad = useCallback((key: string, ok: boolean) => {
    setFailedLoads((failed) => {
      if (failed.includes(key) !== ok) return failed;
      return ok ? failed.filter((other) => other !== key) : [...failed, key];
    });
  }, []);

  const refreshPresets = useMemo(() => singleFlight(async () => {
    try {
      setPresets(await api.getPresets());
      noteLoad("common.presets", true);
    } catch (e) {
      console.error("Failed to load presets:", e);
      noteLoad("common.presets", false);
    }
  }), [noteLoad]);

  const refreshTools = useMemo(() => singleFlight(async () => {
    try {
      const t = await api.getToolStatus();
      setTools(t);
      noteLoad("common.agents", true);
    } catch (e) {
      console.error("Failed to load tools:", e);
      noteLoad("common.agents", false);
    }
  }), [noteLoad]);

  const refreshProjects = useMemo(() => singleFlight(async () => {
    try {
      const p = await api.getProjects();
      setProjects(p);
    } catch (e) {
      console.error("Failed to load projects:", e);
    }
  }), []);

  const loadSkills = useMemo(() => singleFlight(async () => {
    try {
      const skills = await api.getManagedSkills();
      setManagedSkills(skills);
      noteLoad("common.skills", true);
    } catch (e) {
      console.error("Failed to load managed skills:", e);
      noteLoad("common.skills", false);
    }
  }), [noteLoad]);

  const refreshManagedSkills = useCallback(async () => {
    await loadSkills();
    // Managed skill changes affect project sync health badges
    refreshProjects();
  }, [loadSkills, refreshProjects]);

  const refreshAppData = useCallback(async () => {
    setLoading(true);
    await Promise.all([refreshPresets(), refreshTools(), loadSkills(), refreshProjects()]);
    setLoading(false);
  }, [loadSkills, refreshProjects, refreshPresets, refreshTools]);

  const handleApplyPresetToDefault = useCallback(
    async (id: string) => {
      await api.applyPresetToDefault(id);
      await Promise.all([refreshPresets(), refreshManagedSkills()]);
    },
    [refreshManagedSkills, refreshPresets]
  );

  useEffect(() => {
    async function init() {
      // Both events log performance.now() (ms since timeOrigin) so the
      // reader can compute duration as done - start. Keeping the unit
      // identical to the other frontend startup marks avoids ambiguity in
      // the log file (see codex review note on #153).
      api.logStartupEvent("refresh_app_data_start", performance.now()).catch(() => {});
      await refreshAppData();
      api.logStartupEvent("refresh_app_data_done", performance.now()).catch(() => {});
      // Apply saved text size on startup
      const savedSize = await api.getSettings("text_size").catch(() => null);
      if (savedSize) {
        applyTextSize(savedSize);
      }
    }
    init();
  }, [refreshAppData]);

  useEffect(() => {
    const unlistenPromise = listen("tray-open-updates", () => {
      setDetailSkillId(null);
      forgetSessionState(LIBRARY_FILTERS);
      if (!window.location.pathname.endsWith("/my-skills")) {
        window.history.pushState(null, "", "/my-skills");
        window.dispatchEvent(new PopStateEvent("popstate"));
      }
    });

    return () => {
      unlistenPromise
        .then((unlisten) => unlisten())
        .catch((error) => {
          console.error("Failed to unlisten tray-open-updates:", error);
        });
    };
  }, []);

  useEffect(() => {
    let refreshTimer: ReturnType<typeof setTimeout> | null = null;

    const unlistenPromise = listen("app-files-changed", () => {
      if (refreshTimer) {
        clearTimeout(refreshTimer);
      }
      refreshTimer = setTimeout(() => {
        refreshAppData().catch((error) => {
          console.error("Failed to refresh after filesystem change:", error);
        });
      }, 500);
    });

    return () => {
      if (refreshTimer) {
        clearTimeout(refreshTimer);
      }
      unlistenPromise
        .then((unlisten) => unlisten())
        .catch((error) => {
          console.error("Failed to unlisten app-files-changed:", error);
        });
    };
  }, [refreshAppData]);

  const openLibrary = useCallback(() => {
    setDetailSkillId(null);
    forgetSessionState(LIBRARY_FILTERS);
    if (!window.location.pathname.endsWith("/my-skills")) {
      window.history.pushState(null, "", "/my-skills");
      window.dispatchEvent(new PopStateEvent("popstate"));
    }
  }, []);

  const notifyUpdatableSkills = useCallback((skills: ManagedSkill[]) => {
    const updatable = skills
      .filter((s) => s.update_status === "update_available")
      .sort((a, b) => a.id.localeCompare(b.id));

    if (updatable.length === 0) {
      lastUpdateNotificationRef.current = null;
      toast.dismiss(SKILL_UPDATE_TOAST_ID);
      return;
    }

    const notificationSignature = updatable.map((skill) => skill.id).join("|");
    if (lastUpdateNotificationRef.current === notificationSignature) {
      return;
    }

    lastUpdateNotificationRef.current = notificationSignature;
    toast.info(
      i18n.t("mySkills.updateNotification", { count: updatable.length }),
      {
        id: SKILL_UPDATE_TOAST_ID,
        duration: 8000,
        action: {
          label: i18n.t("mySkills.viewUpdates"),
          onClick: openLibrary,
        },
      }
    );
  }, [openLibrary]);

  const refreshAppUpdate = useCallback(async () => {
    const info = await api.checkAppUpdate();
    setAppUpdate(info);
    return info;
  }, []);

  // Check for a newer app version on startup. This only ever *notifies* — the
  // download and install stay behind the button in Settings, so the user
  // decides whether to take an update. Deliberately unlike the skill
  // auto-update above, which has an opt-in "apply automatically" setting.
  //
  // Failures are logged, never toasted: this runs unprompted on every launch,
  // and users who cannot reach GitHub would otherwise get an error every time
  // they open the app.
  //
  // The ref makes it once per process, not once per `loading` edge:
  // `refreshAppData` flips `loading` on every call, and a file-change event or
  // a manual reload would otherwise re-hit the GitHub API and re-raise the
  // toast. An in-flight guard would not be enough — it only blocks overlap.
  //
  // Set inside the timer, not before it: `loading` flipping back to true within
  // the delay (the file watcher emits a change event as it builds its initial
  // watch set) tears this effect down and clears the pending timer, and marking
  // it done up front would skip the check for the rest of the session.
  useEffect(() => {
    if (loading || appUpdateCheckedRef.current) return;
    const timer = setTimeout(() => {
      appUpdateCheckedRef.current = true;
      refreshAppUpdate()
        .then((info) => {
          if (!info.has_update) return;
          toast.info(
            i18n.t("settings.updateAvailable", { version: info.latest_version }),
            {
              id: APP_UPDATE_TOAST_ID,
              duration: 8000,
              action: {
                label: i18n.t("settings.viewUpdate"),
                onClick: () => {
                  if (!window.location.pathname.endsWith("/settings")) {
                    window.history.pushState(null, "", "/settings");
                    window.dispatchEvent(new PopStateEvent("popstate"));
                  }
                },
              },
            }
          );
        })
        .catch((err) => {
          console.error("Startup app update check failed:", err);
        });
    }, 3000);
    return () => clearTimeout(timer);
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [loading]);

  // Check skill updates on startup (non-blocking, silent). When the user has
  // opted in via the Settings toggle, also apply any available updates.
  //
  // Once per process, like the app update check above, and for the same
  // reason: `refreshAppData` flips `loading` on every file-change event. The
  // old in-flight guard only blocked overlap, so a busy watcher re-ran the
  // whole check-and-update round back to back for hours, and its toasts piled
  // up while the window was hidden (sonner pauses their timers then).
  useEffect(() => {
    if (loading || managedSkills.length === 0 || skillUpdateCheckedRef.current) return;
    const hasGitSkills = managedSkills.some(
      (s) => s.source_type === "git" || s.source_type === "skillssh"
    );
    if (!hasGitSkills) return;

    // Delay to avoid slowing down initial render
    const timer = setTimeout(() => {
      skillUpdateCheckedRef.current = true;
      (async () => {
        try {
          await api.checkAllSkillUpdates(false);
          let skills = await api.getManagedSkills();

          const autoUpdate = await api
            .getSettings("auto_update_apply")
            .catch(() => null);
          if (autoUpdate === "on") {
            const ids = skills
              .filter(
                (s) =>
                  s.update_status === "update_available" &&
                  (s.source_type === "git" || s.source_type === "skillssh")
              )
              .map((s) => s.id);
            if (ids.length > 0) {
              const result = await api.batchUpdateSkills(ids);
              skills = await api.getManagedSkills();
              if (result.refreshed > 0) {
                toast.success(
                  i18n.t("mySkills.autoUpdated", { count: result.refreshed }),
                  { id: AUTO_UPDATED_TOAST_ID }
                );
              }
              // Held back rather than applied: updating would have removed or
              // overwritten files, and nobody was here to ask.
              if (result.held_back_ids.length > 0) {
                toast.warning(
                  i18n.t("mySkills.heldBack.notice", { count: result.held_back_ids.length }),
                  {
                    id: AUTO_UPDATE_HELD_BACK_TOAST_ID,
                    duration: 8000,
                    action: {
                      label: i18n.t("mySkills.viewUpdates"),
                      onClick: () => {
                        setHeldBack({ ids: result.held_back_ids, presetId: null });
                        openLibrary();
                      },
                    },
                  }
                );
              }
              warnKeptCopies(i18n.t, result.kept_copies);
              if (result.failed.length > 0) {
                console.warn("Auto-update failures:", result.failed);
                toast.error(
                  i18n.t("mySkills.autoUpdateFailed", {
                    count: result.failed.length,
                  }),
                  { id: AUTO_UPDATE_FAILED_TOAST_ID }
                );
              }
            }
          }

          setManagedSkills(skills);
          notifyUpdatableSkills(skills);
          api.setSettings("auto_update_last_run_at", new Date().toISOString())
            .catch(() => {});
        } catch (err) {
          // Startup round is non-blocking and does not toast on failure, but
          // log so a broken check/update is still diagnosable.
          console.error("Startup skill update round failed:", err);
        }
      })();
    }, 3000);
    return () => clearTimeout(timer);
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [loading]);

  // Refresh after a background auto-update round (Rust scheduler) or the
  // tray "check for updates" action finishes.
  useEffect(() => {
    const unlistenPromise = listen("skills-auto-updated", async () => {
      try {
        const skills = await api.getManagedSkills();
        setManagedSkills(skills);
        notifyUpdatableSkills(skills);
      } catch (error) {
        console.error("Failed to refresh after skills-auto-updated:", error);
      }
    });
    return () => {
      unlistenPromise
        .then((unlisten) => unlisten())
        .catch((error) => {
          console.error("Failed to unlisten skills-auto-updated:", error);
        });
    };
  }, [notifyUpdatableSkills]);

  return (
    <AppContext.Provider
      value={{
        presets,
        tools,
        managedSkills,
        projects,
        loading,
        appError,
        helpOpen,
        detailSkillId,
        appUpdate,
        refreshAppUpdate,
        heldBack,
        skillsToDeploy,
        setSkillsToDeploy,
        setHeldBack,
        refreshAppData,
        refreshPresets,
        refreshTools,
        refreshManagedSkills,
        refreshProjects,
        applyPresetToDefault: handleApplyPresetToDefault,
        openHelp: () => setHelpOpen(true),
        closeHelp: () => setHelpOpen(false),
        openSkillDetailById: (skillId: string) => setDetailSkillId(skillId),
        closeSkillDetail: () => setDetailSkillId(null),
      }}
    >
      {children}
    </AppContext.Provider>
  );
}

export function useApp() {
  const ctx = useContext(AppContext);
  if (!ctx) throw new Error("useApp must be used within AppProvider");
  return ctx;
}

/** For leaf components that can also render outside the provider (tests, isolated views). */
export function useOptionalApp() {
  return useContext(AppContext);
}
