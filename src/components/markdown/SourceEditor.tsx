import { useEffect, useLayoutEffect, useRef } from "react";
import { Annotation, Compartment, EditorState } from "@codemirror/state";
import {
  EditorView,
  drawSelection,
  highlightActiveLine,
  highlightActiveLineGutter,
  keymap,
  lineNumbers,
} from "@codemirror/view";
import { defaultKeymap, history, historyKeymap, indentWithTab } from "@codemirror/commands";
import { LanguageDescription, bracketMatching, indentOnInput, syntaxHighlighting } from "@codemirror/language";
import { languages } from "@codemirror/language-data";
import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import { highlightSelectionMatches, search, searchKeymap } from "@codemirror/search";
import { classHighlighter } from "@lezer/highlight";
import { cn } from "../../utils";

export interface SourceEditorProps {
  value: string;
  onChange?: (value: string) => void;
  onSave?: () => void;
  readOnly?: boolean;
  filename?: string;
  className?: string;
}

const ExternalValue = Annotation.define<boolean>();

function isMarkdown(filename?: string) {
  return !filename || /\.(md|markdown|mdx)$/i.test(filename);
}

export function SourceEditor({ value, onChange, onSave, readOnly = false, filename, className }: SourceEditorProps) {
  const hostRef = useRef<HTMLDivElement>(null);
  const viewRef = useRef<EditorView | null>(null);
  const initialProps = useRef({ value, filename, readOnly });
  const callbacks = useRef({ onChange, onSave });
  const readOnlyCompartment = useRef(new Compartment());
  const languageCompartment = useRef(new Compartment());

  useLayoutEffect(() => {
    callbacks.current = { onChange, onSave };
  }, [onChange, onSave]);

  useEffect(() => {
    const host = hostRef.current;
    if (!host) return;
    const initial = initialProps.current;
    const view = new EditorView({
      parent: host,
      state: EditorState.create({
        doc: initial.value,
        extensions: [
          lineNumbers(),
          highlightActiveLineGutter(),
          highlightActiveLine(),
          drawSelection(),
          history(),
          indentOnInput(),
          bracketMatching(),
          search({ top: true }),
          highlightSelectionMatches(),
          EditorView.lineWrapping,
          syntaxHighlighting(classHighlighter),
          languageCompartment.current.of(
            isMarkdown(initial.filename) ? markdown({ base: markdownLanguage, codeLanguages: languages }) : []
          ),
          readOnlyCompartment.current.of(
            [EditorState.readOnly.of(initial.readOnly), EditorView.editable.of(!initial.readOnly)]
          ),
          keymap.of([
            {
              key: "Mod-s",
              preventDefault: true,
              run: () => {
                callbacks.current.onSave?.();
                return true;
              },
            },
            ...defaultKeymap,
            ...historyKeymap,
            ...searchKeymap,
            indentWithTab,
          ]),
          EditorView.updateListener.of((update) => {
            if (!update.docChanged) return;
            if (update.transactions.some((tr) => tr.annotation(ExternalValue))) return;
            callbacks.current.onChange?.(update.state.doc.toString());
          }),
        ],
      }),
    });
    viewRef.current = view;
    return () => {
      view.destroy();
      viewRef.current = null;
    };
  }, []);

  useEffect(() => {
    const view = viewRef.current;
    if (!view) return;
    const current = view.state.doc.toString();
    if (current === value) return;
    const head = Math.min(view.state.selection.main.head, value.length);
    view.dispatch({
      changes: { from: 0, to: current.length, insert: value },
      selection: { anchor: head },
      annotations: ExternalValue.of(true),
    });
  }, [value]);

  useEffect(() => {
    viewRef.current?.dispatch({
      effects: readOnlyCompartment.current.reconfigure([
        EditorState.readOnly.of(readOnly),
        EditorView.editable.of(!readOnly),
      ]),
    });
  }, [readOnly]);

  useEffect(() => {
    if (isMarkdown(filename) || !filename) return;
    const description = LanguageDescription.matchFilename(languages, filename);
    if (!description) return;
    let cancelled = false;
    description
      .load()
      .then((support) => {
        if (!cancelled) viewRef.current?.dispatch({ effects: languageCompartment.current.reconfigure(support) });
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, [filename]);

  return <div ref={hostRef} className={cn("md-source flex min-h-[320px] flex-1 flex-col", className)} />;
}

export default SourceEditor;
