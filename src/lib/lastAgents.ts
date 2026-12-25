const KEY = "skills-manager.lastAgents";

/** Note the agents a new skill was added to, to offer them for the next one. */
export function rememberAgents(keys: string[]) {
  try {
    localStorage.setItem(KEY, JSON.stringify(keys));
  } catch {
    // Without storage nothing is offered.
  }
}

/** May name agents that are off or gone by now. */
export function lastAgents(): string[] {
  try {
    const keys: unknown = JSON.parse(localStorage.getItem(KEY) ?? "[]");
    return Array.isArray(keys) ? keys.filter((key) => typeof key === "string") : [];
  } catch {
    return [];
  }
}
