//! Tauri commands for AI skill organization.

use std::sync::Arc;
use std::time::Instant;
use tauri::State;

use crate::core::ai_organization as ai_org;
use crate::core::ai_organization::AiSettings;
use crate::core::ai_provider::{self, AiConnectionTest, AiOrganizationView};
use crate::core::error::AppError;
use crate::core::skill_store::SkillStore;

const CONNECTION_TEST_PROMPT: &str = "Reply with exactly OK.";

fn trimmed_settings(mut settings: AiSettings) -> AiSettings {
    settings.provider = settings.provider.trim().to_string();
    settings.base_url = settings.base_url.trim().to_string();
    settings.model = settings.model.trim().to_string();
    settings.api_key = settings.api_key.trim().to_string();
    settings.cli_command = settings.cli_command.trim().to_string();
    settings.custom_prompt = settings.custom_prompt.trim().to_string();
    settings
}

fn connection_test_model(settings: &AiSettings) -> String {
    ai_provider::configured_model(settings)
}

fn build_connection_test(
    model: String,
    latency_ms: u64,
    result: Result<String, AppError>,
) -> AiConnectionTest {
    match result {
        Ok(_) => AiConnectionTest {
            ok: true,
            message: "连接成功".to_string(),
            latency_ms,
            model,
        },
        Err(err) => AiConnectionTest {
            ok: false,
            message: err.message,
            latency_ms,
            model,
        },
    }
}

#[tauri::command]
pub fn get_ai_settings(store: State<'_, Arc<SkillStore>>) -> Result<AiSettings, AppError> {
    ai_org::load_ai_settings(store.inner().as_ref())
}

#[tauri::command]
pub async fn save_ai_settings(
    settings: AiSettings,
    store: State<'_, Arc<SkillStore>>,
) -> Result<AiSettings, AppError> {
    let trimmed = trimmed_settings(settings);
    let store = store.inner().clone();
    let settings_to_save = trimmed.clone();
    tauri::async_runtime::spawn_blocking(move || {
        ai_org::save_ai_settings(store.as_ref(), &settings_to_save)?;
        Ok::<AiSettings, AppError>(trimmed)
    })
    .await?
}

#[tauri::command]
pub async fn test_ai_connection(settings: AiSettings) -> Result<AiConnectionTest, AppError> {
    let trimmed = trimmed_settings(settings);
    let model = connection_test_model(&trimmed);
    let (result, latency_ms) = tauri::async_runtime::spawn_blocking(move || {
        let started = Instant::now();
        let result = ai_provider::call_provider_blocking(&trimmed, CONNECTION_TEST_PROMPT);
        (result, started.elapsed().as_millis() as u64)
    })
    .await?;
    Ok(build_connection_test(model, latency_ms, result))
}

#[tauri::command]
pub fn get_ai_organization(
    store: State<'_, Arc<SkillStore>>,
) -> Result<AiOrganizationView, AppError> {
    ai_provider::organization_view(store.inner().as_ref())
}

#[tauri::command]
pub async fn organize_skills(
    force: bool,
    store: State<'_, Arc<SkillStore>>,
) -> Result<AiOrganizationView, AppError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let settings = ai_org::load_ai_settings(store.as_ref())?;
        if !settings.enabled {
            return Err(AppError::invalid_input(
                "AI 技能整理未启用，请先在设置中启用并配置模型",
            ));
        }
        ai_provider::organize_with(store.as_ref(), force, ai_provider::call_provider_blocking)
    })
    .await?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::ai_organization::{AiSettings, DEFAULT_AI_PROMPT};
    use crate::core::error::AppError;

    fn sample_settings() -> AiSettings {
        AiSettings {
            enabled: true,
            provider: "deepseek".to_string(),
            base_url: "https://api.deepseek.com/v1".to_string(),
            model: String::new(),
            api_key: "sk-test".to_string(),
            cli_command: String::new(),
            custom_prompt: DEFAULT_AI_PROMPT.to_string(),
        }
    }

    #[test]
    fn trimmed_settings_trims_text_fields_and_keeps_enabled() {
        let settings = AiSettings {
            enabled: true,
            provider: " deepseek ".to_string(),
            base_url: " https://api.example.com/v1/ ".to_string(),
            model: " deepseek-chat ".to_string(),
            api_key: " sk-secret ".to_string(),
            cli_command: " dsh ".to_string(),
            custom_prompt: " 自定义原则 ".to_string(),
        };

        let trimmed = trimmed_settings(settings);
        assert_eq!(trimmed.provider, "deepseek");
        assert_eq!(trimmed.base_url, "https://api.example.com/v1/");
        assert_eq!(trimmed.model, "deepseek-chat");
        assert_eq!(trimmed.api_key, "sk-secret");
        assert_eq!(trimmed.cli_command, "dsh");
        assert_eq!(trimmed.custom_prompt, "自定义原则");
        assert!(trimmed.enabled);

        let disabled = trimmed_settings(AiSettings {
            enabled: false,
            ..sample_settings()
        });
        assert!(!disabled.enabled);
    }

    #[test]
    fn build_connection_test_maps_success_and_failure() {
        let ok = build_connection_test("deepseek-chat".to_string(), 42, Ok("OK".to_string()));
        assert!(ok.ok);
        assert_eq!(ok.message, "连接成功");
        assert_eq!(ok.latency_ms, 42);
        assert_eq!(ok.model, "deepseek-chat");

        let failed = build_connection_test(
            "deepseek-chat".to_string(),
            7,
            Err(AppError::invalid_input("请填写 API Key")),
        );
        assert!(!failed.ok);
        assert_eq!(failed.message, "请填写 API Key");
        assert_eq!(failed.latency_ms, 7);
        assert_eq!(failed.model, "deepseek-chat");
    }

    #[test]
    fn connection_test_serializes_in_camel_case() {
        let value = serde_json::to_value(build_connection_test(
            "gpt-4.1-mini".to_string(),
            15,
            Ok("OK".to_string()),
        ))
        .unwrap();
        assert_eq!(value["ok"], true);
        assert_eq!(value["message"], "连接成功");
        assert_eq!(value["latencyMs"], 15);
        assert_eq!(value["model"], "gpt-4.1-mini");
        assert!(value.get("latency_ms").is_none());
        assert!(value.get("latencyMs").is_some());
    }

    #[test]
    fn connection_test_model_echo_uses_default_or_explicit_model() {
        let mut settings = sample_settings();
        assert_eq!(connection_test_model(&settings), "deepseek-chat");
        settings.model = " deepseek-reasoner ".to_string();
        assert_eq!(connection_test_model(&settings), "deepseek-reasoner");
        settings.provider = "anthropic".to_string();
        settings.model.clear();
        assert_eq!(connection_test_model(&settings), "claude-3-5-haiku-latest");
    }
}
