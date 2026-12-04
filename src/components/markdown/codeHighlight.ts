import { classHighlighter, highlightCode } from "@lezer/highlight";

export interface HighlightToken {
  text: string;
  className: string;
}

const CACHE_LIMIT = 200;
const MAX_HIGHLIGHT_CHARS = 100_000;
const cache = new Map<string, HighlightToken[][]>();

const ALIASES: Record<string, string> = {
  sh: "shell",
  bash: "shell",
  zsh: "shell",
  console: "shell",
  ps1: "powershell",
  pwsh: "powershell",
  yml: "yaml",
  js: "javascript",
  ts: "typescript",
  py: "python",
  rs: "rust",
  md: "markdown",
};

/** Highlights code on demand and returns null for unsupported languages or oversized blocks. */
export async function highlightToLines(code: string, language: string): Promise<HighlightToken[][] | null> {
  const name = (ALIASES[language.toLowerCase()] ?? language).trim();
  if (!name || code.length > MAX_HIGHLIGHT_CHARS) return null;
  const key = `${name}\u0000${code}`;
  const cached = cache.get(key);
  if (cached) return cached;

  const [{ LanguageDescription }, { languages }] = await Promise.all([
    import("@codemirror/language"),
    import("@codemirror/language-data"),
  ]);
  const description = LanguageDescription.matchLanguageName(languages, name, true);
  if (!description) return null;
  const support = await description.load();
  const tree = support.language.parser.parse(code);

  const lines: HighlightToken[][] = [[]];
  highlightCode(
    code,
    tree,
    classHighlighter,
    (text, classes) => lines[lines.length - 1].push({ text, className: classes }),
    () => lines.push([])
  );

  cache.set(key, lines);
  if (cache.size > CACHE_LIMIT) {
    const oldest = cache.keys().next().value;
    if (oldest !== undefined) cache.delete(oldest);
  }
  return lines;
}
