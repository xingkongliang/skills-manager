import { writeText as clipboardWriteText } from "@tauri-apps/plugin-clipboard-manager";

/** Copies text through Tauri or the browser clipboard. */
export async function copyText(text: string): Promise<boolean> {
  try {
    await clipboardWriteText(text);
    return true;
  } catch {
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch {
      return false;
    }
  }
}
