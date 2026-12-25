// @vitest-environment jsdom
import { act, useState } from "react";
import { afterEach, expect, it, vi } from "vitest";
import { mount, cleanup } from "../test-utils/mount";
import { ConfirmDialog } from "../components/ConfirmDialog";
import { useMultiSelect } from "./useMultiSelect";

vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: (key: string) => key }) }));

const items = ["a", "b"];
const itself = (item: string) => item;
function Page() {
  const { isMultiSelect, setIsMultiSelect, selectedIds, toggleSelect } = useMultiSelect({
    items, filtered: items, getKey: itself, isItemActive: () => true, filterSignal: "",
  });
  const [asking, setAsking] = useState(false);
  return (
    <>
      <button onClick={() => setIsMultiSelect(true)}>select</button>
      <button onClick={() => toggleSelect("a")}>pick</button>
      <button onClick={() => setAsking(true)}>ask</button>
      <output>{`${isMultiSelect} ${[...selectedIds]}`}</output>
      <ConfirmDialog open={asking} message="sure?" onClose={() => setAsking(false)} onConfirm={async () => {}} />
    </>
  );
}

afterEach(cleanup);

it("keeps the selection when Escape closes a dialog on top", () => {
  const node = mount(<Page />);
  const press = (name: string) => act(() =>
    Array.from(node.querySelectorAll("button")).find((b) => b.textContent === name)!.click());
  const escape = () => act(() => {
    document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
  });
  ["select", "pick", "ask"].forEach(press);
  escape();
  expect(node.textContent).not.toContain("sure?");
  expect(node.querySelector("output")!.textContent).toBe("true a");
  escape();
  expect(node.querySelector("output")!.textContent).toBe("false ");
});
