use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

use super::error::AppError;
use super::skill_store::SkillStore;
use super::sync_metadata;

pub const DEFAULT_AI_PROMPT: &str = "按技能的核心用途归类；优先使用清晰、稳定的中文分类名，通常 3–8 类；评分衡量通用性、复用价值与完成度（0–100）；摘要与理由要说明具体能力、适用场景和关键依据。";
pub const AI_ORGANIZATION_FILE: &str = "ai-organization.json";
pub const AI_ORGANIZATION_SCHEMA_VERSION: u32 = 1;

/// Serializes writers of `ai-organization.json` (organization runs and
/// settings saves). Read-only helpers intentionally do not take this lock, so
/// a caller holding it (for example `organize_with` finishing through
/// `organization_view`) cannot deadlock on itself.
pub(crate) static AI_ORGANIZATION_WRITE_LOCK: Mutex<()> = Mutex::new(());

pub(crate) fn lock_ai_organization_writes() -> MutexGuard<'static, ()> {
    AI_ORGANIZATION_WRITE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AiSettings {
    pub enabled: bool,
    pub provider: String,
    pub base_url: String,
    pub model: String,
    pub api_key: String,
    pub cli_command: String,
    pub custom_prompt: String,
    #[serde(default)]
    pub has_api_key: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AiAnalysisItem {
    pub id: String,
    pub category: String,
    pub score: u8,
    pub summary: String,
    pub reason: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AiSkillAnalysis {
    pub category: String,
    pub score: u8,
    pub summary: String,
    pub reason: String,
    pub model: String,
    pub analyzed_at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AiOrganizationFile {
    pub schema_version: u32,
    pub custom_prompt: String,
    pub updated_at: i64,
    pub skills: BTreeMap<String, AiSkillAnalysis>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AiPromptSkill {
    pub id: String,
    pub name: String,
    pub description: String,
}

impl Default for AiOrganizationFile {
    fn default() -> Self {
        Self {
            schema_version: AI_ORGANIZATION_SCHEMA_VERSION,
            custom_prompt: DEFAULT_AI_PROMPT.to_string(),
            updated_at: 0,
            skills: BTreeMap::new(),
        }
    }
}

fn setting_or_default(store: &SkillStore, key: &str, default: &str) -> Result<String, AppError> {
    let value = store.get_setting(key).map_err(AppError::db)?;
    Ok(value.unwrap_or_else(|| default.to_string()))
}

pub fn load_ai_settings(store: &SkillStore) -> Result<AiSettings, AppError> {
    let enabled = store
        .get_setting("ai_enabled")
        .map_err(AppError::db)?
        .map(|value| value == "true")
        .unwrap_or(false);
    let provider = setting_or_default(store, "ai_provider", "openai")?;
    let base_url = setting_or_default(store, "ai_base_url", "")?;
    let model = setting_or_default(store, "ai_model", "")?;
    let api_key = setting_or_default(store, "ai_api_key", "")?;
    let has_api_key = !api_key.is_empty();
    let cli_command = setting_or_default(store, "ai_cli_command", "")?;

    let stored_prompt = store.get_setting("ai_custom_prompt").map_err(AppError::db)?;
    let custom_prompt = match stored_prompt {
        Some(prompt) if !prompt.trim().is_empty() => prompt,
        _ => {
            let from_file = load_organization_file()
                .ok()
                .map(|file| file.custom_prompt)
                .filter(|prompt| !prompt.trim().is_empty());
            from_file.unwrap_or_else(|| DEFAULT_AI_PROMPT.to_string())
        }
    };

    Ok(AiSettings {
        enabled,
        provider,
        base_url,
        model,
        api_key,
        cli_command,
        custom_prompt,
        has_api_key,
    })
}

/// Wire-only view of AI settings: never expose the stored API key.
pub fn redacted_ai_settings(mut settings: AiSettings) -> AiSettings {
    settings.has_api_key = !settings.api_key.is_empty();
    settings.api_key.clear();
    settings
}

/// Caller must already hold `lock_ai_organization_writes`.
pub(crate) fn save_ai_settings_unlocked(
    store: &SkillStore,
    settings: &AiSettings,
) -> Result<(), AppError> {
    let pairs = [
        ("ai_enabled", if settings.enabled { "true" } else { "false" }),
        ("ai_provider", settings.provider.as_str()),
        ("ai_base_url", settings.base_url.as_str()),
        ("ai_model", settings.model.as_str()),
        ("ai_api_key", settings.api_key.as_str()),
        ("ai_cli_command", settings.cli_command.as_str()),
        ("ai_custom_prompt", settings.custom_prompt.as_str()),
    ];
    for (key, value) in pairs {
        store
            .set_setting(key, value)
            .map_err(|err| AppError::db(format!("保存 AI 设置失败（{key}）: {err}")))?;
    }

    let mut file = load_organization_file()?;
    file.custom_prompt = settings.custom_prompt.clone();
    file.updated_at = chrono::Utc::now().timestamp_millis();
    write_organization_file(&file)
}

pub fn save_ai_settings(store: &SkillStore, settings: &AiSettings) -> Result<(), AppError> {
    // Settings saves update `customPrompt` in the same organization file that
    // organize runs write, so they must share the writer lock with them.
    let _write_guard = lock_ai_organization_writes();
    save_ai_settings_unlocked(store, settings)
}

pub fn organization_file_path() -> PathBuf {
    sync_metadata::metadata_dir().join(AI_ORGANIZATION_FILE)
}

pub fn load_organization_file() -> Result<AiOrganizationFile, AppError> {
    let path = organization_file_path();
    if !path.exists() {
        return Ok(AiOrganizationFile::default());
    }
    let raw = fs::read_to_string(&path).map_err(|err| {
        AppError::io(format!(
            "无法读取 AI 整理结果文件 {}: {err}",
            path.display()
        ))
    })?;
    let file: AiOrganizationFile = serde_json::from_str(&raw).map_err(|err| {
        AppError::io(format!(
            "AI 整理结果文件格式无效 {}: {err}",
            path.display()
        ))
    })?;
    if file.schema_version != AI_ORGANIZATION_SCHEMA_VERSION {
        return Err(AppError::io(format!(
            "不支持的 AI 整理结果文件版本 {}（期望 {}）",
            file.schema_version, AI_ORGANIZATION_SCHEMA_VERSION
        )));
    }
    Ok(file)
}

pub fn write_organization_file(file: &AiOrganizationFile) -> Result<(), AppError> {
    let path = organization_file_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| {
            AppError::io(format!(
                "无法创建 AI 整理结果目录 {}: {err}",
                parent.display()
            ))
        })?;
    }
    sync_metadata::atomic_write_json(&path, file).map_err(|err| {
        AppError::io(format!(
            "无法写入 AI 整理结果文件 {}: {err:#}",
            path.display()
        ))
    })
}

pub fn build_analysis_prompt(custom_prompt: &str, skills: &[AiPromptSkill]) -> String {
    let principle = if custom_prompt.trim().is_empty() {
        DEFAULT_AI_PROMPT
    } else {
        custom_prompt.trim()
    };
    let skill_lines = skills
        .iter()
        .map(|skill| {
            format!(
                "- id: {}\n  name: {}\n  description: {}",
                skill.id, skill.name, skill.description
            )
        })
        .collect::<Vec<_>>()
        .join("\n");

    format!(
        "你是一名 AI 技能整理助手。请阅读下面每个技能的信息，按技能的核心用途进行语义分类，并给出复用价值评分（0–100）、具体摘要和评分理由。\n\n\
分类原则：\n{principle}\n\n\
评分维度：通用性、复用价值与完成度（0–100）。\n\n\
输出要求：\n\
1. 只输出一个 JSON 对象，不要输出解释、Markdown 或额外文字。\n\
2. JSON 结构必须为：{{\"items\":[{{\"id\":\"技能 id\",\"category\":\"中文分类名\",\"score\":0,\"summary\":\"...\",\"reason\":\"...\"}}]}}\n\
3. 每个输入技能 id 必须恰好对应一项，不得遗漏、不得重复、不得编造未知 id。\n\
4. category 使用清晰、稳定的中文分类名，通常 3–8 类。\n\
5. summary 约 60–120 个中文字符，说明该技能的具体用途、输入输出或适用场景，不要只写空泛套话。\n\
6. reason 约 80–160 个中文字符，结合通用性、复用价值与完成度说明评分依据，要具体、不空泛。\n\
7. score 为 0–100 的整数。\n\n\
待整理技能（id / name / description）：\n{skill_lines}"
    )
}

fn strip_code_fence(raw: &str) -> &str {
    let mut text = raw.trim();
    if let Some(rest) = text.strip_prefix("```") {
        text = match rest.find('\n') {
            Some(index) => &rest[index + 1..],
            None => "",
        };
        text = text.trim_end();
        if let Some(stripped) = text.strip_suffix("```") {
            text = stripped.trim();
        }
    }
    text
}

fn non_empty_field(item: &serde_json::Value, key: &str) -> Option<String> {
    item.get(key)?
        .as_str()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
}

pub fn parse_analysis_response(
    raw: &str,
    valid_ids: &[String],
) -> Result<Vec<AiAnalysisItem>, AppError> {
    let text = strip_code_fence(raw);
    let value: serde_json::Value = serde_json::from_str(text)
        .map_err(|err| AppError::invalid_input(format!("无法解析 AI 响应 JSON: {err}")))?;
    let items = if let Some(array) = value.as_array() {
        array
    } else if let Some(array) = value.get("items").and_then(|items| items.as_array()) {
        array
    } else {
        return Err(AppError::invalid_input(
            "AI 响应缺少 items 数组，无法解析分析结果",
        ));
    };

    let valid: HashSet<&str> = valid_ids.iter().map(String::as_str).collect();
    let mut seen: HashSet<String> = HashSet::new();
    let mut parsed = Vec::new();
    for item in items {
        let Some(id) = non_empty_field(item, "id") else {
            continue;
        };
        if !valid.contains(id.as_str()) || seen.contains(&id) {
            continue;
        }
        let Some(category) = non_empty_field(item, "category") else {
            continue;
        };
        let Some(summary) = non_empty_field(item, "summary") else {
            continue;
        };
        let Some(reason) = non_empty_field(item, "reason") else {
            continue;
        };
        let Some(score) = item
            .get("score")
            .and_then(|score| score.as_f64())
            .filter(|score| score.is_finite())
            .map(|score| score.round().clamp(0.0, 100.0) as u8)
        else {
            continue;
        };
        seen.insert(id.clone());
        parsed.push(AiAnalysisItem {
            id,
            category,
            score,
            summary,
            reason,
        });
    }

    if parsed.is_empty() {
        return Err(AppError::invalid_input(
            "AI 响应中没有有效的技能分析结果",
        ));
    }
    Ok(parsed)
}

pub fn merge_analysis(
    file: &mut AiOrganizationFile,
    items: &[AiAnalysisItem],
    model: &str,
    now: i64,
) {
    for item in items {
        file.skills.insert(
            item.id.clone(),
            AiSkillAnalysis {
                category: item.category.clone(),
                score: item.score.min(100),
                summary: item.summary.clone(),
                reason: item.reason.clone(),
                model: model.to_string(),
                analyzed_at: now,
            },
        );
    }
    file.updated_at = now;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{central_repo, skill_store::SkillStore};
    use std::sync::MutexGuard;
    use tempfile::{TempDir, tempdir};

    struct TestRepo {
        _lock: MutexGuard<'static, ()>,
        _tmp: TempDir,
        store: SkillStore,
        db_path: std::path::PathBuf,
    }

    impl Drop for TestRepo {
        fn drop(&mut self) {
            central_repo::set_test_base_dir_override(None);
        }
    }

    fn test_repo() -> TestRepo {
        let lock = central_repo::test_base_dir_lock();
        let tmp = tempdir().unwrap();
        let base = tmp.path().join("repo");
        central_repo::set_test_base_dir_override(Some(base.clone()));
        std::fs::create_dir_all(central_repo::skills_dir()).unwrap();
        let db_path = base.join("test.db");
        let store = SkillStore::new(&db_path).unwrap();
        TestRepo {
            _lock: lock,
            _tmp: tmp,
            store,
            db_path,
        }
    }

    #[test]
    fn load_organization_file_defaults_when_missing() {
        let _repo = test_repo();
        let file = load_organization_file().unwrap();
        assert_eq!(file.schema_version, 1);
        assert_eq!(file.custom_prompt, DEFAULT_AI_PROMPT);
        assert_eq!(file.updated_at, 0);
        assert!(file.skills.is_empty());
    }

    #[test]
    fn organization_write_lock_recovers_after_poisoning() {
        let result = std::thread::spawn(|| {
            let _guard = AI_ORGANIZATION_WRITE_LOCK.lock().unwrap();
            panic!("intentional panic to poison the write lock");
        })
        .join();
        assert!(result.is_err());

        // A poisoned lock must not make later saves or organize runs panic.
        let guard = lock_ai_organization_writes();
        drop(guard);
    }

    #[test]
    fn write_then_load_organization_file_roundtrips() {
        let _repo = test_repo();
        let mut skills = std::collections::BTreeMap::new();
        skills.insert(
            "skill-1".to_string(),
            AiSkillAnalysis {
                category: "文档处理".to_string(),
                score: 88,
                summary: "提取并合并 PDF 文档内容".to_string(),
                reason: "适用场景明确，复用价值高".to_string(),
                model: "gpt-4o-mini".to_string(),
                analyzed_at: 1_700_000_000_000,
            },
        );
        let file = AiOrganizationFile {
            schema_version: 1,
            custom_prompt: "自定义分类原则".to_string(),
            updated_at: 1_700_000_000_100,
            skills,
        };

        write_organization_file(&file).unwrap();
        let loaded = load_organization_file().unwrap();
        assert_eq!(loaded, file);

        let raw = std::fs::read_to_string(organization_file_path()).unwrap();
        assert!(raw.contains("\"customPrompt\""), "camelCase field expected: {raw}");
        assert!(raw.contains("\"analyzedAt\""), "camelCase field expected: {raw}");
    }

    #[test]
    fn parse_analysis_accepts_fenced_json_and_clamps_scores() {
        let raw = "```json\n{\n  \"items\": [\n    {\"id\":\"s1\",\"category\":\"文档处理\",\"score\":150,\"summary\":\"摘要一\",\"reason\":\"理由一\"},\n    {\"id\":\"s2\",\"category\":\"代码开发\",\"score\":-3,\"summary\":\"摘要二\",\"reason\":\"理由二\"},\n    {\"id\":\"unknown\",\"category\":\"未知\",\"score\":80,\"summary\":\"摘要三\",\"reason\":\"理由三\"},\n    {\"id\":\"s3\",\"category\":\"写作\",\"score\":70,\"summary\":\"摘要四\",\"reason\":\"\"}\n  ]\n}\n```";
        let valid_ids = vec!["s1".to_string(), "s2".to_string(), "s3".to_string()];

        let items = parse_analysis_response(raw, &valid_ids).unwrap();

        assert_eq!(items.len(), 2);
        assert_eq!(items[0].id, "s1");
        assert_eq!(items[0].score, 100);
        assert_eq!(items[1].id, "s2");
        assert_eq!(items[1].score, 0);
    }

    #[test]
    fn parse_analysis_rejects_response_without_valid_items() {
        let valid_ids = vec!["s1".to_string()];
        let raw = "```json\n{\"items\":[{\"id\":\"unknown\",\"category\":\"x\",\"score\":\"high\",\"summary\":\"s\",\"reason\":\"r\"}]}\n```";
        assert!(parse_analysis_response(raw, &valid_ids).is_err());
        assert!(parse_analysis_response("not json at all", &valid_ids).is_err());
    }

    #[test]
    fn build_analysis_prompt_contains_detail_rubric_and_custom_principle() {
        let custom = "我的自定义原则：优先按工作流阶段分类。";
        let skills = vec![AiPromptSkill {
            id: "s1".to_string(),
            name: "PDF 工具箱".to_string(),
            description: "提取 PDF 文本并合并多个文档".to_string(),
        }];

        let prompt = build_analysis_prompt(custom, &skills);

        assert!(prompt.contains(custom));
        assert!(prompt.contains("PDF 工具箱"));
        assert!(prompt.contains("提取 PDF 文本并合并多个文档"));
        assert!(prompt.contains("s1"));
        for keyword in ["items", "id", "category", "score", "summary", "reason", "JSON"] {
            assert!(prompt.contains(keyword), "prompt missing {keyword}");
        }
        assert!(prompt.contains("60–120"));
        assert!(prompt.contains("80–160"));
    }

    #[test]
    fn save_ai_settings_encrypts_api_key_and_persists_prompt() {
        let repo = test_repo();
        let existing = AiOrganizationFile {
            schema_version: 1,
            custom_prompt: DEFAULT_AI_PROMPT.to_string(),
            updated_at: 1,
            skills: std::collections::BTreeMap::from([(
                "skill-1".to_string(),
                AiSkillAnalysis {
                    category: "文档处理".to_string(),
                    score: 90,
                    summary: "摘要".to_string(),
                    reason: "理由".to_string(),
                    model: "gpt-4o-mini".to_string(),
                    analyzed_at: 1,
                },
            )]),
        };
        write_organization_file(&existing).unwrap();

        let secret = "sk-test-secret-plaintext-123";
        let settings = AiSettings {
            enabled: true,
            provider: "openai".to_string(),
            base_url: "https://api.example.com/v1".to_string(),
            model: "gpt-4o-mini".to_string(),
            api_key: secret.to_string(),
            cli_command: "dsh".to_string(),
            custom_prompt: "新的分类原则".to_string(),
            has_api_key: true,
        };
        save_ai_settings(&repo.store, &settings).unwrap();

        let conn = rusqlite::Connection::open(&repo.db_path).unwrap();
        let raw_key: String = conn
            .query_row(
                "SELECT value FROM settings WHERE key = 'ai_api_key'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_ne!(raw_key, secret);
        assert!(!raw_key.contains(secret), "api key stored in plaintext: {raw_key}");

        let loaded = load_ai_settings(&repo.store).unwrap();
        assert_eq!(loaded, settings);
        assert!(loaded.has_api_key);

        let file = load_organization_file().unwrap();
        assert_eq!(file.custom_prompt, "新的分类原则");
        assert!(file.updated_at > 0);
        assert!(file.skills.contains_key("skill-1"), "skills must be preserved");

        let raw_file = std::fs::read_to_string(organization_file_path()).unwrap();
        assert!(!raw_file.contains(secret), "api key leaked into organization file");
    }

    #[test]
    fn redacted_ai_settings_clears_key_and_reports_presence() {
        let redacted = redacted_ai_settings(AiSettings {
            enabled: true,
            provider: "deepseek".to_string(),
            base_url: "https://api.deepseek.com/v1".to_string(),
            model: "deepseek-chat".to_string(),
            api_key: "sk-secret-value".to_string(),
            cli_command: String::new(),
            custom_prompt: DEFAULT_AI_PROMPT.to_string(),
            has_api_key: false,
        });
        assert_eq!(redacted.api_key, "");
        assert!(redacted.has_api_key);
        assert_eq!(redacted.provider, "deepseek");

        let json = serde_json::to_value(&redacted).unwrap();
        assert_eq!(json["apiKey"], "");
        assert_eq!(json["hasApiKey"], true);
        assert!(!json.to_string().contains("sk-secret-value"));

        let redacted_empty = redacted_ai_settings(AiSettings {
            api_key: String::new(),
            has_api_key: true,
            ..redacted
        });
        assert_eq!(redacted_empty.api_key, "");
        assert!(!redacted_empty.has_api_key);
    }

    #[test]
    fn ai_settings_serde_defaults_has_api_key_flag() {
        let without_flag: AiSettings = serde_json::from_value(serde_json::json!({
            "enabled": false,
            "provider": "deepseek",
            "baseUrl": "",
            "model": "",
            "apiKey": "",
            "cliCommand": "",
            "customPrompt": DEFAULT_AI_PROMPT
        }))
        .unwrap();
        assert!(!without_flag.has_api_key);

        let with_flag: AiSettings = serde_json::from_value(serde_json::json!({
            "enabled": false,
            "provider": "deepseek",
            "baseUrl": "",
            "model": "",
            "apiKey": "",
            "cliCommand": "",
            "customPrompt": DEFAULT_AI_PROMPT,
            "hasApiKey": true
        }))
        .unwrap();
        assert!(with_flag.has_api_key);
    }

    #[test]
    fn load_ai_settings_reports_api_key_presence() {
        let repo = test_repo();
        let empty = load_ai_settings(&repo.store).unwrap();
        assert_eq!(empty.api_key, "");
        assert!(!empty.has_api_key);

        repo.store
            .set_setting("ai_api_key", "sk-persisted")
            .unwrap();
        let loaded = load_ai_settings(&repo.store).unwrap();
        assert_eq!(loaded.api_key, "sk-persisted");
        assert!(loaded.has_api_key);
    }
}
