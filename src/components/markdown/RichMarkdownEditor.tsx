import { useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { EditorContent, useEditor, useEditorState, type Editor } from "@tiptap/react";
import { TextSelection } from "@tiptap/pm/state";
import {
  BetweenHorizontalEnd,
  BetweenVerticalEnd,
  Bold,
  Code,
  Heading1,
  Heading2,
  Heading3,
  Italic,
  Link as LinkIcon,
  List,
  ListOrdered,
  ListTodo,
  Quote,
  Redo2,
  SquareCode,
  Strikethrough,
  Table as TableIcon,
  TableColumnsSplit,
  TableRowsSplit,
  Trash2,
  Undo2,
  Unlink,
} from "lucide-react";
import { cn } from "../../utils";
import { relativeLinkPath } from "../../lib/relativeLink";
import { createRichExtensions, setRichShortcutHandlers } from "./richMarkdown";
import { mapSource, serializePreservingSource, type SourceMap } from "./sourcePreservation";
import "./richEditor.css";

export interface RichMarkdownEditorProps {
  /** Markdown body with LF line endings and no YAML frontmatter. */
  value: string;
  /** Called only for user edits. */
  onChange: (markdown: string) => void;
  onSave?: () => void;
  onRelativeLink?: (path: string) => void;
  readOnly?: boolean;
  className?: string;
}

const EMPTY_STATE = {
  bold: false,
  italic: false,
  strike: false,
  code: false,
  h1: false,
  h2: false,
  h3: false,
  bulletList: false,
  orderedList: false,
  taskList: false,
  blockquote: false,
  codeBlock: false,
  link: false,
  table: false,
  canUndo: false,
  canRedo: false,
};

/** The body as Markdown, keeping the source text of blocks that were not edited. */
function serializeBody(editor: Editor, sourceMap: SourceMap | null) {
  const markdown = sourceMap ? serializePreservingSource(editor, sourceMap) : editor.getMarkdown();
  return markdown.replace(/^\n+/, "");
}

function sameBody(a: string, b: string) {
  return trimOuterNewlines(a) === trimOuterNewlines(b);
}

function trimOuterNewlines(markdown: string) {
  return markdown.replace(/^\n+/, "").replace(/\n+$/, "");
}

function selectToolbarState({ editor }: { editor: Editor | null }) {
  if (!editor) return EMPTY_STATE;
  return {
    bold: editor.isActive("bold"),
    italic: editor.isActive("italic"),
    strike: editor.isActive("strike"),
    code: editor.isActive("code"),
    h1: editor.isActive("heading", { level: 1 }),
    h2: editor.isActive("heading", { level: 2 }),
    h3: editor.isActive("heading", { level: 3 }),
    bulletList: editor.isActive("bulletList"),
    orderedList: editor.isActive("orderedList"),
    taskList: editor.isActive("taskList"),
    blockquote: editor.isActive("blockquote"),
    codeBlock: editor.isActive("codeBlock"),
    link: editor.isActive("link"),
    table: editor.isActive("table"),
    canUndo: editor.can().undo(),
    canRedo: editor.can().redo(),
  };
}

export function RichMarkdownEditor({
  value,
  onChange,
  onSave,
  onRelativeLink,
  readOnly = false,
  className,
}: RichMarkdownEditorProps) {
  const { t } = useTranslation();
  const onChangeRef = useRef(onChange);
  const onSaveRef = useRef(onSave);
  const onRelativeLinkRef = useRef(onRelativeLink);
  const readOnlyRef = useRef(readOnly);
  const lastMarkdownRef = useRef(value);
  const lastSerializedRef = useRef(value);
  const sourceMapRef = useRef<SourceMap | null>(null);
  const [linkOpen, setLinkOpen] = useState(false);

  useLayoutEffect(() => {
    onChangeRef.current = onChange;
    onSaveRef.current = onSave;
    onRelativeLinkRef.current = onRelativeLink;
    readOnlyRef.current = readOnly;
  });

  const extensions = useMemo(() => createRichExtensions(), []);

  const editor = useEditor({
    extensions,
    content: value,
    contentType: "markdown",
    editable: !readOnly,
    immediatelyRender: true,
    shouldRerenderOnTransaction: false,
    editorProps: {
      attributes: { class: "md-rich-content", spellcheck: "false" },
      // In read-only mode, ProseMirror leaves anchor navigation to the browser.
      handleDOMEvents: {
        click: (_view, event) => handleLinkClick(event, readOnlyRef.current, onRelativeLinkRef.current),
        auxclick: preventLinkNavigation,
      },
    },
    onUpdate: ({ editor: current, transaction }) => {
      // ProseMirror can append a document change to a selection-only transaction.
      if (!transaction.docChanged) return;
      const markdown = serializeBody(current, sourceMapRef.current);
      if (sameBody(markdown, lastSerializedRef.current) || sameBody(markdown, lastMarkdownRef.current)) return;
      lastSerializedRef.current = markdown;
      lastMarkdownRef.current = markdown;
      onChangeRef.current(markdown);
    },
  });

  // Tiptap fires onCreate a tick late, so map the source before any edit can land.
  useLayoutEffect(() => {
    if (!editor || editor.isDestroyed) return;
    sourceMapRef.current = mapSource(editor, lastMarkdownRef.current);
    lastSerializedRef.current = serializeBody(editor, sourceMapRef.current);
  }, [editor]);

  useEffect(() => {
    if (!editor) return;
    setRichShortcutHandlers(editor, {
      onSave: () => {
        const save = onSaveRef.current;
        if (!save) return false;
        save();
        return true;
      },
      onLinkShortcut: () => {
        if (!editor.isEditable) return false;
        setLinkOpen(true);
        return true;
      },
    });
  }, [editor]);

  useEffect(() => {
    if (!editor || editor.isDestroyed || sameBody(value, lastMarkdownRef.current)) return;
    lastMarkdownRef.current = value;
    applyExternalValue(editor, value);
    sourceMapRef.current = mapSource(editor, value);
    lastSerializedRef.current = serializeBody(editor, sourceMapRef.current);
  }, [editor, value]);

  useEffect(() => {
    if (!editor || editor.isDestroyed || editor.isEditable === !readOnly) return;
    editor.setEditable(!readOnly, false);
  }, [editor, readOnly]);

  const state = useEditorState({ editor, selector: selectToolbarState }) ?? EMPTY_STATE;
  const disabled = readOnly || !editor;
  const run = (command: (chain: ReturnType<Editor["chain"]>) => ReturnType<Editor["chain"]>) => {
    if (!editor || readOnly) return;
    command(editor.chain().focus()).run();
  };

  const button = (key: string, label: string, icon: ReactNode, active: boolean, action: () => void, isDisabled = disabled) => (
    <ToolbarButton key={key} label={label} active={active} disabled={isDisabled} onClick={action}>
      {icon}
    </ToolbarButton>
  );

  return (
    <div className={cn("md-rich flex min-h-0 flex-col", className)}>
      <div
        role="toolbar"
        aria-label={t("richEditor.toolbar")}
        className="sticky top-0 z-10 flex flex-wrap items-center gap-0.5 border-b border-border-subtle bg-surface px-2 py-1"
      >
        {button("bold", t("richEditor.bold"), <Bold size={15} />, state.bold, () => run((c) => c.toggleBold()))}
        {button("italic", t("richEditor.italic"), <Italic size={15} />, state.italic, () => run((c) => c.toggleItalic()))}
        {button("strike", t("richEditor.strike"), <Strikethrough size={15} />, state.strike, () => run((c) => c.toggleStrike()))}
        {button("code", t("richEditor.code"), <Code size={15} />, state.code, () => run((c) => c.toggleCode()))}
        <Separator />
        {button("h1", t("richEditor.heading1"), <Heading1 size={15} />, state.h1, () => run((c) => c.toggleHeading({ level: 1 })))}
        {button("h2", t("richEditor.heading2"), <Heading2 size={15} />, state.h2, () => run((c) => c.toggleHeading({ level: 2 })))}
        {button("h3", t("richEditor.heading3"), <Heading3 size={15} />, state.h3, () => run((c) => c.toggleHeading({ level: 3 })))}
        <Separator />
        {button("bulletList", t("richEditor.bulletList"), <List size={15} />, state.bulletList, () => run((c) => c.toggleBulletList()))}
        {button("orderedList", t("richEditor.orderedList"), <ListOrdered size={15} />, state.orderedList, () => run((c) => c.toggleOrderedList()))}
        {button("taskList", t("richEditor.taskList"), <ListTodo size={15} />, state.taskList, () => run((c) => c.toggleTaskList()))}
        {button("blockquote", t("richEditor.blockquote"), <Quote size={15} />, state.blockquote, () => run((c) => c.toggleBlockquote()))}
        {button("codeBlock", t("richEditor.codeBlock"), <SquareCode size={15} />, state.codeBlock, () => run((c) => c.toggleCodeBlock()))}
        <Separator />
        <div className="relative">
          {button("link", t("richEditor.link"), <LinkIcon size={15} />, state.link || linkOpen, () => setLinkOpen((open) => !open))}
          {linkOpen && editor && !readOnly && <LinkPopover editor={editor} onClose={() => setLinkOpen(false)} />}
        </div>
        {button("table", t("richEditor.insertTable"), <TableIcon size={15} />, false, () =>
          run((c) => c.insertTable({ rows: 3, cols: 3, withHeaderRow: true })), disabled || state.table)}
        {state.table && (
          <>
            {button("addRow", t("richEditor.addRow"), <BetweenHorizontalEnd size={15} />, false, () => run((c) => c.addRowAfter()))}
            {button("addColumn", t("richEditor.addColumn"), <BetweenVerticalEnd size={15} />, false, () => run((c) => c.addColumnAfter()))}
            {button("deleteRow", t("richEditor.deleteRow"), <TableRowsSplit size={15} />, false, () => run((c) => c.deleteRow()))}
            {button("deleteColumn", t("richEditor.deleteColumn"), <TableColumnsSplit size={15} />, false, () => run((c) => c.deleteColumn()))}
            {button("deleteTable", t("richEditor.deleteTable"), <Trash2 size={15} />, false, () => run((c) => c.deleteTable()))}
          </>
        )}
        <Separator />
        {button("undo", t("richEditor.undo"), <Undo2 size={15} />, false, () => run((c) => c.undo()), disabled || !state.canUndo)}
        {button("redo", t("richEditor.redo"), <Redo2 size={15} />, false, () => run((c) => c.redo()), disabled || !state.canRedo)}
      </div>
      <EditorContent
        editor={editor}
        className="md-rich-body flex flex-1 flex-col px-6 py-4"
        onMouseDown={(event) => {
          if (!readOnly && editor && event.target === event.currentTarget) {
            event.preventDefault();
            editor.commands.focus("end");
          }
        }}
      />
    </div>
  );
}

function preventLinkNavigation(_view: unknown, event: MouseEvent) {
  if (event.target instanceof Element && event.target.closest("a[href]")) event.preventDefault();
  return false;
}

function handleLinkClick(event: MouseEvent, readOnly: boolean, onRelativeLink?: (path: string) => void) {
  const anchor = event.target instanceof Element ? event.target.closest("a[href]") : null;
  if (!anchor) return false;
  event.preventDefault();
  if (onRelativeLink && (readOnly || event.ctrlKey || event.metaKey)) {
    const relativePath = relativeLinkPath(anchor.getAttribute("href") ?? undefined);
    if (relativePath !== null) {
      onRelativeLink(relativePath);
      return true;
    }
  }
  return false;
}

function applyExternalValue(editor: Editor, markdown: string) {
  const hadFocus = editor.isFocused;
  const { from } = editor.state.selection;
  editor
    .chain()
    .command(({ tr }) => {
      tr.setMeta("addToHistory", false);
      return true;
    })
    .setContent(markdown, { contentType: "markdown", emitUpdate: false })
    .run();
  if (!hadFocus) return;
  const { doc } = editor.state;
  const pos = Math.min(from, doc.content.size);
  const tr = editor.state.tr.setSelection(TextSelection.near(doc.resolve(pos))).setMeta("addToHistory", false);
  editor.view.dispatch(tr);
}

function ToolbarButton({
  label,
  active,
  disabled,
  onClick,
  children,
}: {
  label: string;
  active: boolean;
  disabled: boolean;
  onClick: () => void;
  children: ReactNode;
}) {
  return (
    <button
      type="button"
      title={label}
      aria-label={label}
      aria-pressed={active}
      disabled={disabled}
      // Prevent toolbar focus from clearing the editor selection.
      onMouseDown={(event) => event.preventDefault()}
      onClick={onClick}
      className={cn(
        "flex h-7 w-7 items-center justify-center rounded-md transition-colors disabled:cursor-default disabled:opacity-40",
        active ? "bg-surface-active text-secondary" : "text-muted hover:bg-surface-hover hover:text-secondary"
      )}
    >
      {children}
    </button>
  );
}

function Separator() {
  return <span aria-hidden className="mx-1 h-4 border-l border-border-subtle" />;
}

function LinkPopover({ editor, onClose }: { editor: Editor; onClose: () => void }) {
  const { t } = useTranslation();
  const initial = (editor.getAttributes("link").href as string | undefined) ?? "";
  const [url, setUrl] = useState(initial);
  const inputRef = useRef<HTMLInputElement>(null);
  const rootRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    inputRef.current?.focus();
    inputRef.current?.select();
  }, []);

  useEffect(() => {
    const handlePointer = (event: MouseEvent) => {
      const target = event.target as globalThis.Node | null;
      if (target && rootRef.current?.parentElement?.contains(target)) return;
      onClose();
    };
    document.addEventListener("mousedown", handlePointer);
    return () => document.removeEventListener("mousedown", handlePointer);
  }, [onClose]);

  const close = () => {
    onClose();
    editor.commands.focus();
  };

  const apply = () => {
    const href = url.trim();
    if (!href) {
      editor.chain().focus().extendMarkRange("link").unsetLink().run();
    } else if (editor.state.selection.empty && !editor.isActive("link")) {
      editor
        .chain()
        .focus()
        .insertContent({ type: "text", text: href, marks: [{ type: "link", attrs: { href } }] })
        .run();
    } else {
      editor.chain().focus().extendMarkRange("link").setLink({ href }).run();
    }
    onClose();
  };

  const remove = () => {
    editor.chain().focus().extendMarkRange("link").unsetLink().run();
    onClose();
  };

  return (
    <div
      ref={rootRef}
      className="absolute left-0 top-full z-20 mt-1 flex w-72 items-center gap-1 rounded-lg border border-border-subtle bg-surface p-1.5 shadow-overlay"
    >
      <input
        ref={inputRef}
        type="url"
        value={url}
        onChange={(event) => setUrl(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === "Enter") {
            event.preventDefault();
            apply();
          } else if (event.key === "Escape") {
            event.preventDefault();
            close();
          }
        }}
        placeholder={t("richEditor.linkPlaceholder")}
        aria-label={t("richEditor.linkUrl")}
        className="h-7 min-w-0 flex-1 rounded-md border border-border-subtle bg-background px-2 text-[12px] text-secondary outline-none placeholder:text-faint focus:border-accent-border"
      />
      <button
        type="button"
        onClick={apply}
        className="h-7 rounded-md border border-accent bg-accent px-2.5 text-[12px] font-medium text-on-accent transition-colors hover:bg-accent-hover"
      >
        {t("richEditor.linkApply")}
      </button>
      {initial && (
        <button
          type="button"
          title={t("richEditor.linkRemove")}
          aria-label={t("richEditor.linkRemove")}
          onClick={remove}
          className="flex h-7 w-7 items-center justify-center rounded-md text-muted hover:bg-surface-hover hover:text-secondary"
        >
          <Unlink size={14} />
        </button>
      )}
    </div>
  );
}

export default RichMarkdownEditor;
