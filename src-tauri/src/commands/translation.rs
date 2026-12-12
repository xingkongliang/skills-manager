use regex::Regex;
use reqwest::Client;
use serde_json::{json, Value};
use std::time::Duration;

const GOOGLE_TRANSLATE_ENDPOINT: &str = "https://translate.googleapis.com/translate_a/single";
const AZURE_TRANSLATE_ENDPOINT: &str = "https://api.cognitive.microsofttranslator.com/translate?api-version=3.0&to=zh-Hans";
const DEEPL_FREE_ENDPOINT: &str = "https://api-free.deepl.com/v2/translate";
const MAX_TRANSLATE_CHARS: usize = 1_500;

#[derive(Clone, Copy)]
enum TranslationProvider {
    Google,
    Azure,
    DeepL,
    LibreTranslate,
}

/// Translate Markdown for preview only. The source skill file is never written.
#[tauri::command]
pub async fn translate_skill_markdown(
    content: String,
    provider: String,
    api_key: Option<String>,
    endpoint: Option<String>,
    region: Option<String>,
) -> Result<String, String> {
    if content.len() > 1_000_000 {
        return Err("This document is too large to translate in one request.".to_string());
    }
    if content.trim().is_empty() {
        return Ok(content);
    }

    let provider = match provider.as_str() {
        "google" => TranslationProvider::Google,
        "azure" => TranslationProvider::Azure,
        "deepl" => TranslationProvider::DeepL,
        "libretranslate" => TranslationProvider::LibreTranslate,
        _ => return Err("Unsupported translation provider.".to_string()),
    };
    if matches!(provider, TranslationProvider::Azure | TranslationProvider::DeepL)
        && api_key.as_deref().unwrap_or("").trim().is_empty()
    {
        return Err("This translation provider requires an API key.".to_string());
    }
    if matches!(provider, TranslationProvider::Azure)
        && region.as_deref().unwrap_or("").trim().is_empty()
    {
        return Err("Azure Translator requires a region.".to_string());
    }

    let client = Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(120))
        .user_agent("SkillsManager")
        .build()
        .map_err(|error| format!("Could not create translation client: {error}"))?;

    let mut output = String::with_capacity(content.len());
    let mut prose = String::new();
    let mut in_frontmatter = false;
    let mut first_line = true;
    let mut code_fence: Option<char> = None;

    for line in content.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\r', '\n']).trim();

        if first_line && trimmed == "---" {
            in_frontmatter = true;
            output.push_str(line);
            first_line = false;
            continue;
        }
        first_line = false;

        if in_frontmatter {
            output.push_str(line);
            if trimmed == "---" {
                in_frontmatter = false;
            }
            continue;
        }

        if let Some(fence) = code_fence {
            output.push_str(line);
            if trimmed.starts_with(fence) && trimmed.chars().take(3).all(|ch| ch == fence) {
                code_fence = None;
            }
            continue;
        }

        if trimmed.starts_with("\u{60}\u{60}\u{60}") || trimmed.starts_with("~~~") {
            flush_prose(&client, &mut prose, &mut output, provider, api_key.as_deref(), endpoint.as_deref(), region.as_deref()).await?;
            code_fence = Some(trimmed.chars().next().unwrap_or('\u{60}'));
            output.push_str(line);
            continue;
        }

        if trimmed.is_empty() {
            flush_prose(&client, &mut prose, &mut output, provider, api_key.as_deref(), endpoint.as_deref(), region.as_deref()).await?;
            output.push_str(line);
            continue;
        }

        if prose.chars().count() + line.chars().count() > MAX_TRANSLATE_CHARS {
            flush_prose(&client, &mut prose, &mut output, provider, api_key.as_deref(), endpoint.as_deref(), region.as_deref()).await?;
        }
        prose.push_str(line);
    }

    flush_prose(&client, &mut prose, &mut output, provider, api_key.as_deref(), endpoint.as_deref(), region.as_deref()).await?;
    Ok(output)
}

async fn flush_prose(
    client: &Client,
    prose: &mut String,
    output: &mut String,
    provider: TranslationProvider,
    api_key: Option<&str>,
    endpoint: Option<&str>,
    region: Option<&str>,
) -> Result<(), String> {
    if prose.is_empty() {
        return Ok(());
    }
    output.push_str(&translate_prose(client, prose, provider, api_key, endpoint, region).await?);
    prose.clear();
    Ok(())
}

async fn translate_prose(
    client: &Client,
    text: &str,
    provider: TranslationProvider,
    api_key: Option<&str>,
    endpoint: Option<&str>,
    region: Option<&str>,
) -> Result<String, String> {
    let protected_pattern = Regex::new(r"\x60[^\x60\n]*\x60|https?://[^\s<>()]+|www\.[^\s<>()]+|\]\([^)]+\)")
        .map_err(|error| error.to_string())?;
    let mut protected_values = Vec::new();
    let protected = protected_pattern
        .replace_all(text, |captures: &regex::Captures<'_>| {
            let index = protected_values.len();
            protected_values.push(captures[0].to_string());
            format!("⟪SKM{index}⟫")
        })
        .into_owned();

    let mut translated = String::new();
    for chunk in split_text(&protected, MAX_TRANSLATE_CHARS) {
        let part = translate_chunk(client, chunk, provider, api_key, endpoint, region).await?;
        translated.push_str(&part);
    }

    for (index, original) in protected_values.iter().enumerate() {
        translated = translated.replace(&format!("⟪SKM{index}⟫"), original);
    }
    Ok(translated)
}

async fn translate_chunk(
    client: &Client,
    text: &str,
    provider: TranslationProvider,
    api_key: Option<&str>,
    endpoint: Option<&str>,
    region: Option<&str>,
) -> Result<String, String> {
    let response = match provider {
        TranslationProvider::Google => {
            client.get(GOOGLE_TRANSLATE_ENDPOINT)
                .query(&[("client", "gtx"), ("sl", "auto"), ("tl", "zh-CN"), ("dt", "t"), ("q", text)])
                .send().await
                .map_err(|error| format!("Google Translate request failed: {error}"))?
        }
        TranslationProvider::Azure => {
            client.post(AZURE_TRANSLATE_ENDPOINT)
                .header("Ocp-Apim-Subscription-Key", api_key.unwrap_or_default())
                .header("Ocp-Apim-Subscription-Region", region.unwrap_or_default())
                .header("Content-Type", "application/json")
                .json(&json!([{ "Text": text }]))
                .send().await
                .map_err(|error| format!("Azure Translator request failed: {error}"))?
        }
        TranslationProvider::DeepL => {
            let url = endpoint.filter(|value| !value.trim().is_empty()).unwrap_or(DEEPL_FREE_ENDPOINT);
            validate_http_endpoint(url)?;
            client.post(url)
                .header("Authorization", format!("DeepL-Auth-Key {}", api_key.unwrap_or_default()))
                .json(&json!({ "text": [text], "target_lang": "ZH" }))
                .send().await
                .map_err(|error| format!("DeepL request failed: {error}"))?
        }
        TranslationProvider::LibreTranslate => {
            let configured = endpoint.filter(|value| !value.trim().is_empty())
                .ok_or_else(|| "Enter a LibreTranslate endpoint.".to_string())?;
            let url = if configured.trim_end_matches('/').ends_with("/translate") {
                configured.trim_end_matches('/').to_string()
            } else {
                format!("{}/translate", configured.trim_end_matches('/'))
            };
            validate_http_endpoint(&url)?;
            let mut body = json!({ "q": text, "source": "auto", "target": "zh", "format": "text" });
            if let Some(key) = api_key.filter(|value| !value.trim().is_empty()) {
                body["api_key"] = json!(key);
            }
            client.post(url)
                .header("Content-Type", "application/json")
                .json(&body)
                .send().await
                .map_err(|error| format!("LibreTranslate request failed: {error}"))?
        }
    }
    .error_for_status()
    .map_err(|error| format!("Translation service returned an error: {error}"))?;

    let payload: Value = response.json().await
        .map_err(|error| format!("Could not read the translation response: {error}"))?;
    match provider {
        TranslationProvider::Google => {
            let segments = payload.get(0).and_then(Value::as_array)
                .ok_or_else(|| "Google Translate returned an unexpected response.".to_string())?;
            let mut result = String::new();
            for segment in segments {
                if let Some(text) = segment.get(0).and_then(Value::as_str) {
                    result.push_str(text);
                }
            }
            Ok(result)
        }
        TranslationProvider::Azure => payload.get(0)
            .and_then(|value| value.get("translations"))
            .and_then(Value::as_array)
            .and_then(|items| items.first())
            .and_then(|item| item.get("text"))
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| "Azure Translator returned an unexpected response.".to_string()),
        TranslationProvider::DeepL => payload.get("translations")
            .and_then(Value::as_array)
            .and_then(|items| items.first())
            .and_then(|item| item.get("text"))
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| "DeepL returned an unexpected response.".to_string()),
        TranslationProvider::LibreTranslate => payload.get("translatedText")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| "LibreTranslate returned an unexpected response.".to_string()),
    }
}

fn validate_http_endpoint(endpoint: &str) -> Result<(), String> {
    let trimmed = endpoint.trim();
    if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
        return Err("Translation endpoint must start with http:// or https://.".to_string());
    }
    Ok(())
}

fn split_text(text: &str, max_chars: usize) -> Vec<&str> {
    if text.chars().count() <= max_chars {
        return vec![text];
    }

    let mut chunks = Vec::new();
    let mut remainder = text;
    while remainder.chars().count() > max_chars {
        let mut end = remainder.char_indices().nth(max_chars)
            .map(|(index, _)| index).unwrap_or(remainder.len());
        if let Some((index, ch)) = remainder[..end].char_indices().rev()
            .find(|(_, ch)| ch.is_whitespace())
        {
            if index > 0 { end = index + ch.len_utf8(); }
        }
        if end == 0 {
            end = remainder.char_indices().nth(max_chars)
                .map(|(index, _)| index).unwrap_or(remainder.len());
        }
        chunks.push(&remainder[..end]);
        remainder = &remainder[end..];
    }
    if !remainder.is_empty() { chunks.push(remainder); }
    chunks
}
