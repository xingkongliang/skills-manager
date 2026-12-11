import { Pencil } from "lucide-react";
import { cn } from "../utils";

interface Props {
  note: string;
  placeholder: string;
  /** Controlled, so a card can lift itself above siblings while editing. */
  editing: boolean;
  value: string;
  onValueChange: (value: string) => void;
  onStartEditing: () => void;
  onStopEditing: () => void;
  onCommit: (value: string) => void;
  className?: string;
}

/**
 * A skill's local note: one-line text under the description. Click to edit,
 * Enter commits, Escape cancels. Never written to SKILL.md.
 */
export function SkillNoteEditor({
  note,
  placeholder,
  editing,
  value,
  onValueChange,
  onStartEditing,
  onStopEditing,
  onCommit,
  className,
}: Props) {
  if (editing) {
    return (
      <div className={cn("mt-1", className)} onClick={(e) => e.stopPropagation()}>
        <input
          autoFocus
          type="text"
          value={value}
          placeholder={placeholder}
          onChange={(e) => onValueChange(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              e.preventDefault();
              onCommit(value);
            }
            if (e.key === "Escape") {
              e.preventDefault();
              onStopEditing();
            }
          }}
          onBlur={() => onCommit(value)}
          className="w-full rounded-md border border-border-subtle bg-surface px-2 py-1 text-[12px] leading-[16px] text-secondary outline-none placeholder:text-faint focus:border-amber-500/60"
        />
      </div>
    );
  }

  return (
    <div className={cn("mt-1 flex items-start gap-1", className)}>
      {note ? (
        <span
          onClick={(e) => { e.stopPropagation(); onStartEditing(); }}
          title={note}
          className="min-w-0 flex-1 cursor-text truncate text-[12px] leading-[16px] text-amber-600 dark:text-amber-400/80 hover:underline"
        >
          {note}
        </span>
      ) : (
        <button
          onClick={(e) => { e.stopPropagation(); onStartEditing(); }}
          className="inline-flex items-center gap-1 text-[12px] leading-[16px] text-faint opacity-0 transition-opacity hover:text-secondary group-hover:opacity-100"
        >
          <Pencil className="h-2.5 w-2.5" />
          {placeholder}
        </button>
      )}
    </div>
  );
}
