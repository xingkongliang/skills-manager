import { useEffect, useState } from "react";
import { Check, Copy, WrapText } from "lucide-react";
import { useTranslation } from "react-i18next";
import { cn } from "../../utils";
import { copyText } from "./clipboard";
import { highlightToLines, type HighlightToken } from "./codeHighlight";

interface Props {
  code: string;
  language?: string;
}

/** Displays a code block and loads syntax highlighting on demand. */
export function CodeBlock({ code, language }: Props) {
  const { t } = useTranslation();
  const [wrap, setWrap] = useState(false);
  const [copied, setCopied] = useState(false);
  const [highlighted, setHighlighted] = useState<{ key: string; lines: HighlightToken[][] } | null>(null);
  const text = code.replace(/\n$/, "");
  const key = `${language ?? ""}\u0000${text}`;

  useEffect(() => {
    if (!language) return;
    let cancelled = false;
    highlightToLines(text, language)
      .then((lines) => {
        if (!cancelled && lines) setHighlighted({ key, lines });
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, [key, language, text]);

  useEffect(() => {
    if (!copied) return;
    const timer = window.setTimeout(() => setCopied(false), 1200);
    return () => window.clearTimeout(timer);
  }, [copied]);

  const lines = highlighted?.key === key ? highlighted.lines : null;

  return (
    <div className="md-code mb-4 overflow-hidden rounded-xl border border-border-subtle bg-background">
      <div className="flex h-8 items-center gap-1 border-b border-border-faint pl-3 pr-1.5">
        <span className="min-w-0 flex-1 truncate font-mono text-[11px] text-muted">{language || t("markdown.code.plainText")}</span>
        <button
          type="button"
          title={t("markdown.code.wrap")}
          aria-pressed={wrap}
          onClick={() => setWrap((prev) => !prev)}
          className={cn(
            "flex h-6 w-6 items-center justify-center rounded-md text-muted transition-colors hover:bg-surface-hover hover:text-secondary",
            wrap && "bg-surface-active text-secondary"
          )}
        >
          <WrapText className="h-3.5 w-3.5" />
        </button>
        <button
          type="button"
          title={copied ? t("markdown.code.copied") : t("markdown.code.copy")}
          onClick={() => {
            copyText(text).then((ok) => setCopied(ok));
          }}
          className="flex h-6 w-6 items-center justify-center rounded-md text-muted transition-colors hover:bg-surface-hover hover:text-secondary"
        >
          {copied ? <Check className="h-3.5 w-3.5 text-accent-light" /> : <Copy className="h-3.5 w-3.5" />}
        </button>
      </div>
      <pre
        className={cn(
          "px-4 py-3 font-mono text-[12px] leading-5 text-secondary",
          wrap ? "whitespace-pre-wrap break-words" : "overflow-x-auto"
        )}
      >
        <code>
          {lines
            ? lines.map((line, lineIndex) => (
                <span key={lineIndex}>
                  {line.map((token, tokenIndex) =>
                    token.className ? (
                      <span key={tokenIndex} className={token.className}>
                        {token.text}
                      </span>
                    ) : (
                      token.text
                    )
                  )}
                  {lineIndex < lines.length - 1 ? "\n" : null}
                </span>
              ))
            : text}
        </code>
      </pre>
    </div>
  );
}
