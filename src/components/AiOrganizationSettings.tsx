import { useEffect, useState } from "react";
import { CheckCircle2, Loader2, ShieldCheck, Sparkles, XCircle } from "lucide-react";
import { useTranslation } from "react-i18next";
import { AI_PROVIDER_IDS, AI_PROVIDER_PRESETS, switchAiProvider } from "../lib/aiSettings";
import { getErrorMessage } from "../lib/error";
import * as api from "../lib/tauri";
import type { AiConnectionTest, AiProviderId, AiSettings } from "../lib/tauri";

interface SaveFeedback {
  kind: "success" | "error";
  text: string;
}

const fieldLabelClass = "block text-[12px] font-medium text-secondary";
const fieldHintClass = "text-[12px] leading-5 text-muted";

export function AiOrganizationSettings() {
  const { t } = useTranslation();
  const [form, setForm] = useState<AiSettings | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [testing, setTesting] = useState(false);
  const [saving, setSaving] = useState(false);
  const [testResult, setTestResult] = useState<AiConnectionTest | null>(null);
  const [saveFeedback, setSaveFeedback] = useState<SaveFeedback | null>(null);

  useEffect(() => {
    let cancelled = false;
    api
      .getAiSettings()
      .then((settings) => {
        if (!cancelled) setForm(settings);
      })
      .catch((error: unknown) => {
        if (!cancelled) setLoadError(getErrorMessage(error, ""));
      });
    return () => {
      cancelled = true;
    };
  }, []);

  function update<K extends keyof AiSettings>(key: K, value: AiSettings[K]) {
    setForm((previous) => (previous ? { ...previous, [key]: value } : previous));
  }

  function handleProviderChange(provider: AiProviderId) {
    setForm((previous) => (previous ? switchAiProvider(previous, provider) : previous));
    setTestResult(null);
    setSaveFeedback(null);
  }

  async function handleTest() {
    if (!form || testing) return;
    setTesting(true);
    setTestResult(null);
    setSaveFeedback(null);
    try {
      const result = await api.testAiConnection(form);
      setTestResult(result);
    } catch (error: unknown) {
      setTestResult({
        ok: false,
        message: getErrorMessage(error, ""),
        latencyMs: 0,
        model: form.model,
      });
    } finally {
      setTesting(false);
    }
  }

  async function handleSave() {
    if (!form || saving) return;
    setSaving(true);
    setSaveFeedback(null);
    try {
      const saved = await api.saveAiSettings(form);
      setForm(saved);
      setSaveFeedback({ kind: "success", text: t("settings.ai.saveSuccess") });
    } catch (error: unknown) {
      const message = getErrorMessage(error, "");
      setSaveFeedback({
        kind: "error",
        text: `${t("settings.ai.saveFailed")}${message ? `: ${message}` : ""}`,
      });
    } finally {
      setSaving(false);
    }
  }

  const preset = form
    ? (AI_PROVIDER_PRESETS[form.provider] ?? AI_PROVIDER_PRESETS.openai)
    : AI_PROVIDER_PRESETS.openai;
  const isCli = preset.mode === "cli";

  return (
    <section className="app-panel p-5">
      <div className="mb-4 flex items-start gap-2.5">
        <div className="mt-0.5 rounded-lg bg-accent/10 p-1.5 text-accent">
          <Sparkles className="h-4 w-4" />
        </div>
        <div>
          <h2 className="text-[14px] font-semibold text-primary">{t("settings.ai.title")}</h2>
          <p className="mt-1 text-[12px] leading-5 text-muted">{t("settings.ai.description")}</p>
        </div>
      </div>

      {loadError !== null ? (
        <p role="alert" className="text-[13px] text-red-700 dark:text-red-300">
          {t("settings.ai.loadFailed")}
          {loadError ? `: ${loadError}` : ""}
        </p>
      ) : !form ? null : (
        <div className="space-y-4">
          <label
            htmlFor="ai-enabled"
            className="flex w-fit cursor-pointer items-center gap-2.5 text-[13px] font-medium text-secondary"
          >
            <input
              id="ai-enabled"
              type="checkbox"
              checked={form.enabled}
              onChange={(event) => update("enabled", event.target.checked)}
              className="h-4 w-4 accent-accent"
            />
            {t("settings.ai.enabled")}
          </label>

          <div className="space-y-1.5">
            <label htmlFor="ai-provider" className={fieldLabelClass}>
              {t("settings.ai.provider")}
            </label>
            <select
              id="ai-provider"
              value={form.provider}
              onChange={(event) => handleProviderChange(event.target.value as AiProviderId)}
              className="app-input w-full sm:max-w-sm"
            >
              {AI_PROVIDER_IDS.map((id) => (
                <option key={id} value={id}>
                  {t(`ai.providers.${id}`)}
                </option>
              ))}
            </select>
          </div>

          <div className="grid gap-4 sm:grid-cols-2">
            {isCli ? (
              <div className="space-y-1.5">
                <label htmlFor="ai-cli-command" className={fieldLabelClass}>
                  {t("settings.ai.cliCommand")}
                </label>
                <input
                  id="ai-cli-command"
                  type="text"
                  value={form.cliCommand}
                  onChange={(event) => update("cliCommand", event.target.value)}
                  placeholder={preset.defaultCliCommand}
                  autoComplete="off"
                  spellCheck={false}
                  className="app-input w-full font-mono"
                />
                <p className={fieldHintClass}>{t("settings.ai.cliCommandHint")}</p>
              </div>
            ) : (
              <div className="space-y-1.5">
                <label htmlFor="ai-base-url" className={fieldLabelClass}>
                  {t("settings.ai.baseUrl")}
                </label>
                <input
                  id="ai-base-url"
                  type="text"
                  value={form.baseUrl}
                  onChange={(event) => update("baseUrl", event.target.value)}
                  placeholder={preset.defaultBaseUrl}
                  autoComplete="off"
                  spellCheck={false}
                  className="app-input w-full font-mono"
                />
              </div>
            )}

            <div className="space-y-1.5">
              <label htmlFor="ai-model" className={fieldLabelClass}>
                {t("settings.ai.model")}
              </label>
              <input
                id="ai-model"
                type="text"
                value={form.model}
                onChange={(event) => update("model", event.target.value)}
                placeholder={isCli ? undefined : preset.defaultModel}
                autoComplete="off"
                spellCheck={false}
                className="app-input w-full font-mono"
              />
            </div>
          </div>

          {!isCli && (
            <div className="space-y-1.5">
              <label htmlFor="ai-api-key" className={fieldLabelClass}>
                {t("settings.ai.apiKey")}
              </label>
              <input
                id="ai-api-key"
                type="password"
                value={form.apiKey}
                onChange={(event) => update("apiKey", event.target.value)}
                autoComplete="new-password"
                spellCheck={false}
                className="app-input w-full font-mono"
              />
              <p className={fieldHintClass}>{t("settings.ai.apiKeyHint")}</p>
            </div>
          )}

          <p className="flex items-start gap-2 rounded-lg border border-border-subtle bg-bg-secondary px-3 py-2 text-[12px] leading-5 text-muted">
            <ShieldCheck className="mt-0.5 h-3.5 w-3.5 shrink-0" />
            <span>{t("settings.ai.notSyncedHint")}</span>
          </p>

          <div className="space-y-1.5">
            <label htmlFor="ai-custom-prompt" className={fieldLabelClass}>
              {t("settings.ai.customPrompt")}
            </label>
            <textarea
              id="ai-custom-prompt"
              rows={5}
              value={form.customPrompt}
              onChange={(event) => update("customPrompt", event.target.value)}
              placeholder={t("settings.ai.customPromptHint")}
              className="app-input block h-auto min-h-28 w-full resize-y py-2 leading-5"
            />
            <p className={fieldHintClass}>{t("settings.ai.customPromptHint")}</p>
          </div>

          <div className="flex flex-wrap items-center gap-3">
            <button
              type="button"
              onClick={() => void handleTest()}
              disabled={testing || saving}
              className="app-button-secondary"
            >
              {testing && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
              {testing ? t("settings.ai.testing") : t("settings.ai.test")}
            </button>
            <button
              type="button"
              onClick={() => void handleSave()}
              disabled={saving || testing}
              className="app-button-primary"
            >
              {saving && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
              {saving ? t("settings.ai.saving") : t("settings.ai.save")}
            </button>
            {saveFeedback && (
              <span
                role="status"
                className={
                  saveFeedback.kind === "success"
                    ? "text-[12px] text-emerald-600 dark:text-emerald-400"
                    : "text-[12px] text-red-700 dark:text-red-300"
                }
              >
                {saveFeedback.text}
              </span>
            )}
          </div>

          {testResult && (
            <div
              role="status"
              className={
                testResult.ok
                  ? "flex items-start gap-2 rounded-lg border border-emerald-500/30 bg-emerald-500/5 px-3 py-2 text-[12px] leading-5 text-emerald-700 dark:text-emerald-300"
                  : "flex items-start gap-2 rounded-lg border border-red-500/30 bg-red-500/5 px-3 py-2 text-[12px] leading-5 text-red-700 dark:text-red-300"
              }
            >
              {testResult.ok ? (
                <CheckCircle2 className="mt-0.5 h-3.5 w-3.5 shrink-0" />
              ) : (
                <XCircle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
              )}
              <span>
                {testResult.ok ? t("settings.ai.testSuccess") : t("settings.ai.testFailed")}
                {testResult.message ? `: ${testResult.message}` : ""}
                {testResult.latencyMs > 0 ? ` (${testResult.latencyMs} ms)` : ""}
                {testResult.model ? ` · ${testResult.model}` : ""}
              </span>
            </div>
          )}
        </div>
      )}
    </section>
  );
}
