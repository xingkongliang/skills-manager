// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { SkillOverwriteDialog, type SkillOverwriteDialogProps } from "./SkillOverwriteDialog";

vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string, opts?: Record<string, unknown>) => {
      if (key === "install.overwriteDialog.singleMessage") {
        return `A skill named "${String(opts?.name ?? "")}" already exists. Overwriting will replace its contents.`;
      }
      if (key === "install.overwriteDialog.multipleMessage") {
        return `The following ${String(opts?.count ?? 0)} skills already exist. Overwriting all will replace their contents.`;
      }
      return key;
    },
  }),
}));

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

function createProps(overrides: Partial<SkillOverwriteDialogProps> = {}): SkillOverwriteDialogProps {
  return {
    open: true,
    skillNames: ["my-skill"],
    onCancel: vi.fn(),
    onKeepExisting: vi.fn().mockResolvedValue(undefined),
    onOverwrite: vi.fn().mockResolvedValue(undefined),
    ...overrides,
  };
}

describe("SkillOverwriteDialog", () => {
  it("renders nothing when closed or skillNames is empty", async () => {
    await act(async () => root.render(<SkillOverwriteDialog {...createProps({ open: false })} />));
    expect(container.querySelector('[role="alertdialog"]')).toBeNull();

    await act(async () => root.render(<SkillOverwriteDialog {...createProps({ skillNames: [] })} />));
    expect(container.querySelector('[role="alertdialog"]')).toBeNull();
  });

  it("renders single-item inline copy without list and single Overwrite CTA", async () => {
    await act(async () => root.render(<SkillOverwriteDialog {...createProps({ skillNames: ["alpha-skill"] })} />));
    const dialog = container.querySelector('[role="alertdialog"]');
    expect(dialog).not.toBeNull();
    expect(dialog!.textContent).toContain('A skill named "alpha-skill" already exists.');
    expect(dialog!.querySelector("ul")).toBeNull();
    expect(dialog!.textContent).toContain("install.overwriteDialog.overwrite");
    expect(dialog!.textContent).not.toContain("install.overwriteDialog.overwriteAll");
  });

  it("renders multi-item list with titles and Overwrite All CTA for 2+ skills", async () => {
    const names = ["skill-one", "skill-two", "very-long-skill-name-example"];
    await act(async () => root.render(<SkillOverwriteDialog {...createProps({ skillNames: names })} />));
    const dialog = container.querySelector('[role="alertdialog"]')!;
    expect(dialog.textContent).toContain("The following 3 skills already exist.");
    const items = Array.from(dialog.querySelectorAll("ul li span"));
    expect(items).toHaveLength(3);
    expect(items.map((el) => el.getAttribute("title"))).toEqual(names);
    expect(dialog.textContent).toContain("install.overwriteDialog.overwriteAll");
  });

  it("focuses Cancel on open, cancels on Escape/X/backdrop, and restores focus on close", async () => {
    const trigger = document.createElement("button");
    trigger.textContent = "Open";
    document.body.append(trigger);
    trigger.focus();

    const props = createProps();
    await act(async () => root.render(<SkillOverwriteDialog {...props} />));

    const buttons = Array.from(container.querySelectorAll<HTMLButtonElement>("button"));
    const cancelBtn = buttons.find((b) => b.textContent === "common.cancel")!;
    expect(document.activeElement).toBe(cancelBtn);

    // Escape cancels when idle.
    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    });
    expect(props.onCancel).toHaveBeenCalledTimes(1);

    // X close button cancels when idle.
    const closeBtn = container.querySelector<HTMLButtonElement>('button[aria-label="common.close"]')!;
    await act(async () => closeBtn.click());
    expect(props.onCancel).toHaveBeenCalledTimes(2);

    // Closing dialog restores focus to previous trigger.
    await act(async () => root.render(<SkillOverwriteDialog {...props} open={false} />));
    expect(document.activeElement).toBe(trigger);
    trigger.remove();
  });

  it("locks all close and submit paths while Overwrite is running, moves focus to dialog, announces status, and restores focus on failure and close", async () => {
    const trigger = document.createElement("button");
    trigger.textContent = "Install";
    document.body.append(trigger);
    trigger.focus();

    let rejectOverwrite!: (err: Error) => void;
    const onOverwrite = vi.fn(
      () => new Promise<void>((_, reject) => {
        rejectOverwrite = reject;
      }),
    );
    const props = createProps({ onOverwrite });
    await act(async () => root.render(<SkillOverwriteDialog {...props} />));

    const dialog = container.querySelector<HTMLElement>('[role="alertdialog"]')!;
    const statusRegion = dialog.querySelector<HTMLElement>('[role="status"][aria-live="polite"]')!;
    expect(dialog.getAttribute("tabindex")).toBe("-1");
    expect(statusRegion).not.toBeNull();
    expect(statusRegion.textContent).toBe("");

    const buttons = Array.from(container.querySelectorAll<HTMLButtonElement>("button"));
    const overwriteBtn = buttons.find((b) => b.textContent?.includes("install.overwriteDialog.overwrite"))!;
    const keepBtn = buttons.find((b) => b.textContent?.includes("install.overwriteDialog.keepExisting"))!;
    const cancelBtn = buttons.find((b) => b.textContent === "common.cancel")!;
    const actionsBar = overwriteBtn.parentElement!;

    await act(async () => {
      overwriteBtn.focus();
      overwriteBtn.click();
    });

    expect(dialog.getAttribute("aria-busy")).toBeNull();
    expect(actionsBar.getAttribute("aria-busy")).toBe("true");
    expect(dialog.contains(statusRegion)).toBe(true);
    expect(statusRegion.closest('[aria-busy="true"]')).toBeNull();
    expect(overwriteBtn.disabled).toBe(true);
    expect(keepBtn.disabled).toBe(true);
    expect(cancelBtn.disabled).toBe(true);
    expect(document.activeElement).toBe(dialog);
    expect(statusRegion.textContent).toBe("install.overwriteDialog.overwriting");

    // Escape, Tab, and secondary clicks must be ignored while running, keeping focus on dialog.
    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab", bubbles: true }));
      keepBtn.click();
      overwriteBtn.click();
    });
    expect(props.onCancel).not.toHaveBeenCalled();
    expect(props.onKeepExisting).not.toHaveBeenCalled();
    expect(onOverwrite).toHaveBeenCalledTimes(1);
    expect(document.activeElement).toBe(dialog);

    // Rejection unlocks dialog, clears status announcement, and restores focus to Overwrite button.
    await act(async () => {
      rejectOverwrite(new Error("IO failed"));
      await Promise.resolve();
    });
    expect(dialog.getAttribute("aria-busy")).toBeNull();
    expect(actionsBar.getAttribute("aria-busy")).toBeNull();
    expect(cancelBtn.disabled).toBe(false);
    expect(keepBtn.disabled).toBe(false);
    expect(overwriteBtn.disabled).toBe(false);
    expect(statusRegion.textContent).toBe("");
    expect(document.activeElement).toBe(overwriteBtn);

    // Closing dialog afterwards still restores focus to the original trigger control.
    await act(async () => root.render(<SkillOverwriteDialog {...props} open={false} />));
    expect(document.activeElement).toBe(trigger);
    trigger.remove();
  });

  it("moves focus to dialog and announces installing status during Keep Existing, restoring focus to Keep Existing on failure", async () => {
    let resolveKeep!: () => void;
    const onKeepExisting = vi.fn(
      () => new Promise<void>((resolve) => {
        resolveKeep = resolve;
      }),
    );
    const props = createProps({ onKeepExisting });
    await act(async () => root.render(<SkillOverwriteDialog {...props} />));

    const dialog = container.querySelector<HTMLElement>('[role="alertdialog"]')!;
    const statusRegion = dialog.querySelector<HTMLElement>('[role="status"][aria-live="polite"]')!;
    const buttons = Array.from(container.querySelectorAll<HTMLButtonElement>("button"));
    const keepBtn = buttons.find((b) => b.textContent?.includes("install.overwriteDialog.keepExisting"))!;
    const actionsBar = keepBtn.parentElement!;

    await act(async () => {
      keepBtn.focus();
      keepBtn.click();
    });

    expect(dialog.getAttribute("aria-busy")).toBeNull();
    expect(actionsBar.getAttribute("aria-busy")).toBe("true");
    expect(dialog.contains(statusRegion)).toBe(true);
    expect(statusRegion.closest('[aria-busy="true"]')).toBeNull();
    expect(document.activeElement).toBe(dialog);
    expect(statusRegion.textContent).toBe("install.overwriteDialog.installing");

    // Unlocking while dialog remains open (e.g. caller handled error and kept dialog open)
    // restores focus to the Keep Existing button.
    await act(async () => {
      resolveKeep();
      await Promise.resolve();
    });
    expect(dialog.getAttribute("aria-busy")).toBeNull();
    expect(actionsBar.getAttribute("aria-busy")).toBeNull();
    expect(statusRegion.textContent).toBe("");
    expect(document.activeElement).toBe(keepBtn);
  });

  it("applies high-visibility focus rings, accessible danger button styling, and dark scrollbar color-scheme", async () => {
    const names = ["skill-one", "skill-two"];
    await act(async () => root.render(<SkillOverwriteDialog {...createProps({ skillNames: names })} />));

    const dialog = container.querySelector<HTMLElement>('[role="alertdialog"]')!;
    const buttons = Array.from(dialog.querySelectorAll<HTMLButtonElement>("button"));
    expect(buttons).toHaveLength(4);

    for (const button of buttons) {
      expect(button.className).toContain("focus-visible:ring-2");
      expect(button.className).toContain("focus-visible:ring-accent");
      expect(button.className).not.toContain("focus-visible:ring-border");
      expect(button.className).not.toContain("focus-visible:ring-red-500/50");
    }

    const overwriteBtn = buttons.find((b) => b.textContent?.includes("install.overwriteDialog.overwriteAll"))!;
    expect(overwriteBtn.className).toContain("bg-danger");
    expect(overwriteBtn.className).toContain("text-white");
    expect(overwriteBtn.className).toContain("hover:bg-red-700");
    expect(overwriteBtn.className).toContain("dark:text-background");
    expect(overwriteBtn.className).toContain("dark:hover:bg-red-400");

    const scrollContainer = dialog.querySelector("ul")!.parentElement!;
    expect(scrollContainer.className).toContain("dark:[color-scheme:dark]");
    expect(scrollContainer.style.scrollbarGutter).toBe("stable");
  });
});
