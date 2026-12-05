import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import i18n from "i18next";
import { toast } from "sonner";
import { decodeText, encodeText, type TextCodec } from "./markdownSource";

export type DocumentSaveResult = { status: "saved"; contents: string } | { status: "conflict"; current: string };

/** Saves only while the on-disk text matches `expected`. */
export type DocumentSaveFn = (expected: string, contents: string) => Promise<DocumentSaveResult>;

export type DraftStatus = "idle" | "saving" | "saved" | "error" | "conflict";

interface StashedDraft {
  /** The file text the draft was written against. */
  baselineRaw: string;
  text: string;
  /** The file changed under the draft; only an explicit overwrite may save it. */
  conflict?: boolean;
  save?: DocumentSaveFn;
  onSaved?: (contents: string) => void;
}

const stashedDrafts = new Map<string, StashedDraft>();
/** Open drafts by document key; each entry saves its pending edits. */
const openDrafts = new Map<string, () => Promise<boolean>>();
/** Writes still running, by document key, so no two overlap for one file. */
const savesInFlight = new Map<string, Promise<unknown>>();

function trackSave<T>(key: string, write: Promise<T>): Promise<T> {
  savesInFlight.set(key, write);
  const clear = () => {
    if (savesInFlight.get(key) === write) savesInFlight.delete(key);
  };
  write.then(clear, clear);
  return write;
}

async function settleSaves(key: string) {
  for (let write = savesInFlight.get(key); write; write = savesInFlight.get(key)) {
    await write.catch(() => {});
    // A queued save starts as the last one settles; let it register.
    await Promise.resolve();
  }
}

export function hasStashedDraft(documentKey: string) {
  return stashedDrafts.has(documentKey);
}

/**
 * Saves every open and closed draft whose key starts with `prefix`. Resolves
 * to the keys that could not be saved; their edits stay in their drafts.
 */
export async function saveDrafts(prefix: string): Promise<string[]> {
  const failed = new Set<string>();
  const flushOpen = async () => {
    for (const [key, flush] of [...openDrafts]) {
      if (key.startsWith(prefix) && !failed.has(key) && !(await flush())) failed.add(key);
    }
  };
  await flushOpen();
  for (const key of [...stashedDrafts.keys()]) {
    if (key.startsWith(prefix) && !failed.has(key) && !(await saveStashed(key))) failed.add(key);
  }
  // Edits made in the open document while the closed ones were saving.
  await flushOpen();
  return [...failed];
}

async function saveStashed(key: string): Promise<boolean> {
  // A save started as the document closed may still be running; it updates
  // or clears the stash when it lands.
  await settleSaves(key);
  const stash = stashedDrafts.get(key);
  if (!stash) return true;
  if (stash.conflict) return false;
  const baseline = decodeText(stash.baselineRaw);
  if (baseline.text === stash.text) {
    stashedDrafts.delete(key);
    return true;
  }
  if (!stash.save) return true;
  try {
    const result = await trackSave(key, stash.save(stash.baselineRaw, encodeText(stash.text, baseline.codec)));
    if (result.status !== "saved") {
      stash.conflict = true;
      return false;
    }
    if (stashedDrafts.get(key) === stash) stashedDrafts.delete(key);
    stash.onSaved?.(result.contents);
    return true;
  } catch {
    return false;
  }
}

interface Options {
  documentKey: string;
  /** Original file text, including its BOM and line endings. */
  content: string;
  save?: DocumentSaveFn;
  onSaved?: (contents: string) => void;
  /** Saves pending edits when the document closes, instead of only keeping them as a draft. */
  saveOnClose?: boolean;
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
export function useDocumentDraft({ documentKey, content, save, onSaved, saveOnClose = false }: Options): DocumentDraft {
  const [initial] = useState(() => {
    const decoded = decodeText(content);
    const stash = stashedDrafts.get(documentKey);
    const restored = !!stash && !!save && stash.text !== decoded.text;
    const conflict = restored && (stash.conflict || stash.baselineRaw !== content) ? content : null;
    // A draft in conflict keeps the text it was written against, so closing
    // it again cannot pass the newer file off as its baseline.
    const baselineRaw = conflict !== null ? stash!.baselineRaw : content;
    return { decoded, restored, conflict, baselineRaw, text: restored ? stash.text : decoded.text };
  });

  const [text, setTextState] = useState(initial.text);
  const [savedText, setSavedText] = useState(initial.decoded.text);
  const [openedText, setOpenedText] = useState(initial.decoded.text);
  const [status, setStatus] = useState<DraftStatus>(initial.conflict === null ? "idle" : "conflict");
  const [error, setError] = useState<string | null>(null);
  const [conflict, setConflict] = useState<string | null>(initial.conflict);

  const baselineRawRef = useRef(initial.baselineRaw);
  const codecRef = useRef<TextCodec>(initial.decoded.codec);
  const textRef = useRef(initial.text);
  const savedTextRef = useRef(initial.decoded.text);
  const conflictRef = useRef<string | null>(initial.conflict);
  const savingRef = useRef(false);
  const inFlightRef = useRef<Promise<boolean> | null>(null);
  const pendingRef = useRef<string | null>(null);
  const mountedRef = useRef(true);
  const latest = useRef({ save, onSaved, documentKey, saveOnClose });
  useLayoutEffect(() => {
    latest.current = { save, onSaved, documentKey, saveOnClose };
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

  const runSave = useCallback(async (draft = textRef.current): Promise<boolean> => {
    const saveFn = latest.current.save;
    if (!saveFn || conflictRef.current !== null) return false;
    if (savingRef.current) {
      pendingRef.current = draft;
      return false;
    }
    if (draft === savedTextRef.current) return true;
    savingRef.current = true;
    let resolveRun: (saved: boolean) => void = () => {};
    inFlightRef.current = new Promise<boolean>((resolve) => { resolveRun = resolve; });
    let saved = false;
    if (mountedRef.current) setStatus("saving");
    const key = latest.current.documentKey;
    const expected = baselineRawRef.current;
    try {
      const result = await trackSave(key, saveFn(expected, encodeText(draft, codecRef.current)));
      if (result.status === "saved") {
        saved = true;
        applyBaseline(result.contents, false);
        // Update the closed draft's baseline so reopening does not report this save as a conflict.
        const stash = stashedDrafts.get(key);
        if (stash && stash.baselineRaw === expected) {
          if (stash.text === draft) stashedDrafts.delete(key);
          else stash.baselineRaw = result.contents;
        }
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
        } else {
          const stash = stashedDrafts.get(key);
          if (stash) stash.conflict = true;
          toast.error(i18n.t("markdown.save.closedConflict"));
        }
      }
    } catch (err) {
      const message = err instanceof Error ? err.message : String((err as { message?: string })?.message ?? err);
      if (mountedRef.current) {
        setStatus("error");
        setError(message);
      } else {
        toast.error(i18n.t("markdown.save.closedFailed", { error: message }));
      }
    } finally {
      savingRef.current = false;
      inFlightRef.current = null;
      resolveRun(saved);
      const pending = pendingRef.current;
      pendingRef.current = null;
      if (pending !== null) void runSave(pending);
    }
    return saved;
  }, [applyBaseline]);

  /** Saves the current text, waiting for any save already running. */
  const flush = useCallback(async (): Promise<boolean> => {
    if (!latest.current.save) return true;
    for (;;) {
      if (conflictRef.current !== null) return false;
      const inFlight = inFlightRef.current;
      if (inFlight) {
        await inFlight;
        continue;
      }
      if (pendingRef.current !== null) {
        await Promise.resolve();
        continue;
      }
      if (textRef.current === savedTextRef.current) return true;
      if (!(await runSave())) return false;
    }
  }, [runSave]);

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

  const flushRef = useRef(flush);
  const runSaveRef = useRef(runSave);
  useLayoutEffect(() => {
    flushRef.current = flush;
    runSaveRef.current = runSave;
  });

  useEffect(() => {
    mountedRef.current = true;
    const openKey = latest.current.documentKey;
    stashedDrafts.delete(openKey);
    const flushOpen = () => flushRef.current();
    openDrafts.set(openKey, flushOpen);
    return () => {
      mountedRef.current = false;
      if (openDrafts.get(openKey) === flushOpen) openDrafts.delete(openKey);
      const { save: saveFn, onSaved: onSavedFn, documentKey: key, saveOnClose: saveWhenClosed } = latest.current;
      if (!saveFn || (!savingRef.current && textRef.current === savedTextRef.current)) return;
      // The draft stays stashed until a save lands, so a failed save loses nothing.
      stashedDrafts.set(key, {
        baselineRaw: baselineRawRef.current,
        text: textRef.current,
        conflict: conflictRef.current !== null,
        save: saveFn,
        onSaved: onSavedFn,
      });
      if (saveWhenClosed && conflictRef.current === null) void runSaveRef.current();
    };
  }, []);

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
