import { useState } from "react";
import { RestoreDeployDialog } from "../components/RestoreDeployDialog";

/**
 * Call `offer` once a restore has succeeded and the library is refreshed;
 * render `dialog` where it stays mounted after the restoring dialog closes.
 */
export function useRestoreDeployOffer() {
  const [open, setOpen] = useState(false);
  return {
    offer: () => setOpen(true),
    // Mounted only while offered, so each offer starts from "all skills".
    dialog: open ? <RestoreDeployDialog onClose={() => setOpen(false)} /> : null,
  };
}
