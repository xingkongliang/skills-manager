export const LIBRARY_PATH = "/my-skills";

/** State carried by a navigation that opened a skill from the library grid. */
export interface SkillRouteState {
  fromLibrary?: boolean;
}

export function skillPath(skillId: string): string {
  return `${LIBRARY_PATH}/${encodeURIComponent(skillId)}`;
}

export function isLibraryPath(pathname: string): boolean {
  return pathname === LIBRARY_PATH || pathname.startsWith(`${LIBRARY_PATH}/`);
}
