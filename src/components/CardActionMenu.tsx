import { MoreHorizontal } from "lucide-react";
import { usePopover } from "../hooks/usePopover";
import { cn } from "../utils";

export interface CardAction {
  key: string;
  label: string;
  icon: React.ReactNode;
  onSelect: () => void;
  danger?: boolean;
  disabled?: boolean;
}

interface Props {
  actions: CardAction[];
  label: string;
  className?: string;
  /** Lets the host lift the whole card above its siblings while the menu is open. */
  onOpenChange?: (open: boolean) => void;
  /** "md" is the 28px icon button of a sheet header; cards keep the 20px default. */
  size?: "sm" | "md";
}

/** Overflow "…" menu for low-frequency card actions (see UI spec in CLAUDE.md). */
export function CardActionMenu({ actions, label, className, onOpenChange, size = "sm" }: Props) {
  const { open, setOpen, containerRef, menuClassName } = usePopover({
    onOpenChange,
    width: 156,
    maxHeight: actions.length * 32 + 10,
  });

  if (actions.length === 0) return null;

  return (
    <div ref={containerRef} className={cn("relative shrink-0", className)}>
      <button
        type="button"
        title={label}
        aria-label={label}
        onClick={(e) => {
          e.stopPropagation();
          setOpen(!open);
        }}
        className={cn(
          "flex items-center justify-center rounded-md text-muted outline-none transition-colors hover:bg-surface-hover hover:text-secondary",
          size === "md" ? "h-7 w-7" : "h-5 w-5",
          open && "bg-surface-hover text-secondary"
        )}
      >
        <MoreHorizontal className={size === "md" ? "h-4 w-4" : "h-3.5 w-3.5"} />
      </button>
      {open && (
        <div
          className={cn(menuClassName, "min-w-[156px] rounded-lg border border-border bg-surface p-1 shadow-lg")}
          onClick={(e) => e.stopPropagation()}
        >
          {actions.map(({ key, ...action }) => (
            <MenuItem
              key={key}
              {...action}
              onSelect={() => {
                setOpen(false);
                action.onSelect();
              }}
            />
          ))}
        </div>
      )}
    </div>
  );
}

export function MenuItem({ label, icon, onSelect, danger, disabled }: Omit<CardAction, "key">) {
  return (
    <button
      type="button"
      disabled={disabled}
      onClick={onSelect}
      className={cn(
        "flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left text-[13px] outline-none transition-colors focus-visible:ring-2 focus-visible:ring-accent disabled:cursor-not-allowed disabled:opacity-40",
        danger ? "text-danger hover:bg-danger-bg" : "text-secondary hover:bg-surface-hover"
      )}
    >
      <span className="flex h-3.5 w-3.5 shrink-0 items-center justify-center opacity-70">{icon}</span>
      {label}
    </button>
  );
}
