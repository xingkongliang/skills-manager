// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { MarkdownDiffView } from "./MarkdownDiffView";

vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string, opts?: Record<string, unknown>) => (opts ? `${key}${JSON.stringify(opts)}` : key),
  }),
}));

vi.mock("../SkillMarkdown", () => ({
  SkillMarkdown: ({ content }: { content: string }) => <div data-markdown>{content}</div>,
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let container: HTMLDivElement;
let root: Root;

beforeEach(() => {
  localStorage.clear();
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
});

afterEach(() => {
  act(() => root.unmount());
  container.remove();
});

const render = (ui: React.ReactElement) => act(() => root.render(ui));
const button = (text: string) =>
  Array.from(container.querySelectorAll<HTMLButtonElement>("button")).find((b) => b.textContent?.includes(text));
const click = (text: string) => {
  const target = button(text);
  if (!target) throw new Error(`no button ${text}`);
  act(() => target.click());
};
const tones = (tone: string) => container.querySelectorAll(`[data-line-tone="${tone}"]`);

const before = Array.from({ length: 30 }, (_, i) => `line ${i + 1}`).join("\n");
const after = before.replace("line 15", "line fifteen");

describe("MarkdownDiffView", () => {
  it("shows an empty state for identical documents", () => {
    render(<MarkdownDiffView original={"a\nb\n"} updated={"a\nb\n"} />);
    expect(container.textContent).toContain("diffView.noDifferences");
    expect(container.querySelector("[data-diff-body]")).toBeNull();
  });

  it("says when only line endings differ", () => {
    render(<MarkdownDiffView original={"a\r\nb\r\n"} updated={"a\nb"} emptyText="Same" />);
    expect(container.textContent).toContain("diffView.lineEndingsOnly");
    expect(container.textContent).not.toContain("Same");
  });

  it("uses the caller's empty text", () => {
    render(<MarkdownDiffView original="a" updated="a" emptyText="Same as library" />);
    expect(container.textContent).toContain("Same as library");
  });

  it("summarizes a pair too large to compare", () => {
    const lines = (tag: string) => Array.from({ length: 10_001 }, (_, i) => `${tag}${i}`).join("\n");
    render(<MarkdownDiffView original={lines("a")} updated={lines("b")} />);
    expect(container.textContent).toContain("common.diffTooLarge");
    expect(container.querySelector("[data-diff-body]")).toBeNull();
  });

  it("defaults to a split source view with wrapping, word highlights, and a summary", () => {
    render(<MarkdownDiffView original={before} updated={after} originalLabel="Library" updatedLabel="Local" />);
    const body = container.querySelector('[data-diff-body="source"]');
    expect(body?.getAttribute("data-layout")).toBe("split");
    expect(body?.getAttribute("data-wrap")).toBe("true");
    expect(button("diffView.wrap")?.getAttribute("aria-pressed")).toBe("true");
    expect(container.textContent).toContain("Library");
    expect(container.textContent).toContain("Local");
    expect(container.textContent).toContain("+1");
    expect(container.textContent).toContain("−1");
    expect(tones("removed")).toHaveLength(1);
    expect(tones("added")).toHaveLength(1);
    expect(container.querySelector(".bg-diff-del-word")?.textContent).toBe("15");
    expect(container.querySelector(".bg-diff-add-word")?.textContent).toBe("fifteen");
  });

  it("toggles line wrapping and remembers the preference", () => {
    render(<MarkdownDiffView original={before} updated={after} />);
    expect(container.querySelector('[data-diff-body="source"]')?.getAttribute("data-wrap")).toBe("true");
    click("diffView.wrap");
    expect(container.querySelector('[data-diff-body="source"]')?.getAttribute("data-wrap")).toBe("false");
    expect(button("diffView.wrap")?.getAttribute("aria-pressed")).toBe("false");
    expect(JSON.parse(localStorage.getItem("skills-manager.diffView")!)).toEqual({
      mode: "source",
      layout: "split",
      wrap: false,
    });
  });

  it("collapses unchanged lines and expands a gap on click", () => {
    render(<MarkdownDiffView original={before} updated={after} />);
    expect(tones("context")).toHaveLength(12);
    const gaps = Array.from(container.querySelectorAll("button")).filter((b) =>
      b.textContent?.includes("diffView.showUnchanged")
    );
    expect(gaps.map((b) => b.textContent)).toEqual([
      'diffView.showUnchanged{"count":11}',
      'diffView.showUnchanged{"count":12}',
    ]);
    act(() => gaps[0].click());
    expect(tones("context")).toHaveLength(34);
    expect(button("diffView.showUnchanged")?.textContent).toBe('diffView.showUnchanged{"count":12}');
  });

  it("switches to the unified layout and remembers it", () => {
    render(<MarkdownDiffView original={before} updated={after} />);
    click("diffView.unified");
    expect(container.querySelector("[data-diff-body]")?.getAttribute("data-layout")).toBe("unified");
    expect(tones("none")).toHaveLength(0);
    expect(JSON.parse(localStorage.getItem("skills-manager.diffView")!)).toEqual({
      mode: "source",
      layout: "unified",
      wrap: true,
    });

    act(() => root.unmount());
    root = createRoot(container);
    render(<MarkdownDiffView original={before} updated={after} />);
    expect(container.querySelector("[data-diff-body]")?.getAttribute("data-layout")).toBe("unified");
  });

  it("lists a run's removed lines before its added lines in the unified layout", () => {
    localStorage.setItem("skills-manager.diffView", JSON.stringify({ mode: "source", layout: "unified" }));
    render(<MarkdownDiffView original={"a\nb\nc\n"} updated={"x\ny\nc\n"} />);
    const order = Array.from(container.querySelectorAll("[data-line-tone]")).map((el) => el.getAttribute("data-line-tone"));
    expect(order).toEqual(["removed", "removed", "added", "added", "context"]);
  });

  it("keeps working when storage holds junk", () => {
    localStorage.setItem("skills-manager.diffView", "{not json");
    render(<MarkdownDiffView original={before} updated={after} />);
    expect(container.querySelector("[data-diff-body]")?.getAttribute("data-layout")).toBe("split");
  });

  it("renders Markdown blocks marked added, removed and changed", () => {
    render(
      <MarkdownDiffView
        original={"# Title\n\nOld text.\n\nGone.\n\nSee [docs][r].\n\n[r]: https://example.com\n"}
        updated={"# Title\n\nNew text.\n\nSee [docs][r].\n\nFresh.\n\n[r]: https://example.com\n"}
      />
    );
    click("diffView.rendered");
    expect(container.querySelector('[data-diff-body="rendered"]')).not.toBeNull();
    expect(button("diffView.split")).toBeUndefined();

    const kinds = Array.from(container.querySelectorAll("[data-block-kind]")).map((el) => el.getAttribute("data-block-kind"));
    expect(kinds).toEqual(["equal", "changed", "removed", "equal", "added"]);
    const equalLink = container.querySelectorAll('[data-block-kind="equal"]')[1];
    expect(equalLink.textContent).toContain("[r]: https://example.com");

    expect(container.querySelector('[data-block-kind="previous"]')).toBeNull();
    click("diffView.showPrevious");
    expect(container.querySelector('[data-block-kind="previous"]')?.textContent).toContain("Old text.");
    expect(container.querySelector('[data-block-kind="changed"]')?.textContent).toContain("New text.");
    click("diffView.hidePrevious");
    expect(container.querySelector('[data-block-kind="previous"]')).toBeNull();
  });

  it("shows a frontmatter change as a properties block with a source diff", () => {
    localStorage.setItem("skills-manager.diffView", JSON.stringify({ mode: "rendered", layout: "split" }));
    render(<MarkdownDiffView original={"---\nname: a\n---\n# T\n"} updated={"---\nname: b\n---\n# T\n"} />);
    const properties = container.querySelector('[data-block-kind="properties"]');
    expect(properties?.textContent).toContain("diffView.propertiesChanged");
    expect(properties?.querySelectorAll('[data-line-tone="removed"]')).toHaveLength(1);
    expect(properties?.querySelectorAll('[data-line-tone="added"]')).toHaveLength(1);
    expect(container.querySelectorAll("[data-diff-body]")).toHaveLength(1);
  });

  it("offers only the source diff for non-Markdown files, whatever was stored", () => {
    localStorage.setItem("skills-manager.diffView", JSON.stringify({ mode: "rendered", layout: "split" }));
    render(<MarkdownDiffView original={"a = 1\n"} updated={"a = 2\n"} markdown={false} />);
    expect(button("diffView.rendered")).toBeUndefined();
    expect(container.querySelector('[data-diff-body="source"]')).not.toBeNull();
  });

  it("keeps every mounted diff on the same view", () => {
    render(
      <>
        <MarkdownDiffView original={before} updated={after} />
        <MarkdownDiffView original={before} updated={after} />
      </>
    );
    click("diffView.unified");
    const layouts = Array.from(container.querySelectorAll("[data-diff-body]")).map((el) => el.getAttribute("data-layout"));
    expect(layouts).toEqual(["unified", "unified"]);
  });
});
