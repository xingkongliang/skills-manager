import { Navigate } from "react-router-dom";
import { useApp } from "../context/AppContext";
import { lastWorkspace } from "../lib/lastWorkspace";

/** Where the app starts: in the last workspace, or in the library while it is
 *  empty, which is where the first steps are. */
export function Home() {
  const { loading, managedSkills, projects } = useApp();
  if (loading) return null;
  return <Navigate to={managedSkills.length === 0 ? "/my-skills" : lastWorkspace(projects)} replace />;
}
