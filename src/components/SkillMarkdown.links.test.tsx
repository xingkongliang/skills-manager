// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { SkillMarkdown } from "./SkillMarkdown";

const openUrl = vi.hoisted(() => vi.fn(async () => {}));
vi.mock("../lib/openUrl", () => ({ openUrl }));

const content = "See [notes](./references/notes.md#top) and [site](https://example.com).";

let container: HTMLDivElement;
let root: Root;

beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
});

afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

/** Clicks the link and reports whether something cancelled the navigation. */
function click(text: string): boolean {
  const link = [...container.querySelectorAll("a")].find((a) => a.textContent === text)!;
  const event = new MouseEvent("click", { bubbles: true, cancelable: true });
  link.dispatchEvent(event);
  return event.defaultPrevented;
}

describe("SkillMarkdown links", () => {
  it("hands a relative link to onRelativeLink instead of following it", async () => {
    const onRelativeLink = vi.fn();
    await act(async () => root.render(<SkillMarkdown content={content} onRelativeLink={onRelativeLink} />));
    expect(click("notes")).toBe(true);
    expect(onRelativeLink).toHaveBeenCalledWith("references/notes.md");
    expect(openUrl).not.toHaveBeenCalled();
    click("site");
    expect(onRelativeLink).toHaveBeenCalledTimes(1);
  });

  it("leaves a relative link alone without onRelativeLink", async () => {
    await act(async () => root.render(<SkillMarkdown content={content} />));
    expect(click("notes")).toBe(false);
  });

  // Left to the opener plugin, it would not open in the Linux AppImage (#708).
  it("opens a web link through the app's own command", async () => {
    await act(async () => root.render(<SkillMarkdown content={content} />));
    expect(click("site")).toBe(true);
    expect(openUrl).toHaveBeenCalledWith("https://example.com");
  });
});
