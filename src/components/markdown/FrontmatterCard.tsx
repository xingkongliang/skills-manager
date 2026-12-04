import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { Check, ChevronRight, Lock, Plus, SlidersHorizontal, Trash2, X } from "lucide-react";
import { useTranslation } from "react-i18next";
import { cn } from "../../utils";
import {
  addFrontmatterField,
  isValidFrontmatterKey,
  parseEditableFrontmatter,
  removeFrontmatterField,
  renameFrontmatterFieldKey,
  updateFrontmatterFieldValue,
  type EditableFrontmatterField,
} from "./markdownSource";

interface Props {
  /** Full document text (with or without YAML frontmatter). */
  document: string;
  editable?: boolean;
  onChange?: (nextDocument: string) => void;
  defaultOpen?: boolean;
  className?: string;
}

/** Displays or edits YAML frontmatter properties while keeping untouched lines byte-for-byte intact. */
export function FrontmatterCard({ document, editable = false, onChange, defaultOpen = false, className }: Props) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(defaultOpen);
  const [adding, setAdding] = useState(false);
  const [newKey, setNewKey] = useState("");
  const [newValue, setNewValue] = useState("");
  const newKeyRef = useRef<HTMLInputElement>(null);

  const { hasFrontmatter, fields } = parseEditableFrontmatter(document);
  const canEdit = editable && !!onChange;

  useEffect(() => {
    if (adding) newKeyRef.current?.focus();
  }, [adding]);

  if (!hasFrontmatter && !canEdit) return null;

  const commitAdd = () => {
    if (!onChange || !isValidFrontmatterKey(newKey)) return;
    onChange(addFrontmatterField(document, newKey, newValue));
    setNewKey("");
    setNewValue("");
    setAdding(false);
  };

  const cancelAdd = () => {
    setNewKey("");
    setNewValue("");
    setAdding(false);
  };

  return (
    <div className={cn("rounded-lg border border-border-subtle bg-bg-secondary", className)}>
      <button
        type="button"
        aria-expanded={open}
        onClick={(e) => {
          e.stopPropagation();
          setOpen((prev) => !prev);
        }}
        className="flex w-full items-center gap-2 px-3 py-2 text-left text-[12px] text-muted transition-colors hover:text-secondary"
      >
        <ChevronRight className={cn("h-3.5 w-3.5 shrink-0 transition-transform", open && "rotate-90")} />
        <SlidersHorizontal className="h-3.5 w-3.5 shrink-0" />
        <span className="font-medium">{t("markdown.properties.title")}</span>
        <span className="text-faint">{t("markdown.properties.count", { count: fields.length })}</span>
      </button>

      {open && !canEdit && (
        <dl className="grid grid-cols-[max-content_minmax(0,1fr)] gap-x-4 gap-y-1.5 border-t border-border-faint px-3 py-2.5 text-[12px]">
          {fields.map((field) => (
            <div key={field.startLine} className="contents">
              <dt className="font-mono text-muted">{field.key}</dt>
              <dd className="min-w-0 break-words text-secondary">
                {field.complex ? (
                  <pre className="whitespace-pre-wrap break-words font-mono text-[12px] leading-5 text-secondary">
                    {field.value}
                  </pre>
                ) : (
                  field.value || "—"
                )}
              </dd>
            </div>
          ))}
        </dl>
      )}

      {open && canEdit && (
        <div className="space-y-2 border-t border-border-faint px-3 py-2.5">
          {fields.length > 0 && (
            <div className="space-y-2">
              {fields.map((field) => (
                <EditableFieldRow
                  key={field.startLine}
                  field={field}
                  onUpdateValue={(value) => onChange(updateFrontmatterFieldValue(document, field.index, value))}
                  onRenameKey={(key) => onChange(renameFrontmatterFieldKey(document, field.index, key))}
                  onRemove={() => onChange(removeFrontmatterField(document, field.index))}
                />
              ))}
            </div>
          )}

          {adding ? (
            <div className="grid grid-cols-[minmax(96px,150px)_minmax(0,1fr)_auto] items-start gap-2 pt-1">
              <input
                ref={newKeyRef}
                type="text"
                value={newKey}
                onChange={(e) => setNewKey(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") {
                    e.preventDefault();
                    commitAdd();
                  } else if (e.key === "Escape") {
                    e.preventDefault();
                    cancelAdd();
                  }
                }}
                placeholder={t("markdown.properties.keyPlaceholder")}
                aria-label={t("markdown.properties.keyLabel")}
                className="h-7 w-full min-w-0 rounded-lg border border-border-subtle bg-surface px-2 font-mono text-[12px] text-secondary outline-none transition-colors placeholder:text-faint focus:border-accent-border"
              />
              <AutoGrowTextarea
                value={newValue}
                onChange={setNewValue}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
                    e.preventDefault();
                    commitAdd();
                  } else if (e.key === "Escape") {
                    e.preventDefault();
                    cancelAdd();
                  }
                }}
                placeholder={t("markdown.properties.valuePlaceholder")}
                ariaLabel={t("markdown.properties.newValueLabel")}
              />
              <div className="flex shrink-0 items-center gap-1">
                <button
                  type="button"
                  disabled={!isValidFrontmatterKey(newKey)}
                  onClick={commitAdd}
                  title={t("markdown.properties.confirmAdd")}
                  aria-label={t("markdown.properties.confirmAdd")}
                  className="flex h-7 w-7 items-center justify-center rounded-md border border-accent-border bg-accent-dark text-white transition-colors hover:bg-accent disabled:cursor-not-allowed disabled:opacity-40"
                >
                  <Check className="h-3.5 w-3.5" />
                </button>
                <button
                  type="button"
                  onClick={cancelAdd}
                  title={t("common.cancel")}
                  aria-label={t("common.cancel")}
                  className="flex h-7 w-7 items-center justify-center rounded-md text-muted transition-colors hover:bg-surface-hover hover:text-secondary"
                >
                  <X className="h-3.5 w-3.5" />
                </button>
              </div>
            </div>
          ) : (
            <button
              type="button"
              onClick={() => setAdding(true)}
              className="inline-flex h-7 items-center gap-1.5 rounded-lg px-2 text-[12px] font-medium text-muted transition-colors hover:bg-surface-hover hover:text-secondary"
            >
              <Plus className="h-3.5 w-3.5" />
              {t("markdown.properties.add")}
            </button>
          )}
        </div>
      )}
    </div>
  );
}

function EditableFieldRow({
  field,
  onUpdateValue,
  onRenameKey,
  onRemove,
}: {
  field: EditableFrontmatterField;
  onUpdateValue: (value: string) => void;
  onRenameKey: (key: string) => void;
  onRemove: () => void;
}) {
  const { t } = useTranslation();

  if (field.complex) {
    return (
      <div className="grid grid-cols-[minmax(96px,150px)_minmax(0,1fr)_auto] items-start gap-2">
        <span className="truncate pt-1.5 font-mono text-[12px] text-muted" title={field.key}>
          {field.key}
        </span>
        <div className="min-w-0">
          <pre className="whitespace-pre-wrap break-words rounded-lg border border-border-faint bg-surface px-2.5 py-1 font-mono text-[12px] leading-5 text-muted">
            {field.value}
          </pre>
          <p className="mt-1 text-[11px] text-faint">{t("markdown.properties.editInSource")}</p>
        </div>
        <span
          className="flex h-7 w-7 shrink-0 items-center justify-center text-faint"
          title={t("markdown.properties.editInSource")}
          aria-label={t("markdown.properties.editInSource")}
        >
          <Lock className="h-3 w-3" />
        </span>
      </div>
    );
  }

  return (
    <div className="grid grid-cols-[minmax(96px,150px)_minmax(0,1fr)_auto] items-start gap-2">
      <PropertyKeyInput value={field.key} onCommit={onRenameKey} />
      <AutoGrowTextarea
        value={field.value}
        onChange={onUpdateValue}
        placeholder={t("markdown.properties.valuePlaceholder")}
        ariaLabel={t("markdown.properties.valueLabel", { key: field.key })}
      />
      <button
        type="button"
        onClick={onRemove}
        title={t("markdown.properties.remove")}
        aria-label={t("markdown.properties.removeField", { key: field.key })}
        className="flex h-7 w-7 shrink-0 items-center justify-center rounded-md text-muted transition-colors hover:bg-surface-hover hover:text-danger"
      >
        <Trash2 className="h-3.5 w-3.5" />
      </button>
    </div>
  );
}

function PropertyKeyInput({ value, onCommit }: { value: string; onCommit: (key: string) => void }) {
  const { t } = useTranslation();
  const [draft, setDraft] = useState(value);
  const [prevValue, setPrevValue] = useState(value);

  if (value !== prevValue) {
    setPrevValue(value);
    setDraft(value);
  }

  const invalid = draft.trim() !== "" && !isValidFrontmatterKey(draft);

  return (
    <input
      type="text"
      value={draft}
      aria-label={t("markdown.properties.keyLabel")}
      aria-invalid={invalid || undefined}
      onChange={(e) => {
        const next = e.target.value;
        setDraft(next);
        if (isValidFrontmatterKey(next) && next.trim() !== value) {
          onCommit(next.trim());
        }
      }}
      onBlur={() => {
        const trimmed = draft.trim();
        if (!isValidFrontmatterKey(trimmed)) {
          setDraft(value);
        } else if (trimmed !== value) {
          onCommit(trimmed);
        } else if (draft !== value) {
          setDraft(value);
        }
      }}
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          setDraft(value);
          e.currentTarget.blur();
        }
      }}
      className={cn(
        "h-7 w-full min-w-0 rounded-lg border bg-surface px-2 font-mono text-[12px] text-secondary outline-none transition-colors focus:border-accent-border",
        invalid ? "border-danger" : "border-border-subtle"
      )}
    />
  );
}

function AutoGrowTextarea({
  value,
  onChange,
  onKeyDown,
  placeholder,
  ariaLabel,
}: {
  value: string;
  onChange: (value: string) => void;
  onKeyDown?: (event: React.KeyboardEvent<HTMLTextAreaElement>) => void;
  placeholder?: string;
  ariaLabel: string;
}) {
  const ref = useRef<HTMLTextAreaElement>(null);

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const resize = () => {
      el.style.height = "auto";
      el.style.height = `${el.scrollHeight}px`;
    };
    resize();
    window.addEventListener("resize", resize);
    return () => window.removeEventListener("resize", resize);
  }, [value]);

  return (
    <textarea
      ref={ref}
      rows={1}
      value={value}
      placeholder={placeholder}
      aria-label={ariaLabel}
      onChange={(e) => onChange(e.target.value)}
      onKeyDown={onKeyDown}
      className="min-h-7 w-full min-w-0 resize-none overflow-hidden rounded-lg border border-border-subtle bg-surface px-2.5 py-1 text-[12px] leading-5 text-secondary outline-none transition-colors placeholder:text-faint focus:border-accent-border"
    />
  );
}
