import ReactMarkdown, { type Components } from "react-markdown";
import remarkGfm from "remark-gfm";
import type { Root as MdastRoot, Blockquote, Paragraph, Text } from "mdast";
import type { Root as HastRoot, Element, ElementContent } from "hast";
import { AlertTriangle, Info, Lightbulb, MessageSquareWarning, OctagonAlert, type LucideIcon } from "lucide-react";
import { cn } from "../utils";
import { relativeLinkPath } from "../lib/relativeLink";
import { CodeBlock } from "./markdown/CodeBlock";
import { createSlugger, HEADING_ID_PREFIX, SUPPORTS_LOOKBEHIND } from "./markdown/markdownSource";
import "./markdown/markdown.css";

interface SkillMarkdownProps {
  content: string;
  className?: string;
  /** Opens document-relative links with a path that excludes the query and fragment. */
  onRelativeLink?: (path: string) => void;
  /** Preserves source offsets when the caller has masked the frontmatter. */
  keepFrontmatter?: boolean;
}

type AlertType = "note" | "tip" | "important" | "warning" | "caution";

const ALERT_META: Record<AlertType, { icon: LucideIcon; className: string }> = {
  note: { icon: Info, className: "md-alert-note" },
  tip: { icon: Lightbulb, className: "md-alert-tip" },
  important: { icon: MessageSquareWarning, className: "md-alert-important" },
  warning: { icon: AlertTriangle, className: "md-alert-warning" },
  caution: { icon: OctagonAlert, className: "md-alert-caution" },
};

function remarkAlerts() {
  return (tree: MdastRoot) => {
    const visit = (node: { children?: unknown[] }) => {
      for (const child of (node.children ?? []) as { type: string; children?: unknown[] }[]) {
        if (child.type === "blockquote") markAlert(child as Blockquote);
        if (child.children) visit(child);
      }
    };
    visit(tree);
  };
}

function markAlert(quote: Blockquote) {
  const first = quote.children[0] as Paragraph | undefined;
  if (first?.type !== "paragraph") return;
  const lead = first.children[0] as Text | undefined;
  if (lead?.type !== "text") return;
  const match = /^\[!(note|tip|important|warning|caution)\][ \t]*(?:\r?\n|$)/i.exec(lead.value);
  if (!match) return;
  lead.value = lead.value.slice(match[0].length);
  if (!lead.value) first.children.shift();
  if (first.children.length === 0) quote.children.shift();
  quote.data = { ...quote.data, hProperties: { dataAlert: match[1].toLowerCase() } };
}

function hastText(node: ElementContent | HastRoot): string {
  if (node.type === "text") return node.value;
  if ("children" in node) return (node.children as ElementContent[]).map(hastText).join("");
  return "";
}

// Heading IDs let fragment links inside a rendered document scroll to headings.
function rehypeHeadingIds() {
  return (tree: HastRoot) => {
    const slug = createSlugger();
    const visit = (node: HastRoot | Element) => {
      for (const child of node.children) {
        if (child.type !== "element") continue;
        if (/^h[1-6]$/.test(child.tagName)) {
          child.properties = { ...child.properties, id: HEADING_ID_PREFIX + slug(hastText(child)) };
        } else {
          visit(child);
        }
      }
    };
    visit(tree);
  };
}

const REMARK_PLUGINS = SUPPORTS_LOOKBEHIND ? [remarkGfm, remarkAlerts] : [remarkAlerts];
const REHYPE_PLUGINS = [rehypeHeadingIds];

function stripMarkdownFrontmatter(text: string) {
  const content = text.charCodeAt(0) === 0xfeff ? text.slice(1) : text;
  const opening = /^---\r?\n/.exec(content);
  if (!opening) return content;

  const rest = content.slice(opening[0].length);
  const closing = /(?:^|\n)---(?:\r?\n|$)/.exec(rest);
  if (!closing) return content;

  return rest.slice(closing.index + closing[0].length).trimStart();
}

function codeText(node: Element | undefined): { code: string; language?: string } {
  const code = node?.children.find((child): child is Element => child.type === "element" && child.tagName === "code");
  const classes = code?.properties?.className;
  const list = Array.isArray(classes) ? classes.map(String) : typeof classes === "string" ? classes.split(" ") : [];
  const language = list.find((name) => name.startsWith("language-"))?.slice("language-".length);
  return { code: code ? hastText(code) : node ? hastText(node) : "", language };
}

type ClassValue = Parameters<typeof cn>[number];

function withClass<P extends { node?: unknown; className?: string }>(props: P, ...classes: ClassValue[]) {
  const rest: Partial<P> = { ...props };
  delete rest.node;
  return { ...(rest as Omit<P, "node">), className: cn(...classes, props.className) };
}

function buildComponents(onRelativeLink?: (path: string) => void): Components {
  const linkClass = "text-accent-light underline decoration-accent-border underline-offset-4";
  return {
    h1: (props) => <h1 {...withClass(props, "mb-4 scroll-mt-4 text-[20px] font-semibold leading-tight text-primary")} />,
    h2: (props) => (
      <h2
        {...withClass(
          props,
          "mb-3 mt-8 scroll-mt-4 border-b border-border-faint pb-2 first:mt-0 text-[16px] font-semibold leading-tight text-primary"
        )}
      />
    ),
    h3: (props) => (
      <h3 {...withClass(props, "mb-2 mt-6 scroll-mt-4 first:mt-0 text-[14px] font-semibold leading-tight text-primary")} />
    ),
    h4: (props) => (
      <h4 {...withClass(props, "mb-2 mt-5 scroll-mt-4 first:mt-0 text-[13px] font-semibold leading-tight text-primary")} />
    ),
    h5: (props) => (
      <h5 {...withClass(props, "mb-2 mt-4 scroll-mt-4 first:mt-0 text-[13px] font-semibold leading-tight text-secondary")} />
    ),
    h6: (props) => (
      <h6
        {...withClass(props, "mb-2 mt-4 scroll-mt-4 first:mt-0 text-[12px] font-semibold uppercase leading-tight text-muted")}
      />
    ),
    p: (props) => <p {...withClass(props, "mb-4 text-[13px] leading-6 text-secondary")} />,
    a: ({ href, ...rest }) => {
      const props = withClass(rest, linkClass);
      const dangerous = /^(javascript|vbscript|data):/i;
      const safeHref = href && !dangerous.test(href.trim()) ? href : undefined;
      if (safeHref?.startsWith("#")) {
        return (
          <a
            {...props}
            href={safeHref}
            onClick={(e) => {
              // The router uses the URL fragment for navigation.
              e.preventDefault();
              let fragment = safeHref.slice(1);
              try {
                fragment = decodeURIComponent(fragment);
              } catch {
                // Use the original fragment if URL decoding fails.
              }
              const target = (e.currentTarget.closest(".md-doc") ?? document).querySelector(
                `[id="${HEADING_ID_PREFIX}${CSS.escape(fragment)}"]`
              );
              target?.scrollIntoView({ block: "start", behavior: "smooth" });
            }}
          />
        );
      }
      const relativePath = onRelativeLink ? relativeLinkPath(safeHref) : null;
      return (
        <a
          target="_blank"
          rel="noreferrer"
          {...props}
          href={safeHref}
          {...(relativePath !== null && onRelativeLink
            ? {
                onClick: (e: React.MouseEvent<HTMLAnchorElement>) => {
                  e.preventDefault();
                  onRelativeLink(relativePath);
                },
              }
            : {})}
        />
      );
    },
    ul: (props) => {
      const taskList = String(props.className ?? "").includes("contains-task-list");
      return <ul {...withClass(props, "mb-4 space-y-1 text-secondary", taskList ? "list-none pl-1" : "list-disc pl-5")} />;
    },
    ol: (props) => <ol {...withClass(props, "mb-4 list-decimal space-y-1 pl-5 text-secondary")} />,
    li: (props) => (
      <li
        {...withClass(
          props,
          "pl-1 marker:text-muted [&>ol]:mb-0 [&>ol]:mt-1 [&>p]:mb-1 [&>ul]:mb-0 [&>ul]:mt-1",
          String(props.className ?? "").includes("task-list-item") && "flex items-start gap-2 pl-0"
        )}
      />
    ),
    input: (props) => <input {...withClass(props, "md-task-checkbox mt-1.5 shrink-0")} />,
    blockquote: ({ children, ...rest }) => {
      const props = withClass(rest, "mb-4 border-l-2 border-accent-border bg-surface/70 px-4 py-2 text-tertiary italic");
      const alert = (props as Record<string, unknown>)["data-alert"] as AlertType | undefined;
      const meta = alert ? ALERT_META[alert] : undefined;
      if (meta) {
        const Icon = meta.icon;
        return (
          <div className={cn("md-alert mb-4 rounded-lg border-l-2 px-4 py-2.5", meta.className)} role="note">
            <div className="md-alert-title mb-1 flex items-center gap-1.5 text-[12px] font-semibold uppercase">
              <Icon className="h-3.5 w-3.5" />
              {alert}
            </div>
            <div className="[&>*:last-child]:mb-0">{children}</div>
          </div>
        );
      }
      return <blockquote {...props}>{children}</blockquote>;
    },
    hr: (props) => <hr {...withClass(props, "my-6 border-border-subtle")} />,
    img: ({ alt, ...rest }) => (
      <img {...withClass(rest, "my-2 max-w-full rounded-lg border border-border-subtle")} alt={alt ?? ""} />
    ),
    code: (props) => (
      <code {...withClass(props, "rounded bg-surface-hover px-1.5 py-0.5 font-mono text-[12px] text-accent-light")} />
    ),
    pre: ({ node }) => {
      const { code, language } = codeText(node);
      return <CodeBlock code={code} language={language} />;
    },
    table: (props) => (
      <div className="mb-4 overflow-x-auto rounded-xl border border-border-subtle">
        <table {...withClass(props, "min-w-full border-collapse text-left text-[13px]")} />
      </div>
    ),
    thead: (props) => <thead {...withClass(props, "bg-surface-hover text-primary")} />,
    th: (props) => <th {...withClass(props, "border-b border-border-subtle px-3 py-2 font-medium")} />,
    td: (props) => <td {...withClass(props, "border-b border-border-subtle px-3 py-2 text-secondary")} />,
    del: (props) => <del {...withClass(props, "text-muted")} />,
  };
}

export function SkillMarkdown({ content, className, onRelativeLink, keepFrontmatter = false }: SkillMarkdownProps) {
  const markdown = keepFrontmatter ? content : stripMarkdownFrontmatter(content);

  return (
    <article className={cn("md-doc mx-auto w-full max-w-[1240px] text-[13px] leading-6 text-secondary", className)}>
      <ReactMarkdown
        remarkPlugins={REMARK_PLUGINS}
        rehypePlugins={REHYPE_PLUGINS}
        components={buildComponents(onRelativeLink)}
      >
        {markdown}
      </ReactMarkdown>
    </article>
  );
}
