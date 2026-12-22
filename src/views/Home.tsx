import { Navigate } from "react-router-dom";
import { useApp } from "../context/AppContext";
import { lastWorkspace } from "../lib/lastWorkspace";

/** Where the app starts: in the last workspace, or in the library while it is
 *  empty, which is where the first steps are. A library that failed to load is
 *  not empty. */
export function Home() {
  const { loading, appError, managedSkills, projects } = useApp();
  if (loading) return null;
  const empty = managedSkills.length === 0 && !appError;
  return <Navigate to={empty ? "/my-skills" : lastWorkspace(projects)} replace />;
}
