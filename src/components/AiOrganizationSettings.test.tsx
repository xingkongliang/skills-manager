// @vitest-environment jsdom
import { act } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { cleanup, mount } from "../test-utils/mount";
import * as api from "../lib/tauri";
import type { AiConnectionTest, AiSettings } from "../lib/tauri";
import { AiOrganizationSettings } from "./AiOrganizationSettings";

vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));

vi.mock("../lib/tauri", () => ({
  getAiSettings: vi.fn(),
  saveAiSettings: vi.fn(),
  testAiConnection: vi.fn(),
}));

// Backend never sends the stored key back to the UI: apiKey is "" and hasApiKey flags it.
const saved: AiSettings = {
  enabled: true,
  provider: "openai",
  baseUrl: "https://api.openai.com/v1",
  model: "gpt-4.1-mini",
  apiKey: "",
  hasApiKey: true,
  cliCommand: "",
  customPrompt: "原则",
};

const successResult: AiConnectionTest = {
  ok: true,
  message: "连接成功",
  latencyMs: 42,
  model: "gpt-4.1-mini",
};

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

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

function getButton(node: HTMLElement, text: string): HTMLButtonElement {
  const button = [...node.querySelectorAll("button")].find(
    (candidate) => candidate.textContent === text,
  );
  if (!button) throw new Error(`button not found: ${text}`);
  return button;
}

function query(node: HTMLElement, selector: string): HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement {
  const el = node.querySelector<HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement>(selector);
  if (!el) throw new Error(`element not found: ${selector}`);
  return el;
}

async function renderSettings() {
  const node = mount(<AiOrganizationSettings />);
  await act(async () => {});
  return node;
}

beforeEach(() => {
  vi.restoreAllMocks();
  vi.clearAllMocks();
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.clearAllMocks();
});

it("loads_redacted_settings_and_hides_saved_api_key", async () => {
  vi.spyOn(api, "getAiSettings").mockResolvedValue(saved);
  const node = await renderSettings();

  expect(api.getAiSettings).toHaveBeenCalledTimes(1);
  expect(node.querySelector<HTMLInputElement>("#ai-enabled")?.checked).toBe(true);
  expect(node.querySelector<HTMLTextAreaElement>("#ai-custom-prompt")?.value).toBe("原则");

  const baseUrl = node.querySelector<HTMLInputElement>("#ai-base-url");
  const apiKey = node.querySelector<HTMLInputElement>("#ai-api-key");
  expect(baseUrl?.value).toBe("https://api.openai.com/v1");
  expect(apiKey?.value).toBe("");
  expect(apiKey?.type).toBe("password");
  expect(apiKey?.placeholder).toBe("settings.ai.apiKeySavedPlaceholder");
  expect(node.querySelector("#ai-cli-command")).toBeNull();
  expect(getButton(node, "settings.ai.test").disabled).toBe(false);
  expect(getButton(node, "settings.ai.save").disabled).toBe(false);

  const select = node.querySelector<HTMLSelectElement>("#ai-provider")!;
  expect(select.options).toHaveLength(10);
  await act(async () => {
    setValue(select, "bailian-cli");
  });

  expect(node.querySelector<HTMLInputElement>("#ai-cli-command")?.value).toBe("bailian");
  expect(node.querySelector("#ai-api-key")).toBeNull();
  expect(node.querySelector("#ai-base-url")).toBeNull();
  expect(getButton(node, "settings.ai.test").disabled).toBe(true);
  expect(node.textContent).toContain("settings.ai.unsavedTestHint");
});

it("tests_with_redacted_snapshot_and_renders_localized_success_without_backend_message", async () => {
  vi.spyOn(api, "getAiSettings").mockResolvedValue(saved);
  const test = vi.spyOn(api, "testAiConnection").mockResolvedValue(successResult);
  const node = await renderSettings();

  await act(async () => {
    getButton(node, "settings.ai.test").click();
  });

  expect(test).toHaveBeenCalledWith(saved);
  expect(test).toHaveBeenCalledWith(expect.objectContaining({ apiKey: "" }));
  const status = node.querySelector('[role="status"]');
  expect(status?.textContent).toContain("settings.ai.testSuccess");
  expect(status?.textContent).toContain("42 ms");
  expect(status?.textContent).toContain("gpt-4.1-mini");
  expect(status?.textContent).not.toContain("连接成功");
  expect(node.querySelector('[role="alert"]')).toBeNull();
});

it("shows_failed_connection_as_alert_with_message", async () => {
  vi.spyOn(api, "getAiSettings").mockResolvedValue(saved);
  const test = vi.spyOn(api, "testAiConnection").mockResolvedValue({
    ok: false,
    message: "无效密钥",
    latencyMs: 12,
    model: "gpt",
  });
  const node = await renderSettings();

  await act(async () => {
    getButton(node, "settings.ai.test").click();
  });

  expect(test).toHaveBeenCalledWith(saved);
  const alert = node.querySelector('[role="alert"]');
  expect(alert?.textContent).toContain("settings.ai.testFailed");
  expect(alert?.textContent).toContain("无效密钥");
  expect(alert?.textContent).toContain("12 ms");
  expect(alert?.textContent).toContain("gpt");
  expect(node.querySelector('[role="status"]')).toBeNull();
});

it("typing_an_api_key_disables_test_until_saved_then_clears_and_restores_placeholder", async () => {
  vi.spyOn(api, "getAiSettings").mockResolvedValue(saved);
  const save = vi.spyOn(api, "saveAiSettings").mockResolvedValue({ ...saved, apiKey: "", hasApiKey: true });
  const node = await renderSettings();

  const apiKey = query(node, "#ai-api-key") as HTMLInputElement;
  await act(async () => {
    setValue(apiKey, "sk-new");
  });

  expect(apiKey.value).toBe("sk-new");
  expect(getButton(node, "settings.ai.test").disabled).toBe(true);
  expect(node.textContent).toContain("settings.ai.unsavedTestHint");
  const saveButton = getButton(node, "settings.ai.save");
  expect(saveButton.disabled).toBe(false);

  await act(async () => {
    saveButton.click();
  });

  expect(save).toHaveBeenCalledWith({ ...saved, apiKey: "sk-new" });
  const inputAfter = query(node, "#ai-api-key") as HTMLInputElement;
  expect(inputAfter.value).toBe("");
  expect(inputAfter.placeholder).toBe("settings.ai.apiKeySavedPlaceholder");
  expect(getButton(node, "settings.ai.test").disabled).toBe(false);
  expect(node.textContent).not.toContain("settings.ai.unsavedTestHint");
  const status = node.querySelector('[role="status"]');
  expect(status?.textContent).toContain("settings.ai.saveSuccess");
});

it("editing_any_field_disables_test_and_clears_previous_test_feedback", async () => {
  const cases: Array<[string, (node: HTMLElement) => void]> = [
    ["baseUrl", (node) => setValue(query(node, "#ai-base-url"), "https://proxy.example/v1")],
    ["model", (node) => setValue(query(node, "#ai-model"), "gpt-custom")],
    ["customPrompt", (node) => setValue(query(node, "#ai-custom-prompt"), "新的原则")],
    ["provider", (node) => setValue(query(node, "#ai-provider"), "deepseek")],
  ];

  for (const [name, edit] of cases) {
    cleanup();
    vi.restoreAllMocks();
    vi.spyOn(api, "getAiSettings").mockResolvedValue(saved);
    vi.spyOn(api, "testAiConnection").mockResolvedValue(successResult);
    const node = await renderSettings();

    await act(async () => {
      getButton(node, "settings.ai.test").click();
    });
    expect(node.textContent, name).toContain("settings.ai.testSuccess");

    await act(async () => {
      edit(node);
    });

    expect(getButton(node, "settings.ai.test").disabled, name).toBe(true);
    expect(getButton(node, "settings.ai.save").disabled, name).toBe(false);
    expect(node.textContent, name).toContain("settings.ai.unsavedTestHint");
    expect(node.textContent, name).not.toContain("settings.ai.testSuccess");
    expect(node.querySelector('[role="status"]'), name).toBeNull();
  }
});

it("editing_clears_previous_save_feedback", async () => {
  vi.spyOn(api, "getAiSettings").mockResolvedValue(saved);
  vi.spyOn(api, "saveAiSettings").mockImplementation(async (settings) => settings);
  const node = await renderSettings();

  await act(async () => {
    setValue(query(node, "#ai-custom-prompt"), "新的原则");
  });
  await act(async () => {
    getButton(node, "settings.ai.save").click();
  });
  expect(node.querySelector('[role="status"]')?.textContent).toContain("settings.ai.saveSuccess");

  await act(async () => {
    setValue(query(node, "#ai-custom-prompt"), "再改一次");
  });

  expect(node.querySelector('[role="status"]')).toBeNull();
  expect(getButton(node, "settings.ai.test").disabled).toBe(true);
});

it("provider_switch_clears_typed_key_draft_and_saves_empty_key_for_new_provider", async () => {
  vi.spyOn(api, "getAiSettings").mockResolvedValue(saved);
  const nextProvider: AiSettings = {
    ...saved,
    provider: "deepseek",
    baseUrl: "https://api.deepseek.com/v1",
    model: "deepseek-chat",
    apiKey: "",
    hasApiKey: false,
  };
  const save = vi.spyOn(api, "saveAiSettings").mockResolvedValue(nextProvider);
  const node = await renderSettings();

  await act(async () => {
    setValue(query(node, "#ai-api-key"), "sk-draft");
  });
  expect((query(node, "#ai-api-key") as HTMLInputElement).value).toBe("sk-draft");

  await act(async () => {
    setValue(query(node, "#ai-provider"), "deepseek");
  });

  const apiKey = query(node, "#ai-api-key") as HTMLInputElement;
  expect(apiKey.value).toBe("");
  expect(apiKey.placeholder).toBe("settings.ai.apiKeyPlaceholder");
  expect(getButton(node, "settings.ai.test").disabled).toBe(true);

  await act(async () => {
    getButton(node, "settings.ai.save").click();
  });

  expect(save).toHaveBeenCalledWith({ ...nextProvider, hasApiKey: true });
  expect(save.mock.lastCall?.[0].apiKey).toBe("");
  expect((query(node, "#ai-api-key") as HTMLInputElement).value).toBe("");
  expect((query(node, "#ai-api-key") as HTMLInputElement).placeholder).toBe("settings.ai.apiKeyPlaceholder");
  expect(getButton(node, "settings.ai.test").disabled).toBe(false);
});

it("discards_stale_test_result_when_edited_while_pending", async () => {
  vi.spyOn(api, "getAiSettings").mockResolvedValue(saved);
  const pending = deferred<AiConnectionTest>();
  vi.spyOn(api, "testAiConnection").mockReturnValue(pending.promise);
  const node = await renderSettings();

  await act(async () => {
    getButton(node, "settings.ai.test").click();
  });
  expect(getButton(node, "settings.ai.testing").disabled).toBe(true);

  await act(async () => {
    setValue(query(node, "#ai-model"), "edited-while-testing");
  });

  await act(async () => {
    pending.resolve(successResult);
  });
  await act(async () => {});

  expect(node.textContent).not.toContain("settings.ai.testSuccess");
  expect(node.querySelector('[role="status"]')).toBeNull();
  expect(query(node, "#ai-model").value).toBe("edited-while-testing");
  const testButton = getButton(node, "settings.ai.test");
  expect(testButton.textContent).toBe("settings.ai.test");
  expect(testButton.disabled).toBe(true);
});

it("disables_fieldset_while_save_is_pending_and_applies_redacted_baseline", async () => {
  vi.spyOn(api, "getAiSettings").mockResolvedValue(saved);
  const pending = deferred<AiSettings>();
  const save = vi.spyOn(api, "saveAiSettings").mockReturnValue(pending.promise);
  const node = await renderSettings();

  const prompt = query(node, "#ai-custom-prompt") as HTMLTextAreaElement;
  await act(async () => {
    setValue(prompt, "  新原则  ");
  });
  expect(getButton(node, "settings.ai.test").disabled).toBe(true);

  await act(async () => {
    getButton(node, "settings.ai.save").click();
  });

  expect(save).toHaveBeenCalledWith({ ...saved, apiKey: "", customPrompt: "  新原则  " });
  const fieldset = node.querySelector("fieldset")!;
  expect(fieldset.disabled).toBe(true);
  expect(node.querySelector<HTMLInputElement>("#ai-model")?.matches(":disabled")).toBe(true);
  expect(getButton(node, "settings.ai.saving").disabled).toBe(true);

  const normalized: AiSettings = { ...saved, customPrompt: "新原则", apiKey: "", hasApiKey: true };
  await act(async () => {
    pending.resolve(normalized);
  });
  await act(async () => {});

  expect(node.querySelector("fieldset")?.disabled).toBe(false);
  expect((query(node, "#ai-custom-prompt") as HTMLTextAreaElement).value).toBe("新原则");
  expect(node.querySelector<HTMLInputElement>("#ai-model")?.matches(":disabled")).toBe(false);
  expect(getButton(node, "settings.ai.save").textContent).toBe("settings.ai.save");
  expect(getButton(node, "settings.ai.save").disabled).toBe(false);
  expect(getButton(node, "settings.ai.test").disabled).toBe(false);
  expect(node.textContent).not.toContain("settings.ai.unsavedTestHint");
  expect(node.querySelector('[role="status"]')?.textContent).toContain("settings.ai.saveSuccess");
  expect((query(node, "#ai-api-key") as HTMLInputElement).value).toBe("");
  expect((query(node, "#ai-api-key") as HTMLInputElement).placeholder).toBe("settings.ai.apiKeySavedPlaceholder");
});

it("shows_load_error_without_crashing", async () => {
  vi.spyOn(api, "getAiSettings").mockRejectedValue({ kind: "io", message: "磁盘错误" });
  const node = await renderSettings();

  expect(node.textContent).toContain("settings.ai.loadFailed");
  expect(node.textContent).toContain("磁盘错误");
  expect(node.querySelector("#ai-custom-prompt")).toBeNull();
});
