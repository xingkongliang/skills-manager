import { invoke } from "@tauri-apps/api/core";

/**
 * Open an http(s) link in the default browser.
 *
 * Goes through the backend rather than the opener plugin so a Linux AppImage
 * can drop its bundled `LD_LIBRARY_PATH` before `xdg-open` starts.
 */
export function openUrl(url: string): Promise<void> {
  return invoke<void>("open_external_url", { url });
}
