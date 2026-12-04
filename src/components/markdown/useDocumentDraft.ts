import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import i18n from "i18next";
import { toast } from "sonner";
import type { MarkdownSaveMode } from "../../hooks/useMarkdownPreferences";
import { decodeText, encodeText, type TextCodec } from "./markdownSource";

export type DocumentSaveResult = { status: "saved"; contents: string } | { status: "conflict"; current: string };

/** Saves only while the on-disk text matches `expected`. */
export type DocumentSaveFn = (expected: string, contents: string) => Promise<DocumentSaveResult>;

export type DraftStatus = "idle" | "saving" | "saved" | "error" | "conflict";

const AUTOSAVE_DELAY_MS = 800;

interface StashedDraft {
  baselineRaw: string;
  text: string;
}

const stashedDrafts = new Map<string, StashedDraft>();

export function hasStashedDraft(documentKey: string) {
  return stashedDrafts.has(documentKey);
}

interface Options {
  documentKey: string;
  /** Original file text, including its BOM and line endings. */
  content: string;
  save?: DocumentSaveFn;
  saveMode: MarkdownSaveMode;
  onSaved?: (contents: string) => void;
}

export interface DocumentDraft {
  text: string;
  setText: (text: string) => void;
  savedText: string;
  openedText: string;
  dirty: boolean;
  status: DraftStatus;
  error: string | null;
  conflict: string | null;
  saving: boolean;
  saveNow: () => void;
  discard: () => void;
  reloadFromDisk: () => void;
  overwrite: () => void;
  restoredFromStash: boolean;
}

/** Tracks a document draft across saves, reloads, and conflicts. */
export function useDocumentDraft({ documentKey, content, save, saveMode, onSaved }: Options): DocumentDraft {
  const [initial] = useState(() => {
    const decoded = decodeText(content);
    const stash = stashedDrafts.get(documentKey);
    stashedDrafts.delete(documentKey);
    const restored = !!stash && !!save && stash.text !== decoded.text;
    const conflict = restored && stash.baselineRaw !== content ? content : null;
    return { decoded, restored, conflict, text: restored ? stash.text : decoded.text };
  });

  const [text, setTextState] = useState(initial.text);
  const [savedText, setSavedText] = useState(initial.decoded.text);
  const [openedText, setOpenedText] = useState(initial.decoded.text);
  const [status, setStatus] = useState<DraftStatus>(initial.conflict === null ? "idle" : "conflict");
  const [error, setError] = useState<string | null>(null);
  const [conflict, setConflict] = useState<string | null>(initial.conflict);

  const baselineRawRef = useRef(content);
  const codecRef = useRef<TextCodec>(initial.decoded.codec);
  const textRef = useRef(initial.text);
  const savedTextRef = useRef(initial.decoded.text);
  const conflictRef = useRef<string | null>(initial.conflict);
  const savingRef = useRef(false);
  const pendingRef = useRef(false);
  const mountedRef = useRef(true);
  const latest = useRef({ save, onSaved, saveMode, documentKey });
  useLayoutEffect(() => {
    latest.current = { save, onSaved, saveMode, documentKey };
  });

  const setText = useCallback((next: string) => {
    textRef.current = next;
    setTextState(next);
    setStatus((prev) => (prev === "saved" || prev === "error" ? "idle" : prev));
  }, []);

  const applyBaseline = useCallback((raw: string, replaceDraft: boolean) => {
    const decoded = decodeText(raw);
    baselineRawRef.current = raw;
    codecRef.current = decoded.codec;
    savedTextRef.current = decoded.text;
    setSavedText(decoded.text);
    if (replaceDraft) {
      textRef.current = decoded.text;
      setTextState(decoded.text);
      setOpenedText(decoded.text);
    }
  }, []);

  const runSave = useCallback(async () => {
    const saveFn = latest.current.save;
    if (!saveFn || conflictRef.current !== null) return;
    if (savingRef.current) {
      pendingRef.current = true;
      return;
    }
    const draft = textRef.current;
    if (draft === savedTextRef.current) return;
    savingRef.current = true;
    if (mountedRef.current) setStatus("saving");
    const key = latest.current.documentKey;
    const expected = baselineRawRef.current;
    const keepClosedDraft = (message: string) => {
      if (mountedRef.current) return;
      stashedDrafts.set(key, { baselineRaw: expected, text: textRef.current });
      toast.error(message);
    };
    try {
      const result = await saveFn(expected, encodeText(draft, codecRef.current));
      if (result.status === "saved") {
        applyBaseline(result.contents, false);
        // Update the closed draft's baseline so reopening does not report this save as a conflict.
        const stash = stashedDrafts.get(key);
        if (stash && stash.baselineRaw === expected) stash.baselineRaw = result.contents;
        latest.current.onSaved?.(result.contents);
        if (mountedRef.current) {
          setStatus("saved");
          setError(null);
        }
      } else {
        conflictRef.current = result.current;
        if (mountedRef.current) {
          setConflict(result.current);
          setStatus("conflict");
        }
        keepClosedDraft(i18n.t("markdown.save.closedConflict"));
      }
    } catch (err) {
      const message = err instanceof Error ? err.message : String((err as { message?: string })?.message ?? err);
      if (mountedRef.current) {
        setStatus("error");
        setError(message);
      }
      keepClosedDraft(i18n.t("markdown.save.closedFailed", { error: message }));
    } finally {
      savingRef.current = false;
      if (pendingRef.current) {
        pendingRef.current = false;
        if (textRef.current !== savedTextRef.current) void runSave();
      }
    }
  }, [applyBaseline]);

  useEffect(() => {
    if (content === baselineRawRef.current) return;
    const decoded = decodeText(content);
    if (decoded.text === textRef.current) {
      applyBaseline(content, false);
      conflictRef.current = null;
      setConflict(null);
      setStatus((prev) => (prev === "conflict" ? "idle" : prev));
      return;
    }
    if (textRef.current === savedTextRef.current && conflictRef.current === null) {
      applyBaseline(content, true);
      return;
    }
    conflictRef.current = content;
    setConflict(content);
    setStatus("conflict");
  }, [content, applyBaseline]);

  const dirty = text !== savedText;
  const canSave = !!save;

  // After a failed autosave, wait for the next edit before retrying.
  useEffect(() => {
    if (saveMode !== "auto" || !dirty || conflict !== null || !canSave || status === "error") return;
    const timer = window.setTimeout(() => void runSave(), AUTOSAVE_DELAY_MS);
    return () => window.clearTimeout(timer);
  }, [text, dirty, saveMode, conflict, canSave, status, runSave]);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      const { save: saveFn, saveMode: mode, documentKey: key } = latest.current;
      if (!saveFn || textRef.current === savedTextRef.current) return;
      if (mode === "auto" && conflictRef.current === null) {
        void runSave();
      } else {
        stashedDrafts.set(key, { baselineRaw: baselineRawRef.current, text: textRef.current });
      }
    };
  }, [runSave]);

  const discard = useCallback(() => {
    textRef.current = savedTextRef.current;
    setTextState(savedTextRef.current);
    setStatus("idle");
    setError(null);
  }, []);

  const reloadFromDisk = useCallback(() => {
    const current = conflictRef.current;
    if (current === null) return;
    conflictRef.current = null;
    setConflict(null);
    applyBaseline(current, true);
    setStatus("idle");
  }, [applyBaseline]);

  const overwrite = useCallback(() => {
    const current = conflictRef.current;
    if (current === null) return;
    conflictRef.current = null;
    setConflict(null);
    applyBaseline(current, false);
    setStatus("idle");
    void runSave();
  }, [applyBaseline, runSave]);

  const saveNow = useCallback(() => void runSave(), [runSave]);

  return {
    text,
    setText,
    savedText,
    openedText,
    dirty,
    status,
    error,
    conflict,
    saving: status === "saving",
    saveNow,
    discard,
    reloadFromDisk,
    overwrite,
    restoredFromStash: initial.restored,
  };
}
