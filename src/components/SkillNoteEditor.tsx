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
 * The user's own note on a skill: one line under the description. Click to
 * edit, Enter or blur saves, Escape cancels. Kept only in this device's
 * database — never in SKILL.md or the Git backup.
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
            // Enter / Escape while an IME is composing pick a candidate.
            if (e.nativeEvent.isComposing) return;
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
          className="app-input h-8 w-full bg-background px-2 text-[12px]"
        />
      </div>
    );
  }

  return (
    <div className={cn("mt-1 flex items-start gap-1", className)}>
      {note ? (
        <button
          type="button"
          onClick={(e) => { e.stopPropagation(); onStartEditing(); }}
          title={note}
          className="min-w-0 flex-1 cursor-text truncate text-left text-[12px] leading-[16px] text-muted hover:underline"
        >
          {note}
        </button>
      ) : (
        <button
          onClick={(e) => { e.stopPropagation(); onStartEditing(); }}
          type="button"
          className="inline-flex items-center gap-1 text-[12px] leading-[16px] text-faint opacity-0 transition-opacity hover:text-secondary focus-visible:opacity-100 group-hover:opacity-100"
        >
          <Pencil className="h-2.5 w-2.5" />
          {placeholder}
        </button>
      )}
    </div>
  );
}
