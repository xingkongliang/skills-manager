import type { AiProviderId, AiSettings } from "./tauri";

export interface AiProviderPreset {
  mode: "api" | "cli";
  defaultBaseUrl: string;
  defaultModel: string;
  defaultCliCommand: string;
}

export const AI_PROVIDER_PRESETS: Record<AiProviderId, AiProviderPreset> = {
  openai: {
    mode: "api",
    defaultBaseUrl: "https://api.openai.com/v1",
    defaultModel: "gpt-4.1-mini",
    defaultCliCommand: "",
  },
  anthropic: {
    mode: "api",
    defaultBaseUrl: "https://api.anthropic.com",
    defaultModel: "claude-3-5-haiku-latest",
    defaultCliCommand: "",
  },
  gemini: {
    mode: "api",
    defaultBaseUrl: "https://generativelanguage.googleapis.com/v1beta",
    defaultModel: "gemini-2.0-flash",
    defaultCliCommand: "",
  },
  deepseek: {
    mode: "api",
    defaultBaseUrl: "https://api.deepseek.com/v1",
    defaultModel: "deepseek-chat",
    defaultCliCommand: "",
  },
  openrouter: {
    mode: "api",
    defaultBaseUrl: "https://openrouter.ai/api/v1",
    defaultModel: "openai/gpt-4.1-mini",
    defaultCliCommand: "",
  },
  ollama: {
    mode: "api",
    defaultBaseUrl: "http://localhost:11434/v1",
    defaultModel: "qwen2.5:7b",
    defaultCliCommand: "",
  },
  "custom-openai": {
    mode: "api",
    defaultBaseUrl: "",
    defaultModel: "",
    defaultCliCommand: "",
  },
  "bailian-cli": {
    mode: "cli",
    defaultBaseUrl: "",
    defaultModel: "",
    defaultCliCommand: "bailian",
  },
  "dsh-cli": {
    mode: "cli",
    defaultBaseUrl: "",
    defaultModel: "",
    defaultCliCommand: "dsh",
  },
  "custom-cli": {
    mode: "cli",
    defaultBaseUrl: "",
    defaultModel: "",
    defaultCliCommand: "",
  },
};

export const AI_PROVIDER_IDS = Object.keys(AI_PROVIDER_PRESETS) as AiProviderId[];

function fillIfDefault(current: string, previousDefault: string, nextDefault: string): string {
  if (current.trim() === "" || current === previousDefault) return nextDefault;
  return current;
}

/**
 * Switches providers while keeping user-customized endpoint values intact.
 * Any typed API key draft is dropped so it can never be sent for another provider.
 */
export function switchAiProvider(settings: AiSettings, next: AiProviderId): AiSettings {
  if (settings.provider === next) return settings;
  const previous = AI_PROVIDER_PRESETS[settings.provider] ?? AI_PROVIDER_PRESETS.openai;
  const preset = AI_PROVIDER_PRESETS[next];
  return {
    ...settings,
    provider: next,
    apiKey: "",
    baseUrl: fillIfDefault(settings.baseUrl, previous.defaultBaseUrl, preset.defaultBaseUrl),
    model: fillIfDefault(settings.model, previous.defaultModel, preset.defaultModel),
    cliCommand: fillIfDefault(settings.cliCommand, previous.defaultCliCommand, preset.defaultCliCommand),
  };
}

/**
 * Whether the editable form values differ from the last persisted settings.
 * `hasApiKey` is server metadata and never itself counts as an edit.
 */
export function isAiSettingsDirty(current: AiSettings, saved: AiSettings): boolean {
  return (
    current.enabled !== saved.enabled ||
    current.provider !== saved.provider ||
    current.baseUrl !== saved.baseUrl ||
    current.model !== saved.model ||
    current.apiKey !== saved.apiKey ||
    current.cliCommand !== saved.cliCommand ||
    current.customPrompt !== saved.customPrompt
  );
}
