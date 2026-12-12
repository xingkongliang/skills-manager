use regex::Regex;
use reqwest::Client;
use serde_json::Value;
use std::time::Duration;

const GOOGLE_TRANSLATE_ENDPOINT: &str = "https://translate.googleapis.com/translate_a/single";
const MAX_TRANSLATE_CHARS: usize = 1_500;

/// Translate Markdown for preview only. The source skill file is never written.
#[tauri::command]
pub async fn translate_skill_markdown(content: String) -> Result<String, String> {
    if content.len() > 1_000_000 {
        return Err("This document is too large to translate in one request.".to_string());
    }
    if content.trim().is_empty() {
        return Ok(content);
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
            flush_prose(&client, &mut prose, &mut output).await?;
            code_fence = Some(trimmed.chars().next().unwrap_or('\u{60}'));
            output.push_str(line);
            continue;
        }

        if trimmed.is_empty() {
            flush_prose(&client, &mut prose, &mut output).await?;
            output.push_str(line);
            continue;
        }

        if prose.chars().count() + line.chars().count() > MAX_TRANSLATE_CHARS {
            flush_prose(&client, &mut prose, &mut output).await?;
        }
        prose.push_str(line);
    }

    flush_prose(&client, &mut prose, &mut output).await?;
    Ok(output)
}

async fn flush_prose(client: &Client, prose: &mut String, output: &mut String) -> Result<(), String> {
    if prose.is_empty() {
        return Ok(());
    }
    output.push_str(&translate_prose(client, prose).await?);
    prose.clear();
    Ok(())
}

async fn translate_prose(client: &Client, text: &str) -> Result<String, String> {
    let protected_pattern = Regex::new(r"\x60[^\x60\n]*\x60|https?://[^\s<>()]+|www\.[^\s<>()]+")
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
        let response = client
            .get(GOOGLE_TRANSLATE_ENDPOINT)
            .query(&[
                ("client", "gtx"),
                ("sl", "auto"),
                ("tl", "zh-CN"),
                ("dt", "t"),
                ("q", chunk),
            ])
            .send()
            .await
            .map_err(|error| format!("Google Translate request failed: {error}"))?
            .error_for_status()
            .map_err(|error| format!("Google Translate returned an error: {error}"))?;

        let payload: Value = response
            .json()
            .await
            .map_err(|error| format!("Could not read the translation response: {error}"))?;
        let segments = payload
            .get(0)
            .and_then(Value::as_array)
            .ok_or_else(|| "Google Translate returned an unexpected response.".to_string())?;

        for segment in segments {
            if let Some(text) = segment.get(0).and_then(Value::as_str) {
                translated.push_str(text);
            }
        }
    }

    for (index, original) in protected_values.iter().enumerate() {
        translated = translated.replace(&format!("⟪SKM{index}⟫"), original);
    }
    Ok(translated)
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
