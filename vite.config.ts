import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

export default defineConfig({
  plugins: [react()],
  server: {
    host: "127.0.0.1",
    port: 1420,
    strictPort: true,
    watch: {
      // dev.ps1 puts TMP/TEMP in .tmpbuild, where skill update clones are
      // created. Watching them reloads the page mid-update and restarts the
      // startup update round.
      ignored: ["**/src-tauri/target/**", "**/.tmpbuild/**"],
    },
  },
  preview: {
    host: "127.0.0.1",
    port: 1420,
    strictPort: true,
  },
});
