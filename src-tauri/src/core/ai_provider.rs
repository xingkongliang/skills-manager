//! AI provider HTTP/CLI adapters and organization orchestration.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::ai_organization::{
    AiOrganizationFile, AiPromptSkill, AiSettings, build_analysis_prompt, load_ai_settings,
    load_organization_file, lock_ai_organization_writes, merge_analysis, parse_analysis_response,
    write_organization_file,
};
use super::error::AppError;
use super::skill_store::SkillStore;

pub const HTTP_TIMEOUT_SECS: u64 = 90;
pub const CLI_TIMEOUT_SECS: u64 = 180;
pub const BATCH_SIZE: usize = 20;

const MAX_ERROR_STDERR_CHARS: usize = 500;

/// A prepared HTTP request. Deliberately does not derive `Debug` so headers
/// and API keys can never be printed by accident.
pub struct ProviderRequest {
    pub method: &'static str,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AiConnectionTest {
    pub ok: bool,
    pub message: String,
    pub latency_ms: u64,
    pub model: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AiOrganizationView {
    pub file: AiOrganizationFile,
    pub total_skills: usize,
    pub analyzed_skills: usize,
    pub estimated_tokens: u64,
    pub estimated_batches: usize,
    pub enabled: bool,
}

fn is_cli_provider(provider: &str) -> bool {
    matches!(provider, "bailian-cli" | "dsh-cli" | "custom-cli")
}

fn default_base_and_model(provider: &str) -> Option<(&'static str, &'static str)> {
    match provider {
        "openai" => Some(("https://api.openai.com/v1", "gpt-4.1-mini")),
        "deepseek" => Some(("https://api.deepseek.com/v1", "deepseek-chat")),
        "openrouter" => Some((
            "https://openrouter.ai/api/v1",
            "openai/gpt-4.1-mini",
        )),
        "ollama" => Some(("http://localhost:11434/v1", "qwen2.5:7b")),
        "anthropic" => Some(("https://api.anthropic.com", "claude-3-5-haiku-latest")),
        "gemini" => Some((
            "https://generativelanguage.googleapis.com/v1beta",
            "gemini-2.0-flash",
        )),
        _ => None,
    }
}

/// The model actually used for a provider request: the user's explicit model
/// when set, otherwise the provider default. CLI providers keep the explicit
/// model if any, otherwise the provider id is a readable label.
pub(crate) fn configured_model(settings: &AiSettings) -> String {
    let provider = settings.provider.trim();
    let explicit = settings.model.trim();
    if !explicit.is_empty() {
        return explicit.to_string();
    }
    if let Some((_, default_model)) = default_base_and_model(provider) {
        return default_model.to_string();
    }
    if provider == "custom-openai" {
        String::new()
    } else {
        provider.to_string()
    }
}

pub fn provider_request(settings: &AiSettings, prompt: &str) -> Result<ProviderRequest, AppError> {
    let provider = settings.provider.trim();
    if is_cli_provider(provider) {
        return Err(AppError::invalid_input(format!(
            "{provider} 是 CLI 服务商，请通过 CLI 调用而不是 HTTP 请求"
        )));
    }

    let base_input = settings.base_url.trim().trim_end_matches('/');
    let key = settings.api_key.trim();

    if matches!(
        provider,
        "openai" | "deepseek" | "openrouter" | "ollama" | "custom-openai"
    ) {
        let default_base = match provider {
            "openai" => "https://api.openai.com/v1",
            "deepseek" => "https://api.deepseek.com/v1",
            "openrouter" => "https://openrouter.ai/api/v1",
            "ollama" => "http://localhost:11434/v1",
            _ => "",
        };
        let base = if base_input.is_empty() {
            default_base
        } else {
            base_input
        };
        if base.is_empty() {
            return Err(AppError::invalid_input(
                "custom-openai 需要填写 Base URL（例如 https://your-endpoint/v1）",
            ));
        }
        let model = configured_model(settings);
        if model.is_empty() {
            return Err(AppError::invalid_input("custom-openai 需要填写模型名称"));
        }
        if provider == "custom-openai" && key.is_empty() {
            return Err(AppError::invalid_input("custom-openai 需要填写 API Key"));
        }
        if provider != "ollama" && key.is_empty() {
            return Err(AppError::invalid_input(format!(
                "{provider} 需要填写 API Key，请先在设置中配置"
            )));
        }

        let mut headers = vec![(
            "Content-Type".to_string(),
            "application/json".to_string(),
        )];
        if !key.is_empty() {
            headers.push((
                "Authorization".to_string(),
                format!("Bearer {key}"),
            ));
        }
        let body = json!({
            "model": model,
            "messages": [{ "role": "user", "content": prompt }],
        })
        .to_string();
        return Ok(ProviderRequest {
            method: "POST",
            url: format!("{base}/chat/completions"),
            headers,
            body,
        });
    }

    match provider {
        "anthropic" => {
            if key.is_empty() {
                return Err(AppError::invalid_input(
                    "anthropic 需要填写 API Key，请先在设置中配置",
                ));
            }
            let base = if base_input.is_empty() {
                "https://api.anthropic.com"
            } else {
                base_input
            };
            let model = if settings.model.trim().is_empty() {
                "claude-3-5-haiku-latest"
            } else {
                settings.model.trim()
            };
            let headers = vec![
                (
                    "Content-Type".to_string(),
                    "application/json".to_string(),
                ),
                ("x-api-key".to_string(), key.to_string()),
                (
                    "anthropic-version".to_string(),
                    "2023-06-01".to_string(),
                ),
            ];
            let body = json!({
                "model": model,
                "max_tokens": 4096,
                "messages": [{ "role": "user", "content": prompt }],
            })
            .to_string();
            Ok(ProviderRequest {
                method: "POST",
                url: format!("{base}/v1/messages"),
                headers,
                body,
            })
        }
        "gemini" => {
            if key.is_empty() {
                return Err(AppError::invalid_input(
                    "gemini 需要填写 API Key，请先在设置中配置",
                ));
            }
            let base = if base_input.is_empty() {
                "https://generativelanguage.googleapis.com/v1beta"
            } else {
                base_input
            };
            let model = if settings.model.trim().is_empty() {
                "gemini-2.0-flash"
            } else {
                settings.model.trim()
            };
            let headers = vec![(
                "Content-Type".to_string(),
                "application/json".to_string(),
            )];
            let body = json!({
                "contents": [{ "parts": [{ "text": prompt }] }],
            })
            .to_string();
            Ok(ProviderRequest {
                method: "POST",
                url: format!("{base}/models/{model}:generateContent?key={key}"),
                headers,
                body,
            })
        }
        other => Err(AppError::invalid_input(format!(
            "不支持的 AI 服务商：{other}"
        ))),
    }
}

fn non_empty_text(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(ToOwned::to_owned)
}

/// Returns the concatenated text blocks of a JSON array, or `None` when no
/// non-empty text block exists. Messages carrying an error object are
/// intentionally not echoed: they may contain provider-side request details.
fn join_text_blocks(blocks: Option<&Value>, text_field: &str) -> Option<String> {
    let blocks = blocks?.as_array()?;
    let mut joined = String::new();
    for block in blocks {
        if let Some(text) = block
            .get(text_field)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
        {
            joined.push_str(text);
        }
    }
    if joined.is_empty() {
        None
    } else {
        Some(joined)
    }
}

pub fn parse_provider_response(provider: &str, raw_http_body: &str) -> Result<String, AppError> {
    let provider = provider.trim();
    if is_cli_provider(provider) {
        return Err(AppError::invalid_input(format!(
            "{provider} 是 CLI 服务商，不使用 HTTP 响应解析"
        )));
    }
    let value: Value = serde_json::from_str(raw_http_body).map_err(|_| {
        AppError::network("AI 服务返回的内容不是有效的 JSON，无法解析响应")
    })?;

    let text = match provider {
        "openai" | "deepseek" | "openrouter" | "ollama" | "custom-openai" => {
            non_empty_text(value.pointer("/choices/0/message/content"))
        }
        "anthropic" => join_text_blocks(value.get("content"), "text"),
        "gemini" => join_text_blocks(
            value
                .pointer("/candidates/0/content/parts")
                .or_else(|| value.get("parts")),
            "text",
        ),
        other => {
            return Err(AppError::invalid_input(format!(
                "不支持的 AI 服务商：{other}"
            )));
        }
    };

    text.ok_or_else(|| {
        AppError::network(format!(
            "{provider} 的响应缺少文本内容，请检查模型名称与接口地址"
        ))
    })
}

pub fn cli_command_args(
    provider: &str,
    prompt: &str,
    model: &str,
) -> Result<Vec<String>, AppError> {
    match provider.trim() {
        "bailian-cli" => {
            let mut args: Vec<String> = vec![
                "text",
                "chat",
                "--message",
                prompt,
                "--output",
                "json",
                "--no-stream",
                "--enable-search",
                "false",
                "--enable-thinking",
                "false",
                "--max-tokens",
                "8192",
            ]
            .into_iter()
            .map(str::to_string)
            .collect();
            let model = model.trim();
            if !model.is_empty() {
                args.push("--model".to_string());
                args.push(model.to_string());
            }
            Ok(args)
        }
        "dsh-cli" => Ok(vec!["headless".to_string(), prompt.to_string()]),
        "custom-cli" => Ok(vec![prompt.to_string()]),
        other => Err(AppError::invalid_input(format!(
            "不支持的 CLI 服务商：{other}"
        ))),
    }
}

fn find_content_or_text(value: &Value) -> Option<String> {
    match value {
        Value::Object(map) => {
            for key in ["content", "text"] {
                if let Some(text) = non_empty_text(map.get(key)) {
                    return Some(text);
                }
            }
            for child in map.values() {
                if let Some(found) = find_content_or_text(child) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(items) => items.iter().find_map(find_content_or_text),
        _ => None,
    }
}

pub fn extract_cli_output(provider: &str, stdout: &str) -> Result<String, AppError> {
    match provider.trim() {
        "bailian-cli" => {
            let value: Value = serde_json::from_str(stdout.trim()).map_err(|_| {
                AppError::network("无法解析 bailian-cli 输出：返回内容不是有效的 JSON")
            })?;
            if let Some(text) = non_empty_text(value.get("content")) {
                return Ok(text);
            }
            if let Some(text) = non_empty_text(value.pointer("/choices/0/message/content")) {
                return Ok(text);
            }
            if let Some(text) = find_content_or_text(&value) {
                return Ok(text);
            }
            let finish_reason = value
                .pointer("/choices/0/finish_reason")
                .and_then(Value::as_str);
            if finish_reason == Some("length") {
                return Err(AppError::network(
                    "百炼 CLI 返回被截断（finish_reason=length），没有有效文本内容；请确认已启用 --enable-thinking false 且 --max-tokens 足够生成完整结果",
                ));
            }
            Err(AppError::network(format!(
                "百炼 CLI 输出中没有有效的文本内容（finish_reason={}）",
                finish_reason.unwrap_or("unknown")
            )))
        }
        "dsh-cli" | "custom-cli" => {
            let text = stdout.trim();
            if text.is_empty() {
                Err(AppError::network("CLI 输出为空，未返回任何分析结果"))
            } else {
                Ok(text.to_string())
            }
        }
        other => Err(AppError::invalid_input(format!(
            "不支持的 CLI 服务商：{other}"
        ))),
    }
}

fn redact_secret(text: &str, secret: &str) -> String {
    let secret = secret.trim();
    if secret.is_empty() {
        text.to_string()
    } else {
        text.replace(secret, "***")
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let prefix: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{prefix}…")
    } else {
        prefix
    }
}

fn safe_stderr(stderr: &str, api_key: &str) -> String {
    let redacted = redact_secret(stderr.trim(), api_key);
    if redacted.is_empty() {
        "（无错误输出）".to_string()
    } else {
        truncate_chars(&redacted, MAX_ERROR_STDERR_CHARS)
    }
}

#[cfg(unix)]
extern "C" {
    fn kill(pid: i32, sig: i32) -> i32;
}

/// Kills every process in the CLI child's process group. On Unix the child is
/// spawned as its own group leader, so descendants that inherited its pipes
/// are cleaned up too. On non-Unix platforms this is a no-op and the caller
/// falls back to `Child::kill`.
fn kill_process_group(pgid: u32) {
    #[cfg(unix)]
    {
        const SIGKILL: i32 = 9;
        if pgid > 0 && pgid <= i32::MAX as u32 {
            // SAFETY: `kill(2)` is thread-safe and takes only integer ids; a
            // negative pid targets the process group created for this child.
            unsafe {
                kill(-(pgid as i32), SIGKILL);
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = pgid;
    }
}

fn format_timeout(timeout: Duration) -> String {
    if timeout.as_secs() >= 1 {
        format!("{} 秒", timeout.as_secs())
    } else {
        format!("{} 毫秒", timeout.as_millis())
    }
}

/// GUI apps on macOS inherit a minimal PATH (`/usr/bin:/bin:/usr/sbin:/sbin`),
/// so tools installed through NVM, Bun, Cargo, Homebrew or `~/.local/bin`
/// cannot be spawned by bare name. Build a PATH that keeps the caller's
/// entries first and adds the usual per-user tool locations as fallbacks.
fn cli_search_path(home: Option<&Path>, current_path: Option<&OsStr>) -> OsString {
    let mut dirs: Vec<PathBuf> = current_path
        .map(std::env::split_paths)
        .into_iter()
        .flatten()
        .filter(|dir| !dir.as_os_str().is_empty())
        .collect();
    let mut extra = Vec::new();
    if let Some(home) = home {
        let versions_dir = home.join(".nvm/versions/node");
        if let Ok(entries) = std::fs::read_dir(&versions_dir) {
            let mut version_bins: Vec<PathBuf> = entries
                .filter_map(|entry| entry.ok().map(|entry| entry.path()))
                .filter(|version| version.join("bin").is_dir())
                .collect();
            version_bins.sort_by(|left, right| {
                let left = left.file_name().and_then(OsStr::to_str).unwrap_or("");
                let right = right.file_name().and_then(OsStr::to_str).unwrap_or("");
                right.cmp(left)
            });
            extra.extend(version_bins.into_iter().map(|version| version.join("bin")));
        }
        extra.push(home.join(".local/bin"));
        extra.push(home.join(".bun/bin"));
        extra.push(home.join(".volta/bin"));
        extra.push(home.join(".fnm/aliases/default/bin"));
        extra.push(home.join(".asdf/shims"));
        extra.push(home.join(".local/share/mise/shims"));
        extra.push(home.join(".cargo/bin"));
    }
    extra.push(PathBuf::from("/opt/homebrew/bin"));
    extra.push(PathBuf::from("/usr/local/bin"));
    extra.push(PathBuf::from("/opt/local/bin"));
    for dir in extra {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    std::env::join_paths(dirs).unwrap_or_else(|_| current_path.unwrap_or_default().to_os_string())
}

#[cfg(unix)]
fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .map(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

/// Resolve a bare command name against the augmented PATH before spawning.
/// The child also receives this PATH so `#!/usr/bin/env node` launchers can
/// find the matching Node runtime from the same directory.
fn resolve_cli_program(program: &str, search_path: &OsStr) -> PathBuf {
    let path = Path::new(program);
    if program.contains('/') || program.contains('\\') {
        return path.to_path_buf();
    }
    #[cfg(unix)]
    {
        for dir in std::env::split_paths(search_path) {
            let candidate = dir.join(program);
            if is_executable_file(&candidate) {
                return candidate;
            }
        }
    }
    path.to_path_buf()
}

#[allow(dead_code)]
fn run_cli_with_timeout(
    provider: &str,
    program: &str,
    args: &[String],
    api_key: &str,
    timeout: Duration,
) -> Result<String, AppError> {
    run_cli_with_timeout_cancellable(provider, program, args, api_key, timeout, None)
}

pub(crate) fn run_cli_with_timeout_cancellable(
    provider: &str,
    program: &str,
    args: &[String],
    api_key: &str,
    timeout: Duration,
    cancel: Option<&AtomicBool>,
) -> Result<String, AppError> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let current_path = std::env::var_os("PATH");
    let search_path = cli_search_path(home.as_deref(), current_path.as_deref());
    run_cli_with_timeout_in_cancellable(
        provider,
        program,
        args,
        api_key,
        timeout,
        &search_path,
        cancel,
    )
}

#[allow(dead_code)]
fn run_cli_with_timeout_in(
    provider: &str,
    program: &str,
    args: &[String],
    api_key: &str,
    timeout: Duration,
    search_path: &OsStr,
) -> Result<String, AppError> {
    run_cli_with_timeout_in_cancellable(provider, program, args, api_key, timeout, search_path, None)
}

fn run_cli_with_timeout_in_cancellable(
    provider: &str,
    program: &str,
    args: &[String],
    api_key: &str,
    timeout: Duration,
    search_path: &OsStr,
    cancel: Option<&AtomicBool>,
) -> Result<String, AppError> {
    if cancel.map_or(false, |flag| flag.load(Ordering::SeqCst)) {
        return Err(AppError::cancelled("AI 分析任务已停止"));
    }
    let executable = resolve_cli_program(program, search_path);
    let mut command = Command::new(executable);
    command
        .env("PATH", search_path)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command
        .spawn()
        .map_err(|err| AppError::invalid_input(format!("无法启动 CLI 命令「{program}」：{err}")))?;
    let pgid = child.id();

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let (stdout_tx, stdout_rx) = std::sync::mpsc::channel::<Vec<u8>>();
    let (stderr_tx, stderr_rx) = std::sync::mpsc::channel::<Vec<u8>>();
    let _stdout_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut pipe) = stdout_pipe {
            let _ = pipe.read_to_end(&mut buf);
        }
        let _ = stdout_tx.send(buf);
    });
    let _stderr_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut pipe) = stderr_pipe {
            let _ = pipe.read_to_end(&mut buf);
        }
        let _ = stderr_tx.send(buf);
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if cancel.map_or(false, |flag| flag.load(Ordering::SeqCst)) {
                    kill_process_group(pgid);
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(AppError::cancelled("AI 分析任务已停止"));
                }
                if Instant::now() >= deadline {
                    kill_process_group(pgid);
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(AppError::internal(format!(
                        "CLI 命令执行超时（{}）",
                        format_timeout(timeout)
                    )));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(err) => {
                kill_process_group(pgid);
                let _ = child.kill();
                let _ = child.wait();
                return Err(AppError::internal(format!(
                    "等待 CLI 命令结束失败：{err}"
                )));
            }
        }
    };

    // A well-behaved CLI closes its pipes as it exits, so the readers deliver
    // immediately. If a descendant inherited the pipes, wait only a short
    // grace period and then tear down the process group instead of joining
    // threads that would stay blocked until the descendant exits.
    const READER_GRACE: Duration = Duration::from_millis(300);
    let mut stdout_result = stdout_rx.recv_timeout(READER_GRACE);
    let mut stderr_result = stderr_rx.recv_timeout(READER_GRACE);
    if stdout_result.is_err() || stderr_result.is_err() {
        kill_process_group(pgid);
        if stdout_result.is_err() {
            stdout_result = stdout_rx.recv_timeout(READER_GRACE);
        }
        if stderr_result.is_err() {
            stderr_result = stderr_rx.recv_timeout(READER_GRACE);
        }
    }
    let stdout_bytes = stdout_result.unwrap_or_default();
    let stderr_bytes = stderr_result.unwrap_or_default();
    let stdout = String::from_utf8_lossy(&stdout_bytes);
    let stderr = String::from_utf8_lossy(&stderr_bytes);

    if !status.success() {
        let code = status
            .code()
            .map(|code| code.to_string())
            .unwrap_or_else(|| "未知".to_string());
        return Err(AppError::internal(format!(
            "CLI 命令执行失败（退出码 {code}）：{}",
            safe_stderr(&stderr, api_key)
        )));
    }

    extract_cli_output(provider, &stdout)
}

fn sanitized_http_error(err: reqwest::Error, api_key: &str) -> AppError {
    // `without_url` drops the request URL from the error chain; Gemini puts
    // the API key in the query string, so leaving it in would leak the key.
    let message = redact_secret(&err.without_url().to_string(), api_key);
    AppError::network(format!("AI 请求失败：{message}"))
}

pub fn call_provider_blocking(settings: &AiSettings, prompt: &str) -> Result<String, AppError> {
    call_provider_blocking_with_cancel(settings, prompt, None)
}

pub fn call_provider_blocking_cancellable(
    settings: &AiSettings,
    prompt: &str,
    cancel: Option<&AtomicBool>,
) -> Result<String, AppError> {
    call_provider_blocking_with_cancel(settings, prompt, cancel)
}

fn call_provider_blocking_with_cancel(
    settings: &AiSettings,
    prompt: &str,
    cancel: Option<&AtomicBool>,
) -> Result<String, AppError> {
    let provider = settings.provider.trim();
    if is_cli_provider(provider) {
        let program = settings.cli_command.trim();
        if program.is_empty() {
            return Err(AppError::invalid_input(format!(
                "请先在设置中填写 {provider} 的 CLI 命令"
            )));
        }
        let args = cli_command_args(provider, prompt, &settings.model)?;
        return run_cli_with_timeout_cancellable(
            provider,
            program,
            &args,
            settings.api_key.trim(),
            Duration::from_secs(CLI_TIMEOUT_SECS),
            cancel,
        );
    }

    let request = provider_request(settings, prompt)?;
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(HTTP_TIMEOUT_SECS))
        .build()
        .map_err(|err| {
            AppError::network(format!(
                "无法初始化 HTTP 客户端：{}",
                redact_secret(&err.without_url().to_string(), settings.api_key.trim())
            ))
        })?;

    let method = reqwest::Method::from_bytes(request.method.as_bytes())
        .map_err(|_| AppError::invalid_input("AI 请求方法无效"))?;
    let mut builder = client.request(method, &request.url);
    for (name, value) in &request.headers {
        let header_name = reqwest::header::HeaderName::from_bytes(name.as_bytes())
            .map_err(|_| AppError::invalid_input("AI 请求头名称无效"))?;
        let header_value = reqwest::header::HeaderValue::from_str(value).map_err(|_| {
            AppError::invalid_input(
                "AI 请求头内容无效，请检查 API Key 等配置是否包含非法字符",
            )
        })?;
        builder = builder.header(header_name, header_value);
    }

    let response = builder
        .body(request.body)
        .send()
        .map_err(|err| sanitized_http_error(err, settings.api_key.trim()))?;
    let status = response.status();
    if !status.is_success() {
        return Err(AppError::network(format!(
            "{provider} 返回错误状态：HTTP {}",
            status.as_u16()
        )));
    }
    let raw = response
        .text()
        .map_err(|err| sanitized_http_error(err, settings.api_key.trim()))?;
    let parsed = parse_provider_response(provider, &raw);
    if cancel.map_or(false, |flag| flag.load(Ordering::SeqCst)) {
        return Err(AppError::cancelled("AI 分析任务已停止"));
    }
    parsed
}

pub fn organization_view(store: &SkillStore) -> Result<AiOrganizationView, AppError> {
    let settings = load_ai_settings(store)?;
    let file = load_organization_file()?;
    let skills = store.get_all_skills().map_err(AppError::db)?;

    let total_skills = skills.len();
    let current_ids: HashSet<&str> = skills.iter().map(|skill| skill.id.as_str()).collect();
    let analyzed_skills = file
        .skills
        .keys()
        .filter(|id| current_ids.contains(id.as_str()))
        .count();
    let total_chars: usize = skills
        .iter()
        .map(|skill| {
            skill.name.chars().count()
                + skill
                    .description
                    .as_deref()
                    .unwrap_or("")
                    .chars()
                    .count()
        })
        .sum();
    let estimated_tokens = if total_skills == 0 {
        0
    } else {
        ((total_chars + 3) / 4).max(1) as u64
    };
    let estimated_batches = (total_skills + BATCH_SIZE - 1) / BATCH_SIZE;

    Ok(AiOrganizationView {
        file,
        total_skills,
        analyzed_skills,
        estimated_tokens,
        estimated_batches,
        enabled: settings.enabled,
    })
}

pub fn organize_with<F>(
    store: &SkillStore,
    force: bool,
    mut call: F,
) -> Result<AiOrganizationView, AppError>
where
    F: FnMut(&AiSettings, &str) -> Result<String, AppError>,
{
    // Hold the shared write lock across the whole read/select/call/merge/write
    // cycle so concurrent organize runs cannot duplicate provider calls or
    // overwrite each other's persisted batches. Read-only helpers called from
    // `organization_view` do not take this lock, so this cannot deadlock.
    let _organize_guard = lock_ai_organization_writes();
    let settings = load_ai_settings(store)?;
    if !settings.enabled {
        return Err(AppError::invalid_input(
            "AI 技能整理未启用，请先在设置中启用 AI 技能整理并配置模型",
        ));
    }
    let skills = store.get_all_skills().map_err(AppError::db)?;
    let mut file = load_organization_file()?;
    let model = configured_model(&settings);

    let todo: Vec<_> = skills
        .into_iter()
        .filter(|skill| force || !file.skills.contains_key(&skill.id))
        .collect();

    for batch in todo.chunks(BATCH_SIZE) {
        let prompt_skills: Vec<AiPromptSkill> = batch
            .iter()
            .map(|skill| AiPromptSkill {
                id: skill.id.clone(),
                name: skill.name.clone(),
                description: skill.description.clone().unwrap_or_default(),
            })
            .collect();
        let prompt = build_analysis_prompt(&settings.custom_prompt, &prompt_skills);
        let raw = call(&settings, &prompt)?;
        let valid_ids: Vec<String> = batch.iter().map(|skill| skill.id.clone()).collect();
        let items = parse_analysis_response(&raw, &valid_ids)?;
        let now = chrono::Utc::now().timestamp_millis();
        merge_analysis(&mut file, &items, &model, now);
        write_organization_file(&file)?;
    }

    organization_view(store)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::ai_organization::{
        AiSettings, DEFAULT_AI_PROMPT, load_organization_file, write_organization_file,
    };
    use crate::core::error::ErrorKind;
    use crate::core::{central_repo, skill_store::SkillStore};
    use serde_json::{Value, json};
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::MutexGuard;
    use tempfile::{TempDir, tempdir};

    fn settings_for(provider: &str) -> AiSettings {
        AiSettings {
            enabled: true,
            provider: provider.to_string(),
            base_url: String::new(),
            model: String::new(),
            api_key: "sk-test-secret".to_string(),
            cli_command: String::new(),
            custom_prompt: DEFAULT_AI_PROMPT.to_string(),
            has_api_key: true,
        }
    }

    #[test]
    fn provider_request_builds_openai_compatible_body_and_auth_header() {
        let settings = settings_for("deepseek");
        let req = provider_request(&settings, "请整理这些技能").unwrap();

        assert_eq!(req.method, "POST");
        assert_eq!(req.url, "https://api.deepseek.com/v1/chat/completions");
        assert!(
            req.headers.iter().any(|(name, value)| {
                name.eq_ignore_ascii_case("authorization")
                    && value == "Bearer sk-test-secret"
            }),
            "missing Authorization header: {:?}",
            req.headers
        );
        let body: Value = serde_json::from_str(&req.body).unwrap();
        assert_eq!(body["model"], "deepseek-chat");
        assert_eq!(body["messages"][0]["role"], "user");
        assert_eq!(body["messages"][0]["content"], "请整理这些技能");
    }

    #[test]
    fn provider_request_trims_trailing_slash_and_uses_custom_config() {
        let mut settings = settings_for("custom-openai");
        settings.base_url = " https://example.com/v1/ ".to_string();
        settings.model = " my-model ".to_string();
        settings.api_key = " custom-key ".to_string();

        let req = provider_request(&settings, "hello").unwrap();
        assert_eq!(req.url, "https://example.com/v1/chat/completions");
        let body: Value = serde_json::from_str(&req.body).unwrap();
        assert_eq!(body["model"], "my-model");
        assert!(req
            .headers
            .iter()
            .any(|(name, value)| name.eq_ignore_ascii_case("authorization")
                && value == "Bearer custom-key"));
    }

    #[test]
    fn provider_request_builds_anthropic_and_gemini_shapes() {
        let anthropic = settings_for("anthropic");
        let req = provider_request(&anthropic, "hello anthropic").unwrap();
        assert_eq!(req.method, "POST");
        assert_eq!(req.url, "https://api.anthropic.com/v1/messages");
        assert!(req
            .headers
            .iter()
            .any(|(name, value)| name.eq_ignore_ascii_case("x-api-key")
                && value == "sk-test-secret"));
        assert!(req.headers.iter().any(|(name, value)| {
            name.eq_ignore_ascii_case("anthropic-version") && value == "2023-06-01"
        }));
        let body: Value = serde_json::from_str(&req.body).unwrap();
        assert_eq!(body["model"], "claude-3-5-haiku-latest");
        assert_eq!(body["max_tokens"], 4096);
        assert_eq!(body["messages"][0]["role"], "user");
        assert_eq!(body["messages"][0]["content"], "hello anthropic");

        let gemini = settings_for("gemini");
        let req = provider_request(&gemini, "hello gemini").unwrap();
        assert_eq!(req.method, "POST");
        assert_eq!(
            req.url,
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.0-flash:generateContent?key=sk-test-secret"
        );
        let body: Value = serde_json::from_str(&req.body).unwrap();
        assert_eq!(body["contents"][0]["parts"][0]["text"], "hello gemini");
    }

    #[test]
    fn provider_request_rejects_missing_required_config() {
        let mut custom = settings_for("custom-openai");
        custom.model = "m".to_string();
        assert!(provider_request(&custom, "hi").is_err());

        let mut custom_no_model = settings_for("custom-openai");
        custom_no_model.base_url = "https://example.com/v1".to_string();
        assert!(provider_request(&custom_no_model, "hi").is_err());

        let mut openai = settings_for("openai");
        openai.api_key = "   ".to_string();
        assert!(provider_request(&openai, "hi").is_err());

        let mut anthropic = settings_for("anthropic");
        anthropic.api_key = String::new();
        assert!(provider_request(&anthropic, "hi").is_err());

        let mut gemini = settings_for("gemini");
        gemini.api_key = String::new();
        assert!(provider_request(&gemini, "hi").is_err());

        let mut ollama = settings_for("ollama");
        ollama.api_key = String::new();
        let req = provider_request(&ollama, "hi").unwrap();
        assert_eq!(req.url, "http://localhost:11434/v1/chat/completions");
        assert!(
            !req.headers
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case("authorization")),
            "ollama without key must not send Authorization"
        );
        let body: Value = serde_json::from_str(&req.body).unwrap();
        assert_eq!(body["model"], "qwen2.5:7b");

        for provider in ["bailian-cli", "dsh-cli", "custom-cli", "unknown-provider"] {
            let settings = settings_for(provider);
            let err = match provider_request(&settings, "hi") {
                Ok(_) => panic!("{provider} should not build an HTTP request"),
                Err(err) => err,
            };
            assert!(
                !err.message.contains("sk-test-secret"),
                "error leaked api key: {}",
                err.message
            );
        }
    }

    #[test]
    fn parse_provider_response_reads_each_wire_format() {
        let openai = r#"{"choices":[{"message":{"role":"assistant","content":"OK-one"}}]}"#;
        assert_eq!(parse_provider_response("openai", openai).unwrap(), "OK-one");
        assert_eq!(parse_provider_response("deepseek", openai).unwrap(), "OK-one");
        assert_eq!(parse_provider_response("custom-openai", openai).unwrap(), "OK-one");

        let anthropic = r#"{"content":[{"type":"text","text":"part1"},{"type":"tool_use","id":"x"},{"type":"text","text":"part2"}]}"#;
        assert_eq!(
            parse_provider_response("anthropic", anthropic).unwrap(),
            "part1part2"
        );

        let gemini = r#"{"candidates":[{"content":{"parts":[{"text":"g1"},{"text":"g2"}]}}]}"#;
        assert_eq!(parse_provider_response("gemini", gemini).unwrap(), "g1g2");

        assert!(parse_provider_response("openai", "{}").is_err());
        assert!(parse_provider_response("openai", r#"{"choices":[]}"#).is_err());
        assert!(parse_provider_response("openai", r#"{"choices":[{"message":{"content":null}}]}"#).is_err());
        assert!(parse_provider_response("anthropic", r#"{"content":[]}"#).is_err());
        assert!(parse_provider_response(
            "anthropic",
            r#"{"content":[{"type":"tool_use","id":"x"}]}"#
        )
        .is_err());
        assert!(parse_provider_response(
            "gemini",
            r#"{"candidates":[{"content":{"parts":[]}}]}"#
        )
        .is_err());
        assert!(parse_provider_response("gemini", "not json").is_err());
        assert!(parse_provider_response("dsh-cli", openai).is_err());
    }

    #[test]
    fn cli_command_args_match_supported_cli_contracts() {
        let bailian = cli_command_args("bailian-cli", "hi", "qwen-plus").unwrap();
        assert_eq!(
            bailian,
            vec![
                "text",
                "chat",
                "--message",
                "hi",
                "--output",
                "json",
                "--no-stream",
                "--enable-search",
                "false",
                "--enable-thinking",
                "false",
                "--max-tokens",
                "8192",
                "--model",
                "qwen-plus"
            ]
        );
        let enable_search_at = bailian
            .windows(2)
            .position(|pair| pair == ["--enable-search", "false"])
            .expect("bailian args must contain --enable-search false");
        let thinking_at = bailian
            .windows(4)
            .position(|pair| {
                pair == ["--enable-thinking", "false", "--max-tokens", "8192"]
            })
            .expect("bailian args must contain --enable-thinking false --max-tokens 8192");
        let model_at = bailian
            .iter()
            .position(|arg| arg == "--model")
            .expect("bailian args must contain --model");
        assert!(enable_search_at < thinking_at, "thinking flag must follow search flag");
        assert!(thinking_at + 4 <= model_at, "thinking/max-tokens flags must precede --model");

        let bailian_no_model = cli_command_args("bailian-cli", "hi", "  ").unwrap();
        assert_eq!(
            bailian_no_model,
            vec![
                "text",
                "chat",
                "--message",
                "hi",
                "--output",
                "json",
                "--no-stream",
                "--enable-search",
                "false",
                "--enable-thinking",
                "false",
                "--max-tokens",
                "8192"
            ]
        );

        let dsh = cli_command_args("dsh-cli", "hi", "ignored-model").unwrap();
        assert_eq!(dsh, vec!["headless", "hi"]);
        assert!(!dsh.contains(&"--enable-thinking".to_string()));
        assert!(!dsh.contains(&"--max-tokens".to_string()));
        let custom = cli_command_args("custom-cli", "hi", "whatever").unwrap();
        assert_eq!(custom, vec!["hi"]);
        assert!(!custom.contains(&"--enable-thinking".to_string()));
        assert!(!custom.contains(&"--max-tokens".to_string()));
        assert!(cli_command_args("openai", "hi", "").is_err());
        assert!(cli_command_args("unknown", "hi", "").is_err());
    }

    #[test]
    fn extract_cli_output_parses_bailian_json_and_rejects_empty() {
        assert_eq!(
            extract_cli_output("bailian-cli", r#"{"content":"OK"}"#).unwrap(),
            "OK"
        );
        assert_eq!(
            extract_cli_output(
                "bailian-cli",
                r#"{"choices":[{"message":{"content":"FROM-CHOICES"}}]}"#
            )
            .unwrap(),
            "FROM-CHOICES"
        );
        assert_eq!(
            extract_cli_output(
                "bailian-cli",
                r#"{"result":{"nested":[{"type":"text","text":"DEEP"}]}}"#
            )
            .unwrap(),
            "DEEP"
        );
        assert_eq!(extract_cli_output("dsh-cli", "  hello \n").unwrap(), "hello");
        assert_eq!(extract_cli_output("custom-cli", "out").unwrap(), "out");
        assert_eq!(
            extract_cli_output(
                "bailian-cli",
                r#"{"choices":[{"finish_reason":"stop","message":{"content":"OK-WITH-REASON"}}]}"#
            )
            .unwrap(),
            "OK-WITH-REASON"
        );
        assert!(extract_cli_output("bailian-cli", "").is_err());
        let empty = extract_cli_output("bailian-cli", r#"{"content":""}"#).unwrap_err();
        assert!(
            empty.message.contains("finish_reason=unknown"),
            "unexpected error: {}",
            empty.message
        );
        assert!(extract_cli_output("bailian-cli", "not json").is_err());
        assert!(extract_cli_output("dsh-cli", "   ").is_err());
        assert!(extract_cli_output("unknown", "x").is_err());
    }

    #[test]
    fn extract_cli_output_reports_truncated_bailian_response() {
        let truncated = r#"{"choices":[{"finish_reason":"length","message":{"content":"","reasoning_content":"SECRET-REASONING"}}]}"#;
        let err = extract_cli_output("bailian-cli", truncated).unwrap_err();
        assert!(err.message.contains("截断"), "unexpected error: {}", err.message);
        assert!(
            err.message.contains("finish_reason=length"),
            "unexpected error: {}",
            err.message
        );
        assert!(
            err.message.contains("--max-tokens"),
            "unexpected error: {}",
            err.message
        );
        assert!(
            !err.message.contains("SECRET-REASONING"),
            "error leaked reasoning_content: {}",
            err.message
        );

        let empty_stop = r#"{"choices":[{"finish_reason":"stop","message":{"content":"","reasoning_content":"SECRET-REASONING"}}]}"#;
        let err = extract_cli_output("bailian-cli", empty_stop).unwrap_err();
        assert!(
            err.message.contains("finish_reason=stop"),
            "unexpected error: {}",
            err.message
        );
        assert!(
            !err.message.contains("SECRET-REASONING"),
            "error leaked reasoning_content: {}",
            err.message
        );
    }

    fn serve_once(
        status: &'static str,
        body: &'static str,
    ) -> (String, std::thread::JoinHandle<String>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
            let mut buf = Vec::new();
            let mut tmp = [0u8; 2048];
            loop {
                match stream.read(&mut tmp) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        buf.extend_from_slice(&tmp[..n]);
                        let text = String::from_utf8_lossy(&buf);
                        if let Some(pos) = text.find("\r\n\r\n") {
                            let content_length = text[..pos]
                                .lines()
                                .find_map(|line| {
                                    let lower = line.to_ascii_lowercase();
                                    lower
                                        .strip_prefix("content-length:")
                                        .and_then(|v| v.trim().parse::<usize>().ok())
                                })
                                .unwrap_or(0);
                            if buf.len() >= pos + 4 + content_length {
                                break;
                            }
                        }
                    }
                }
            }
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            String::from_utf8_lossy(&buf).to_string()
        });
        (url, handle)
    }

    #[test]
    fn call_provider_blocking_sends_request_and_parses_http_response() {
        let (url, handle) = serve_once(
            "200 OK",
            r#"{"choices":[{"message":{"content":"来自假服务的回复"}}]}"#,
        );
        let mut settings = settings_for("openai");
        settings.base_url = url;
        settings.api_key = "sk-local-secret".to_string();

        let text = call_provider_blocking(&settings, "测试提示词").unwrap();
        assert_eq!(text, "来自假服务的回复");

        let request = handle.join().unwrap();
        assert!(
            request.contains("POST /v1/chat/completions"),
            "unexpected request line: {request}"
        );
        assert!(
            request.contains("authorization: Bearer sk-local-secret")
                || request.contains("Authorization: Bearer sk-local-secret"),
            "missing auth header: {request}"
        );
        assert!(request.contains("测试提示词"), "missing prompt: {request}");
    }

    #[test]
    fn call_provider_blocking_http_errors_do_not_leak_secret_or_headers() {
        let (url, _handle) = serve_once("500 Internal Server Error", "{}");
        let mut settings = settings_for("openai");
        settings.base_url = url;
        settings.api_key = "sk-should-never-leak".to_string();

        let err = call_provider_blocking(&settings, "hi").unwrap_err();
        assert!(err.message.contains("500"), "unexpected error: {}", err.message);
        assert!(!err.message.contains("sk-should-never-leak"), "leaked key: {}", err.message);
        assert!(!err.message.to_ascii_lowercase().contains("authorization"));
        assert!(!err.message.to_ascii_lowercase().contains("bearer"));

        let mut gemini = settings_for("gemini");
        gemini.base_url = "http://127.0.0.1:1/v1beta".to_string();
        gemini.api_key = "sk-gemini-secret-value".to_string();
        let err = call_provider_blocking(&gemini, "hi").unwrap_err();
        assert!(!err.message.contains("sk-gemini-secret-value"), "leaked key: {}", err.message);
    }

    #[test]
    fn call_provider_blocking_rejects_invalid_header_without_leaking_key() {
        let mut settings = settings_for("openai");
        settings.api_key = "sk-invalid\nX-Injected: leaked-secret".to_string();
        let err = call_provider_blocking(&settings, "hi").unwrap_err();
        assert!(
            !err.message.contains("sk-invalid") && !err.message.contains("leaked-secret"),
            "error leaked api key: {}",
            err.message
        );
        assert!(!err.message.to_ascii_lowercase().contains("x-injected"));
    }

    #[test]
    fn call_provider_blocking_reports_missing_cli_command() {
        let mut settings = settings_for("custom-cli");
        settings.cli_command = "   ".to_string();
        let err = call_provider_blocking(&settings, "hi").unwrap_err();
        assert!(err.message.contains("CLI"), "unexpected error: {}", err.message);

        settings.cli_command = "definitely-not-a-real-cli-command-skills-manager".to_string();
        let err = call_provider_blocking(&settings, "hi").unwrap_err();
        assert!(err.message.contains("CLI"), "unexpected error: {}", err.message);
        assert!(!err.message.contains("sk-test-secret"));
    }

    #[cfg(unix)]
    #[test]
    fn cli_command_resolves_nvm_binary_when_gui_path_is_minimal() {
        use std::ffi::OsStr;
        use std::os::unix::fs::PermissionsExt;

        let home = tempdir().unwrap();
        let nvm_bin = home.path().join(".nvm/versions/node/v22.22.3/bin");
        std::fs::create_dir_all(&nvm_bin).unwrap();
        let node = nvm_bin.join("node");
        std::fs::write(&node, "#!/bin/sh\nprintf '{\"content\":\"CLI-OK\"}'\n").unwrap();
        let bl = nvm_bin.join("bl");
        std::fs::write(&bl, "#!/usr/bin/env node\n").unwrap();
        for binary in [&node, &bl] {
            std::fs::set_permissions(binary, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        let search_path =
            cli_search_path(Some(home.path()), Some(OsStr::new("/usr/bin:/bin")));
        let args =
            cli_command_args("bailian-cli", "hi", "deepseek-v4.1-flash-1214").unwrap();
        let answer = run_cli_with_timeout_in(
            "bailian-cli",
            "bl",
            &args,
            "",
            Duration::from_secs(5),
            &search_path,
        )
        .unwrap();
        assert_eq!(answer, "CLI-OK");
    }

    #[cfg(unix)]
    #[test]
    fn call_provider_blocking_cli_redacts_and_truncates_stderr() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempdir().unwrap();
        let script = dir.path().join("fake-cli.sh");
        let long_noise = "x".repeat(3000);
        std::fs::write(
            &script,
            format!("#!/bin/sh\necho 'sk-cli-secret-value {long_noise}' >&2\nexit 7\n"),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        let mut settings = settings_for("custom-cli");
        settings.cli_command = script.to_string_lossy().to_string();
        settings.api_key = "sk-cli-secret-value".to_string();

        let err = call_provider_blocking(&settings, "hi").unwrap_err();
        assert!(err.message.contains('7'), "unexpected error: {}", err.message);
        assert!(!err.message.contains("sk-cli-secret-value"), "leaked key: {}", err.message);
        assert!(err.message.contains("***"), "expected redaction marker: {}", err.message);
        assert!(
            err.message.chars().count() < 800,
            "stderr was not truncated: {} chars",
            err.message.chars().count()
        );
    }

    #[cfg(unix)]
    #[test]
    fn call_provider_blocking_returns_cli_stdout_for_custom_cli() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempdir().unwrap();
        let script = dir.path().join("echo-cli.sh");
        std::fs::write(&script, "#!/bin/sh\nprintf '  CLI-OK  '\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        let mut settings = settings_for("custom-cli");
        settings.cli_command = script.to_string_lossy().to_string();
        assert_eq!(call_provider_blocking(&settings, "hi").unwrap(), "CLI-OK");
    }

    #[cfg(unix)]
    #[test]
    fn http_call_observes_cancelled_flag_after_response() {
        use std::io::{Read, Write};
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_for_server = Arc::clone(&cancel);
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let mut buf = Vec::new();
            let mut tmp = [0u8; 2048];
            loop {
                match stream.read(&mut tmp) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        buf.extend_from_slice(&tmp[..n]);
                        let text = String::from_utf8_lossy(&buf);
                        if let Some(pos) = text.find("\r\n\r\n") {
                            let content_length = text[..pos]
                                .lines()
                                .find_map(|line| {
                                    let lower = line.to_ascii_lowercase();
                                    lower
                                        .strip_prefix("content-length:")
                                        .and_then(|v| v.trim().parse::<usize>().ok())
                                })
                                .unwrap_or(0);
                            if buf.len() >= pos + 4 + content_length {
                                break;
                            }
                        }
                    }
                }
            }
            cancel_for_server.store(true, Ordering::SeqCst);
            let body = r#"{"choices":[{"message":{"content":"OK-after-cancel"}}]}"#;
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        });

        let mut settings = settings_for("openai");
        settings.base_url = url;
        settings.api_key = "sk-local-secret".to_string();
        let result = call_provider_blocking_cancellable(&settings, "测试取消", Some(cancel.as_ref()));
        server.join().unwrap();
        let err = result.unwrap_err();
        assert_eq!(err.kind, ErrorKind::Cancelled);
    }

    #[cfg(unix)]
    fn write_script(dir: &TempDir, name: &str, body: &str) -> String {
        use std::os::unix::fs::PermissionsExt;
        let script = dir.path().join(name);
        std::fs::write(&script, format!("#!/bin/sh\n{body}")).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        script.to_string_lossy().to_string()
    }

    #[cfg(unix)]
    #[test]
    fn cli_cancellation_kills_process_group_and_reports_cancelled() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        let dir = tempdir().unwrap();
        let script = write_script(&dir, "cancel-hang.sh", "sleep 20\n");
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_for_thread = Arc::clone(&cancel);
        let started = Instant::now();
        let handle = std::thread::spawn(move || {
            run_cli_with_timeout_cancellable(
                "custom-cli",
                &script,
                &["hi".to_string()],
                "",
                Duration::from_secs(5),
                Some(cancel_for_thread.as_ref()),
            )
        });
        std::thread::sleep(Duration::from_millis(150));
        cancel.store(true, Ordering::SeqCst);
        let err = handle.join().unwrap().unwrap_err();
        let elapsed = started.elapsed();
        assert_eq!(err.kind, ErrorKind::Cancelled);
        assert!(err.message.contains("停止"), "unexpected error: {}", err.message);
        assert!(
            elapsed < Duration::from_secs(2),
            "CLI cancellation took too long: {elapsed:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn cli_pre_cancelled_flag_skips_spawning_script() {
        use std::sync::Arc;
        use std::sync::atomic::AtomicBool;

        let dir = tempdir().unwrap();
        let marker = dir.path().join("started-marker");
        let script = write_script(
            &dir,
            "pre-cancelled.sh",
            &format!("touch '{}'\nsleep 20\n", marker.to_string_lossy()),
        );
        let cancel = Arc::new(AtomicBool::new(true));
        let started = Instant::now();
        let err = run_cli_with_timeout_cancellable(
            "custom-cli",
            &script,
            &["hi".to_string()],
            "",
            Duration::from_secs(5),
            Some(cancel.as_ref()),
        )
        .unwrap_err();
        assert_eq!(err.kind, ErrorKind::Cancelled);
        assert!(err.message.contains("停止"), "unexpected error: {}", err.message);
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "pre-cancelled CLI call was not fast"
        );
        assert!(!marker.exists(), "script should not have been launched");
    }

    #[cfg(unix)]
    #[test]
    fn cli_timeout_kills_grandchild_holding_stderr_promptly() {
        let dir = tempdir().unwrap();
        let script = write_script(
            &dir,
            "hang-with-grandchild.sh",
            "sleep 10 &\nsleep 20\n",
        );
        let started = Instant::now();
        let err = run_cli_with_timeout(
            "custom-cli",
            &script,
            &["hi".to_string()],
            "",
            Duration::from_millis(200),
        )
        .unwrap_err();
        let elapsed = started.elapsed();
        assert!(
            err.message.contains("超时"),
            "expected timeout error, got: {}",
            err.message
        );
        assert!(
            elapsed < Duration::from_secs(5),
            "CLI timeout blocked on grandchild holding stderr for {elapsed:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn cli_error_returns_promptly_when_grandchild_holds_stderr() {
        let dir = tempdir().unwrap();
        let script = write_script(
            &dir,
            "exit-with-grandchild.sh",
            "sleep 10 &\necho 'child exited with failure' >&2\nexit 7\n",
        );
        let started = Instant::now();
        let err = run_cli_with_timeout(
            "custom-cli",
            &script,
            &["hi".to_string()],
            "",
            Duration::from_secs(5),
        )
        .unwrap_err();
        let elapsed = started.elapsed();
        assert!(err.message.contains('7'), "unexpected error: {}", err.message);
        assert!(
            err.message.contains("child exited with failure"),
            "stderr was lost: {}",
            err.message
        );
        assert!(
            elapsed < Duration::from_secs(5),
            "CLI error return blocked on grandchild holding stderr for {elapsed:?}"
        );
    }

    struct TestRepo {
        _lock: MutexGuard<'static, ()>,
        _tmp: TempDir,
        store: SkillStore,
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
        }
    }

    fn seed_skills(store: &SkillStore, count: usize) {
        use crate::core::skill_store::SkillRecord;
        for i in 1..=count {
            let skill = SkillRecord {
                id: format!("skill-{i:02}"),
                name: format!("技能 {i:02}"),
                description: Some(format!("用于测试的 AI 技能描述 {i}")),
                source_type: "import".to_string(),
                source_ref: None,
                source_ref_resolved: None,
                source_subpath: None,
                source_branch: None,
                source_revision: None,
                remote_revision: None,
                central_path: format!("/tmp/skill-{i:02}"),
                content_hash: None,
                enabled: true,
                created_at: 1,
                updated_at: 1,
                status: "ok".to_string(),
                update_status: "local_only".to_string(),
                last_checked_at: None,
                last_check_error: None,
            };
            store.insert_skill(&skill).unwrap();
        }
    }

    fn enable_deepseek(store: &SkillStore) {
        store.set_setting("ai_enabled", "true").unwrap();
        store.set_setting("ai_provider", "deepseek").unwrap();
        store.set_setting("ai_api_key", "sk-fake-key").unwrap();
    }

    fn fake_provider_response(prompt: &str) -> String {
        let items: Vec<Value> = prompt
            .lines()
            .filter_map(|line| line.trim().strip_prefix("- id: "))
            .enumerate()
            .map(|(index, id)| {
                json!({
                    "id": id,
                    "category": "文档处理",
                    "score": 80 + (index % 10),
                    "summary": "用于处理文档的技能摘要",
                    "reason": "通用性强，适用场景明确"
                })
            })
            .collect();
        json!({ "items": items }).to_string()
    }

    #[test]
    fn organize_with_persists_each_batch_and_skips_existing_when_not_forced() {
        let repo = test_repo();
        seed_skills(&repo.store, 21);
        enable_deepseek(&repo.store);

        let first_calls = Rc::new(RefCell::new(Vec::<usize>::new()));
        let first_seen = Rc::new(RefCell::new(Vec::<usize>::new()));
        let calls = first_calls.clone();
        let seen = first_seen.clone();
        let view = organize_with(&repo.store, false, move |_settings, prompt| {
            let ids: Vec<&str> = prompt
                .lines()
                .filter_map(|line| line.trim().strip_prefix("- id: "))
                .collect();
            calls.borrow_mut().push(ids.len());
            seen.borrow_mut()
                .push(load_organization_file().unwrap().skills.len());
            Ok(fake_provider_response(prompt))
        })
        .unwrap();

        assert_eq!(*first_calls.borrow(), vec![20, 1]);
        assert_eq!(
            *first_seen.borrow(),
            vec![0, 20],
            "previous batch must be persisted before the next call"
        );
        assert_eq!(view.total_skills, 21);
        assert_eq!(view.analyzed_skills, 21);
        assert!(view.enabled);
        assert_eq!(view.estimated_batches, 2);

        let file = load_organization_file().unwrap();
        assert_eq!(file.skills.len(), 21);
        assert!(file.updated_at > 0);
        for i in 1..=21 {
            let analysis = file
                .skills
                .get(&format!("skill-{i:02}"))
                .expect("every skill must be persisted");
            assert_eq!(analysis.model, "deepseek-chat");
            assert!(analysis.analyzed_at > 0);
            assert_eq!(analysis.category, "文档处理");
        }

        let second_calls = Rc::new(RefCell::new(Vec::<usize>::new()));
        let calls = second_calls.clone();
        let view = organize_with(&repo.store, false, move |_settings, prompt| {
            calls.borrow_mut().push(1);
            Ok(fake_provider_response(prompt))
        })
        .unwrap();
        assert!(*second_calls.borrow() == Vec::<usize>::new(), "no batch expected when complete");
        assert_eq!(view.analyzed_skills, 21);

        let forced_calls = Rc::new(RefCell::new(Vec::<usize>::new()));
        let calls = forced_calls.clone();
        organize_with(&repo.store, true, move |_settings, prompt| {
            let ids: Vec<&str> = prompt
                .lines()
                .filter_map(|line| line.trim().strip_prefix("- id: "))
                .collect();
            calls.borrow_mut().push(ids.len());
            Ok(fake_provider_response(prompt))
        })
        .unwrap();
        assert_eq!(*forced_calls.borrow(), vec![20, 1]);
    }

    #[test]
    fn organize_with_stops_on_bad_batch_after_saving_previous_batch() {
        let repo = test_repo();
        seed_skills(&repo.store, 21);
        enable_deepseek(&repo.store);

        let call_count = Rc::new(RefCell::new(0usize));
        let counter = call_count.clone();
        let result = organize_with(&repo.store, false, move |_settings, prompt| {
            let mut n = counter.borrow_mut();
            *n += 1;
            if *n > 1 {
                return Ok("this is not valid json".to_string());
            }
            Ok(fake_provider_response(prompt))
        });

        assert!(result.is_err(), "bad second batch must fail the run");
        assert_eq!(*call_count.borrow(), 2);
        let file = load_organization_file().unwrap();
        assert_eq!(
            file.skills.len(),
            20,
            "first batch must remain persisted after the second batch fails"
        );
        for i in 1..=20 {
            assert!(file.skills.contains_key(&format!("skill-{i:02}")));
        }
    }

    #[test]
    fn organize_with_refuses_disabled_settings_without_calling_provider() {
        let repo = test_repo();
        seed_skills(&repo.store, 2);

        let calls = Rc::new(RefCell::new(0usize));
        let counter = calls.clone();
        let err = organize_with(&repo.store, false, move |_settings, _prompt| {
            *counter.borrow_mut() += 1;
            Ok(String::new())
        })
        .unwrap_err();

        assert_eq!(*calls.borrow(), 0);
        assert!(
            err.message.contains("启用") || err.message.contains("禁用"),
            "unexpected error: {}",
            err.message
        );
        assert!(load_organization_file().unwrap().skills.is_empty());
    }

    #[test]
    fn concurrent_organize_with_runs_only_one_provider_pass() {
        let repo = test_repo();
        seed_skills(&repo.store, 21);
        enable_deepseek(&repo.store);

        let barrier = std::sync::Barrier::new(2);
        let batches = std::sync::Mutex::new(Vec::<usize>::new());
        let results = std::thread::scope(|scope| {
            let mut handles = Vec::new();
            for _ in 0..2 {
                let store = &repo.store;
                let barrier = &barrier;
                let batches = &batches;
                handles.push(scope.spawn(move || {
                    barrier.wait();
                    organize_with(store, false, |_settings, prompt| {
                        let count = prompt
                            .lines()
                            .filter_map(|line| line.trim().strip_prefix("- id: "))
                            .count();
                        batches.lock().unwrap().push(count);
                        std::thread::sleep(Duration::from_millis(120));
                        Ok(fake_provider_response(prompt))
                    })
                }));
            }
            handles
                .into_iter()
                .map(|handle| handle.join().unwrap())
                .collect::<Vec<_>>()
        });

        assert_eq!(
            *batches.lock().unwrap(),
            vec![20, 1],
            "overlapping runs must share one provider pass instead of duplicating batches"
        );
        for result in results {
            let view = result.expect("both concurrent runs should succeed");
            assert_eq!(view.total_skills, 21);
            assert_eq!(view.analyzed_skills, 21);
            assert_eq!(view.estimated_batches, 2);
            assert_eq!(view.file.skills.len(), 21);
        }
        assert_eq!(load_organization_file().unwrap().skills.len(), 21);
    }

    #[test]
    fn save_ai_settings_waits_for_organization_write_lock_and_preserves_analysis() {
        let repo = test_repo();
        seed_skills(&repo.store, 2);
        enable_deepseek(&repo.store);
        organize_with(&repo.store, false, |_settings, prompt| {
            Ok(fake_provider_response(prompt))
        })
        .unwrap();
        assert_eq!(load_organization_file().unwrap().skills.len(), 2);

        // Simulate an in-flight organization cycle holding the shared lock.
        let guard = lock_ai_organization_writes();
        let mut updated = settings_for("deepseek");
        updated.custom_prompt = "新的分类原则".to_string();
        let (tx, rx) = std::sync::mpsc::channel();
        let store_ref = &repo.store;
        let settings_ref = &updated;
        std::thread::scope(|scope| {
            let handle = scope.spawn(move || {
                let result =
                    crate::core::ai_organization::save_ai_settings(store_ref, settings_ref);
                tx.send(result.is_ok()).unwrap();
            });
            std::thread::sleep(Duration::from_millis(120));
            assert!(
                rx.try_recv().is_err(),
                "save_ai_settings must wait for the organization write lock"
            );
            drop(guard);
            let completed = rx
                .recv_timeout(Duration::from_secs(3))
                .expect("save_ai_settings should finish once the lock is released");
            assert!(completed);
            handle.join().unwrap();
        });

        let file = load_organization_file().unwrap();
        assert_eq!(file.custom_prompt, "新的分类原则");
        assert_eq!(
            file.skills.len(),
            2,
            "settings save must not drop persisted analysis results"
        );
    }

    #[test]
    fn organization_view_counts_current_skills_and_estimates_work() {
        let repo = test_repo();
        seed_skills(&repo.store, 21);

        let empty = organization_view(&repo.store).unwrap();
        assert_eq!(empty.total_skills, 21);
        assert_eq!(empty.analyzed_skills, 0);
        assert_eq!(empty.estimated_batches, 2);
        assert!(!empty.enabled);
        assert!(empty.estimated_tokens > 0);

        let expected_chars: usize = (1..=21)
            .map(|i| format!("技能 {i:02}").chars().count() + format!("用于测试的 AI 技能描述 {i}").chars().count())
            .sum();
        assert_eq!(empty.estimated_tokens as usize, (expected_chars + 3) / 4);

        enable_deepseek(&repo.store);
        let mut file = load_organization_file().unwrap();
        for i in 1..=21 {
            file.skills.insert(
                format!("skill-{i:02}"),
                crate::core::ai_organization::AiSkillAnalysis {
                    category: "文档处理".to_string(),
                    score: 88,
                    summary: "摘要".to_string(),
                    reason: "理由".to_string(),
                    model: "deepseek-chat".to_string(),
                    analyzed_at: 123,
                },
            );
        }
        file.skills.insert(
            "deleted-skill".to_string(),
            crate::core::ai_organization::AiSkillAnalysis {
                category: "旧分类".to_string(),
                score: 50,
                summary: "已删除技能的摘要".to_string(),
                reason: "已删除技能的理由".to_string(),
                model: "deepseek-chat".to_string(),
                analyzed_at: 1,
            },
        );
        write_organization_file(&file).unwrap();

        let view = organization_view(&repo.store).unwrap();
        assert!(view.enabled);
        assert_eq!(view.total_skills, 21);
        assert_eq!(
            view.analyzed_skills, 21,
            "stale ids no longer in the store must not be counted as analyzed"
        );

        let json = serde_json::to_value(&view).unwrap();
        for key in [
            "file",
            "totalSkills",
            "analyzedSkills",
            "estimatedTokens",
            "estimatedBatches",
            "enabled",
        ] {
            assert!(json.get(key).is_some(), "missing camelCase field {key}: {json}");
        }
    }

    #[test]
    fn organization_view_handles_empty_library() {
        let repo = test_repo();
        let view = organization_view(&repo.store).unwrap();
        assert_eq!(view.total_skills, 0);
        assert_eq!(view.analyzed_skills, 0);
        assert_eq!(view.estimated_tokens, 0);
        assert_eq!(view.estimated_batches, 0);
        let file: crate::core::ai_organization::AiOrganizationFile = view.file;
        assert_eq!(file.schema_version, 1);
    }

    #[test]
    fn provider_request_does_not_include_secret_in_non_secret_fields() {
        let mut settings = settings_for("gemini");
        settings.api_key = "sk-gemini-key-777".to_string();
        let req = provider_request(&settings, "hi").unwrap();
        assert!(req.url.contains("key=sk-gemini-key-777"));
        let anthropic = settings_for("anthropic");
        let req = provider_request(&anthropic, "hi").unwrap();
        assert!(!req.body.contains("sk-test-secret"));
    }
}
