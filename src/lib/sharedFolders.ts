import type { ToolInfo } from "./tauri";

/** Names of the agents that get or lose a skill together with `agentKeys`,
 *  because they read a folder one of those deploys into. */
export function alsoReadBy(agentKeys: string[], tools: ToolInfo[]): string[] {
  const readers = new Set(
    tools.filter((tool) => agentKeys.includes(tool.key)).flatMap((tool) => tool.read_by)
  );
  return tools
    .filter((tool) => readers.has(tool.key) && !agentKeys.includes(tool.key))
    .map((tool) => tool.display_name);
}
