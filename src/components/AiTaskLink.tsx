import { Link, useLocation } from "react-router-dom";
import { useTranslation } from "react-i18next";
import { AlertCircle, CheckCircle2, ListTodo, Loader2, Square } from "lucide-react";
import { useAiTask } from "../context/AiTaskContext";
import { cn } from "../utils";

export function AiTaskLink({ className }: { className?: string } = {}) {
  const { t } = useTranslation();
  const { task } = useAiTask();
  const location = useLocation();
  const active = location.pathname === "/tasks";
  const running = task?.status === "running";
  const status = task?.status ?? "idle";
  const percent = Math.min(100, Math.max(0, task?.percent ?? 0));

  let StatusIcon = ListTodo;
  let iconClass = active ? "text-accent" : "text-muted";
  let badge: string | null = null;
  let badgeClass = "text-muted";
  if (running) {
    StatusIcon = Loader2;
    iconClass = "text-accent";
    badge = `${percent}%`;
    badgeClass = "text-accent";
  } else if (status === "completed") {
    StatusIcon = CheckCircle2;
    iconClass = "text-accent";
    badge = "100%";
    badgeClass = "text-accent";
  } else if (status === "failed") {
    StatusIcon = AlertCircle;
    iconClass = "text-danger";
    badge = t("aiTasks.status.failed");
    badgeClass = "text-danger";
  } else if (status === "cancelled") {
    StatusIcon = Square;
    iconClass = "text-muted";
    badge = t("aiTasks.status.cancelled");
  }

  return (
    <div className={className}>
      <Link
        to="/tasks"
        aria-current={active ? "page" : undefined}
        className={cn(
          "flex items-center gap-2.5 px-2.5 py-[7px] rounded-md text-[14px] leading-5 font-medium transition-colors outline-none",
          active
            ? "bg-surface-active text-primary"
            : "text-tertiary hover:text-secondary hover:bg-surface-hover"
        )}
      >
        <StatusIcon className={cn("w-4 h-4 shrink-0", iconClass, running && "animate-spin")} />
        <span className="min-w-0 flex-1 truncate">{t("sidebar.aiTask")}</span>
        {badge && (
          <span className={cn("shrink-0 whitespace-nowrap text-[12px] font-medium tabular-nums", badgeClass)}>
            {badge}
          </span>
        )}
      </Link>
      {running && (
        <div
          role="progressbar"
          aria-label={t("sidebar.aiTask")}
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={percent}
          className="mx-2.5 mt-1 h-1 overflow-hidden rounded-full bg-surface-hover"
        >
          <div
            className="h-full rounded-full bg-accent transition-[width]"
            style={{ width: `${percent}%` }}
          />
        </div>
      )}
    </div>
  );
}
