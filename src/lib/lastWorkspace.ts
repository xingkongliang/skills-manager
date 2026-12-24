import type { Project } from "./tauri";

const KEY = "skills-manager.lastWorkspace";
const OVERVIEW = "/global-workspace";
const PROJECT = "/project/";

/** Note the page being shown, if it is a workspace. */
export function rememberWorkspace(pathname: string) {
  if (!pathname.startsWith(OVERVIEW) && !pathname.startsWith(PROJECT)) return;
  try {
    localStorage.setItem(KEY, pathname);
  } catch {
    // Without storage the app starts on the overview.
  }
}

/** The workspace to start on. An agent that is gone shows the overview by
 *  itself; a project that is gone would not. */
export function lastWorkspace(projects: Project[]): string {
  let path: string | null = null;
  try {
    path = localStorage.getItem(KEY);
  } catch {
    // See above.
  }
  if (!path) return OVERVIEW;
  const gone = path.startsWith(PROJECT) && !projects.some((p) => path === PROJECT + p.id);
  return gone ? OVERVIEW : path;
}
