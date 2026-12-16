use crate::appwindow::RnAppWindow;
use adw::prelude::*;
use gettextrs::gettext;
use gtk4::{
    Align, Box as GtkBox, Button, CheckButton, ContentFit, DropDown, Entry, EventControllerKey,
    FlowBox, InputPurpose, Label, Orientation, PasswordEntry, Picture, PolicyType, Revealer,
    RevealerTransitionType, ScrolledWindow, SelectionMode, Separator, StringList, TextView,
    ToggleButton, WrapMode, gdk, glib, glib::clone, subclass::prelude::*,
};
use image::{GenericImageView, imageops::FilterType, ImageFormat};
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tracing::{debug, error};

const DEFAULT_MODELS: &[&str] = &[
    "nvidia/nemotron-3.5-super-vl:free",
    "nvidia/nemotron-3-super-120b-a12b:free",
    "google/gemini-2.5-flash",
    "google/gemini-2.5-pro",
    "google/gemma-3-27b-it:free",
    "anthropic/claude-sonnet-4",
    "openai/gpt-4o",
    "openai/gpt-4o-mini",
    "deepseek/deepseek-chat",
    "deepseek/deepseek-r1:free",
    "meta-llama/llama-3.3-70b-instruct:free",
    "qwen/qwen2.5-vl-72b-instruct:free",
    "mistralai/mistral-small-3.1-24b-instruct:free",
];

/// Token-efficient Google Gemini models: lightweight Flash-Lite / Flash web-app models first.
const DEFAULT_GEMINI_MODELS: &[&str] = &[
    "gemini-3.5-flash-lite",
    "gemini-2.5-flash-lite",
    "gemini-3.6-flash",
    "gemini-3.8-flash",
    "gemini-4-hydrogen",
];

const MAX_TOOL_ROUNDS: usize = 10;
const TOKEN_SAVER_TOOL_ROUNDS: usize = 4;
const MAX_OPENROUTER_PAYLOAD_BYTES: usize = 7_500_000;
const MAX_TOOL_RESULT_TRIM_CHARS: usize = 120_000;
const MAX_HTTP_RETRIES: usize = 3;
const RETRY_BASE_DELAY_MS: u64 = 2000;
/// Keep the note context and chat history inside a typical model context window.
const MAX_CONTEXT_JSON_CHARS: usize = 16_000;
const TOKEN_SAVER_CONTEXT_JSON_CHARS: usize = 4_000;
const MAX_HISTORY_MESSAGES: usize = 12;
const TOKEN_SAVER_HISTORY_MESSAGES: usize = 6;
const MAX_HISTORY_STRING_CHARS: usize = 4_000;
/// Vision models bill images by resolution; handwriting stays legible at this size.
const MAX_PAGE_IMAGE_DIM: u32 = 1600;
const TOKEN_SAVER_PAGE_IMAGE_DIM: u32 = 1024;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub(crate) enum AiProvider {
    #[default]
    OpenRouter,
    Gemini,
}

impl AiProvider {
    pub(crate) fn chat_completions_url(&self) -> &'static str {
        match self {
            Self::OpenRouter => "https://openrouter.ai/api/v1/chat/completions",
            Self::Gemini => "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions",
        }
    }

    pub(crate) fn models_url(&self) -> &'static str {
        match self {
            Self::OpenRouter => "https://openrouter.ai/api/v1/models",
            Self::Gemini => "https://generativelanguage.googleapis.com/v1beta/openai/models",
        }
    }

    pub(crate) fn default_models(&self) -> &'static [&'static str] {
        match self {
            Self::OpenRouter => DEFAULT_MODELS,
            Self::Gemini => DEFAULT_GEMINI_MODELS,
        }
    }

    pub(crate) fn display_name(&self) -> &'static str {
        match self {
            Self::OpenRouter => "OpenRouter",
            Self::Gemini => "Google Gemini",
        }
    }
}

/// Decides whether a prompt actually needs notebook/CLI function-calling tools.
/// In Token-Sparmodus this avoids sending the ~3,000-token tool schema on normal questions
/// or Lasso crops that already contain the image.
pub(crate) fn prompt_needs_note_tools(prompt: &str, has_selection_image: bool) -> bool {
    let lower = prompt.to_lowercase();
    let explicit_tool_keywords = [
        "rnote_",
        "page_index",
        "html-animation",
        "html animation",
        "inhaltsverzeichnis",
        "seite ",
        "seiten ",
        "seitenbereich",
        "ganzen heft",
        "ganzes heft",
        "einfügen",
        "einfuegen",
        "zeichne",
        "schreib",
        "diagramm erstellen",
        "diagramm einfügen",
        "skizze",
        "auf seite",
    ];
    if explicit_tool_keywords.iter().any(|k| lower.contains(k)) {
        return true;
    }
    if !has_selection_image
        && ["heft", "notizbuch", "pdf", "handschrift", "zusammenfassung", "zusammenfassen"]
            .iter()
            .any(|k| lower.contains(k))
    {
        return true;
    }
    false
}

/// Recursively caps arrays and strings in a JSON value.
fn trim_json_value(value: &mut serde_json::Value, max_items: usize, max_string: usize) {
    match value {
        serde_json::Value::Array(items) => {
            items.truncate(max_items);
            for item in items.iter_mut() {
                trim_json_value(item, max_items, max_string);
            }
        }
        serde_json::Value::Object(map) => {
            for child in map.values_mut() {
                trim_json_value(child, max_items, max_string);
            }
        }
        serde_json::Value::String(text) => {
            if text.chars().count() > max_string {
                let shortened: String = text.chars().take(max_string).collect();
                *text = format!("{shortened} … [truncated]");
            }
        }
        _ => {}
    }
}

/// Downscales a rendered page to a compact color PNG so it costs fewer vision
/// tokens while preserving pen/highlighter colors and legibility.
#[cfg_attr(not(test), allow(dead_code))]
fn compact_page_image(bytes: Vec<u8>) -> Option<Vec<u8>> {
    compact_page_image_with_max(bytes, MAX_PAGE_IMAGE_DIM, false)
}

fn compact_page_image_for_mode(bytes: Vec<u8>, token_saver: bool) -> Option<Vec<u8>> {
    let max_dim = if token_saver {
        TOKEN_SAVER_PAGE_IMAGE_DIM
    } else {
        MAX_PAGE_IMAGE_DIM
    };
    compact_page_image_with_max(bytes, max_dim, false)
}

fn compact_page_image_with_max(
    bytes: Vec<u8>,
    max_dim: u32,
    grayscale: bool,
) -> Option<Vec<u8>> {
    let image = image::load_from_memory(&bytes).ok()?;
    let (width, height) = image.dimensions();
    let longest = width.max(height);
    let image = if longest > max_dim {
        let factor = max_dim as f64 / longest as f64;
        let new_width = (width as f64 * factor).round().max(1.0) as u32;
        let new_height = (height as f64 * factor).round().max(1.0) as u32;
        image.resize_exact(new_width, new_height, FilterType::Lanczos3)
    } else {
        image
    };

    let mut output = Vec::new();
    let encoded = if grayscale {
        image::DynamicImage::ImageLuma8(image.to_luma8())
    } else {
        image
    };
    encoded
        .write_to(&mut std::io::Cursor::new(&mut output), ImageFormat::Png)
        .ok()?;
    Some(output)
}

/// Trims history values but never cuts tool-call arguments or ids in half.
fn trim_history_value(value: &mut serde_json::Value, max_items: usize, max_string: usize) {
    match value {
        serde_json::Value::Array(items) => {
            items.truncate(max_items);
            for item in items.iter_mut() {
                trim_history_value(item, max_items, max_string);
            }
        }
        serde_json::Value::Object(map) => {
            for (key, child) in map.iter_mut() {
                if matches!(
                    key.as_str(),
                    "arguments" | "tool_call_id" | "id" | "name" | "type" | "role"
                ) {
                    continue;
                }
                trim_history_value(child, max_items, max_string);
            }
        }
        serde_json::Value::String(text) => {
            if text.chars().count() > max_string {
                let shortened: String = text.chars().take(max_string).collect();
                *text = format!("{shortened} … [truncated]");
            }
        }
        _ => {}
    }
}

/// Keeps complete assistant/tool turns instead of cutting between a tool
/// message and its preceding `tool_calls` block.
#[cfg_attr(not(test), allow(dead_code))]
fn select_history_window(history: &[serde_json::Value]) -> Vec<serde_json::Value> {
    select_history_window_max(history, MAX_HISTORY_MESSAGES)
}

fn select_history_window_max(
    history: &[serde_json::Value],
    max_messages: usize,
) -> Vec<serde_json::Value> {
    if history.len() <= max_messages {
        return history.to_vec();
    }
    let mut start = history.len() - max_messages;
    while start < history.len()
        && history[start]
            .get("role")
            .and_then(|role| role.as_str())
            == Some("tool")
    {
        start += 1;
    }
    history[start..].to_vec()
}

/// Removes rendered page images from a history message before it is trimmed.
///
/// Truncating a `data:image/png;base64,...` URL corrupts the image and makes
/// providers answer `422 Provider returned error`.
fn sanitize_history_images(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(map) => {
            if map.get("type").and_then(|v| v.as_str()) == Some("image_url") {
                *value = serde_json::json!({
                    "type": "text",
                    "text": "[Rendered Rnote page image omitted to save bandwidth]"
                });
                return;
            }
            for child in map.values_mut() {
                sanitize_history_images(child);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items.iter_mut() {
                sanitize_history_images(item);
            }
        }
        _ => {}
    }
}

/// Builds a fast, bounded summary of the active note for the system prompt.
/// Avoids serializing all strokes across large notebooks; only includes document
/// metadata and a small page window around the current viewport.
fn compact_context_json(appwindow: &RnAppWindow, max_chars: usize) -> Option<String> {
    let canvas = appwindow.active_tab_canvas()?;
    let engine_ref = canvas.try_engine_ref().ok()?;
    let (current_page, total_pages) = engine_ref.current_page_info();
    let doc = &engine_ref.document;
    let vp = engine_ref.camera.viewport();

    let all_pages = rnote_engine::page_html::list_pages_summary(&engine_ref);
    let current_idx = current_page.saturating_sub(1);
    let win_start = current_idx.saturating_sub(2);
    let win_end = (current_idx + 3).min(all_pages.len());
    let pages_window = all_pages
        .get(win_start..win_end)
        .unwrap_or(&[])
        .to_vec();

    let mut value = serde_json::json!({
        "current_page": current_page,
        "total_pages": total_pages,
        "stroke_count": engine_ref.store.n_strokes(),
        "document": {
            "format_width": doc.config.format.width(),
            "format_height": doc.config.format.height(),
            "format_dpi": doc.config.format.dpi(),
            "width": doc.width,
            "height": doc.height,
        },
        "camera": {
            "zoom": engine_ref.camera.total_zoom(),
            "viewport": [vp.mins.x, vp.mins.y, vp.extents().x, vp.extents().y],
        },
        "nearby_pages": pages_window,
    });
    if let Some(path) = canvas.output_file().and_then(|file| file.path())
        && let Some(map) = value.as_object_mut()
    {
        map.insert(
            "active_file_path".to_string(),
            serde_json::json!(path.display().to_string()),
        );
    }

    let json = value.to_string();
    if json.chars().count() <= max_chars {
        return Some(json);
    }

    trim_json_value(&mut value, 10, 160);
    Some(value.to_string().chars().take(max_chars).collect())
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct AiChatConfig {
    #[serde(default)]
    pub(crate) provider: AiProvider,
    #[serde(default)]
    pub(crate) api_key: String,
    #[serde(default = "default_model")]
    pub(crate) model: String,
    #[serde(default)]
    pub(crate) gemini_api_key: String,
    #[serde(default = "default_gemini_model")]
    pub(crate) gemini_model: String,
    #[serde(default = "default_include_context")]
    pub(crate) include_context: bool,
    #[serde(default = "default_token_saver")]
    pub(crate) token_saver: bool,
}

fn default_model() -> String {
    DEFAULT_MODELS[0].to_string()
}

fn default_gemini_model() -> String {
    DEFAULT_GEMINI_MODELS[0].to_string()
}

fn default_include_context() -> bool {
    true
}

fn default_token_saver() -> bool {
    true
}

impl AiChatConfig {
    pub(crate) fn active_api_key(&self) -> &str {
        match self.provider {
            AiProvider::OpenRouter => &self.api_key,
            AiProvider::Gemini => &self.gemini_api_key,
        }
    }

    pub(crate) fn active_model(&self) -> &str {
        match self.provider {
            AiProvider::OpenRouter => &self.model,
            AiProvider::Gemini => &self.gemini_model,
        }
    }
}

impl Default for AiChatConfig {
    fn default() -> Self {
        Self {
            provider: AiProvider::default(),
            api_key: String::new(),
            model: default_model(),
            gemini_api_key: String::new(),
            gemini_model: default_gemini_model(),
            include_context: default_include_context(),
            token_saver: default_token_saver(),
        }
    }
}

pub(crate) fn default_config_path() -> PathBuf {
    glib::user_config_dir().join("rnote").join("ai_chat.json")
}

pub(crate) fn load_config_from(path: &Path) -> AiChatConfig {
    match fs::read_to_string(path) {
        Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
        Err(_) => AiChatConfig::default(),
    }
}

pub(crate) fn save_config_to(path: &Path, cfg: &AiChatConfig) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(cfg)?;
    let temporary = path.with_extension(format!("tmp.{}", std::process::id()));
    {
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temporary)?;
        file.write_all(json.as_bytes())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
    }
    fs::rename(&temporary, path)?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OpenRouterModel {
    pub(crate) id: String,
    pub(crate) name: String,
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn parse_models_response(json_str: &str) -> anyhow::Result<Vec<OpenRouterModel>> {
    parse_models_response_for_provider(AiProvider::OpenRouter, json_str)
}

pub(crate) fn parse_models_response_for_provider(
    provider: AiProvider,
    json_str: &str,
) -> anyhow::Result<Vec<OpenRouterModel>> {
    let val: serde_json::Value = serde_json::from_str(json_str)?;
    if let Some(err) = val.get("error") {
        let msg = err
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("Unknown API error");
        anyhow::bail!("{msg}");
    }
    let arr = val
        .get("data")
        .and_then(|v| v.as_array())
        .ok_or_else(|| anyhow::anyhow!("Missing 'data' array in models response"))?;
    let mut models: Vec<OpenRouterModel> = arr
        .iter()
        .filter_map(|item| {
            let raw_id = item.get("id").and_then(|v| v.as_str())?;
            let id = match provider {
                AiProvider::Gemini => raw_id.strip_prefix("models/").unwrap_or(raw_id),
                AiProvider::OpenRouter => raw_id,
            };
            if provider == AiProvider::Gemini {
                let lower = id.to_ascii_lowercase();
                let is_chat = (lower.contains("gemini") || lower.contains("gemma"))
                    && !lower.contains("embedding")
                    && !lower.contains("imagen")
                    && !lower.contains("veo")
                    && !lower.contains("aqa");
                if !is_chat {
                    return None;
                }
            }
            let name = item
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or(id)
                .to_string();
            Some(OpenRouterModel {
                id: id.to_string(),
                name,
            })
        })
        .collect();
    models.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(models)
}

/// Some OpenAI-compatible providers send tool arguments as a JSON object
/// instead of a JSON-encoded string; accept both.
fn deserialize_tool_arguments<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(match value {
        serde_json::Value::String(text) => text,
        serde_json::Value::Null => String::new(),
        other => other.to_string(),
    })
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct ToolFunctionCall {
    pub(crate) name: String,
    #[serde(default, deserialize_with = "deserialize_tool_arguments")]
    pub(crate) arguments: String,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct OpenAiToolCall {
    #[serde(default)]
    pub(crate) id: String,
    pub(crate) function: ToolFunctionCall,
}

#[derive(Debug, Clone)]
pub(crate) struct ChatCompletionResponse {
    pub(crate) content: Option<String>,
    pub(crate) tool_calls: Vec<OpenAiToolCall>,
    pub(crate) raw_message: serde_json::Value,
}

pub(crate) fn parse_chat_completion_response(
    json_str: &str,
) -> anyhow::Result<ChatCompletionResponse> {
    let val: serde_json::Value = serde_json::from_str(json_str)?;
    if let Some(err) = val.get("error") {
        let msg = err
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("Unknown OpenRouter API error");
        anyhow::bail!("{msg}");
    }
    let msg = val
        .get("choices")
        .and_then(|v| v.as_array())
        .and_then(|arr| arr.first())
        .and_then(|choice| choice.get("message"))
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("Missing choices[0].message in OpenRouter response"))?;

    let mut content = msg
        .get("content")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let tool_calls = match msg.get("tool_calls") {
        Some(tc) if !tc.is_null() => serde_json::from_value(tc.clone())?,
        _ => Vec::new(),
    };

    if content.is_none() && tool_calls.is_empty() {
        content = msg
            .get("reasoning")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
    }

    Ok(ChatCompletionResponse {
        content,
        tool_calls,
        raw_message: msg,
    })
}

struct CurlAuthConfigFile(std::path::PathBuf);

impl Drop for CurlAuthConfigFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn write_curl_auth_config(api_key: &str) -> anyhow::Result<CurlAuthConfigFile> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);

    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(seq as u128);
    let path = std::env::temp_dir().join(format!(
        "rnote_curl_{}_{}_{unique}.cfg",
        std::process::id(),
        seq
    ));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(&path)?;
    let guard = CurlAuthConfigFile(path);
    let escaped = api_key
        .trim()
        .replace(['\r', '\n'], "")
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    writeln!(file, "header = \"Authorization: Bearer {escaped}\"")?;
    file.flush()?;
    Ok(guard)
}

fn split_http_status(raw: &str) -> (Option<u16>, &str) {
    if let Some((body, code_str)) = raw.rsplit_once('\n')
        && let Ok(code) = code_str.trim().parse::<u16>()
    {
        return (Some(code), body);
    }
    (None, raw)
}

fn fetch_models_http(provider: AiProvider, api_key: &str) -> anyhow::Result<Vec<OpenRouterModel>> {
    let mut cmd = Command::new("curl");
    cmd.arg("-sS")
        .arg("-m")
        .arg("20")
        .arg("-w")
        .arg("\n%{http_code}")
        .arg("-H")
        .arg("Accept: application/json");
    let _auth_cfg = if !api_key.trim().is_empty() {
        let cfg = write_curl_auth_config(api_key)?;
        cmd.arg("-K").arg(&cfg.0);
        Some(cfg)
    } else {
        None
    };
    cmd.arg(provider.models_url());
    let out = cmd.output()?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        anyhow::bail!("curl failed: {}", err.trim());
    }
    let raw = String::from_utf8(out.stdout)?;
    let (status, body) = split_http_status(&raw);
    if let Some(code) = status
        && code >= 400
    {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(body)
            && let Some(msg) = val
                .get("error")
                .and_then(|e| e.get("message"))
                .and_then(|m| m.as_str())
        {
            anyhow::bail!("{} HTTP {code}: {msg}", provider.display_name());
        }
        anyhow::bail!("{} HTTP {code}", provider.display_name());
    }
    parse_models_response_for_provider(provider, body)
}

#[derive(Debug)]
enum ChatRequestError {
    PayloadTooLarge { bytes: usize },
    Cancelled,
    NonRetryable(String),
    Retryable(String),
}

impl std::fmt::Display for ChatRequestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::PayloadTooLarge { bytes } => {
                let mb = *bytes as f64 / (1024.0 * 1024.0);
                write!(f, "Request payload ({mb:.2} MB) exceeds OpenRouter 8 MB limit")
            }
            Self::Cancelled => write!(f, "Cancelled by user"),
            Self::NonRetryable(msg) | Self::Retryable(msg) => write!(f, "{msg}"),
        }
    }
}

fn trim_history_for_payload_limit(history: &mut [serde_json::Value]) -> bool {
    let mut changed = false;
    for msg in history.iter_mut() {
        if msg.get("role").and_then(|r| r.as_str()) == Some("user")
            && let Some(arr) = msg.get("content").and_then(|c| c.as_array())
            && arr
                .iter()
                .any(|p| p.get("type").and_then(|t| t.as_str()) == Some("image_url"))
        {
            let summary = arr
                .iter()
                .find_map(|p| p.get("text").and_then(|t| t.as_str()))
                .unwrap_or("Rendered Rnote page image(s)");
            msg["content"] = serde_json::json!(format!(
                "[{summary} — omitted because request exceeded OpenRouter 8 MB limit]"
            ));
            changed = true;
        }
        if msg.get("role").and_then(|r| r.as_str()) == Some("tool")
            && let Some(content) = msg.get("content").and_then(|c| c.as_str())
            && content.len() > MAX_TOOL_RESULT_TRIM_CHARS
        {
            let suffix = format!(
                "\n... [truncated from {} bytes because request exceeded OpenRouter 8 MB limit]",
                content.len()
            );
            let mut cut = MAX_TOOL_RESULT_TRIM_CHARS.saturating_sub(suffix.len());
            while cut > 0 && !content.is_char_boundary(cut) {
                cut -= 1;
            }
            msg["content"] = serde_json::json!(format!("{}{}", &content[..cut], suffix));
            changed = true;
        }
    }
    changed
}

fn extract_api_error_message(body: &str) -> Option<String> {
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(body) {
        if let Some(msg) = val
            .get("error")
            .and_then(|e| e.get("message"))
            .and_then(|m| m.as_str())
        {
            return Some(msg.to_string());
        }
        if let Some(msg) = val
            .as_array()
            .and_then(|arr| arr.first())
            .and_then(|item| item.get("error"))
            .and_then(|e| e.get("message"))
            .and_then(|m| m.as_str())
        {
            return Some(msg.to_string());
        }
    }
    let trimmed = body.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.chars().take(240).collect())
    }
}

fn is_reasoning_effort_unsupported_error(err: &str) -> bool {
    let lower = err.to_lowercase();
    (lower.contains("400") || lower.contains("invalid") || lower.contains("unknown"))
        && (lower.contains("reasoning") || lower.contains("thinking"))
}

fn post_chat_http(
    provider: AiProvider,
    api_key: &str,
    payload_bytes: &[u8],
    timeout_secs: &str,
    cancel_flag: &AtomicBool,
) -> Result<ChatCompletionResponse, ChatRequestError> {
    if cancel_flag.load(Ordering::Relaxed) {
        return Err(ChatRequestError::Cancelled);
    }

    let auth_cfg = write_curl_auth_config(api_key)
        .map_err(|e| ChatRequestError::NonRetryable(e.to_string()))?;

    let mut cmd = Command::new("curl");
    cmd.arg("-sS")
        .arg("--http1.1")
        .arg("--connect-timeout")
        .arg("15")
        .arg("-m")
        .arg(timeout_secs)
        .arg("-w")
        .arg("\n%{http_code}")
        .arg("-X")
        .arg("POST")
        .arg("-K")
        .arg(&auth_cfg.0)
        .arg("-H")
        .arg("Content-Type: application/json")
        .arg("-H")
        .arg("Expect:");
    if provider == AiProvider::OpenRouter {
        cmd.arg("-H")
            .arg("HTTP-Referer: https://github.com/flxzt/rnote")
            .arg("-H")
            .arg("X-Title: HyprNote");
    }
    let mut child = cmd
        .arg("-d")
        .arg("@-")
        .arg(provider.chat_completions_url())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| ChatRequestError::Retryable(format!("Failed to start curl: {e}")))?;

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let stdout_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut out) = stdout_pipe {
            let _ = out.read_to_end(&mut buf);
        }
        buf
    });
    let stderr_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut err) = stderr_pipe {
            let _ = err.read_to_end(&mut buf);
        }
        buf
    });

    if let Some(mut stdin) = child.stdin.take() {
        if let Err(e) = stdin.write_all(payload_bytes) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = stdout_handle.join();
            let _ = stderr_handle.join();
            return Err(ChatRequestError::Retryable(format!(
                "Failed to write request: {e}"
            )));
        }
    }

    let status = loop {
        if cancel_flag.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = stdout_handle.join();
            let _ = stderr_handle.join();
            return Err(ChatRequestError::Cancelled);
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => std::thread::sleep(Duration::from_millis(120)),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = stdout_handle.join();
                let _ = stderr_handle.join();
                return Err(ChatRequestError::Retryable(format!("curl wait error: {e}")));
            }
        }
    };

    let stdout_buf = stdout_handle.join().unwrap_or_default();
    let stderr_buf = stderr_handle.join().unwrap_or_default();

    if !status.success() {
        let err = String::from_utf8_lossy(&stderr_buf);
        return Err(ChatRequestError::Retryable(format!(
            "curl failed: {}",
            err.trim()
        )));
    }
    let raw = String::from_utf8(stdout_buf)
        .map_err(|e| ChatRequestError::Retryable(format!("Invalid UTF-8 response: {e}")))?;
    let (http_status, body) = split_http_status(&raw);
    if let Some(code) = http_status
        && code >= 400
    {
        let msg = extract_api_error_message(body);
        let full_msg = match msg {
            Some(m) => format!("{} HTTP {code}: {m}", provider.display_name()),
            None => format!("{} HTTP {code}", provider.display_name()),
        };
        if matches!(code, 400 | 401 | 403 | 404) {
            return Err(ChatRequestError::NonRetryable(full_msg));
        }
        return Err(ChatRequestError::Retryable(full_msg));
    }
    parse_chat_completion_response(body)
        .map_err(|e| ChatRequestError::Retryable(e.to_string()))
}

fn post_chat_payload_with_gemini_fallback(
    provider: AiProvider,
    api_key: &str,
    payload: &mut serde_json::Value,
    add_reasoning_effort: bool,
    timeout_secs: &str,
    cancel_flag: &AtomicBool,
) -> Result<ChatCompletionResponse, ChatRequestError> {
    if add_reasoning_effort && let Some(map) = payload.as_object_mut() {
        map.insert("reasoning_effort".to_string(), serde_json::json!("low"));
    }
    let payload_bytes = serde_json::to_vec(payload)
        .map_err(|e| ChatRequestError::NonRetryable(e.to_string()))?;
    if payload_bytes.len() > MAX_OPENROUTER_PAYLOAD_BYTES {
        return Err(ChatRequestError::PayloadTooLarge {
            bytes: payload_bytes.len(),
        });
    }

    match post_chat_http(provider, api_key, &payload_bytes, timeout_secs, cancel_flag) {
        Err(err)
            if add_reasoning_effort && is_reasoning_effort_unsupported_error(&err.to_string()) =>
        {
            if let Some(map) = payload.as_object_mut() {
                map.remove("reasoning_effort");
            }
            let retry_bytes = serde_json::to_vec(payload)
                .map_err(|e| ChatRequestError::NonRetryable(e.to_string()))?;
            post_chat_http(provider, api_key, &retry_bytes, timeout_secs, cancel_flag)
        }
        other => other,
    }
}

fn send_chat_completion_http(
    provider: AiProvider,
    api_key: &str,
    model: &str,
    messages: &[serde_json::Value],
    tools: Option<&serde_json::Value>,
    token_saver: bool,
    cancel_flag: &AtomicBool,
) -> Result<ChatCompletionResponse, ChatRequestError> {
    if cancel_flag.load(Ordering::Relaxed) {
        return Err(ChatRequestError::Cancelled);
    }

    let mut payload = serde_json::json!({
        "model": model,
        "messages": messages,
    });
    if let Some(map) = payload.as_object_mut()
        && let Some(tools) = tools
    {
        map.insert("tools".to_string(), tools.clone());
        map.insert("tool_choice".to_string(), serde_json::json!("auto"));
    }

    post_chat_payload_with_gemini_fallback(
        provider,
        api_key,
        &mut payload,
        provider == AiProvider::Gemini && token_saver,
        "180",
        cancel_flag,
    )
}

/// Compresses and base64-encodes a selection PNG crop off the main thread.
pub(crate) fn prepare_selection_image(png_bytes: Vec<u8>) -> Option<(String, Vec<u8>)> {
    use base64::Engine as _;
    let compacted = compact_page_image_with_max(png_bytes, 1600, false)?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&compacted);
    Some((b64, compacted))
}

/// Rough capability check: page image inspection requires a vision-capable model.
pub(crate) fn is_vision_model(model: &str) -> bool {
    let model = model.to_ascii_lowercase();
    [
        "vl",
        "vision",
        "gemini",
        "gemma-3",
        "gpt-4o",
        "gpt-4.1",
        "gpt-5",
        "o3",
        "o4",
        "claude",
        "pixtral",
        "llava",
        "omni",
        "grok-4",
        "grok-2-vision",
        "llama-4",
        "mistral-small-3.1",
        "qwen2.5-vl",
        "qwen3-vl",
        "kimi-vl",
    ]
    .iter()
    .any(|marker| model.contains(marker))
}

fn push_line_words(
    line_text: &str,
    y: f32,
    x0: f32,
    x1: f32,
    out_words: &mut Vec<rnote_engine::engine::import::ExtractedWord>,
) {
    let tokens: Vec<&str> = line_text.split_whitespace().collect();
    if tokens.is_empty() {
        return;
    }
    let y = if y.is_finite() { y.clamp(0.02, 0.96) } else { 0.5 };
    let x0 = if x0.is_finite() { x0.clamp(0.0, 0.92) } else { 0.06 };
    let x1 = if x1.is_finite() {
        x1.clamp((x0 + 0.04).min(1.0), 1.0)
    } else {
        0.94
    };
    let span_x = (x1 - x0).max(0.04);
    let wy0 = (y - 0.015).clamp(0.0, 0.98);
    let wy1 = (y + 0.022).clamp((wy0 + 0.008).min(1.0), 1.0);

    let total_units: usize = tokens
        .iter()
        .map(|w| w.chars().count().max(1) + 1)
        .sum::<usize>()
        .saturating_sub(1)
        .max(1);
    let mut cursor = 0usize;
    for tok in tokens {
        let len = tok.chars().count().max(1);
        let wx0 = x0 + (cursor as f32 / total_units as f32) * span_x;
        let wx1 = x0 + (((cursor + len) as f32 / total_units as f32) * span_x);
        out_words.push(rnote_engine::engine::import::ExtractedWord {
            text: tok.to_string(),
            norm_bounds: [wx0.clamp(0.0, 1.0), wy0, wx1.clamp(wx0, 1.0), wy1],
        });
        cursor += len + 1;
    }
}

pub(crate) fn parse_vision_index_response(
    raw: &str,
) -> (String, Vec<rnote_engine::engine::import::ExtractedWord>) {
    let mut cleaned = raw.trim();
    if let Some(fence_start) = cleaned.find("```") {
        let after_fence = &cleaned[fence_start + 3..];
        let body_start = after_fence.find('\n').map(|i| i + 1).unwrap_or(0);
        let body = &after_fence[body_start..];
        cleaned = body
            .rfind("```")
            .map(|end| body[..end].trim())
            .unwrap_or_else(|| body.trim());
    }

    let json_slice = if let (Some(a), Some(b)) = (cleaned.find('{'), cleaned.rfind('}'))
        && a < b
    {
        &cleaned[a..=b]
    } else if let (Some(a), Some(b)) = (cleaned.find('['), cleaned.rfind(']'))
        && a < b
    {
        &cleaned[a..=b]
    } else {
        cleaned
    };

    if let Ok(val) = serde_json::from_str::<serde_json::Value>(json_slice) {
        let items = val
            .get("lines")
            .and_then(|v| v.as_array())
            .or_else(|| val.as_array());
        if let Some(arr) = items {
            let mut full_lines = Vec::new();
            let mut words = Vec::new();
            let count = arr.len().max(1);
            for (idx, item) in arr.iter().enumerate() {
                let text_opt = item
                    .get("t")
                    .or_else(|| item.get("text"))
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let Some(line_txt) = text_opt else {
                    continue;
                };
                let default_y = 0.06 + (idx as f32 / count as f32) * 0.88;
                let y = item
                    .get("y")
                    .and_then(|v| v.as_f64())
                    .filter(|v| v.is_finite())
                    .map(|v| v as f32)
                    .unwrap_or(default_y);
                let x0 = item
                    .get("x0")
                    .and_then(|v| v.as_f64())
                    .filter(|v| v.is_finite())
                    .map(|v| v as f32)
                    .unwrap_or(0.06);
                let x1 = item
                    .get("x1")
                    .and_then(|v| v.as_f64())
                    .filter(|v| v.is_finite())
                    .map(|v| v as f32)
                    .unwrap_or(0.94);
                push_line_words(line_txt, y, x0, x1, &mut words);
                full_lines.push(line_txt.to_string());
            }
            if !full_lines.is_empty() {
                return (full_lines.join("\n"), words);
            }
        }
    }

    // Fallback: parse as plain lines distributed top-to-bottom.
    let lines: Vec<&str> = cleaned
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let mut words = Vec::new();
    let count = lines.len().max(1);
    for (idx, line) in lines.iter().enumerate() {
        let y = 0.06 + (idx as f32 / count as f32) * 0.88;
        push_line_words(line, y, 0.06, 0.94, &mut words);
    }
    (lines.join("\n"), words)
}

pub(crate) fn index_page_with_vision_http(
    provider: AiProvider,
    api_key: &str,
    model: &str,
    page_png_bytes: Vec<u8>,
    token_saver: bool,
    cancel_flag: &AtomicBool,
) -> Result<(String, Vec<rnote_engine::engine::import::ExtractedWord>), String> {
    use base64::Engine as _;

    if cancel_flag.load(Ordering::Relaxed) {
        return Err("Abgebrochen".to_string());
    }
    let max_dim = if token_saver { 1024 } else { 1400 };
    let compacted = compact_page_image_with_max(page_png_bytes, max_dim, false)
        .ok_or_else(|| "Seitenbild konnte nicht komprimiert werden.".to_string())?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(compacted);

    let sys = "You are a precise OCR & handwriting transcription indexer. Transcribe ALL visible text on this notebook page (both printed PDF text and handwritten notes/headings/annotations) accurately in reading order from top to bottom. Return ONLY compact JSON in this exact schema (no prose, no markdown explanation): {\"lines\":[{\"t\":\"line text\",\"y\":0.12,\"x0\":0.08,\"x1\":0.88}]} where y, x0, x1 are normalized page coordinates in [0.0, 1.0]. Never invent words that are not visible.";
    let msgs = vec![
        serde_json::json!({ "role": "system", "content": sys }),
        serde_json::json!({
            "role": "user",
            "content": [
                { "type": "text", "text": "Transcribe all printed and handwritten text on this page into the JSON lines array." },
                { "type": "image_url", "image_url": { "url": format!("data:image/png;base64,{b64}") } }
            ]
        }),
    ];
    let mut payload = serde_json::json!({
        "model": model,
        "messages": msgs,
    });
    let resp = post_chat_payload_with_gemini_fallback(
        provider,
        api_key,
        &mut payload,
        provider == AiProvider::Gemini && token_saver,
        "90",
        cancel_flag,
    )
    .map_err(|e| e.to_string())?;
    let content = resp.content.unwrap_or_default();
    Ok(parse_vision_index_response(&content))
}

/// Checks if an API error looks like an unknown / deprecated / 404 model ID.
pub(crate) fn is_model_not_found_error(err: &str) -> bool {
    let lower = err.to_lowercase();
    lower.contains("404")
        || lower.contains("not found")
        || lower.contains("no endpoints found")
        || lower.contains("does not exist")
}

/// Transcribes handwritten notes/math in a cropped PNG (`image_b64`) into Markdown + LaTeX.
pub(crate) fn transcribe_selection_to_latex_http(
    provider: AiProvider,
    api_key: &str,
    model: &str,
    image_b64: &str,
    token_saver: bool,
    cancel_flag: &AtomicBool,
) -> Result<String, String> {
    let sys = "You are a precise math and handwriting transcription assistant. Transcribe handwritten formulas, equations, and notes from the image into clean Markdown with LaTeX: use $...$ for inline math, $$...$$ for standalone equations/blocks, and plain text for regular words. Output ONLY the Markdown/LaTeX result with NO code fences, NO preamble, and NO commentary.";
    let msgs = vec![
        serde_json::json!({ "role": "system", "content": sys }),
        serde_json::json!({
            "role": "user",
            "content": [
                { "type": "text", "text": "Transcribe this handwritten selection into clean Markdown + LaTeX." },
                { "type": "image_url", "image_url": { "url": format!("data:image/png;base64,{image_b64}") } }
            ]
        }),
    ];
    let mut payload = serde_json::json!({
        "model": model,
        "messages": msgs,
    });
    let resp = post_chat_payload_with_gemini_fallback(
        provider,
        api_key,
        &mut payload,
        provider == AiProvider::Gemini && token_saver,
        "90",
        cancel_flag,
    )
    .map_err(|e| e.to_string())?;
    let raw = resp.content.unwrap_or_default();
    let trimmed = raw.trim();
    let cleaned = if let Some(fence_start) = trimmed.find("```") {
        let after_fence = &trimmed[fence_start + 3..];
        let body_start = after_fence.find('\n').map(|i| i + 1).unwrap_or(0);
        let body = &after_fence[body_start..];
        body.rfind("```")
            .map(|end| body[..end].trim())
            .unwrap_or_else(|| body.trim())
    } else {
        trimmed
    };
    if cleaned.is_empty() {
        Err("Die KI hat keinen transkribierten Text zurückgegeben.".to_string())
    } else {
        Ok(cleaned.to_string())
    }
}

mod imp {
    use super::*;

    #[derive(Debug)]
    pub(crate) struct RnAiChatPanel {
        pub(crate) appwindow: glib::WeakRef<RnAppWindow>,
        pub(crate) config: RefCell<AiChatConfig>,
        pub(crate) history: RefCell<Vec<serde_json::Value>>,
        /// Page images rendered by tools, consumed exactly once by the next request.
        pub(crate) pending_images: RefCell<Vec<(usize, f64, String)>>,
        /// Optional Lasso/selection crop PNG `(base64, raw_png_bytes)` attached by the user.
        pub(crate) attached_selection_image: RefCell<Option<(String, Vec<u8>)>>,
        pub(crate) busy: Cell<bool>,
        pub(crate) generation: Cell<u64>,
        pub(crate) cancel_flag: RefCell<Option<Arc<AtomicBool>>>,
        pub(crate) model_ids: RefCell<Vec<String>>,
        pub(crate) syncing_model: Cell<bool>,
        pub(crate) syncing_provider: Cell<bool>,
        pub(crate) last_page_indicator: Cell<(usize, usize)>,

        pub(crate) settings_revealer: Revealer,
        pub(crate) summary_revealer: Revealer,
        pub(crate) summary_toggle: ToggleButton,
        pub(crate) summary_toc_btn: Button,
        pub(crate) page_entry: Entry,
        pub(crate) page_total_label: Label,
        pub(crate) summary_from_entry: Entry,
        pub(crate) summary_to_entry: Entry,
        pub(crate) provider_dropdown: DropDown,
        pub(crate) api_key_entry: PasswordEntry,
        pub(crate) include_context_check: CheckButton,
        pub(crate) token_saver_check: CheckButton,
        pub(crate) model_dropdown: DropDown,
        pub(crate) refresh_models_btn: Button,
        pub(crate) messages_box: GtkBox,
        pub(crate) messages_scroller: ScrolledWindow,
        pub(crate) attachment_box: GtkBox,
        pub(crate) attachment_picture: Picture,
        pub(crate) lasso_preset_buttons: RefCell<Vec<Button>>,
        pub(crate) input_view: TextView,
        pub(crate) send_btn: Button,
        pub(crate) stop_btn: Button,
        pub(crate) status_label: Label,
    }

    impl Default for RnAiChatPanel {
        fn default() -> Self {
            Self {
                appwindow: glib::WeakRef::new(),
                config: RefCell::new(AiChatConfig::default()),
                history: RefCell::new(Vec::new()),
                pending_images: RefCell::new(Vec::new()),
                attached_selection_image: RefCell::new(None),
                busy: Cell::new(false),
                generation: Cell::new(0),
                cancel_flag: RefCell::new(None),
                model_ids: RefCell::new(DEFAULT_MODELS.iter().map(|s| s.to_string()).collect()),
                syncing_model: Cell::new(false),
                syncing_provider: Cell::new(false),
                last_page_indicator: Cell::new((0, 0)),

                settings_revealer: Revealer::new(),
                summary_revealer: Revealer::new(),
                summary_toggle: ToggleButton::with_label("Inhalt / Zusammenfassung ▾"),
                summary_toc_btn: Button::with_label("Erstellen"),
                page_entry: Entry::new(),
                page_total_label: Label::new(Some("/ 1")),
                summary_from_entry: Entry::new(),
                summary_to_entry: Entry::new(),
                provider_dropdown: DropDown::from_strings(&["OpenRouter", "Google Gemini"]),
                api_key_entry: PasswordEntry::new(),
                include_context_check: CheckButton::with_label(&gettext("Include note context")),
                token_saver_check: CheckButton::with_label(
                    "Token-Sparmodus (kompakt, Tools nur bei Bedarf)",
                ),
                model_dropdown: DropDown::new(None::<StringList>, None::<gtk4::Expression>),
                refresh_models_btn: Button::from_icon_name("view-refresh-symbolic"),
                messages_box: GtkBox::new(Orientation::Vertical, 8),
                messages_scroller: ScrolledWindow::new(),
                attachment_box: GtkBox::new(Orientation::Vertical, 4),
                attachment_picture: Picture::new(),
                lasso_preset_buttons: RefCell::new(Vec::new()),
                input_view: TextView::new(),
                send_btn: Button::with_label(&gettext("Send")),
                stop_btn: Button::with_label(&gettext("Stop")),
                status_label: Label::new(None),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RnAiChatPanel {
        const NAME: &'static str = "RnAiChatPanel";
        type Type = super::RnAiChatPanel;
        type ParentType = GtkBox;
    }

    impl ObjectImpl for RnAiChatPanel {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.set_orientation(Orientation::Vertical);
            obj.set_width_request(360);
            obj.set_vexpand(true);
            obj.add_css_class("background");
            obj.build_ui();
        }
    }

    impl WidgetImpl for RnAiChatPanel {}
    impl BoxImpl for RnAiChatPanel {}
}

glib::wrapper! {
    pub(crate) struct RnAiChatPanel(ObjectSubclass<imp::RnAiChatPanel>)
        @extends gtk4::Box, gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget, gtk4::Orientable;
}

impl Default for RnAiChatPanel {
    fn default() -> Self {
        Self::new()
    }
}

impl RnAiChatPanel {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    fn build_ui(&self) {
        let imp = self.imp();

        // Top header bar
        let header = GtkBox::new(Orientation::Horizontal, 6);
        header.set_margin_top(8);
        header.set_margin_bottom(6);
        header.set_margin_start(10);
        header.set_margin_end(10);

        let title = Label::new(Some(&gettext("AI Assistant")));
        title.set_xalign(0.0);
        title.set_hexpand(true);
        title.add_css_class("heading");

        imp.page_entry.set_width_chars(3);
        imp.page_entry.set_max_width_chars(4);
        gtk4::prelude::EditableExt::set_alignment(&imp.page_entry, 0.5);
        imp.page_entry.set_input_purpose(InputPurpose::Digits);
        imp.page_entry.set_text("1");
        imp.page_entry.set_tooltip_text(Some(&gettext(
            "Current page — enter a page number and press Enter to jump",
        )));
        imp.page_total_label.add_css_class("dim-label");
        imp.page_total_label.add_css_class("caption");

        let page_box = GtkBox::new(Orientation::Horizontal, 4);
        page_box.set_valign(Align::Center);
        page_box.append(&imp.page_entry);
        page_box.append(&imp.page_total_label);

        let clear_btn = Button::from_icon_name("edit-clear-all-symbolic");
        clear_btn.set_tooltip_text(Some(&gettext("Clear chat")));
        clear_btn.add_css_class("flat");

        let settings_btn = ToggleButton::new();
        settings_btn.set_icon_name("emblem-system-symbolic");
        settings_btn.set_tooltip_text(Some("KI-Einstellungen (OpenRouter / Google Gemini)"));
        settings_btn.add_css_class("flat");

        header.append(&title);
        header.append(&page_box);
        header.append(&clear_btn);
        header.append(&settings_btn);
        self.append(&header);

        // Collapsible settings section (Provider + API key + Token-Sparmodus + include context)
        let settings_box = GtkBox::new(Orientation::Vertical, 6);
        settings_box.set_margin_start(10);
        settings_box.set_margin_end(10);
        settings_box.set_margin_bottom(8);

        let provider_row = GtkBox::new(Orientation::Horizontal, 6);
        let provider_lbl = Label::new(Some("Anbieter:"));
        provider_lbl.add_css_class("caption");
        imp.provider_dropdown.set_hexpand(true);
        provider_row.append(&provider_lbl);
        provider_row.append(&imp.provider_dropdown);

        let key_label = Label::new(Some("API-Key"));
        key_label.set_xalign(0.0);
        key_label.add_css_class("caption");
        imp.api_key_entry.set_show_peek_icon(true);
        imp.api_key_entry.set_hexpand(true);
        imp.include_context_check.set_active(true);
        imp.token_saver_check.set_active(true);

        let save_key_btn = Button::with_label(&gettext("Save Key"));
        save_key_btn.set_halign(Align::End);

        settings_box.append(&provider_row);
        settings_box.append(&key_label);
        settings_box.append(&imp.api_key_entry);
        settings_box.append(&imp.token_saver_check);
        settings_box.append(&imp.include_context_check);
        settings_box.append(&save_key_btn);

        imp.settings_revealer
            .set_transition_type(RevealerTransitionType::SlideDown);
        imp.settings_revealer.set_reveal_child(false);
        imp.settings_revealer.set_child(Some(&settings_box));
        self.append(&imp.settings_revealer);

        settings_btn
            .bind_property("active", &imp.settings_revealer, "reveal-child")
            .bidirectional()
            .sync_create()
            .build();

        // Model selector row
        let model_row = GtkBox::new(Orientation::Horizontal, 6);
        model_row.set_margin_start(10);
        model_row.set_margin_end(10);
        model_row.set_margin_bottom(6);

        imp.model_dropdown.set_hexpand(true);
        imp.model_dropdown.set_enable_search(true);
        imp.refresh_models_btn
            .set_tooltip_text(Some(&gettext("Fetch models from OpenRouter")));
        imp.refresh_models_btn.add_css_class("flat");

        model_row.append(&imp.model_dropdown);
        model_row.append(&imp.refresh_models_btn);
        self.append(&model_row);

        // Collapsible Summary / TOC section with Von–Bis page range
        let summary_toggle = &imp.summary_toggle;
        summary_toggle.set_margin_start(10);
        summary_toggle.set_margin_end(10);
        summary_toggle.set_margin_bottom(4);
        summary_toggle.add_css_class("flat");
        summary_toggle.set_tooltip_text(Some(
            "Inhaltsverzeichnis / Zusammenfassung für einen Seitenbereich ein- oder ausklappen",
        ));
        summary_toggle.connect_toggled(|btn| {
            btn.set_label(if btn.is_active() {
                "Inhalt / Zusammenfassung ▴"
            } else {
                "Inhalt / Zusammenfassung ▾"
            });
        });
        self.append(summary_toggle);

        let quick_row = GtkBox::new(Orientation::Horizontal, 4);
        quick_row.set_margin_start(10);
        quick_row.set_margin_end(10);
        quick_row.set_margin_bottom(6);

        let range_lbl = Label::new(Some("Seiten:"));
        range_lbl.add_css_class("caption");

        imp.summary_from_entry.set_width_chars(3);
        imp.summary_from_entry.set_max_width_chars(4);
        imp.summary_from_entry.set_placeholder_text(Some("Von"));
        imp.summary_from_entry.set_input_purpose(InputPurpose::Digits);
        gtk4::prelude::EditableExt::set_alignment(&imp.summary_from_entry, 0.5);

        let dash_lbl = Label::new(Some("–"));
        dash_lbl.add_css_class("dim-label");

        imp.summary_to_entry.set_width_chars(3);
        imp.summary_to_entry.set_max_width_chars(4);
        imp.summary_to_entry.set_placeholder_text(Some("Bis"));
        imp.summary_to_entry.set_input_purpose(InputPurpose::Digits);
        gtk4::prelude::EditableExt::set_alignment(&imp.summary_to_entry, 0.5);

        let summary_toc_btn = &imp.summary_toc_btn;
        summary_toc_btn.set_hexpand(true);
        summary_toc_btn.add_css_class("suggested-action");
        summary_toc_btn.set_tooltip_text(Some(
            "Erstellt ein Inhaltsverzeichnis / eine Zusammenfassung für den angegebenen Seitenbereich (leer = ganzes Heft)",
        ));

        quick_row.append(&range_lbl);
        quick_row.append(&imp.summary_from_entry);
        quick_row.append(&dash_lbl);
        quick_row.append(&imp.summary_to_entry);
        quick_row.append(summary_toc_btn);

        imp.summary_revealer
            .set_transition_type(RevealerTransitionType::SlideDown);
        imp.summary_revealer.set_reveal_child(false);
        imp.summary_revealer.set_child(Some(&quick_row));
        self.append(&imp.summary_revealer);

        summary_toggle
            .bind_property("active", &imp.summary_revealer, "reveal-child")
            .bidirectional()
            .sync_create()
            .build();

        self.append(&Separator::new(Orientation::Horizontal));

        // Transcript scroller
        imp.messages_box.set_margin_top(10);
        imp.messages_box.set_margin_bottom(10);
        imp.messages_box.set_margin_start(10);
        imp.messages_box.set_margin_end(10);

        imp.messages_scroller.set_vexpand(true);
        imp.messages_scroller
            .set_policy(PolicyType::Never, PolicyType::Automatic);
        imp.messages_scroller.set_child(Some(&imp.messages_box));
        self.append(&imp.messages_scroller);

        self.append(&Separator::new(Orientation::Horizontal));

        // Optional Lasso selection crop attachment banner
        imp.attachment_box.set_visible(false);
        imp.attachment_box.set_margin_top(6);
        imp.attachment_box.set_margin_start(10);
        imp.attachment_box.set_margin_end(10);
        imp.attachment_box.add_css_class("card");

        let att_header = GtkBox::new(Orientation::Horizontal, 6);
        att_header.set_margin_top(6);
        att_header.set_margin_start(8);
        att_header.set_margin_end(6);

        imp.attachment_picture.set_content_fit(ContentFit::Contain);
        imp.attachment_picture.set_can_shrink(true);
        imp.attachment_picture.set_size_request(56, 42);

        let att_label = Label::new(Some("Auswahl angehängt"));
        att_label.set_xalign(0.0);
        att_label.set_hexpand(true);
        att_label.add_css_class("caption");
        att_label.add_css_class("heading");

        let att_remove_btn = Button::from_icon_name("window-close-symbolic");
        att_remove_btn.set_tooltip_text(Some("Angehängte Auswahl entfernen"));
        att_remove_btn.add_css_class("flat");

        att_header.append(&imp.attachment_picture);
        att_header.append(&att_label);
        att_header.append(&att_remove_btn);
        imp.attachment_box.append(&att_header);

        let att_actions = FlowBox::new();
        att_actions.set_selection_mode(SelectionMode::None);
        att_actions.set_max_children_per_line(2);
        att_actions.set_column_spacing(4);
        att_actions.set_row_spacing(4);
        att_actions.set_margin_start(6);
        att_actions.set_margin_end(6);
        att_actions.set_margin_bottom(6);
        imp.lasso_preset_buttons.borrow_mut().clear();
        for (btn_label, preset_prompt) in [
            ("Erklären", "Erkläre mir den markierten Ausschnitt Schritt für Schritt."),
            ("Prüfen", "Prüfe meinen Rechenweg / Inhalt im markierten Ausschnitt auf Fehler."),
            ("Zusammenfassen", "Fasse den markierten Ausschnitt kurz und strukturiert zusammen."),
            ("HTML-Animation", "Erstelle zu diesem markierten Ausschnitt eine passende HTML-Animation."),
        ] {
            let qbtn = Button::with_label(btn_label);
            qbtn.add_css_class("pill");
            qbtn.connect_clicked(clone!(
                #[weak(rename_to = panel)]
                self,
                move |_| {
                    panel.send_prompt_text(preset_prompt.to_string());
                }
            ));
            imp.lasso_preset_buttons.borrow_mut().push(qbtn.clone());
            att_actions.insert(&qbtn, -1);
        }
        imp.attachment_box.append(&att_actions);
        self.append(&imp.attachment_box);

        att_remove_btn.connect_clicked(clone!(
            #[weak(rename_to = panel)]
            self,
            move |_| {
                panel.clear_selection_attachment();
            }
        ));

        summary_toc_btn.connect_clicked(clone!(
            #[weak(rename_to = panel)]
            self,
            move |_| {
                let imp = panel.imp();
                let parse_page_opt = |raw: &str| -> Result<Option<usize>, &'static str> {
                    let trimmed = raw.trim();
                    if trimmed.is_empty() {
                        return Ok(None);
                    }
                    match trimmed.parse::<usize>() {
                        Ok(n) if n >= 1 => Ok(Some(n)),
                        _ => Err("Ungültige Seitenzahl — bitte nur ganze Zahlen ab 1 eingeben."),
                    }
                };
                let from_opt = match parse_page_opt(&imp.summary_from_entry.text()) {
                    Ok(v) => v,
                    Err(msg) => {
                        panel.set_status(msg);
                        return;
                    }
                };
                let to_opt = match parse_page_opt(&imp.summary_to_entry.text()) {
                    Ok(v) => v,
                    Err(msg) => {
                        panel.set_status(msg);
                        return;
                    }
                };

                let Some(canvas) = imp.appwindow.upgrade().and_then(|w| w.active_tab_canvas()) else {
                    panel.set_status("Kein aktives Dokument gefunden.");
                    return;
                };
                let Ok(engine) = canvas.try_engine_ref() else {
                    panel.set_status("Dokument ist gerade beschäftigt — bitte erneut versuchen.");
                    return;
                };
                let nav_pages = engine.navigation_pages_bounds();
                let all_pages = rnote_engine::page_html::page_bounds_list(&engine);
                drop(engine);

                let total_pages = nav_pages.len().max(1);
                let (start, end) = match (from_opt, to_opt) {
                    (Some(a), Some(b)) => {
                        if a > b {
                            panel.set_status("Startseite („Von“) darf nicht größer als Endseite („Bis“) sein.");
                            return;
                        }
                        if b > total_pages {
                            panel.set_status(&format!(
                                "Seitenbereich {a}–{b} überschreitet die vorhandene Seitenzahl ({total_pages})."
                            ));
                            return;
                        }
                        (Some(a), Some(b))
                    }
                    (Some(a), None) => {
                        if a > total_pages {
                            panel.set_status(&format!(
                                "Seite {a} existiert nicht (Dokument hat {total_pages} Seiten)."
                            ));
                            return;
                        }
                        (Some(a), Some(total_pages))
                    }
                    (None, Some(b)) => {
                        if b > total_pages {
                            panel.set_status(&format!(
                                "Seite {b} existiert nicht (Dokument hat {total_pages} Seiten)."
                            ));
                            return;
                        }
                        (Some(1), Some(b))
                    }
                    (None, None) => (None, None),
                };

                let map_page = |page_num: usize| -> String {
                    let idx = nav_pages
                        .get(page_num - 1)
                        .and_then(|target| {
                            let c = target.center();
                            all_pages
                                .iter()
                                .enumerate()
                                .min_by(|(_, a), (_, b)| {
                                    (a.center() - c)
                                        .length_squared()
                                        .total_cmp(&(b.center() - c).length_squared())
                                })
                                .map(|(i, _)| i)
                        })
                        .unwrap_or(page_num - 1);
                    idx.to_string()
                };

                let prompt = if let (Some(s), Some(e)) = (start, end) {
                    let mapped: Vec<String> = (s..=e).map(map_page).collect();
                    if s == e {
                        format!(
                            "Erstelle ein strukturiertes Inhaltsverzeichnis und eine kompakte Zusammenfassung (als sauberes Markdown mit Überschriften, Stichpunkten und wichtigen Formeln) AUSSCHLIESSLICH für Seite {s} (0-basierter `page_index`: {}). Rendere KEINE anderen Seiten.",
                            mapped[0]
                        )
                    } else {
                        format!(
                            "Erstelle ein strukturiertes Inhaltsverzeichnis und eine kompakte Zusammenfassung (als sauberes Markdown mit Überschriften, Stichpunkten und wichtigen Formeln) AUSSCHLIESSLICH für die Seiten {s} bis {e} (0-basierte `page_index`: {}). Rendere und lies KEINE anderen Seiten außerhalb dieses Bereichs.",
                            mapped.join(", ")
                        )
                    }
                } else {
                    let mapped: Vec<String> = (1..=total_pages).map(map_page).collect();
                    format!(
                        "Erstelle ein strukturiertes Inhaltsverzeichnis und eine kompakte Zusammenfassung (als sauberes Markdown mit Überschriften, Stichpunkten und wichtigen Formeln) zu allen geschriebenen Seiten dieses Hefts (0-basierte `page_index`: {}).",
                        mapped.join(", ")
                    )
                };
                panel.send_prompt_text(prompt);
            }
        ));

        // Status label
        imp.status_label.set_xalign(0.0);
        imp.status_label.set_margin_start(10);
        imp.status_label.set_margin_end(10);
        imp.status_label.set_margin_top(4);
        imp.status_label.add_css_class("caption");
        imp.status_label.add_css_class("dim-label");
        imp.status_label.set_visible(false);
        self.append(&imp.status_label);

        // Composer row
        let composer = GtkBox::new(Orientation::Horizontal, 6);
        composer.set_margin_top(6);
        composer.set_margin_bottom(8);
        composer.set_margin_start(10);
        composer.set_margin_end(10);

        imp.input_view.set_wrap_mode(WrapMode::WordChar);
        imp.input_view.set_accepts_tab(false);
        imp.input_view.set_top_margin(6);
        imp.input_view.set_bottom_margin(6);
        imp.input_view.set_left_margin(8);
        imp.input_view.set_right_margin(8);

        let input_scroll = ScrolledWindow::new();
        input_scroll.set_hexpand(true);
        input_scroll.set_min_content_height(52);
        input_scroll.set_max_content_height(120);
        input_scroll.set_policy(PolicyType::Never, PolicyType::Automatic);
        input_scroll.add_css_class("frame");
        input_scroll.set_child(Some(&imp.input_view));

        imp.send_btn.add_css_class("suggested-action");
        imp.send_btn.set_valign(Align::End);

        imp.stop_btn.add_css_class("destructive-action");
        imp.stop_btn.set_valign(Align::End);
        imp.stop_btn.set_visible(false);
        imp.stop_btn.set_sensitive(false);

        composer.append(&input_scroll);
        composer.append(&imp.send_btn);
        composer.append(&imp.stop_btn);
        self.append(&composer);

        // Load config and populate provider/models
        let cfg = load_config_from(&default_config_path());
        imp.syncing_provider.set(true);
        imp.provider_dropdown.set_selected(match cfg.provider {
            AiProvider::OpenRouter => 0,
            AiProvider::Gemini => 1,
        });
        imp.syncing_provider.set(false);
        imp.api_key_entry.set_text(cfg.active_api_key());
        imp.api_key_entry.set_placeholder_text(Some(match cfg.provider {
            AiProvider::OpenRouter => "OpenRouter API Key (sk-or-...)",
            AiProvider::Gemini => "Google Gemini API Key (AIza...)",
        }));
        imp.include_context_check.set_active(cfg.include_context);
        imp.token_saver_check.set_active(cfg.token_saver);
        if cfg.active_api_key().trim().is_empty() {
            settings_btn.set_active(true);
        }
        let initial_provider = cfg.provider;
        let initial_model = cfg.active_model().to_string();
        *imp.config.borrow_mut() = cfg;
        self.set_models_list(
            initial_provider
                .default_models()
                .iter()
                .map(|s| s.to_string())
                .collect(),
            &initial_model,
        );

        // Signal wiring
        imp.provider_dropdown.connect_selected_notify(clone!(
            #[weak(rename_to = panel)]
            self,
            #[weak]
            settings_btn,
            move |dd| {
                let imp = panel.imp();
                if imp.syncing_provider.get() {
                    return;
                }
                let old_provider = imp.config.borrow().provider;
                let new_provider = if dd.selected() == 1 {
                    AiProvider::Gemini
                } else {
                    AiProvider::OpenRouter
                };
                if new_provider == old_provider {
                    return;
                }
                // Persist edits on the previous provider before switching.
                panel.save_current_config();

                let (new_key, new_model) = {
                    let mut cfg = imp.config.borrow_mut();
                    cfg.provider = new_provider;
                    (
                        cfg.active_api_key().to_string(),
                        cfg.active_model().to_string(),
                    )
                };
                imp.api_key_entry.set_text(&new_key);
                imp.api_key_entry.set_placeholder_text(Some(match new_provider {
                    AiProvider::OpenRouter => "OpenRouter API Key (sk-or-...)",
                    AiProvider::Gemini => "Google Gemini API Key (AIza...)",
                }));
                panel.set_models_list(
                    new_provider
                        .default_models()
                        .iter()
                        .map(|s| s.to_string())
                        .collect(),
                    &new_model,
                );
                if new_key.trim().is_empty() {
                    settings_btn.set_active(true);
                }
                panel.save_current_config();
                panel.set_status(&format!("Anbieter: {}", new_provider.display_name()));
            }
        ));

        save_key_btn.connect_clicked(clone!(
            #[weak(rename_to = panel)]
            self,
            #[weak]
            settings_btn,
            move |_| {
                panel.save_current_config();
                settings_btn.set_active(false);
                let name = panel.imp().config.borrow().provider.display_name();
                panel.set_status(&format!("{name}-Einstellungen gespeichert."));
            }
        ));

        imp.include_context_check.connect_toggled(clone!(
            #[weak(rename_to = panel)]
            self,
            move |_| {
                panel.save_current_config();
            }
        ));

        imp.token_saver_check.connect_toggled(clone!(
            #[weak(rename_to = panel)]
            self,
            move |_| {
                panel.save_current_config();
            }
        ));

        imp.model_dropdown.connect_selected_notify(clone!(
            #[weak(rename_to = panel)]
            self,
            move |_| {
                if panel.imp().syncing_model.get() {
                    return;
                }
                panel.save_current_config();
            }
        ));

        imp.refresh_models_btn.connect_clicked(clone!(
            #[weak(rename_to = panel)]
            self,
            move |_| {
                panel.refresh_models();
            }
        ));

        clear_btn.connect_clicked(clone!(
            #[weak(rename_to = panel)]
            self,
            move |_| {
                panel.clear_chat();
            }
        ));

        imp.send_btn.connect_clicked(clone!(
            #[weak(rename_to = panel)]
            self,
            move |_| {
                panel.send_prompt();
            }
        ));

        imp.stop_btn.connect_clicked(clone!(
            #[weak(rename_to = panel)]
            self,
            move |_| {
                panel.stop_generation();
            }
        ));

        let key_ctrl = EventControllerKey::new();
        key_ctrl.connect_key_pressed(clone!(
            #[weak(rename_to = panel)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, mods| {
                if matches!(key, gdk::Key::Return | gdk::Key::KP_Enter)
                    && !mods.contains(gdk::ModifierType::SHIFT_MASK)
                {
                    panel.send_prompt();
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            }
        ));
        imp.input_view.add_controller(key_ctrl);
    }

    pub(crate) fn current_api_config(&self) -> (AiProvider, String, String, bool) {
        self.save_current_config();
        let cfg = self.imp().config.borrow();
        (
            cfg.provider,
            cfg.active_api_key().to_string(),
            cfg.active_model().to_string(),
            cfg.token_saver,
        )
    }

    pub(crate) fn open_settings_and_refresh_models(&self) {
        self.imp().settings_revealer.set_reveal_child(true);
        self.refresh_models();
    }

    pub(crate) fn init(&self, appwindow: &RnAppWindow) {
        self.imp().appwindow.set(Some(appwindow));

        self.imp().page_entry.connect_activate(clone!(
            #[weak(rename_to = panel)]
            self,
            move |entry| {
                let Ok(page) = entry.text().trim().parse::<usize>() else {
                    return;
                };
                if page < 1 {
                    return;
                }
                if let Some(appwindow) = panel.imp().appwindow.upgrade() {
                    appwindow.jump_to_page(page);
                }
            }
        ));

        if let Some(canvas) = appwindow.active_tab_canvas() {
            let (current, total) = canvas.engine_ref().current_page_info();
            self.refresh_page_indicator(current, total);
        }
    }

    pub(crate) fn refresh_page_indicator(&self, current: usize, total: usize) {
        let imp = self.imp();
        if imp.last_page_indicator.get() == (current, total) {
            return;
        }
        imp.page_total_label.set_text(&format!("/ {total}"));
        if !imp.page_entry.has_focus() {
            imp.page_entry.set_text(&current.to_string());
            imp.last_page_indicator.set((current, total));
        }
    }

    fn save_current_config(&self) {
        let imp = self.imp();
        let mut cfg = imp.config.borrow().clone();
        let provider = cfg.provider;
        let selected_idx = imp.model_dropdown.selected() as usize;
        let selected_model = imp
            .model_ids
            .borrow()
            .get(selected_idx)
            .cloned()
            .unwrap_or_else(|| provider.default_models()[0].to_string());
        let entered_key = imp.api_key_entry.text().to_string();
        match provider {
            AiProvider::OpenRouter => {
                cfg.api_key = entered_key;
                cfg.model = selected_model;
            }
            AiProvider::Gemini => {
                cfg.gemini_api_key = entered_key;
                cfg.gemini_model = selected_model;
            }
        }
        cfg.include_context = imp.include_context_check.is_active();
        cfg.token_saver = imp.token_saver_check.is_active();

        *imp.config.borrow_mut() = cfg.clone();
        if let Err(e) = save_config_to(&default_config_path(), &cfg) {
            error!("Failed to save AI chat config: {e:?}");
        }
    }

    fn set_models_list(&self, mut ids: Vec<String>, selected: &str) {
        let imp = self.imp();
        if !selected.trim().is_empty() && !ids.iter().any(|m| m == selected) {
            ids.insert(0, selected.to_string());
        }
        if ids.is_empty() {
            let provider = imp.config.borrow().provider;
            ids = provider
                .default_models()
                .iter()
                .map(|s| s.to_string())
                .collect();
        }
        imp.syncing_model.set(true);
        let str_refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        let model_list = StringList::new(&str_refs);
        imp.model_dropdown.set_model(Some(&model_list));
        if let Some(pos) = ids.iter().position(|m| m == selected) {
            imp.model_dropdown.set_selected(pos as u32);
        }
        *imp.model_ids.borrow_mut() = ids;
        imp.syncing_model.set(false);
    }

    fn set_status(&self, text: &str) {
        let lbl = &self.imp().status_label;
        if text.is_empty() {
            lbl.set_visible(false);
            lbl.set_text("");
        } else {
            lbl.set_text(text);
            lbl.set_visible(true);
        }
    }

    fn append_bubble(&self, role: &str, text: &str, is_tool: bool) {
        self.append_bubble_full(role, text, is_tool, false, None);
    }

    fn append_assistant_bubble(&self, role: &str, text: &str) {
        self.append_bubble_full(role, text, false, true, None);
    }

    fn append_bubble_full(
        &self,
        role: &str,
        text: &str,
        is_tool: bool,
        is_assistant: bool,
        attachment_png: Option<&[u8]>,
    ) {
        let imp = self.imp();
        let card = GtkBox::new(Orientation::Vertical, 4);
        card.set_margin_bottom(4);

        let role_lbl = Label::new(Some(role));
        role_lbl.set_xalign(0.0);
        role_lbl.add_css_class(if is_tool { "caption" } else { "heading" });
        if is_tool {
            role_lbl.add_css_class("dim-label");
        }
        card.append(&role_lbl);

        if let Some(png_bytes) = attachment_png
            && let Ok(texture) = gdk::Texture::from_bytes(&glib::Bytes::from(png_bytes))
        {
            let pic = Picture::for_paintable(&texture);
            pic.set_content_fit(ContentFit::Contain);
            pic.set_can_shrink(true);
            pic.set_size_request(180, 110);
            pic.set_halign(Align::Start);
            card.append(&pic);
        }

        if !text.is_empty() {
            let body = Label::new(Some(text));
            body.set_xalign(0.0);
            body.set_wrap(true);
            body.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
            body.set_selectable(true);
            if is_tool {
                body.add_css_class("caption");
                body.add_css_class("dim-label");
            }
            card.append(&body);
        }

        if is_assistant && (text.trim().len() >= 120 || text.contains('\n')) {
            let action_row = GtkBox::new(Orientation::Horizontal, 6);
            action_row.set_margin_top(2);

            for (label, at_beginning) in [("Am Anfang einfügen", true), ("Am Ende einfügen", false)]
            {
                let insert_btn = Button::with_label(label);
                insert_btn.add_css_class("pill");
                let text_owned = text.to_string();
                insert_btn.connect_clicked(clone!(
                    #[weak(rename_to = panel)]
                    self,
                    move |_| {
                        panel.insert_markdown_as_page(&text_owned, at_beginning);
                    }
                ));
                action_row.append(&insert_btn);
            }
            card.append(&action_row);
        }

        imp.messages_box.append(&card);

        let scroller = imp.messages_scroller.clone();
        glib::idle_add_local_once(move || {
            let adj = scroller.vadjustment();
            adj.set_value(adj.upper());
        });
    }

    pub(crate) fn attach_prepared_selection_image(&self, b64: String, compacted: Vec<u8>) {
        if let Ok(texture) = gdk::Texture::from_bytes(&glib::Bytes::from(&compacted)) {
            self.imp().attachment_picture.set_paintable(Some(&texture));
        }
        *self.imp().attached_selection_image.borrow_mut() = Some((b64, compacted));
        self.imp().attachment_box.set_visible(true);
        if !is_vision_model(self.imp().config.borrow().active_model()) {
            self.set_status("Hinweis: Aktuelles Modell ist ggf. ohne Vision — für Bildanalyse z. B. Gemini Flash / VL / GPT-4o wählen.");
        }
        self.imp().input_view.grab_focus();
    }

    fn clear_selection_attachment(&self) {
        let imp = self.imp();
        imp.attached_selection_image.borrow_mut().take();
        imp.attachment_picture.set_paintable(None::<&gdk::Texture>);
        imp.attachment_box.set_visible(false);
    }

    fn insert_markdown_as_page(&self, text: &str, at_beginning: bool) {
        let Some(appwindow) = self.imp().appwindow.upgrade() else {
            return;
        };
        let Some(canvas) = appwindow.active_tab_canvas() else {
            appwindow
                .overlays()
                .dispatch_toast_error("Kein aktives Dokument zum Einfügen gefunden.");
            return;
        };
        let insert_res = match canvas.try_engine_mut() {
            Ok(mut engine) => engine.insert_summary_page(text, at_beginning),
            Err(_) => {
                appwindow
                    .overlays()
                    .dispatch_toast_error("Dokument ist gerade beschäftigt — bitte erneut versuchen.");
                return;
            }
        };
        match insert_res {
            Ok(widget_flags) => {
                appwindow.handle_widget_flags(widget_flags, &canvas);
                if appwindow.split_view().shows_sidebar()
                    && appwindow
                        .sidebar()
                        .sidebar_stack()
                        .visible_child_name()
                        .as_deref()
                        == Some("pages_page")
                {
                    appwindow.sidebar().pages_panel().refresh();
                }
                appwindow.overlays().dispatch_toast_text(
                    if at_beginning {
                        "Als Seite am Anfang eingefügt"
                    } else {
                        "Als Seite am Ende eingefügt"
                    },
                    crate::overlays::TEXT_TOAST_TIMEOUT_DEFAULT,
                );
            }
            Err(e) => {
                appwindow
                    .overlays()
                    .dispatch_toast_error(&format!("Einfügen fehlgeschlagen: {e}"));
            }
        }
    }

    fn set_busy_ui(&self, busy: bool) {
        let imp = self.imp();
        imp.busy.set(busy);
        imp.send_btn.set_sensitive(!busy);
        imp.send_btn.set_visible(!busy);
        imp.summary_toc_btn.set_sensitive(!busy);
        for btn in imp.lasso_preset_buttons.borrow().iter() {
            btn.set_sensitive(!busy);
        }
        imp.stop_btn.set_visible(busy);
        imp.stop_btn.set_sensitive(busy);
    }

    fn stop_generation(&self) {
        let imp = self.imp();
        if let Some(flag) = imp.cancel_flag.borrow_mut().take() {
            flag.store(true, Ordering::Relaxed);
        }
        imp.generation.set(imp.generation.get().wrapping_add(1));
        self.set_busy_ui(false);
        self.set_status(&gettext("Stopped."));
        self.append_bubble(&gettext("Stopped"), &gettext("Cancelled by user."), true);
    }

    fn clear_chat(&self) {
        let imp = self.imp();
        if let Some(flag) = imp.cancel_flag.borrow_mut().take() {
            flag.store(true, Ordering::Relaxed);
        }
        imp.generation.set(imp.generation.get().wrapping_add(1));
        self.set_busy_ui(false);
        imp.history.borrow_mut().clear();
        imp.pending_images.borrow_mut().clear();
        self.clear_selection_attachment();
        while let Some(child) = imp.messages_box.first_child() {
            imp.messages_box.remove(&child);
        }
        self.set_status("");
    }

    fn refresh_models(&self) {
        self.save_current_config();
        let (provider, api_key, current_model) = {
            let cfg = self.imp().config.borrow();
            (
                cfg.provider,
                cfg.active_api_key().to_string(),
                cfg.active_model().to_string(),
            )
        };
        self.imp().refresh_models_btn.set_sensitive(false);
        self.set_status(&format!("Lade {} Modelle...", provider.display_name()));

        let panel_weak = self.downgrade();
        glib::spawn_future_local(async move {
            let res = blocking::unblock(move || fetch_models_http(provider, &api_key)).await;
            let Some(panel) = panel_weak.upgrade() else {
                return;
            };
            panel.imp().refresh_models_btn.set_sensitive(true);
            match res {
                Ok(models) => {
                    let count = models.len();
                    let ids: Vec<String> = models.into_iter().map(|m| m.id).collect();
                    panel.set_models_list(ids, &current_model);
                    panel.set_status(&format!(
                        "{count} {} Modelle geladen.",
                        provider.display_name()
                    ));
                }
                Err(e) => {
                    panel.set_status(&format!("Failed to load models: {e}"));
                }
            }
        });
    }

    fn send_prompt(&self) {
        let imp = self.imp();
        let buf = imp.input_view.buffer();
        let prompt = buf
            .text(&buf.start_iter(), &buf.end_iter(), false)
            .to_string();
        let prompt = prompt.trim().to_string();
        if prompt.is_empty() {
            return;
        }
        if self.send_prompt_text(prompt) {
            buf.set_text("");
        }
    }

    pub(crate) fn send_prompt_text(&self, prompt: String) -> bool {
        let imp = self.imp();
        if imp.busy.get() {
            return false;
        }
        let prompt = prompt.trim().to_string();
        if prompt.is_empty() {
            return false;
        }
        self.save_current_config();
        let cfg = imp.config.borrow().clone();
        let provider = cfg.provider;
        let active_key = cfg.active_api_key().to_string();
        let active_model = cfg.active_model().to_string();
        if active_key.trim().is_empty() {
            imp.settings_revealer.set_reveal_child(true);
            self.set_status(&format!(
                "Bitte zuerst deinen {}-API-Key eingeben.",
                provider.display_name()
            ));
            return false;
        }

        let Some(appwindow) = imp.appwindow.upgrade() else {
            return false;
        };
        let origin_canvas_weak = appwindow.active_tab_canvas().map(|c| c.downgrade());

        let attached_selection = imp.attached_selection_image.borrow_mut().take();
        imp.attachment_picture.set_paintable(None::<&gdk::Texture>);
        imp.attachment_box.set_visible(false);

        let token_saver = cfg.token_saver;
        let use_tools = !token_saver || prompt_needs_note_tools(&prompt, attached_selection.is_some());

        self.set_busy_ui(true);
        let cancel_flag = Arc::new(AtomicBool::new(false));
        if let Some(prev) = imp.cancel_flag.borrow_mut().replace(cancel_flag.clone()) {
            prev.store(true, Ordering::Relaxed);
        }
        self.set_status(&gettext("Thinking..."));
        self.append_bubble_full(
            &gettext("You"),
            &prompt,
            false,
            false,
            attached_selection.as_ref().map(|(_, bytes)| bytes.as_slice()),
        );
        let restore_selection = attached_selection.clone();
        let selection_b64 = attached_selection.map(|(b64, _)| b64);

        imp.history
            .borrow_mut()
            .push(serde_json::json!({"role": "user", "content": prompt}));

        let context_json = if cfg.include_context {
            let max_ctx = if token_saver {
                TOKEN_SAVER_CONTEXT_JSON_CHARS
            } else {
                MAX_CONTEXT_JSON_CHARS
            };
            compact_context_json(&appwindow, max_ctx)
        } else {
            None
        };

        let generation = imp.generation.get();
        let panel_weak = self.downgrade();
        glib::spawn_future_local(async move {
            const BASE_SYS_PROMPT: &str = "You are HypRnote's built-in AI assistant, specialized in 4 core tasks:\n1. **Summarizing (Zusammenfassen):** Give clear, structured summaries (key points, formulas, definitions) of the requested page(s) or topic — across PDFs, typed text, diagrams, and handwriting.\n2. **HTML Animations (HTML-Animationen):** Create interactive/animated diagrams and visualizations with `rnote_add_html_graphic` / `rnote_update_html_graphic` (`animated: true`, clean CSS/JS, high contrast, explicit `width`/`height` placed in free space without overlapping existing strokes).\n3. **Handwriting & Visual Page Reading (Handschrift, PDFs & Schaubilder):** Use `rnote_render_page` (`page_index` is 0-based = `current_page - 1`) to visually read handwriting, imported PDFs, diagrams, and charts directly. NEVER call `rnote_read_page` or `rnote_grep_pages` to read handwriting, imported PDFs, or diagrams (they only contain raw SVG paths/base64). Use `bitmap_scalefactor: 1.0` by default (or `1.5` when handwriting is small or hard to read), batch 2–3 `rnote_render_page` calls in one turn, and write the summary as soon as the rendered page images arrive. NEVER guess, invent, or hallucinate unreadable handwriting or text — if something is illegible, say so clearly or re-render at `1.5`.\n4. **Study Tips (Tipps):** Provide concise, practical learning tips, corrections, and exam hints when helpful.\n\nEfficiency rules:\n- Answer directly if the provided context (`current_page`, `total_pages`, `nearby_pages`) already has what you need.\n- Never repeat the same read tool call with identical arguments.\n- Reply in the user's language (German if the user writes German).";
            const COMPACT_SYS_PROMPT: &str = "You are HypRnote's AI study assistant (summaries, explanations, handwriting/PDF help, study tips). Be concise, accurate, and reply in the user's language (German if asked in German). Never invent unreadable handwriting. Use notebook tools only when needed.";
            let base_prompt = if token_saver {
                COMPACT_SYS_PROMPT
            } else {
                BASE_SYS_PROMPT
            };
            let tools = if use_tools {
                Some(rnote_engine::mcp::openai_tools_schema())
            } else {
                None
            };
            let first_round_sys_prompt = context_json.as_ref().map(|ctx| {
                format!("{base_prompt}\n\nNote state (JSON):\n{ctx}")
            });
            let max_rounds = if !use_tools {
                1
            } else if token_saver {
                TOKEN_SAVER_TOOL_ROUNDS
            } else {
                MAX_TOOL_ROUNDS
            };
            let history_limit = if token_saver {
                TOKEN_SAVER_HISTORY_MESSAGES
            } else {
                MAX_HISTORY_MESSAGES
            };
            let mut seen_read_calls: std::collections::HashSet<(String, String)> =
                std::collections::HashSet::new();
            for round in 0..max_rounds {
                let is_final_round = round + 1 == max_rounds;
                let is_near_limit = max_rounds > 3 && round + 3 == max_rounds;
                let Some(panel) = panel_weak.upgrade() else {
                    return;
                };
                if panel.imp().generation.get() != generation {
                    return;
                }
                let mut trimmed_once = false;
                let mut retry_attempt = 0usize;
                let sent_images = panel
                    .imp()
                    .pending_images
                    .borrow_mut()
                    .drain(..)
                    .collect::<Vec<_>>();
                let resp = loop {
                    let Some(panel) = panel_weak.upgrade() else {
                        return;
                    };
                    if panel.imp().generation.get() != generation {
                        return;
                    }
                    let mut msgs = Vec::new();
                    let sys_prompt = if round == 0 {
                        first_round_sys_prompt.as_deref().unwrap_or(base_prompt)
                    } else {
                        base_prompt
                    };
                    msgs.push(serde_json::json!({"role": "system", "content": sys_prompt}));
                    {
                        let history = panel.imp().history.borrow();
                        for mut trimmed in select_history_window_max(&history, history_limit) {
                            sanitize_history_images(&mut trimmed);
                            trim_history_value(&mut trimmed, 32, MAX_HISTORY_STRING_CHARS);
                            msgs.push(trimmed);
                        }
                    }

                    // Merge attached Lasso crop into the user's round-0 message so we never
                    // send consecutive user-role messages, and keep it on trimmed retries.
                    if round == 0 && let Some(sel_b64) = &selection_b64 {
                        if let Some(last_msg) = msgs.last_mut()
                            && last_msg.get("role").and_then(|r| r.as_str()) == Some("user")
                        {
                            let user_text = last_msg
                                .get("content")
                                .and_then(|c| c.as_str())
                                .unwrap_or("")
                                .to_string();
                            *last_msg = serde_json::json!({
                                "role": "user",
                                "content": [
                                    { "type": "text", "text": user_text },
                                    {
                                        "type": "image_url",
                                        "image_url": { "url": format!("data:image/png;base64,{sel_b64}") }
                                    }
                                ]
                            });
                        } else {
                            msgs.push(serde_json::json!({
                                "role": "user",
                                "content": [
                                    {
                                        "type": "text",
                                        "text": "User-selected canvas crop (high resolution):"
                                    },
                                    {
                                        "type": "image_url",
                                        "image_url": { "url": format!("data:image/png;base64,{sel_b64}") }
                                    }
                                ]
                            }));
                        }
                    }

                    if !sent_images.is_empty() && !trimmed_once {
                        let desc = sent_images
                            .iter()
                            .map(|(index, scale, _)| format!("page_index {index} (scale {scale})"))
                            .collect::<Vec<_>>()
                            .join(", ");
                        let mut parts = vec![serde_json::json!({
                            "type": "text",
                            "text": format!("Rendered Rnote page image(s): {desc}")
                        })];
                        for (_, _, b64) in &sent_images {
                            parts.push(serde_json::json!({
                                "type": "image_url",
                                "image_url": { "url": format!("data:image/png;base64,{b64}") }
                            }));
                        }
                        msgs.push(serde_json::json!({"role": "user", "content": parts}));
                    }

                    let api_key = active_key.clone();
                    let model = active_model.clone();
                    let tools_clone = if use_tools && !is_final_round {
                        tools.clone()
                    } else {
                        None
                    };
                    if use_tools && is_final_round {
                        msgs.push(serde_json::json!({
                            "role": "user",
                            "content": "SYSTEM NOTICE: Tool limit reached. Stop calling tools and write your final, structured answer for the user now based on everything you have already inspected."
                        }));
                    } else if use_tools && is_near_limit {
                        msgs.push(serde_json::json!({
                            "role": "user",
                            "content": "SYSTEM NOTICE: You are nearing the tool limit. Avoid extra lookups and write your answer for the user as soon as possible."
                        }));
                    }
                    let cancel_clone = cancel_flag.clone();

                    let attempt_res = blocking::unblock(move || {
                        send_chat_completion_http(
                            provider,
                            &api_key,
                            &model,
                            &msgs,
                            tools_clone.as_ref(),
                            token_saver,
                            &cancel_clone,
                        )
                    })
                    .await;

                    let Some(panel) = panel_weak.upgrade() else {
                        return;
                    };
                    if panel.imp().generation.get() != generation {
                        return;
                    }

                    match attempt_res {
                        Ok(reply) => break Ok(reply),
                        Err(ChatRequestError::Cancelled) => return,
                        Err(ChatRequestError::PayloadTooLarge { bytes }) => {
                            let mb = bytes as f64 / (1024.0 * 1024.0);
                            if trimmed_once {
                                break Err(ChatRequestError::NonRetryable(format!(
                                    "Request payload ({mb:.2} MB) still exceeds OpenRouter 8 MB limit after trimming."
                                )));
                            }
                            trimmed_once = true;
                            let trimmed = {
                                let mut hist = panel.imp().history.borrow_mut();
                                let did_trim = trim_history_for_payload_limit(&mut hist);
                                hist.push(serde_json::json!({
                                    "role": "user",
                                    "content": format!(
                                        "SYSTEM NOTICE: Your previous request payload was {mb:.2} MB, which exceeds OpenRouter's 8 MB limit. Embedded images / oversized tool outputs in the chat history were trimmed. Inspect at most 1 page at a time (e.g. `rnote_render_page` with `bitmap_scalefactor: 0.35` or `0.5`, or `rnote_list_pages` / `rnote_grep_pages`) instead of loading multiple large pages at once."
                                    )
                                }));
                                did_trim
                            };
                            panel.append_bubble(
                                "⚠ Limit",
                                &format!(
                                    "Payload ({mb:.2} MB) > 8 MB limit — {} and informed assistant.",
                                    if trimmed { "trimmed history" } else { "notified assistant" }
                                ),
                                true,
                            );
                            panel.set_status(&gettext("Payload > 8 MB, retrying trimmed request..."));
                        }
                        Err(ChatRequestError::Retryable(msg))
                            if retry_attempt < MAX_HTTP_RETRIES =>
                        {
                            retry_attempt += 1;
                            let delay_ms = RETRY_BASE_DELAY_MS * (retry_attempt as u64);
                            panel.set_status(&format!(
                                "Error ({msg}). Retrying {retry_attempt}/{MAX_HTTP_RETRIES} in {}s...",
                                delay_ms / 1000
                            ));
                            panel.append_bubble(
                                &format!("↻ Retry {retry_attempt}/{MAX_HTTP_RETRIES}"),
                                &msg,
                                true,
                            );
                            glib::timeout_future(Duration::from_millis(delay_ms)).await;
                        }
                        Err(e) => break Err(e),
                    }
                };

                let Some(panel) = panel_weak.upgrade() else {
                    return;
                };
                if panel.imp().generation.get() != generation {
                    return;
                }

                match resp {
                    Ok(reply) => {
                        if reply.tool_calls.is_empty() {
                            if let Some(text) = &reply.content {
                                panel.imp().history.borrow_mut().push(
                                    serde_json::json!({"role": "assistant", "content": text}),
                                );
                                panel.append_assistant_bubble(&gettext("Assistant"), text);
                            } else {
                                panel.append_bubble(
                                    &gettext("Assistant"),
                                    &gettext("(Empty response)"),
                                    false,
                                );
                            }
                            panel.set_status("");
                            panel.set_busy_ui(false);
                            return;
                        }

                        panel
                            .imp()
                            .history
                            .borrow_mut()
                            .push(reply.raw_message.clone());

                        if let Some(text) = &reply.content {
                            panel.append_bubble(&gettext("Assistant"), text, false);
                        }

                        let Some(canvas_weak) = origin_canvas_weak.as_ref().cloned() else {
                            panel.append_bubble(
                                &gettext("Tool"),
                                &gettext("Target note tab was closed or unavailable."),
                                true,
                            );
                            break;
                        };

                        let mut rendered_page_images: Vec<(usize, f64, String)> = Vec::new();
                        for tc in reply.tool_calls {
                            let raw_args = tc.function.arguments.trim();
                            let is_read_tool = matches!(
                                tc.function.name.as_str(),
                                "rnote_list_pages"
                                    | "rnote_read_page"
                                    | "rnote_grep_pages"
                                    | "rnote_render_page"
                                    | "rnote_inspect"
                            );
                            if is_read_tool
                                && !seen_read_calls
                                    .insert((tc.function.name.clone(), raw_args.to_string()))
                            {
                                panel.imp().history.borrow_mut().push(serde_json::json!({
                                    "role": "tool",
                                    "tool_call_id": tc.id,
                                    "content": serde_json::json!({
                                        "notice": "Already called with the same arguments earlier in this turn. Reuse the previous result and answer the user."
                                    }).to_string(),
                                }));
                                continue;
                            }

                            let parsed_args: Result<serde_json::Value, _> = if raw_args.is_empty() {
                                Ok(serde_json::json!({}))
                            } else {
                                serde_json::from_str(raw_args)
                            };

                            let exec_res = match parsed_args {
                                Err(parse_err) => Err(anyhow::anyhow!(
                                    "Invalid JSON arguments for '{}': {parse_err}",
                                    tc.function.name
                                )),
                                Ok(args) if tc.function.name == "rnote_add_html_graphic" => {
                                    let html = args
                                        .get("html")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("")
                                        .to_string();
                                    let css = args
                                        .get("css")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("")
                                        .to_string();
                                    let js = args
                                        .get("js")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("")
                                        .to_string();
                                    let x = args.get("x").and_then(|v| v.as_f64()).unwrap_or(f64::NAN);
                                    let y = args.get("y").and_then(|v| v.as_f64()).unwrap_or(f64::NAN);
                                    let width = args
                                        .get("width")
                                        .and_then(|v| v.as_f64())
                                        .unwrap_or(400.0);
                                    let height = args
                                        .get("height")
                                        .and_then(|v| v.as_f64())
                                        .unwrap_or(300.0);
                                    let animated = args.get("animated").and_then(|v| v.as_bool());
                                    let fps = args
                                        .get("fps")
                                        .and_then(|v| v.as_u64())
                                        .map(|n| n.clamp(1, 30) as u8)
                                        .unwrap_or(15);
                                    let duration_ms = args
                                        .get("duration_ms")
                                        .and_then(|v| v.as_u64())
                                        .map(|n| n.clamp(250, 15_000) as u32)
                                        .unwrap_or(3000);
                                    if html.is_empty()
                                        || !x.is_finite()
                                        || !y.is_finite()
                                        || !width.is_finite()
                                        || !height.is_finite()
                                    {
                                        Err(anyhow::anyhow!(
                                            "Missing or non-finite parameters for rnote_add_html_graphic"
                                        ))
                                    } else {
                                        let rendered = blocking::unblock(move || {
                                            rnote_engine::mcp::render_html_artifact_at(
                                                &html,
                                                &css,
                                                &js,
                                                x,
                                                y,
                                                width,
                                                height,
                                                animated,
                                                fps,
                                                duration_ms,
                                            )
                                        })
                                        .await;
                                        let Some(panel) = panel_weak.upgrade() else {
                                            return;
                                        };
                                        if panel.imp().generation.get() != generation {
                                            return;
                                        }
                                        match rendered {
                                            Ok(stroke) => match canvas_weak.upgrade() {
                                                Some(canvas) => match canvas.try_engine_mut() {
                                                    Ok(mut engine) => {
                                                        rnote_engine::mcp::insert_rendered_stroke(
                                                            &mut engine,
                                                            stroke,
                                                        )
                                                        .and_then(|(res, flags)| {
                                                            Ok((serde_json::to_value(res)?, flags))
                                                        })
                                                    }
                                                    Err(_) => Err(anyhow::anyhow!(
                                                        "Canvas engine is currently busy"
                                                    )),
                                                },
                                                None => Err(anyhow::anyhow!(
                                                    "Target canvas tab was closed"
                                                )),
                                            },
                                            Err(e) => Err(e),
                                        }
                                    }
                                }
                                Ok(args) if tc.function.name == "rnote_update_html_graphic" => {
                                    let stroke_id = args
                                        .get("stroke_id")
                                        .and_then(|v| v.as_u64());
                                    let html = args
                                        .get("html")
                                        .and_then(|v| v.as_str())
                                        .map(ToString::to_string);
                                    let css = args
                                        .get("css")
                                        .and_then(|v| v.as_str())
                                        .map(ToString::to_string);
                                    let js = args
                                        .get("js")
                                        .and_then(|v| v.as_str())
                                        .map(ToString::to_string);
                                    let width = args.get("width").and_then(|v| v.as_f64());
                                    let height = args.get("height").and_then(|v| v.as_f64());
                                    let animated = args.get("animated").and_then(|v| v.as_bool());
                                    let fps = args
                                        .get("fps")
                                        .and_then(|v| v.as_u64())
                                        .map(|n| n.clamp(1, 30) as u8);
                                    let duration_ms = args
                                        .get("duration_ms")
                                        .and_then(|v| v.as_u64())
                                        .map(|n| n.clamp(250, 15_000) as u32);
                                    if let Some(stroke_id) = stroke_id {
                                        let spec = match canvas_weak.upgrade() {
                                            Some(canvas) => match canvas.try_engine_ref() {
                                                Ok(engine) => {
                                                    rnote_engine::mcp::prepare_update_html_graphic(
                                                        &engine,
                                                        stroke_id,
                                                        html,
                                                        css,
                                                        js,
                                                        width,
                                                        height,
                                                        animated,
                                                        fps,
                                                        duration_ms,
                                                    )
                                                }
                                                Err(_) => Err(anyhow::anyhow!(
                                                    "Canvas engine is currently busy"
                                                )),
                                            },
                                            None => Err(anyhow::anyhow!(
                                                "Target canvas tab was closed"
                                            )),
                                        };
                                        match spec {
                                            Ok(spec) => {
                                                let rendered = blocking::unblock(move || {
                                                    rnote_engine::mcp::render_html_artifact_at(
                                                        &spec.html,
                                                        &spec.css,
                                                        &spec.js,
                                                        spec.x,
                                                        spec.y,
                                                        spec.width,
                                                        spec.height,
                                                        spec.animated,
                                                        spec.fps,
                                                        spec.duration_ms,
                                                    )
                                                })
                                                .await;
                                                let Some(panel) = panel_weak.upgrade() else {
                                                    return;
                                                };
                                                if panel.imp().generation.get() != generation {
                                                    return;
                                                }
                                                match rendered {
                                                    Ok(stroke) => match canvas_weak.upgrade() {
                                                        Some(canvas) => match canvas.try_engine_mut() {
                                                            Ok(mut engine) => {
                                                                rnote_engine::mcp::replace_rendered_stroke(
                                                                    &mut engine,
                                                                    stroke_id,
                                                                    stroke,
                                                                )
                                                                .and_then(|(res, flags)| {
                                                                    Ok((
                                                                        serde_json::to_value(res)?,
                                                                        flags,
                                                                    ))
                                                                })
                                                            }
                                                            Err(_) => Err(anyhow::anyhow!(
                                                                "Canvas engine is currently busy"
                                                            )),
                                                        },
                                                        None => Err(anyhow::anyhow!(
                                                            "Target canvas tab was closed"
                                                        )),
                                                    },
                                                    Err(e) => Err(e),
                                                }
                                            }
                                            Err(e) => Err(e),
                                        }
                                    } else {
                                        Err(anyhow::anyhow!(
                                            "Missing 'stroke_id' parameter for rnote_update_html_graphic"
                                        ))
                                    }
                                }
                                Ok(args) if tc.function.name == "rnote_edit_page" => {
                                    let page_index = args
                                        .get("page_index")
                                        .and_then(|v| v.as_u64())
                                        .map(|n| n as usize);
                                    let target = args.get("target").and_then(|v| v.as_str());
                                    let replacement = args.get("replacement").and_then(|v| v.as_str());
                                    if let (Some(page_index), Some(target), Some(replacement)) =
                                        (page_index, target, replacement)
                                    {
                                        let plan_res = match canvas_weak.upgrade() {
                                            Some(canvas) => match canvas.try_engine_ref() {
                                                Ok(engine) => {
                                                    rnote_engine::mcp::apply_edit_page_target(
                                                        &engine,
                                                        page_index,
                                                        target,
                                                        replacement,
                                                    )
                                                    .and_then(|new_html| {
                                                        rnote_engine::page_html::prepare_page_html_sync(
                                                            &engine,
                                                            page_index,
                                                            &new_html,
                                                        )
                                                    })
                                                }
                                                Err(_) => Err(anyhow::anyhow!(
                                                    "Canvas engine is currently busy"
                                                )),
                                            },
                                            None => Err(anyhow::anyhow!(
                                                "Target canvas tab was closed"
                                            )),
                                        };
                                        match plan_res {
                                            Ok(plan) => {
                                                let rendered = blocking::unblock(move || {
                                                    let arts = rnote_engine::page_html::render_plan_artifacts(&plan)?;
                                                    Ok::<_, anyhow::Error>((plan, arts))
                                                })
                                                .await;
                                                let Some(panel) = panel_weak.upgrade() else {
                                                    return;
                                                };
                                                if panel.imp().generation.get() != generation {
                                                    return;
                                                }
                                                match rendered {
                                                    Ok((plan, arts)) => match canvas_weak.upgrade() {
                                                        Some(canvas) => match canvas.try_engine_mut() {
                                                            Ok(mut engine) => {
                                                                rnote_engine::page_html::commit_page_html_sync(
                                                                    &mut engine,
                                                                    plan,
                                                                    arts,
                                                                )
                                                                .and_then(|(res, flags)| {
                                                                    Ok((
                                                                        serde_json::to_value(res)?,
                                                                        flags,
                                                                    ))
                                                                })
                                                            }
                                                            Err(_) => Err(anyhow::anyhow!(
                                                                "Canvas engine is currently busy"
                                                            )),
                                                        },
                                                        None => Err(anyhow::anyhow!(
                                                            "Target canvas tab was closed"
                                                        )),
                                                    },
                                                    Err(e) => Err(e),
                                                }
                                            }
                                            Err(e) => Err(e),
                                        }
                                    } else {
                                        Err(anyhow::anyhow!(
                                            "Missing 'page_index', 'target', or 'replacement' for rnote_edit_page"
                                        ))
                                    }
                                }
                                Ok(args) if tc.function.name == "rnote_write_page" => {
                                    let page_index = args
                                        .get("page_index")
                                        .and_then(|v| v.as_u64())
                                        .map(|n| n as usize);
                                    let html = args.get("html").and_then(|v| v.as_str());
                                    if let (Some(page_index), Some(html)) = (page_index, html) {
                                        let plan_res = match canvas_weak.upgrade() {
                                            Some(canvas) => match canvas.try_engine_ref() {
                                                Ok(engine) => {
                                                    rnote_engine::page_html::prepare_page_html_sync(
                                                        &engine,
                                                        page_index,
                                                        html,
                                                    )
                                                }
                                                Err(_) => Err(anyhow::anyhow!(
                                                    "Canvas engine is currently busy"
                                                )),
                                            },
                                            None => Err(anyhow::anyhow!(
                                                "Target canvas tab was closed"
                                            )),
                                        };
                                        match plan_res {
                                            Ok(plan) => {
                                                let rendered = blocking::unblock(move || {
                                                    let arts = rnote_engine::page_html::render_plan_artifacts(&plan)?;
                                                    Ok::<_, anyhow::Error>((plan, arts))
                                                })
                                                .await;
                                                let Some(panel) = panel_weak.upgrade() else {
                                                    return;
                                                };
                                                if panel.imp().generation.get() != generation {
                                                    return;
                                                }
                                                match rendered {
                                                    Ok((plan, arts)) => match canvas_weak.upgrade() {
                                                        Some(canvas) => match canvas.try_engine_mut() {
                                                            Ok(mut engine) => {
                                                                rnote_engine::page_html::commit_page_html_sync(
                                                                    &mut engine,
                                                                    plan,
                                                                    arts,
                                                                )
                                                                .and_then(|(res, flags)| {
                                                                    Ok((
                                                                        serde_json::to_value(res)?,
                                                                        flags,
                                                                    ))
                                                                })
                                                            }
                                                            Err(_) => Err(anyhow::anyhow!(
                                                                "Canvas engine is currently busy"
                                                            )),
                                                        },
                                                        None => Err(anyhow::anyhow!(
                                                            "Target canvas tab was closed"
                                                        )),
                                                    },
                                                    Err(e) => Err(e),
                                                }
                                            }
                                            Err(e) => Err(e),
                                        }
                                    } else {
                                        Err(anyhow::anyhow!(
                                            "Missing 'page_index' or 'html' for rnote_write_page"
                                        ))
                                    }
                                }
                                Ok(args) if tc.function.name == "rnote_render_page" => {
                                    if !is_vision_model(&active_model) {
                                        Err(anyhow::anyhow!(
                                            "Selected model '{}' is text-only and cannot view rendered pages. Switch to a vision-capable model (e.g. gemini-3.5-flash-lite, gemini-3.6-flash, anthropic/claude-sonnet-4, openai/gpt-4o).",
                                            active_model
                                        ))
                                    } else if let Some(page_index) =
                                        args.get("page_index").and_then(|v| v.as_u64())
                                    {
                                        let page_idx = page_index as usize;
                                        let scale = args
                                            .get("bitmap_scalefactor")
                                            .or_else(|| args.get("scale"))
                                            .and_then(|v| v.as_f64())
                                            .unwrap_or(if token_saver { 0.85 } else { 1.0 })
                                            .clamp(0.1, 3.0);
                                        let rx_res = match canvas_weak.upgrade() {
                                            Some(canvas) => match canvas.try_engine_ref() {
                                                Ok(engine) => {
                                                    Ok(engine.export_doc_page_png(page_idx, scale))
                                                }
                                                Err(_) => Err(anyhow::anyhow!(
                                                    "Canvas engine is currently busy"
                                                )),
                                            },
                                            None => Err(anyhow::anyhow!(
                                                "Target canvas tab was closed"
                                            )),
                                        };
                                        match rx_res {
                                            Ok(rx) => {
                                                let png_res = rx.await;
                                                let Some(panel) = panel_weak.upgrade() else {
                                                    return;
                                                };
                                                if panel.imp().generation.get() != generation {
                                                    return;
                                                }
                                                match png_res {
                                                    Ok(Ok(bytes)) => {
                                                        let b64_res = blocking::unblock(move || {
                                                            use base64::Engine as _;
                                                            compact_page_image_for_mode(
                                                                bytes,
                                                                token_saver,
                                                            )
                                                            .map(|compact| {
                                                                base64::engine::general_purpose::STANDARD
                                                                    .encode(compact)
                                                            })
                                                        })
                                                        .await;
                                                        match b64_res {
                                                            Some(b64) => {
                                                                rendered_page_images.push((
                                                                    page_idx,
                                                                    scale,
                                                                    b64,
                                                                ));
                                                                Ok((
                                                                    serde_json::json!({
                                                                        "page_index": page_idx,
                                                                        "bitmap_scalefactor": scale,
                                                                        "status": "rendered_image_attached"
                                                                    }),
                                                                    rnote_engine::WidgetFlags::default(),
                                                                ))
                                                            }
                                                            None => Err(anyhow::anyhow!(
                                                                "Failed to encode rendered page image for page_index {page_idx}"
                                                            )),
                                                        }
                                                    }
                                                    Ok(Err(e)) => Err(e),
                                                    Err(e) => Err(anyhow::anyhow!(
                                                        "Page PNG render channel closed: {e}"
                                                    )),
                                                }
                                            }
                                            Err(e) => Err(e),
                                        }
                                    } else {
                                        Err(anyhow::anyhow!(
                                            "Missing 'page_index' for rnote_render_page"
                                        ))
                                    }
                                }
                                Ok(args) => match canvas_weak.upgrade() {
                                    Some(canvas) => {
                                        let read_only = match canvas.try_engine_ref() {
                                            Ok(engine) => {
                                                rnote_engine::mcp::execute_engine_tool_ref(
                                                    &engine,
                                                    &tc.function.name,
                                                    &args,
                                                )
                                            }
                                            Err(_) => Some(Err(anyhow::anyhow!(
                                                "Canvas engine is currently busy"
                                            ))),
                                        };
                                        if let Some(res) = read_only {
                                            res
                                        } else {
                                            match canvas.try_engine_mut() {
                                                Ok(mut engine) => {
                                                    rnote_engine::mcp::execute_engine_tool(
                                                        &mut engine,
                                                        &tc.function.name,
                                                        &args,
                                                    )
                                                }
                                                Err(_) => Err(anyhow::anyhow!(
                                                    "Canvas engine is currently busy"
                                                )),
                                            }
                                        }
                                    }
                                    None => Err(anyhow::anyhow!("Target canvas tab was closed")),
                                },
                            };

                            let tool_content = match exec_res {
                                Ok((val, flags)) => {
                                    let should_redraw = flags.redraw || flags.store_modified;
                                    if let Some(canvas) = canvas_weak.upgrade() {
                                        canvas.emit_handle_widget_flags(flags);
                                        if should_redraw {
                                            canvas.queue_draw();
                                        }
                                    }
                                    panel.append_bubble(
                                        &format!("✓ {}", tc.function.name),
                                        "",
                                        true,
                                    );
                                    debug!("AI tool '{}' succeeded", tc.function.name);
                                    serde_json::to_string(&val).unwrap_or_else(|_| "{}".to_string())
                                }
                                Err(err) => {
                                    panel.append_bubble(
                                        &format!("✗ {}", tc.function.name),
                                        &err.to_string(),
                                        true,
                                    );
                                    serde_json::json!({"error": err.to_string()}).to_string()
                                }
                            };

                            panel.imp().history.borrow_mut().push(serde_json::json!({
                                "role": "tool",
                                "tool_call_id": tc.id,
                                "content": tool_content,
                            }));
                        }

                        if !rendered_page_images.is_empty() {
                            panel
                                .imp()
                                .pending_images
                                .borrow_mut()
                                .extend(rendered_page_images.drain(..));
                        }

                        panel.set_status(&gettext("Applying changes & continuing..."));
                    }
                    Err(e) => {
                        // Put the vision images back so a retry still has them.
                        panel
                            .imp()
                            .pending_images
                            .borrow_mut()
                            .extend(sent_images);
                        if round == 0 && let Some((b64, compacted)) = restore_selection {
                            panel.attach_prepared_selection_image(b64, compacted);
                        }
                        let err_str = e.to_string();
                        if is_model_not_found_error(&err_str) {
                            panel.append_bubble(
                                &gettext("Error"),
                                &format!(
                                    "Das gewählte Modell wurde nicht gefunden ({err_str}). Die Modellliste wird jetzt automatisch aktualisiert — bitte wähle in den Einstellungen ein verfügbares Modell."
                                ),
                                false,
                            );
                            panel.open_settings_and_refresh_models();
                        } else {
                            panel.append_bubble(&gettext("Error"), &err_str, false);
                        }
                        panel.set_status(&gettext("Request failed."));
                        panel.set_busy_ui(false);
                        return;
                    }
                }
            }

            if let Some(panel) = panel_weak.upgrade() {
                panel.append_bubble(
                    &gettext("Notice"),
                    &gettext("Stopped after reaching the maximum number of tool steps."),
                    true,
                );
                panel.set_status("");
                panel.set_busy_ui(false);
            }
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ai_chat_config_roundtrip_tempdir() {
        let dir = std::env::temp_dir().join(format!("rnote_ai_chat_test_{}", uuid::Uuid::new_v4()));
        let path = dir.join("rnote").join("ai_chat.json");
        let cfg = AiChatConfig {
            api_key: "sk-or-v1-test-key".to_string(),
            model: "anthropic/claude-sonnet-4".to_string(),
            include_context: false,
            ..Default::default()
        };
        save_config_to(&path, &cfg).expect("save config");
        let loaded = load_config_from(&path);
        assert_eq!(loaded, cfg);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_openrouter_models_and_tool_call_responses() {
        let models_json = r#"{"data":[{"id":"openai/gpt-4o-mini","name":"GPT-4o Mini"},{"id":"anthropic/claude-sonnet-4","name":"Claude Sonnet 4"}]}"#;
        let models = parse_models_response(models_json).expect("models");
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].id, "anthropic/claude-sonnet-4");
        assert_eq!(models[1].id, "openai/gpt-4o-mini");

        let chat_json = r#"{
            "choices": [{
                "message": {
                    "role": "assistant",
                    "content": null,
                    "tool_calls": [{
                        "id": "call_123",
                        "type": "function",
                        "function": {
                            "name": "rnote_add_text",
                            "arguments": "{\"text\":\"Hello\",\"x\":100,\"y\":120}"
                        }
                    }]
                }
            }]
        }"#;
        let parsed = parse_chat_completion_response(chat_json).expect("chat response");
        assert!(parsed.content.is_none());
        assert_eq!(parsed.tool_calls.len(), 1);
        assert_eq!(parsed.tool_calls[0].id, "call_123");
        assert_eq!(parsed.tool_calls[0].function.name, "rnote_add_text");
    }
    #[test]
    fn trims_images_and_large_tool_outputs_for_payload_limit() {
        let big_tool = "x".repeat(MAX_TOOL_RESULT_TRIM_CHARS + 500);
        let mut history = vec![
            serde_json::json!({
                "role": "user",
                "content": [
                    {"type": "text", "text": "Rendered Rnote page image(s): page_index 1 (scale 0.5)"},
                    {"type": "image_url", "image_url": {"url": "data:image/png;base64,AAAA"}}
                ]
            }),
            serde_json::json!({
                "role": "tool",
                "tool_call_id": "call_1",
                "content": big_tool
            }),
        ];

        assert!(trim_history_for_payload_limit(&mut history));
        let user_text = history[0]["content"].as_str().expect("stringified user msg");
        assert!(user_text.contains("omitted because request exceeded OpenRouter 8 MB limit"));
        let tool_text = history[1]["content"].as_str().expect("trimmed tool msg");
        assert!(tool_text.len() < MAX_TOOL_RESULT_TRIM_CHARS + 200);
        assert!(tool_text.contains("truncated from"));
        assert!(!trim_history_for_payload_limit(&mut history));
    }
    #[test]
    fn trims_json_arrays_and_strings() {
        let mut value = serde_json::json!({
            "items": [1, 2, 3, 4, 5],
            "text": "abcdefghij",
            "nested": { "text": "0123456789" }
        });
        trim_json_value(&mut value, 2, 4);
        assert_eq!(value["items"].as_array().unwrap().len(), 2);
        assert!(value["text"].as_str().unwrap().starts_with("abcd"));
        assert!(value["nested"]["text"].as_str().unwrap().starts_with("0123"));
    }

    #[test]
    fn sanitizes_history_images() {
        let mut message = serde_json::json!({
            "role": "user",
            "content": [
                { "type": "text", "text": "page 4" },
                { "type": "image_url", "image_url": { "url": "data:image/png;base64,AAAA" } }
            ]
        });
        sanitize_history_images(&mut message);
        assert!(message.to_string().contains("image omitted"));
        assert!(!message.to_string().contains("image_url"));
    }

    #[test]
    fn compacts_large_page_image_and_preserves_color() {
        let source = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            1600,
            2200,
            image::Rgb([220, 30, 40]),
        ));
        let mut bytes = Vec::new();
        source
            .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
            .unwrap();
        let compact = super::compact_page_image(bytes).expect("compact image");
        let decoded = image::load_from_memory(&compact).expect("decode compact image");
        assert!(decoded.width() <= super::MAX_PAGE_IMAGE_DIM);
        assert!(decoded.height() <= super::MAX_PAGE_IMAGE_DIM);
        assert!(decoded.color().has_color(), "rendered page must keep color");
    }

    #[test]
    fn history_window_starts_at_turn_boundary() {
        let mut history = Vec::new();
        for index in 0..20 {
            history.push(serde_json::json!({"role": "user", "content": format!("u{index}")}));
            history.push(serde_json::json!({
                "role": "assistant",
                "tool_calls": [{"id": "c", "function": {"name": "rnote_read_page", "arguments": "{}"}}]
            }));
            history.push(serde_json::json!({"role": "tool", "tool_call_id": "c", "content": "ok"}));
        }
        let window = super::select_history_window(&history);
        assert!(window.len() <= super::MAX_HISTORY_MESSAGES);
        assert_ne!(
            window[0].get("role").and_then(|r| r.as_str()),
            Some("tool"),
            "history must not start with an orphan tool message"
        );
    }

    #[test]
    fn trim_history_keeps_tool_arguments_intact() {
        let long_args = "x".repeat(9000);
        let mut message = serde_json::json!({
            "role": "assistant",
            "content": null,
            "tool_calls": [{
                "id": "call_1",
                "function": { "name": "rnote_write_page", "arguments": long_args.clone() }
            }]
        });
        super::trim_history_value(&mut message, 32, super::MAX_HISTORY_STRING_CHARS);
        assert_eq!(
            message["tool_calls"][0]["function"]["arguments"]
                .as_str()
                .unwrap()
                .len(),
            long_args.len()
        );
    }

    #[cfg(unix)]
    #[test]
    fn saved_config_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("rnote-aichat-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("ai_chat.json");
        let cfg = super::AiChatConfig {
            api_key: "test-key".to_string(),
            ..Default::default()
        };
        super::save_config_to(&path, &cfg).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "config must be private");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn accepts_object_tool_arguments() {
        let json = r#"{
            "choices": [{
                "message": {
                    "content": null,
                    "tool_calls": [{
                        "function": {
                            "name": "rnote_add_text",
                            "arguments": {"text": "hallo", "x": 10}
                        }
                    }]
                }
            }]
        }"#;
        let parsed = super::parse_chat_completion_response(json).expect("response");
        assert_eq!(parsed.tool_calls.len(), 1);
        assert!(parsed.tool_calls[0].function.arguments.contains("hallo"));
    }

    #[test]
    fn detects_vision_models() {
        assert!(super::is_vision_model("nvidia/nemotron-3.5-super-vl:free"));
        assert!(super::is_vision_model("google/gemini-2.5-flash"));
        assert!(super::is_vision_model("google/gemma-3-27b-it:free"));
        assert!(!super::is_vision_model("deepseek/deepseek-chat"));
    }

    #[test]
    fn parses_vision_index_json_and_plaintext_fallback() {
        let fenced = "```json\n{\"lines\":[{\"t\":\"Satz des Pythagoras\",\"y\":0.2,\"x0\":0.1,\"x1\":0.7},{\"text\":\"Handschrift Notiz\",\"y\":0.5}]}\n```";
        let (text, words) = super::parse_vision_index_response(fenced);
        assert!(text.contains("Pythagoras"));
        assert!(text.contains("Handschrift Notiz"));
        assert_eq!(words.len(), 5);
        assert_eq!(words[2].text, "Pythagoras");
        assert!(words[2].norm_bounds[0] > 0.2);

        let plain = "Erste Zeile Handschrift\nZweite Zeile PDF";
        let (text2, words2) = super::parse_vision_index_response(plain);
        assert!(text2.contains("Erste Zeile Handschrift"));
        assert_eq!(words2.len(), 6);
    }

    #[test]
    fn gemini_config_defaults_and_token_saver_tool_gating() {
        let cfg = AiChatConfig::default();
        assert_eq!(cfg.provider, AiProvider::OpenRouter);
        assert!(cfg.token_saver);
        assert_eq!(cfg.gemini_model, "gemini-3.5-flash-lite");

        // Legacy JSON without Gemini fields deserializes cleanly.
        let legacy: AiChatConfig =
            serde_json::from_str(r#"{"api_key":"k","model":"m","include_context":true}"#).unwrap();
        assert_eq!(legacy.provider, AiProvider::OpenRouter);
        assert!(legacy.token_saver);
        assert_eq!(legacy.gemini_model, "gemini-3.5-flash-lite");

        // Gemini model list filters non-chat entries and strips `models/`.
        let gemini_models_json = r#"{"data":[
            {"id":"models/gemini-3.5-flash-lite","name":"Gemini 3.5 Flash-Lite"},
            {"id":"models/gemini-3.6-flash","name":"Gemini 3.6 Flash"},
            {"id":"models/text-embedding-004","name":"Embedding"}
        ]}"#;
        let parsed = parse_models_response_for_provider(AiProvider::Gemini, gemini_models_json)
            .expect("gemini models");
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].id, "gemini-3.5-flash-lite");
        assert_eq!(parsed[1].id, "gemini-3.6-flash");

        // Token-Sparmodus skips heavy tools on normal web/Lasso queries.
        assert!(!prompt_needs_note_tools(
            "Erkläre mir die Mitternachtsformel kurz.",
            false
        ));
        assert!(!prompt_needs_note_tools(
            "Fasse den markierten Ausschnitt kurz zusammen.",
            true
        ));
        assert!(prompt_needs_note_tools(
            "Erstelle dazu eine passende HTML-Animation.",
            true
        ));
        assert!(prompt_needs_note_tools(
            "Fasse Seite 3 zusammen.",
            false
        ));
        assert!(is_model_not_found_error("HTTP 404: models/gemini-x is not found"));
        assert!(is_model_not_found_error("No endpoints found for foo/bar"));
        assert!(!is_model_not_found_error("Rate limit exceeded (429)"));

        // Error extraction handles both object and array Gemini payloads.
        assert_eq!(
            extract_api_error_message(r#"{"error":{"message":"Bad field reasoning_effort"}}"#)
                .as_deref(),
            Some("Bad field reasoning_effort")
        );
        assert_eq!(
            extract_api_error_message(r#"[{"error":{"code":400,"message":"Unknown name reasoning_effort"}}]"#)
                .as_deref(),
            Some("Unknown name reasoning_effort")
        );
        assert!(is_reasoning_effort_unsupported_error(
            "Google Gemini HTTP 400: Unknown name reasoning_effort"
        ));
    }
}
