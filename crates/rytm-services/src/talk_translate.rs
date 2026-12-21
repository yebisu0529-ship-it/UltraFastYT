use std::{
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Mutex,
    time::Duration,
};

use reqwest::{Client, StatusCode, Url};
use rytm_core::{TalkTranslateRequest, TalkTranslateResponse, TalkTranslateStatus};
pub use rytm_core::{
    CaptionParagraph, PLAMO_CREDIT_FOOTER, PLAMO_CREDIT_LINE, format_talk_export,
    group_vtt_into_paragraphs, normalize_caption_text, split_chat_bubbles,
};
use serde_json::{Value, json};

pub const DEFAULT_PLAMO_ENDPOINT: &str = "http://127.0.0.1:17860";
pub const DEFAULT_PLAMO_PORT: u16 = 17860;
pub const PLAMO_ENGINE_LABEL: &str = "PLaMo 3 Translate (Local)";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlamoInstallInfo {
    pub settings_path: PathBuf,
    pub llama_server: PathBuf,
    pub model: PathBuf,
    pub template: Option<PathBuf>,
    pub endpoint: String,
    pub port: u16,
    pub gpu_layers: u64,
    pub model_name: String,
}

#[cfg(windows)]
fn apply_no_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt as _;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn apply_no_window(_cmd: &mut Command) {}

/// Strictly validate that an endpoint URL targets loopback HTTP (`127.0.0.1`, `localhost`, or `[::1]`)
/// with no embedded credentials, query string, fragment, or non-root path.
pub fn validate_loopback_endpoint(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(DEFAULT_PLAMO_ENDPOINT.to_string());
    }
    let parsed = Url::parse(trimmed).map_err(|e| format!("invalid endpoint URL: {e}"))?;
    if parsed.scheme() != "http" {
        return Err("local PLaMo endpoint must use http://".to_string());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("endpoint URL must not include credentials".to_string());
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err("endpoint URL must not include query or fragment".to_string());
    }
    if !parsed.path().is_empty() && parsed.path() != "/" {
        return Err("endpoint URL must not include a path".to_string());
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| "endpoint URL is missing a host".to_string())?;
    let is_loopback =
        host == "127.0.0.1" || host.eq_ignore_ascii_case("localhost") || host == "[::1]";
    if !is_loopback {
        return Err(format!(
            "refusing non-loopback Talk Translate endpoint host '{host}'"
        ));
    }
    let port = parsed.port().unwrap_or(DEFAULT_PLAMO_PORT);
    let canonical_host = if host.eq_ignore_ascii_case("localhost") {
        "localhost"
    } else {
        host
    };
    Ok(format!("http://{canonical_host}:{port}"))
}

fn display_model_name(model: &Path) -> String {
    let raw = model.to_string_lossy();
    let cleaned = raw.strip_prefix("\\\\?\\").unwrap_or(&raw);
    Path::new(cleaned)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("plamo-translate")
        .to_string()
}

fn plamo_settings_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(override_path) = std::env::var_os("RYTM_PLAMO_SETTINGS") {
        let p = PathBuf::from(override_path);
        if !p.as_os_str().is_empty() {
            out.push(p);
        }
    }
    #[cfg(windows)]
    if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
        out.push(
            PathBuf::from(local_app_data)
                .join("LocalTools")
                .join("PlamoTranslate")
                .join("data")
                .join("settings.json"),
        );
    }
    out
}

/// Discover an existing local `PlamoTranslate` installation from `%LOCALAPPDATA%\LocalTools\PlamoTranslate\data\settings.json`.
pub fn discover_plamo_installation() -> Option<PlamoInstallInfo> {
    for candidate in plamo_settings_candidates() {
        let Ok(raw) = std::fs::read_to_string(&candidate) else {
            continue;
        };
        let Ok(json) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        let Some(llama_str) = json.get("llama_server").and_then(Value::as_str) else {
            continue;
        };
        let Some(model_str) = json.get("model").and_then(Value::as_str) else {
            continue;
        };
        let llama_server = PathBuf::from(llama_str.trim());
        let model = PathBuf::from(model_str.trim());
        if !llama_server.is_file() || !model.is_file() {
            continue;
        }
        let template = json
            .get("template")
            .and_then(Value::as_str)
            .map(|s| PathBuf::from(s.trim()))
            .filter(|p| p.is_file());
        let raw_endpoint = json
            .get("translation")
            .and_then(|v| v.get("endpoint"))
            .and_then(Value::as_str)
            .unwrap_or(DEFAULT_PLAMO_ENDPOINT);
        let endpoint = validate_loopback_endpoint(raw_endpoint)
            .unwrap_or_else(|_| DEFAULT_PLAMO_ENDPOINT.to_string());
        let port = Url::parse(&endpoint)
            .ok()
            .and_then(|u| u.port())
            .unwrap_or(DEFAULT_PLAMO_PORT);
        let gpu_layers = json
            .get("gpu_layers")
            .and_then(Value::as_u64)
            .unwrap_or(99);
        let model_name = display_model_name(&model);
        return Some(PlamoInstallInfo {
            settings_path: candidate,
            llama_server,
            model,
            template,
            endpoint,
            port,
            gpu_layers,
            model_name,
        });
    }
    None
}

/// Build the PFML3 translation prompt expected by PLaMo 3 Translate (`plamo-3-translate-8b`).
pub fn build_pfml3_prompt(text: &str, src_lang: &str, dst_lang: &str) -> String {
    format!(
        "<|plamo:op|>dataset\ntranslation\n<|plamo:op|>input lang={src_lang}\n{text}\n<|plamo:op|>output lang={dst_lang}\n"
    )
}

fn clean_plamo_output(raw: &str) -> String {
    let cut = raw
        .find("<|plamo:")
        .map_or(raw, |idx| &raw[..idx]);
    cut.trim().to_string()
}

pub struct PlamoServerManager {
    client: Client,
    probe_client: Client,
    managed_child: Mutex<Option<Child>>,
}

impl Default for PlamoServerManager {
    fn default() -> Self {
        Self::new()
    }
}

impl PlamoServerManager {
    pub fn new() -> Self {
        let client = Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap_or_else(|_| Client::new());
        let probe_client = Client::builder()
            .no_proxy()
            .timeout(Duration::from_millis(1500))
            .build()
            .unwrap_or_else(|_| Client::new());
        Self {
            client,
            probe_client,
            managed_child: Mutex::new(None),
        }
    }

    fn managed_alive(&self) -> bool {
        let Ok(mut guard) = self.managed_child.lock() else {
            return false;
        };
        let Some(child) = guard.as_mut() else {
            return false;
        };
        match child.try_wait() {
            Ok(None) => true,
            Ok(Some(_)) | Err(_) => {
                *guard = None;
                false
            }
        }
    }

    async fn is_running(&self, endpoint: &str) -> bool {
        let url = format!("{endpoint}/health");
        self.probe_client
            .get(&url)
            .send()
            .await
            .is_ok_and(|resp| resp.status().is_success())
    }

    fn resolve_endpoint(&self, configured: Option<&str>, install: Option<&PlamoInstallInfo>) -> Result<String, String> {
        let candidate = configured
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| install.map(|i| i.endpoint.as_str()))
            .unwrap_or(DEFAULT_PLAMO_ENDPOINT);
        validate_loopback_endpoint(candidate)
    }

    pub async fn status(&self, configured_endpoint: Option<&str>) -> TalkTranslateStatus {
        let install = discover_plamo_installation();
        let endpoint = match self.resolve_endpoint(configured_endpoint, install.as_ref()) {
            Ok(url) => url,
            Err(err) => {
                return TalkTranslateStatus {
                    installed: install.is_some(),
                    running: false,
                    managed_by_app: self.managed_alive(),
                    endpoint: DEFAULT_PLAMO_ENDPOINT.to_string(),
                    model_name: install.as_ref().map(|i| i.model_name.clone()),
                    engine_label: PLAMO_ENGINE_LABEL.to_string(),
                    credit: PLAMO_CREDIT_LINE.to_string(),
                    error: Some(err),
                };
            }
        };
        let running = self.is_running(&endpoint).await;
        TalkTranslateStatus {
            installed: install.is_some(),
            running,
            managed_by_app: self.managed_alive(),
            endpoint,
            model_name: install.map(|i| i.model_name),
            engine_label: PLAMO_ENGINE_LABEL.to_string(),
            credit: PLAMO_CREDIT_LINE.to_string(),
            error: None,
        }
    }

    pub async fn start(&self, configured_endpoint: Option<&str>) -> Result<TalkTranslateStatus, String> {
        let install = discover_plamo_installation();
        let endpoint = self.resolve_endpoint(configured_endpoint, install.as_ref())?;
        if self.is_running(&endpoint).await {
            return Ok(self.status(Some(&endpoint)).await);
        }
        let info = install.ok_or_else(|| {
            "Local PLaMoTranslate runtime/model not found under %LOCALAPPDATA%\\LocalTools\\PlamoTranslate".to_string()
        })?;
        let port = Url::parse(&endpoint)
            .ok()
            .and_then(|u| u.port())
            .unwrap_or(info.port);

        let mut cmd = Command::new(&info.llama_server);
        cmd.args([
            "-m",
            &info.model.to_string_lossy(),
            "--port",
            &port.to_string(),
            "--host",
            "127.0.0.1",
            "-c",
            "4096",
            "-ngl",
            &info.gpu_layers.to_string(),
        ]);
        if let Some(tpl) = &info.template {
            cmd.args(["--jinja", "--chat-template-file", &tpl.to_string_lossy()]);
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        apply_no_window(&mut cmd);

        let child = cmd
            .spawn()
            .map_err(|e| format!("failed to launch local PLaMo llama-server: {e}"))?;
        if let Ok(mut guard) = self.managed_child.lock() {
            if let Some(mut old) = guard.take() {
                let _ = old.kill();
                let _ = old.wait();
            }
            *guard = Some(child);
        }

        for _ in 0..60 {
            if self.is_running(&endpoint).await {
                break;
            }
            if !self.managed_alive() {
                return Err("local PLaMo llama-server exited during startup".to_string());
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        Ok(self.status(Some(&endpoint)).await)
    }

    pub fn stop_if_managed(&self) {
        if let Ok(mut guard) = self.managed_child.lock()
            && let Some(mut child) = guard.take()
        {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    pub async fn stop(&self, configured_endpoint: Option<&str>) -> TalkTranslateStatus {
        self.stop_if_managed();
        self.status(configured_endpoint).await
    }

    async fn run_completion(&self, endpoint: &str, prompt: &str, src: &str, dst: &str, text: &str) -> Result<String, String> {
        let comp_url = format!("{endpoint}/v1/completions");
        let comp_body = json!({
            "prompt": prompt,
            "temperature": 0.0,
            "max_tokens": 512,
            "stop": ["<|plamo:op|>", "<|plamo:eos|>"],
        });
        let resp = self
            .client
            .post(&comp_url)
            .json(&comp_body)
            .send()
            .await
            .map_err(|e| format!("PLaMo local server unreachable at {endpoint}: {e}"))?;

        if matches!(
            resp.status(),
            StatusCode::BAD_REQUEST | StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED
        ) {
            let chat_url = format!("{endpoint}/v1/chat/completions");
            let chat_body = json!({
                "messages": [
                    {
                        "role": "system",
                        "content": format!("Translate from {src} to natural conversational {dst}. Return only the translation.")
                    },
                    {
                        "role": "user",
                        "content": text
                    }
                ],
                "temperature": 0.0,
                "max_tokens": 512,
            });
            let chat_resp = self
                .client
                .post(&chat_url)
                .json(&chat_body)
                .send()
                .await
                .map_err(|e| format!("PLaMo chat fallback failed: {e}"))?;
            if !chat_resp.status().is_success() {
                return Err(format!("PLaMo server returned HTTP {}", chat_resp.status()));
            }
            let payload: Value = chat_resp
                .json()
                .await
                .map_err(|e| format!("invalid PLaMo chat JSON: {e}"))?;
            let content = payload["choices"][0]["message"]["content"]
                .as_str()
                .unwrap_or_default();
            return Ok(clean_plamo_output(content));
        }

        if !resp.status().is_success() {
            return Err(format!("PLaMo server returned HTTP {}", resp.status()));
        }
        let payload: Value = resp
            .json()
            .await
            .map_err(|e| format!("invalid PLaMo response JSON: {e}"))?;
        let text_out = payload["choices"][0]["text"]
            .as_str()
            .or_else(|| payload["content"].as_str())
            .unwrap_or_default();
        Ok(clean_plamo_output(text_out))
    }

    pub async fn translate(
        &self,
        configured_endpoint: Option<&str>,
        req: TalkTranslateRequest,
    ) -> Result<TalkTranslateResponse, String> {
        let install = discover_plamo_installation();
        let chosen = req
            .endpoint
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or(configured_endpoint);
        let endpoint = self.resolve_endpoint(chosen, install.as_ref())?;
        let source_text = normalize_caption_text(&req.text);
        if source_text.is_empty() {
            return Err("text must not be empty".to_string());
        }

        let src_lang = req
            .source_lang
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("English");
        let dst_lang = req
            .target_lang
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Japanese");

        let prompt1 = build_pfml3_prompt(&source_text, src_lang, dst_lang);
        let mut translated = self
            .run_completion(&endpoint, &prompt1, src_lang, dst_lang, &source_text)
            .await?;

        if req.easy_japanese
            && !translated.is_empty()
            && (dst_lang.eq_ignore_ascii_case("Japanese") || dst_lang.eq_ignore_ascii_case("ja"))
        {
            let prompt2 = build_pfml3_prompt(&translated, "Japanese", "Japanese(easy)");
            if let Ok(easy) = self
                .run_completion(&endpoint, &prompt2, "Japanese", "easy Japanese", &translated)
                .await
                && !easy.is_empty()
            {
                translated = easy;
            }
        }

        if translated.is_empty() {
            return Err("PLaMo returned an empty translation".to_string());
        }

        let bubbles = split_chat_bubbles(&translated, 60);
        Ok(TalkTranslateResponse {
            ok: true,
            translated,
            bubbles,
            source_text,
            engine: PLAMO_ENGINE_LABEL.to_string(),
            credit: PLAMO_CREDIT_LINE.to_string(),
        })
    }
}

impl Drop for PlamoServerManager {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.managed_child.lock()
            && let Some(mut child) = guard.take()
        {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_endpoint_validation_allows_only_local_http() {
        assert_eq!(
            validate_loopback_endpoint("").unwrap(),
            "http://127.0.0.1:17860"
        );
        assert_eq!(
            validate_loopback_endpoint("http://127.0.0.1:17860/").unwrap(),
            "http://127.0.0.1:17860"
        );
        assert_eq!(
            validate_loopback_endpoint("http://localhost:18000").unwrap(),
            "http://localhost:18000"
        );
        assert_eq!(
            validate_loopback_endpoint("http://[::1]:17860").unwrap(),
            "http://[::1]:17860"
        );
        assert!(validate_loopback_endpoint("https://127.0.0.1:17860").is_err());
        assert!(validate_loopback_endpoint("http://example.com:17860").is_err());
        assert!(validate_loopback_endpoint("http://192.168.1.5:17860").is_err());
        assert!(validate_loopback_endpoint("http://user@127.0.0.1:17860").is_err());
        assert!(validate_loopback_endpoint("http://127.0.0.1:17860/v1").is_err());
    }

    #[test]
    fn pfml3_prompt_matches_plamo3_specification() {
        assert_eq!(
            build_pfml3_prompt("Hello world", "English", "Japanese"),
            "<|plamo:op|>dataset\ntranslation\n<|plamo:op|>input lang=English\nHello world\n<|plamo:op|>output lang=Japanese\n"
        );
    }
}
