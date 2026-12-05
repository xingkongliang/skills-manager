import { useEffect, useRef, useState, type MouseEvent, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { ChevronDown, Search, Square, SquareCheck, X, type LucideIcon } from "lucide-react";
import { cn } from "../utils";

interface MenuContext {
  /** What the user typed into the menu's search field, lower-cased and trimmed. */
  query: string;
  close: () => void;
}

interface Props {
  label: string;
  icon: LucideIcon;
  /** How many values this menu currently filters by; shown on the button. */
  count: number;
  disabled?: boolean;
  /** Clears every value this menu set. Offered as the first row while `count` > 0. */
  onClear: () => void;
  clearLabel: string;
  /** Shows a search field above the rows, for menus that can grow long. */
  searchable?: boolean;
  children: (context: MenuContext) => ReactNode;
  className?: string;
}

/**
 * A toolbar button that opens a checklist of filter values. The Source and Tags
 * filters on My Skills and in the drawer that adds skills to an Agent or a
 * project share it, so both menus open, close and clear the same way.
 */
export function FilterMenu({
  label,
  icon: Icon,
  count,
  disabled,
  onClear,
  clearLabel,
  searchable,
  children,
  className,
}: Props) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const searchRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (!open) return;
    searchRef.current?.focus();
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") setOpen(false);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [open]);

  const close = () => {
    setOpen(false);
    setQuery("");
  };

  return (
    <div className={cn("relative", className)}>
      <button
        type="button"
        onClick={() => (open ? close() : setOpen(true))}
        aria-expanded={open}
        aria-haspopup="true"
        disabled={disabled}
        className={cn(
          "app-toolbar-button app-toolbar-button-secondary disabled:opacity-50",
          count > 0 && "border-border-strong text-primary"
        )}
      >
        <Icon className="h-3.5 w-3.5" />
        {label}
        {count > 0 && (
          <span className="rounded-md bg-surface-active px-1.5 text-[12px] leading-5 tabular-nums text-primary">
            {count}
          </span>
        )}
        <ChevronDown className={cn("h-3.5 w-3.5 text-muted transition-transform", open && "rotate-180")} />
      </button>
      {open && (
        <>
          <div className="fixed inset-0 z-40" onClick={close} />
          {/* overscroll-contain stops a wheel that reaches the end of the list
              from scrolling the page underneath it. */}
          <div className="absolute left-0 top-full z-50 mt-1 flex max-h-80 w-64 flex-col overflow-hidden rounded-lg border border-border bg-surface shadow-overlay">
            {searchable && (
              <div className="relative shrink-0 border-b border-border-subtle">
                <Search className="absolute left-3 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-muted" />
                <input
                  ref={searchRef}
                  type="text"
                  value={query}
                  onChange={(event) => setQuery(event.target.value)}
                  placeholder={t("mySkills.filterMenu.search")}
                  className="h-9 w-full bg-transparent pl-9 pr-3 text-[13px] text-primary outline-none placeholder:text-faint"
                  autoCapitalize="none"
                  autoCorrect="off"
                  spellCheck={false}
                />
              </div>
            )}
            <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain py-1">
              {count > 0 && (
                <button
                  type="button"
                  onClick={onClear}
                  className="flex w-full items-center gap-2 px-3 py-1.5 text-left text-[13px] text-muted hover:bg-surface-hover hover:text-secondary"
                >
                  <X className="h-3.5 w-3.5" />
                  {clearLabel}
                </button>
              )}
              {children({ query: query.trim().toLowerCase(), close })}
            </div>
          </div>
        </>
      )}
    </div>
  );
}

/** A run of rows, ruled off from whatever comes before it in the menu. */
export function FilterMenuSection({ title, children }: { title?: string; children: ReactNode }) {
  return (
    <div role="group" aria-label={title} className="border-t border-border-subtle py-1 first:border-t-0">
      {title && <div className="px-3 py-1 text-[12px] text-muted">{title}</div>}
      {children}
    </div>
  );
}

interface OptionProps {
  label: string;
  checked: boolean;
  onToggle: () => void;
  count?: number;
  icon?: ReactNode;
  title?: string;
  onContextMenu?: (event: MouseEvent<HTMLButtonElement>) => void;
}

export function FilterMenuOption({ label, checked, onToggle, count, icon, title, onContextMenu }: OptionProps) {
  return (
    <button
      type="button"
      aria-pressed={checked}
      onClick={onToggle}
      onContextMenu={onContextMenu}
      title={title ?? label}
      className="flex w-full items-center gap-2 px-3 py-1.5 text-left text-[13px] text-secondary hover:bg-surface-hover"
    >
      {checked ? (
        <SquareCheck className="h-3.5 w-3.5 shrink-0 text-primary" />
      ) : (
        <Square className="h-3.5 w-3.5 shrink-0 text-faint" />
      )}
      {icon}
      <span className="min-w-0 flex-1 truncate">{label}</span>
      {count !== undefined && <span className="shrink-0 text-[12px] tabular-nums text-faint">{count}</span>}
    </button>
  );
}

export function FilterMenuEmpty({ children }: { children: ReactNode }) {
  return <div className="px-3 py-2 text-[13px] text-muted">{children}</div>;
}
