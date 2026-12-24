import { BrowserRouter, Routes, Route } from "react-router-dom";
import { Toaster } from "sonner";
import { AppProvider } from "./context/AppContext";
import { AiTaskProvider } from "./context/AiTaskContext";
import { ThemeProvider, useThemeContext } from "./context/ThemeContext";
import { HelpDialog } from "./components/HelpDialog";
import { CloseActionGuard } from "./components/CloseActionGuard";
import { FirstRunRestoreDialog } from "./components/FirstRunRestoreDialog";
import { WhatsNewOnUpdate } from "./components/WhatsNewDialog";
import { Layout } from "./components/Layout";
import { Home } from "./views/Home";
import { MySkills } from "./views/MySkills";
import { PresetView } from "./views/PresetView";
import { WorkspaceView } from "./views/WorkspaceView";
import { InstallSkills } from "./views/InstallSkills";
import { Settings } from "./views/Settings";
import { ProjectDetail } from "./views/ProjectDetail";
import { Backup } from "./views/Backup";
import { AiTasks } from "./views/AiTasks";

function ThemedToaster() {
  const { resolvedTheme } = useThemeContext();
  return (
    <Toaster
      theme={resolvedTheme}
      position="bottom-right"
      toastOptions={{
        style: {
          background: "var(--color-surface)",
          border: "1px solid var(--color-border)",
          color: "var(--color-text-primary)",
        },
      }}
    />
  );
}

function App() {
  return (
    <ThemeProvider>
      <AppProvider>
        <BrowserRouter>
          <AiTaskProvider>
            <Routes>
              <Route element={<Layout />}>
                <Route path="/" element={<Home />} />
                <Route path="/my-skills" element={<MySkills />} />
                <Route path="/preset/:presetId" element={<PresetView />} />
                <Route path="/global-workspace" element={<WorkspaceView />} />
                <Route path="/global-workspace/:agentKey" element={<WorkspaceView />} />
                <Route path="/install" element={<InstallSkills />} />
                <Route path="/backup" element={<Backup />} />
                <Route path="/project/:id" element={<ProjectDetail />} />
                <Route path="/settings" element={<Settings />} />
                <Route path="/tasks" element={<AiTasks />} />
              </Route>
            </Routes>
            <HelpDialog />
            <CloseActionGuard />
            <FirstRunRestoreDialog />
            <WhatsNewOnUpdate />
          </AiTaskProvider>
        </BrowserRouter>
        <ThemedToaster />
      </AppProvider>
    </ThemeProvider>
  );
}

export default App;
