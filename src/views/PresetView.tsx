import { Navigate, useParams } from "react-router-dom";
import { useApp } from "../context/AppContext";
import { MySkills } from "./MySkills";

/** One preset: the library, with a switch on each skill for being part of it. */
export function PresetView() {
  const { presetId } = useParams<{ presetId: string }>();
  const { presets, loading, appError } = useApp();
  const preset = presets.find((p) => p.id === presetId);
  if (!preset) {
    // An empty list may be one that failed to load; the page then says so.
    const unknown = loading || (presets.length === 0 && appError);
    return unknown ? null : <Navigate to="/my-skills" replace />;
  }
  // A page of its own: what is selected in one preset must not act on the next.
  return <MySkills key={preset.id} preset={preset} />;
}
