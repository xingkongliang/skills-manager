//! Tauri commands for AI skill organization.

use std::sync::Arc;
use std::time::Instant;
use tauri::{AppHandle, Emitter, State};

use crate::core::ai_organization as ai_org;
use crate::core::ai_organization::AiSettings;
use crate::core::ai_provider::{self, AiConnectionTest, AiOrganizationView};
use crate::core::ai_task::{AI_TASK_UPDATED_EVENT, AiTaskManager, AiTaskSnapshot};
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

/// Merge a client save payload with persisted settings. The API key is
/// write-only: an empty incoming key keeps the stored key only for the same
/// provider, and switching providers never carries the old key over.
fn merge_client_settings(mut incoming: AiSettings, stored: &AiSettings) -> AiSettings {
    let incoming_key = incoming.api_key.trim();
    let effective_key = if !incoming_key.is_empty() {
        incoming_key.to_string()
    } else if incoming.provider.trim() == stored.provider.trim() {
        stored.api_key.clone()
    } else {
        String::new()
    };
    incoming.api_key = effective_key;
    incoming.has_api_key = !incoming.api_key.is_empty();
    incoming
}

fn persist_client_settings(
    store: &SkillStore,
    incoming: AiSettings,
) -> Result<AiSettings, AppError> {
    let incoming = trimmed_settings(incoming);
    let _write_guard = ai_org::lock_ai_organization_writes();
    let stored = ai_org::load_ai_settings(store)?;
    let effective = merge_client_settings(incoming, &stored);
    ai_org::save_ai_settings_unlocked(store, &effective)?;
    Ok(ai_org::redacted_ai_settings(effective))
}

/// Load a consistent snapshot of persisted settings while holding the shared
/// writer lock, then release it before any validation or network/CLI call.
fn snapshot_saved_ai_settings(store: &SkillStore) -> Result<AiSettings, AppError> {
    let _write_guard = ai_org::lock_ai_organization_writes();
    ai_org::load_ai_settings(store)
}

/// Connection tests only run against saved settings. Unsaved keys and edits to
/// provider-request fields must be saved first; other fields are ignored.
fn resolve_saved_test_settings(
    incoming: &AiSettings,
    saved: &AiSettings,
) -> Result<AiSettings, AppError> {
    let request_matches = incoming.provider.trim() == saved.provider.trim()
        && incoming.base_url.trim() == saved.base_url.trim()
        && incoming.model.trim() == saved.model.trim()
        && incoming.cli_command.trim() == saved.cli_command.trim();
    if !incoming.api_key.trim().is_empty() || !request_matches {
        return Err(AppError::invalid_input("请先保存 AI 设置，再测试连接"));
    }
    Ok(saved.clone())
}

fn run_saved_connection_test<F>(
    incoming: &AiSettings,
    saved: &AiSettings,
    call: F,
) -> Result<(AiSettings, Result<String, AppError>), AppError>
where
    F: FnOnce(&AiSettings, &str) -> Result<String, AppError>,
{
    let resolved = resolve_saved_test_settings(incoming, saved)?;
    let result = call(&resolved, CONNECTION_TEST_PROMPT);
    Ok((resolved, result))
}

#[tauri::command]
pub fn get_ai_settings(store: State<'_, Arc<SkillStore>>) -> Result<AiSettings, AppError> {
    ai_org::load_ai_settings(store.inner().as_ref()).map(ai_org::redacted_ai_settings)
}

#[tauri::command]
pub async fn save_ai_settings(
    settings: AiSettings,
    store: State<'_, Arc<SkillStore>>,
) -> Result<AiSettings, AppError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || persist_client_settings(store.as_ref(), settings))
    .await?
}

#[tauri::command]
pub async fn test_ai_connection(
    settings: AiSettings,
    store: State<'_, Arc<SkillStore>>,
) -> Result<AiConnectionTest, AppError> {
    let incoming = trimmed_settings(settings);
    let store = store.inner().clone();
    let (model, latency_ms, result) = tauri::async_runtime::spawn_blocking(
        move || -> Result<(String, u64, Result<String, AppError>), AppError> {
            let saved = snapshot_saved_ai_settings(store.as_ref())?;
            let started = Instant::now();
            let (resolved, result) =
                run_saved_connection_test(&incoming, &saved, ai_provider::call_provider_blocking)?;
            let latency_ms = started.elapsed().as_millis() as u64;
            Ok((connection_test_model(&resolved), latency_ms, result))
        },
    )
    .await??;
    Ok(build_connection_test(model, latency_ms, result))
}

#[tauri::command]
pub fn get_ai_organization(
    store: State<'_, Arc<SkillStore>>,
) -> Result<AiOrganizationView, AppError> {
    ai_provider::organization_view(store.inner().as_ref())
}

#[tauri::command]
pub async fn start_ai_organization(
    app: AppHandle,
    force: bool,
    store: State<'_, Arc<SkillStore>>,
    manager: State<'_, Arc<AiTaskManager>>,
) -> Result<AiTaskSnapshot, AppError> {
    let store = Arc::clone(store.inner());
    let manager = Arc::clone(manager.inner());
    let app_for_events = app.clone();
    manager.start(
        store,
        force,
        |settings, prompt, cancel| {
            crate::core::ai_provider::call_provider_blocking_cancellable(settings, prompt, cancel)
        },
        move |snapshot| {
            let _ = app_for_events.emit(AI_TASK_UPDATED_EVENT, snapshot);
        },
    )
}

#[tauri::command]
pub fn get_ai_task(manager: State<'_, Arc<AiTaskManager>>) -> AiTaskSnapshot {
    manager.snapshot()
}

#[tauri::command]
pub fn cancel_ai_task(manager: State<'_, Arc<AiTaskManager>>) -> AiTaskSnapshot {
    manager.cancel()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::central_repo;
    use crate::core::ai_organization::{redacted_ai_settings, AiSettings, DEFAULT_AI_PROMPT};
    use crate::core::error::AppError;
    use std::cell::Cell;
    use std::sync::mpsc;
    use std::sync::MutexGuard;
    use std::time::Duration;
    use tempfile::{tempdir, TempDir};

    struct CommandTestRepo {
        _lock: MutexGuard<'static, ()>,
        _tmp: TempDir,
        store: Arc<SkillStore>,
    }

    impl Drop for CommandTestRepo {
        fn drop(&mut self) {
            central_repo::set_test_base_dir_override(None);
        }
    }

    fn command_test_repo() -> CommandTestRepo {
        let lock = central_repo::test_base_dir_lock();
        let tmp = tempdir().unwrap();
        let base = tmp.path().join("repo");
        central_repo::set_test_base_dir_override(Some(base.clone()));
        std::fs::create_dir_all(central_repo::skills_dir()).unwrap();
        let store = Arc::new(SkillStore::new(&base.join("test.db")).unwrap());
        CommandTestRepo {
            _lock: lock,
            _tmp: tmp,
            store,
        }
    }

    fn sample_settings() -> AiSettings {
        AiSettings {
            enabled: true,
            provider: "deepseek".to_string(),
            base_url: "https://api.deepseek.com/v1".to_string(),
            model: String::new(),
            api_key: "sk-test".to_string(),
            cli_command: String::new(),
            custom_prompt: DEFAULT_AI_PROMPT.to_string(),
            has_api_key: true,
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
            has_api_key: true,
        };

        let trimmed = trimmed_settings(settings);
        assert_eq!(trimmed.provider, "deepseek");
        assert_eq!(trimmed.base_url, "https://api.example.com/v1/");
        assert_eq!(trimmed.model, "deepseek-chat");
        assert_eq!(trimmed.api_key, "sk-secret");
        assert_eq!(trimmed.cli_command, "dsh");
        assert_eq!(trimmed.custom_prompt, "自定义原则");
        assert!(trimmed.enabled);
        assert!(trimmed.has_api_key);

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

    #[test]
    fn merge_client_settings_preserves_same_provider_key_when_incoming_key_is_empty() {
        let stored = sample_settings();
        let incoming = AiSettings {
            api_key: String::new(),
            model: "deepseek-reasoner".to_string(),
            has_api_key: false,
            ..stored.clone()
        };
        let merged = merge_client_settings(incoming, &stored);
        assert_eq!(merged.api_key, "sk-test");
        assert!(merged.has_api_key);
        assert_eq!(merged.model, "deepseek-reasoner");
    }

    #[test]
    fn merge_client_settings_replaces_key_when_incoming_key_is_non_empty() {
        let stored = sample_settings();
        let incoming = AiSettings {
            api_key: "sk-new".to_string(),
            has_api_key: false,
            ..stored.clone()
        };
        let merged = merge_client_settings(incoming, &stored);
        assert_eq!(merged.api_key, "sk-new");
        assert!(merged.has_api_key);
    }

    #[test]
    fn merge_client_settings_clears_key_when_provider_changes_with_empty_key() {
        let stored = sample_settings();
        let incoming = AiSettings {
            provider: "openai".to_string(),
            api_key: String::new(),
            has_api_key: true,
            ..stored.clone()
        };
        let merged = merge_client_settings(incoming, &stored);
        assert_eq!(merged.api_key, "");
        assert!(!merged.has_api_key);
        assert_eq!(merged.provider, "openai");
    }

    #[test]
    fn persist_client_settings_preserves_replaces_and_clears_saved_key() {
        let repo = command_test_repo();
        let stored = sample_settings();
        persist_client_settings(&repo.store, trimmed_settings(stored.clone())).unwrap();

        // Same provider + empty incoming key preserves the persisted secret.
        let mut preserve = trimmed_settings(stored.clone());
        preserve.api_key.clear();
        preserve.model = "deepseek-reasoner".to_string();
        preserve.has_api_key = false;
        let returned = persist_client_settings(&repo.store, preserve).unwrap();
        assert_eq!(returned.api_key, "");
        assert!(returned.has_api_key);
        assert_eq!(returned.model, "deepseek-reasoner");
        let saved = ai_org::load_ai_settings(&repo.store).unwrap();
        assert_eq!(saved.api_key, "sk-test");
        assert!(saved.has_api_key);
        assert_eq!(saved.model, "deepseek-reasoner");

        // Non-empty incoming key replaces the persisted secret.
        let mut replace = trimmed_settings(stored.clone());
        replace.api_key = "sk-replaced".to_string();
        replace.has_api_key = false;
        let returned = persist_client_settings(&repo.store, replace).unwrap();
        assert_eq!(returned.api_key, "");
        assert!(returned.has_api_key);
        assert_eq!(
            ai_org::load_ai_settings(&repo.store).unwrap().api_key,
            "sk-replaced"
        );

        // Switching provider with an empty incoming key clears the old secret.
        let mut switched = trimmed_settings(stored);
        switched.provider = "openai".to_string();
        switched.api_key.clear();
        switched.has_api_key = true;
        let returned = persist_client_settings(&repo.store, switched).unwrap();
        assert_eq!(returned.api_key, "");
        assert!(!returned.has_api_key);
        let saved = ai_org::load_ai_settings(&repo.store).unwrap();
        assert_eq!(saved.provider, "openai");
        assert_eq!(saved.api_key, "");
        assert!(!saved.has_api_key);
    }

    #[test]
    fn saved_test_settings_accepts_matching_redacted_payload_and_returns_persisted_key() {
        let saved = sample_settings();
        let incoming = AiSettings {
            api_key: String::new(),
            has_api_key: true,
            ..saved.clone()
        };
        let resolved = resolve_saved_test_settings(&incoming, &saved).unwrap();
        assert_eq!(resolved, saved);
        assert_eq!(resolved.api_key, "sk-test");
        assert!(resolved.has_api_key);

        // Fields that do not affect the provider call are ignored.
        let ignored = AiSettings {
            enabled: false,
            custom_prompt: "不同的提示词".to_string(),
            ..incoming
        };
        assert_eq!(resolve_saved_test_settings(&ignored, &saved).unwrap(), saved);
    }

    #[test]
    fn saved_test_settings_rejects_unsaved_key_and_changed_request_fields_without_calling_provider() {
        let saved = sample_settings();
        let redacted = redacted_ai_settings(saved.clone());
        let calls = Cell::new(0);

        let mut with_unsaved_key = redacted.clone();
        with_unsaved_key.api_key = "sk-unsaved".to_string();
        let outcome = run_saved_connection_test(&with_unsaved_key, &saved, |settings, _prompt| {
            calls.set(calls.get() + 1);
            Ok(format!("called with {}", settings.api_key))
        });
        let err = outcome.unwrap_err();
        assert_eq!(err.message, "请先保存 AI 设置，再测试连接");
        assert_eq!(calls.get(), 0);

        let mutations: Vec<(&str, fn(&mut AiSettings))> = vec![
            ("provider", |settings| settings.provider = "openai".to_string()),
            ("base_url", |settings| settings.base_url = "https://other.example.com/v1".to_string()),
            ("model", |settings| settings.model = "deepseek-reasoner".to_string()),
            ("cli_command", |settings| settings.cli_command = "other-cli".to_string()),
        ];
        for (field, mutate) in mutations {
            let mut incoming = redacted.clone();
            mutate(&mut incoming);
            let outcome = run_saved_connection_test(&incoming, &saved, |_settings, _prompt| {
                calls.set(calls.get() + 1);
                Ok("OK".to_string())
            });
            let err = outcome.unwrap_err();
            assert_eq!(err.message, "请先保存 AI 设置，再测试连接", "field {field}");
            assert_eq!(calls.get(), 0, "provider called for changed {field}");
        }

        let outcome = run_saved_connection_test(&redacted, &saved, |settings, prompt| {
            calls.set(calls.get() + 1);
            assert_eq!(settings.api_key, "sk-test");
            assert_eq!(prompt, CONNECTION_TEST_PROMPT);
            Ok("OK".to_string())
        })
        .unwrap();
        assert_eq!(calls.get(), 1);
        let (resolved, result) = outcome;
        assert_eq!(resolved.api_key, "sk-test");
        assert_eq!(result.unwrap(), "OK");
    }

    #[test]
    fn run_saved_connection_test_surfaces_provider_failure_as_outcome() {
        let saved = sample_settings();
        let redacted = redacted_ai_settings(saved.clone());
        let (resolved, result) = run_saved_connection_test(&redacted, &saved, |_settings, _prompt| {
            Err(AppError::network("后端口令/Headers 无效"))
        })
        .unwrap();
        assert_eq!(resolved.api_key, "sk-test");
        assert_eq!(result.unwrap_err().message, "后端口令/Headers 无效");
    }

    #[test]
    fn connection_test_snapshot_waits_for_writer_and_never_returns_torn_provider_key() {
        let repo = command_test_repo();
        let old = sample_settings();
        ai_org::save_ai_settings(repo.store.as_ref(), &old).unwrap();

        let new_provider = "openai";
        let new_base_url = "https://new.example.com/v1";
        let new_model = "gpt-4o-mini";

        let (torn_tx, torn_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let writer_store = Arc::clone(&repo.store);
        let writer = std::thread::spawn(move || {
            let _guard = ai_org::lock_ai_organization_writes();
            writer_store.set_setting("ai_provider", new_provider).unwrap();
            writer_store.set_setting("ai_base_url", new_base_url).unwrap();
            writer_store.set_setting("ai_model", new_model).unwrap();
            torn_tx.send(()).unwrap();
            // Pause mid-save: new endpoint fields are persisted, old key is not cleared yet.
            release_rx.recv().unwrap();
            writer_store.set_setting("ai_api_key", "").unwrap();
        });

        torn_rx.recv().unwrap();
        let incoming = AiSettings {
            provider: new_provider.to_string(),
            base_url: new_base_url.to_string(),
            model: new_model.to_string(),
            api_key: String::new(),
            has_api_key: false,
            ..old.clone()
        };

        let (started_tx, started_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        let test_store = Arc::clone(&repo.store);
        let test_incoming = incoming.clone();
        let snapshot_thread = std::thread::spawn(move || {
            started_tx.send(()).unwrap();
            let outcome = snapshot_saved_ai_settings(test_store.as_ref()).and_then(|saved| {
                run_saved_connection_test(&test_incoming, &saved, |settings, _prompt| {
                    Ok(format!("{}|{}", settings.provider, settings.api_key))
                })
            });
            done_tx.send(outcome).unwrap();
        });

        started_rx.recv().unwrap();
        assert!(
            done_rx.recv_timeout(Duration::from_millis(150)).is_err(),
            "connection test snapshot returned while writer held a torn settings state"
        );

        release_tx.send(()).unwrap();
        writer.join().unwrap();

        let (resolved, provider_result) = done_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("connection test snapshot should finish after writer releases")
            .unwrap();
        snapshot_thread.join().unwrap();
        assert_eq!(resolved.provider, new_provider);
        assert_eq!(resolved.base_url, new_base_url);
        assert_eq!(resolved.model, new_model);
        assert_eq!(resolved.api_key, "");
        assert!(!resolved.has_api_key);
        let provider_output = provider_result.unwrap();
        assert_eq!(provider_output, "openai|");
        assert!(!provider_output.contains("sk-test"));
    }
}
