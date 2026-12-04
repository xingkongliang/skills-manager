// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { DocumentPanel } from "./DocumentPanel";
import { buildFileTree } from "./documentTree";

vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: (key: string) => key }) }));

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
});

describe("buildFileTree", () => {
  it("pins the main document first and nests subdirectories", () => {
    const tree = buildFileTree(
      [
        { relative_path: "scripts/run.sh", size: 42, executable: true },
        { relative_path: "README.md", size: 12, executable: false },
        { relative_path: "SKILL.md", size: 100, executable: false },
        { relative_path: "references/nested/guide.md", size: 20, executable: false },
      ],
      "SKILL.md"
    );
    expect(tree.map((n) => `${n.kind}:${n.name}`)).toEqual([
      "file:SKILL.md",
      "dir:references",
      "dir:scripts",
      "file:README.md",
    ]);
  });
});

describe("DocumentPanel", () => {
  it("switches files and copies and toggles collapse", async () => {
    const onSelectFile = vi.fn();
    const onSelectCopy = vi.fn();
    const onToggleCollapse = vi.fn();

    await act(async () =>
      root.render(
        <DocumentPanel
          collapsed={false}
          onToggleCollapse={onToggleCollapse}
          files={{
            mainFilename: "SKILL.md",
            files: [
              { relative_path: "SKILL.md", size: 10, executable: false },
              { relative_path: "references/a.md", size: 20, executable: false },
            ],
            failed: false,
            selectedPath: "SKILL.md",
            onSelectFile,
          }}
          copies={[
            {
              id: "library",
              label: "Library copy",
              icon: "library",
              readOnly: true,
              active: false,
              onSelect: onSelectCopy,
            },
          ]}
        />
      )
    );

    const buttons = [...container.querySelectorAll<HTMLButtonElement>("button")];
    const fileBtn = buttons.find((b) => b.textContent?.includes("a.md"))!;
    await act(async () => fileBtn.click());
    expect(onSelectFile).toHaveBeenCalledWith("references/a.md");

    const copyBtn = buttons.find((b) => b.textContent?.includes("Library copy"))!;
    await act(async () => copyBtn.click());
    expect(onSelectCopy).toHaveBeenCalledTimes(1);

    const collapseBtn = container.querySelector<HTMLButtonElement>('button[aria-label="markdown.panel.collapse"]')!;
    await act(async () => collapseBtn.click());
    expect(onToggleCollapse).toHaveBeenCalledTimes(1);
  });

  it("omits the Copies section when there are no copy entries", async () => {
    await act(async () =>
      root.render(
        <DocumentPanel
          collapsed={false}
          onToggleCollapse={() => {}}
          files={{
            mainFilename: "SKILL.md",
            files: [{ relative_path: "SKILL.md", size: 10, executable: false }],
            failed: false,
            selectedPath: "SKILL.md",
            onSelectFile: () => {},
          }}
        />
      )
    );
    expect(container.textContent).toContain("markdown.panel.files");
    expect(container.textContent).not.toContain("markdown.panel.copies");
  });

  it("renders a compact icon rail when collapsed", async () => {
    const onSelectCopy = vi.fn();
    const onToggleCollapse = vi.fn();

    await act(async () =>
      root.render(
        <DocumentPanel
          collapsed={true}
          onToggleCollapse={onToggleCollapse}
          copies={[
            { id: "local", label: "This copy", icon: "local", active: true, onSelect: () => {} },
            { id: "center", label: "Library copy", icon: "library", active: false, onSelect: onSelectCopy },
          ]}
        />
      )
    );

    expect(container.querySelector("nav")?.getAttribute("data-panel-collapsed")).toBe("true");
    const copyBtn = container.querySelector<HTMLButtonElement>('button[aria-label="Library copy"]')!;
    await act(async () => copyBtn.click());
    expect(onSelectCopy).toHaveBeenCalledTimes(1);

    const expandBtn = container.querySelector<HTMLButtonElement>('button[aria-label="markdown.panel.expand"]')!;
    await act(async () => expandBtn.click());
    expect(onToggleCollapse).toHaveBeenCalledTimes(1);
  });
});
