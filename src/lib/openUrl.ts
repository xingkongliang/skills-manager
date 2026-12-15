import { invoke } from "@tauri-apps/api/core";

/**
 * Open a web or mail link with the desktop's default handler.
 *
 * Same signature as `openUrl` from `@tauri-apps/plugin-opener`, but goes
 * through the app's `open_external_url` command: in the Linux AppImage the
 * plugin's launcher inherits the bundled `LD_LIBRARY_PATH`, which breaks the
 * host's `gio` and `kde-open`, so links silently do not open (#708).
 */
export function openUrl(url: string): Promise<void> {
  return invoke<void>("open_external_url", { url });
}
