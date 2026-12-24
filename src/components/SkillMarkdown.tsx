import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { openUrl } from "../lib/openUrl";
import { cn } from "../utils";
import { relativeLinkPath } from "../lib/relativeLink";

interface SkillMarkdownProps {
  content: string;
  className?: string;
  /**
   * Called instead of following a relative link (no scheme, not starting
   * with `#` or `/`), with `./`, `?query` and `#fragment` removed. Without
   * it every link behaves as a plain anchor.
   */
  onRelativeLink?: (path: string) => void;
}

// remark-gfm's autolink step compiles a regex with lookbehind on every render.
// WebKit before Safari 16.4 (e.g. an un-updated macOS Monterey) rejects that
// with a SyntaxError, which unmounts the whole app and leaves a blank window —
// the symptom reported in #613. Such engines get plain Markdown instead: no
// tables, task lists or strikethrough, but the skill is readable.
const SUPPORTS_LOOKBEHIND = (() => {
  try {
    new RegExp("(?<=a)b");
    return true;
  } catch {
    return false;
  }
})();
const REMARK_PLUGINS = SUPPORTS_LOOKBEHIND ? [remarkGfm] : [];

function stripMarkdownFrontmatter(content: string) {
  // Same delimiters as the backend: a BOM and spaces after --- are allowed.
  const text = content.replace(/^\uFEFF/, "");
  const opening = /^---[ \t]*\r?\n/.exec(text);
  if (!opening) return content;

  const rest = text.slice(opening[0].length);
  // Match a complete line, including an empty block or a delimiter at EOF.
  const closing = /(?:^|\n)---[ \t]*(?:\r?\n|$)/.exec(rest);
  if (!closing) return content;

  return rest.slice(closing.index + closing[0].length).trimStart();
}

export function SkillMarkdown({ content, className, onRelativeLink }: SkillMarkdownProps) {
  const markdown = stripMarkdownFrontmatter(content);

  return (
    <article className={cn("mx-auto w-full max-w-[1240px] text-[13px] leading-6 text-secondary", className)}>
      <ReactMarkdown
        remarkPlugins={REMARK_PLUGINS}
        components={{
          h1: ({ className, ...props }) => (
            <h1
              className={cn("mb-4 text-[20px] font-semibold leading-tight text-primary", className)}
              {...props}
            />
          ),
          h2: ({ className, ...props }) => (
            <h2
              className={cn("mb-3 mt-8 border-b border-border-faint pb-2 first:mt-0 text-[16px] font-semibold leading-tight text-primary", className)}
              {...props}
            />
          ),
          h3: ({ className, ...props }) => (
            <h3
              className={cn("mb-2 mt-6 first:mt-0 text-[14px] font-semibold leading-tight text-primary", className)}
              {...props}
            />
          ),
          p: ({ className, ...props }) => (
            <p className={cn("mb-4 text-[13px] leading-6 text-secondary", className)} {...props} />
          ),
          a: ({ className, href, ...props }) => {
            const dangerous = /^(javascript|vbscript|data):/i;
            const safeHref = href && !dangerous.test(href.trim()) ? href : undefined;
            const relativePath = onRelativeLink ? relativeLinkPath(safeHref) : null;
            return (
              <a
                className={cn("text-accent-light underline decoration-accent-border underline-offset-4", className)}
                href={safeHref}
                target="_blank"
                rel="noreferrer"
                {...props}
                onClick={(e) => {
                  if (relativePath !== null && onRelativeLink) {
                    e.preventDefault();
                    onRelativeLink(relativePath);
                  } else if (safeHref && /^(https?|mailto):/i.test(safeHref)) {
                    // Left alone, the opener plugin opens it, without what openUrl is for.
                    e.preventDefault();
                    openUrl(safeHref).catch(() => {});
                  }
                }}
              />
            );
          },
          ul: ({ className, ...props }) => (
            <ul className={cn("mb-4 list-disc space-y-1 pl-5 text-secondary", className)} {...props} />
          ),
          ol: ({ className, ...props }) => (
            <ol className={cn("mb-4 list-decimal space-y-1 pl-5 text-secondary", className)} {...props} />
          ),
          li: ({ className, ...props }) => (
            <li className={cn("pl-1 marker:text-muted", className)} {...props} />
          ),
          blockquote: ({ className, ...props }) => (
            <blockquote
              className={cn(
                "mb-4 border-l-2 border-accent-border bg-surface/70 px-4 py-2 text-tertiary italic",
                className
              )}
              {...props}
            />
          ),
          hr: ({ className, ...props }) => (
            <hr className={cn("my-6 border-border-subtle", className)} {...props} />
          ),
          code: ({ className, children, ...props }) => {
            const isBlock = String(className || "").includes("language-");
            if (isBlock) {
              return (
                <code className={cn("block text-[13px] leading-6 text-secondary", className)} {...props}>
                  {children}
                </code>
              );
            }

            return (
              <code
                className={cn(
                  "rounded bg-surface-hover px-1.5 py-0.5 font-mono text-[13px] text-accent-light",
                  className
                )}
                {...props}
              >
                {children}
              </code>
            );
          },
          pre: ({ className, ...props }) => (
            <pre
              className={cn(
                "mb-4 overflow-x-auto rounded-xl border border-border-subtle bg-background px-4 py-3",
                className
              )}
              {...props}
            />
          ),
          table: ({ className, ...props }) => (
            <div className="mb-4 overflow-x-auto rounded-xl border border-border-subtle">
              <table className={cn("min-w-full border-collapse text-left text-[13px]", className)} {...props} />
            </div>
          ),
          thead: ({ className, ...props }) => (
            <thead className={cn("bg-surface-hover text-primary", className)} {...props} />
          ),
          th: ({ className, ...props }) => (
            <th className={cn("border-b border-border-subtle px-3 py-2 font-medium", className)} {...props} />
          ),
          td: ({ className, ...props }) => (
            <td className={cn("border-b border-border-subtle px-3 py-2 text-secondary", className)} {...props} />
          ),
        }}
      >
        {markdown}
      </ReactMarkdown>
    </article>
  );
}
