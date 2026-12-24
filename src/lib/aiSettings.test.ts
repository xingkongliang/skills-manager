import { describe, expect, it } from "vitest";
import type { AiSettings } from "./tauri";
import { isAiSettingsDirty, switchAiProvider } from "./aiSettings";

const base: AiSettings = {
  enabled: true,
  provider: "openai",
  baseUrl: "https://api.openai.com/v1",
  model: "gpt-4.1-mini",
  apiKey: "",
  hasApiKey: true,
  cliCommand: "",
  customPrompt: "原则",
};

describe("switchAiProvider", () => {
  it("clears any typed api key draft and never carries it to the new provider", () => {
    const next = switchAiProvider({ ...base, apiKey: "sk-draft" }, "deepseek");
    expect(next.apiKey).toBe("");
    expect(next.provider).toBe("deepseek");
    expect(next.baseUrl).toBe("https://api.deepseek.com/v1");
    expect(next.model).toBe("deepseek-chat");
  });

  it("keeps typed key and settings when selecting the same provider", () => {
    const same = { ...base, apiKey: "sk-draft" };
    expect(switchAiProvider(same, "openai")).toBe(same);
  });
});

describe("isAiSettingsDirty", () => {
  it("ignores hasApiKey and detects every editable field", () => {
    expect(isAiSettingsDirty(base, base)).toBe(false);
    expect(isAiSettingsDirty(base, { ...base, hasApiKey: false })).toBe(false);
    const edits: Array<Partial<AiSettings>> = [
      { enabled: false },
      { provider: "deepseek" },
      { baseUrl: "https://example.test/v1" },
      { model: "other" },
      { apiKey: "sk-new" },
      { cliCommand: "bailian" },
      { customPrompt: "另一个原则" },
    ];
    for (const edit of edits) {
      expect(isAiSettingsDirty({ ...base, ...edit }, base), JSON.stringify(edit)).toBe(true);
    }
  });
});
