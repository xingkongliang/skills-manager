// @vitest-environment jsdom
import { act } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { cleanup, mount } from "../test-utils/mount";
import * as api from "../lib/tauri";
import type { AiSettings } from "../lib/tauri";
import { AiOrganizationSettings } from "./AiOrganizationSettings";

vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));

vi.mock("../lib/tauri", () => ({
  getAiSettings: vi.fn(),
  saveAiSettings: vi.fn(),
  testAiConnection: vi.fn(),
}));

const saved: AiSettings = {
  enabled: true,
  provider: "openai",
  baseUrl: "https://api.openai.com/v1",
  model: "gpt-4.1-mini",
  apiKey: "sk-test",
  cliCommand: "",
  customPrompt: "原则",
};

function setValue(
  el: HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement,
  value: string,
) {
  const setter = Object.getOwnPropertyDescriptor(
    Object.getPrototypeOf(el) as object,
    "value",
  )?.set;
  setter?.call(el, value);
  el.dispatchEvent(new Event(el instanceof HTMLSelectElement ? "change" : "input", { bubbles: true }));
}

async function renderSettings() {
  const node = mount(<AiOrganizationSettings />);
  await act(async () => {});
  return node;
}

beforeEach(() => {
  vi.restoreAllMocks();
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

it("loads_saved_settings_and_switches_api_cli_fields", async () => {
  vi.spyOn(api, "getAiSettings").mockResolvedValue(saved);
  const node = await renderSettings();

  expect(api.getAiSettings).toHaveBeenCalledTimes(1);
  expect(node.querySelector<HTMLInputElement>("#ai-enabled")?.checked).toBe(true);
  expect(node.querySelector<HTMLTextAreaElement>("#ai-custom-prompt")?.value).toBe("原则");

  const baseUrl = node.querySelector<HTMLInputElement>("#ai-base-url");
  const apiKey = node.querySelector<HTMLInputElement>("#ai-api-key");
  expect(baseUrl?.value).toBe("https://api.openai.com/v1");
  expect(apiKey?.value).toBe("sk-test");
  expect(apiKey?.type).toBe("password");
  expect(node.querySelector("#ai-cli-command")).toBeNull();

  const select = node.querySelector<HTMLSelectElement>("#ai-provider")!;
  expect(select.options).toHaveLength(10);
  await act(async () => {
    setValue(select, "bailian-cli");
  });

  expect(node.querySelector<HTMLInputElement>("#ai-cli-command")?.value).toBe("bailian");
  expect(node.querySelector("#ai-api-key")).toBeNull();
  expect(node.querySelector("#ai-base-url")).toBeNull();
});

it("saves_edited_settings_and_shows_success", async () => {
  vi.spyOn(api, "getAiSettings").mockResolvedValue(saved);
  const save = vi.spyOn(api, "saveAiSettings").mockImplementation(async (settings) => settings);
  const node = await renderSettings();

  const prompt = node.querySelector<HTMLTextAreaElement>("#ai-custom-prompt")!;
  await act(async () => {
    setValue(prompt, "新的原则");
  });

  const saveButton = [...node.querySelectorAll("button")].find(
    (button) => button.textContent === "settings.ai.save",
  );
  expect(saveButton).toBeTruthy();
  await act(async () => {
    saveButton!.click();
  });

  expect(save).toHaveBeenCalledWith({ ...saved, customPrompt: "新的原则" });
  expect(node.textContent).toContain("settings.ai.saveSuccess");
});

it("tests_connection_and_shows_result", async () => {
  vi.spyOn(api, "getAiSettings").mockResolvedValue(saved);
  const test = vi.spyOn(api, "testAiConnection").mockResolvedValue({
    ok: false,
    message: "无效密钥",
    latencyMs: 12,
    model: "gpt",
  });
  const node = await renderSettings();

  const testButton = [...node.querySelectorAll("button")].find(
    (button) => button.textContent === "settings.ai.test",
  );
  expect(testButton).toBeTruthy();
  await act(async () => {
    testButton!.click();
  });

  expect(test).toHaveBeenCalledWith(saved);
  expect(node.textContent).toContain("settings.ai.testFailed");
  expect(node.textContent).toContain("无效密钥");
  expect(node.textContent).toContain("12 ms");
  expect(node.textContent).toContain("gpt");
});

it("shows_load_error_without_crashing", async () => {
  vi.spyOn(api, "getAiSettings").mockRejectedValue({ kind: "io", message: "磁盘错误" });
  const node = await renderSettings();

  expect(node.textContent).toContain("settings.ai.loadFailed");
  expect(node.textContent).toContain("磁盘错误");
  expect(node.querySelector("#ai-custom-prompt")).toBeNull();
});
