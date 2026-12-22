import { Navigate, useParams } from "react-router-dom";
import { useApp } from "../context/AppContext";
import { MySkills } from "./MySkills";

/** One preset: the library, with a switch on each skill for being part of it. */
export function PresetView() {
  const { presetId } = useParams<{ presetId: string }>();
  const { presets, loading } = useApp();
  const preset = presets.find((p) => p.id === presetId);
  if (!preset) return loading ? null : <Navigate to="/my-skills" replace />;
  return <MySkills preset={preset} />;
}
