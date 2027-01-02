use std::{
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Mutex,
    time::Duration,
};

use reqwest::{Client, StatusCode, Url};
pub use rytm_core::{
    CaptionParagraph, PLAMO_CREDIT_FOOTER, PLAMO_CREDIT_LINE, format_talk_export,
    group_vtt_into_paragraphs, normalize_caption_text, split_chat_bubbles,
};
use rytm_core::{TalkTranslateRequest, TalkTranslateResponse, TalkTranslateStatus};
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
        let gpu_layers = json.get("gpu_layers").and_then(Value::as_u64).unwrap_or(99);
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
    let cut = raw.find("<|plamo:").map_or(raw, |idx| &raw[..idx]);
    cut.trim().to_string()
}

trait ServerProcess {
    fn alive(&mut self) -> std::io::Result<bool>;
    fn kill(&mut self);
    fn wait(&mut self);
}

impl ServerProcess for Child {
    fn alive(&mut self) -> std::io::Result<bool> {
        self.try_wait().map(|status| status.is_none())
    }

    fn kill(&mut self) {
        let _ = Child::kill(self);
    }

    fn wait(&mut self) {
        let _ = Child::wait(self);
    }
}

struct ManagedChild {
    endpoint: String,
    process: Box<dyn ServerProcess + Send>,
}

#[derive(Default)]
struct ServerState {
    generation: u64,
    shutdown: bool,
    child: Option<ManagedChild>,
}

impl ServerState {
    fn check_start(&self, generation: u64) -> Result<(), String> {
        if self.shutdown || self.generation != generation {
            return Err("local PLaMo startup stopped".into());
        }
        Ok(())
    }

    fn reap(&mut self) {
        if let Some(mut child) = self.child.take() {
            child.process.kill();
            child.process.wait();
        }
    }

    fn alive(&mut self) -> Result<bool, String> {
        let Some(child) = self.child.as_mut() else {
            return Ok(false);
        };
        match child.process.alive() {
            Ok(true) => Ok(true),
            Ok(false) => {
                self.child = None;
                Ok(false)
            }
            Err(e) => Err(format!("failed to check local PLaMo llama-server: {e}")),
        }
    }
}

struct PendingStart<'a> {
    manager: &'a PlamoServerManager,
    owns_child: bool,
}

impl Drop for PendingStart<'_> {
    fn drop(&mut self) {
        if self.owns_child {
            self.manager.state().reap();
        }
    }
}

pub struct PlamoServerManager {
    client: Client,
    probe_client: Client,
    lifecycle: tokio::sync::Mutex<()>,
    state: Mutex<ServerState>,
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
            lifecycle: tokio::sync::Mutex::new(()),
            state: Mutex::default(),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, ServerState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn managed_alive(&self, endpoint: &str) -> bool {
        let mut state = self.state();
        state.child.as_ref().is_some_and(|c| c.endpoint == endpoint)
            && state.alive().unwrap_or(false)
    }

    async fn is_running(&self, endpoint: &str) -> bool {
        let url = format!("{endpoint}/health");
        self.probe_client
            .get(&url)
            .send()
            .await
            .is_ok_and(|resp| resp.status().is_success())
    }

    fn resolve_endpoint(
        &self,
        configured: Option<&str>,
        install: Option<&PlamoInstallInfo>,
    ) -> Result<String, String> {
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
                    managed_by_app: false,
                    endpoint: DEFAULT_PLAMO_ENDPOINT.to_string(),
                    model_name: install.as_ref().map(|i| i.model_name.clone()),
                    engine_label: PLAMO_ENGINE_LABEL.to_string(),
                    credit: PLAMO_CREDIT_LINE.to_string(),
                    error: Some(err),
                };
            }
        };
        let running = self.is_running(&endpoint).await;
        let managed = self.managed_alive(&endpoint);
        Self::status_snapshot(install, endpoint, running, managed)
    }

    fn status_snapshot(
        install: Option<PlamoInstallInfo>,
        endpoint: String,
        running: bool,
        managed_by_app: bool,
    ) -> TalkTranslateStatus {
        TalkTranslateStatus {
            installed: install.is_some(),
            running,
            managed_by_app,
            endpoint,
            model_name: install.map(|i| i.model_name),
            engine_label: PLAMO_ENGINE_LABEL.to_string(),
            credit: PLAMO_CREDIT_LINE.to_string(),
            error: None,
        }
    }

    pub async fn start(
        &self,
        configured_endpoint: Option<&str>,
    ) -> Result<TalkTranslateStatus, String> {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        let install = discover_plamo_installation();
        let endpoint = self.resolve_endpoint(configured_endpoint, install.as_ref())?;
        let managed = self
            .start_until(
                &endpoint,
                deadline,
                || self.is_running(&endpoint),
                || Self::launch(&endpoint, install.as_ref()),
            )
            .await?;
        Ok(Self::status_snapshot(install, endpoint, true, managed))
    }

    async fn start_until<F: std::future::Future<Output = bool>>(
        &self,
        endpoint: &str,
        deadline: tokio::time::Instant,
        mut probe: impl FnMut() -> F,
        launch: impl FnOnce() -> Result<Box<dyn ServerProcess + Send>, String>,
    ) -> Result<bool, String> {
        let timeout = || "local PLaMo llama-server startup timed out".to_string();
        let generation = self.state().generation;
        let _lock = tokio::time::timeout_at(deadline, self.lifecycle.lock())
            .await
            .map_err(|_| timeout())?;
        {
            let mut state = self.state();
            state.check_start(generation)?;
            if tokio::time::Instant::now() >= deadline {
                return Err(timeout());
            }
            if state.child.as_ref().is_some_and(|c| c.endpoint != endpoint) {
                state.reap();
            }
        }
        let mut pending = PendingStart {
            manager: self,
            owns_child: false,
        };
        let mut launch = Some(launch);
        loop {
            if tokio::time::Instant::now() >= deadline {
                return Err(timeout());
            }
            let ready = tokio::time::timeout_at(deadline, probe())
                .await
                .map_err(|_| timeout())?;
            let spawned = {
                let mut state = self.state();
                state.check_start(generation)?;
                let alive = state.alive()?;
                if tokio::time::Instant::now() >= deadline {
                    return Err(timeout());
                }
                if pending.owns_child && !alive {
                    return Err("local PLaMo llama-server exited during startup".into());
                }
                if ready {
                    pending.owns_child = false;
                    return Ok(alive);
                }
                if !alive {
                    let spawn = launch.take().ok_or("local PLaMo startup interrupted")?;
                    state.child = Some(ManagedChild {
                        endpoint: endpoint.to_owned(),
                        process: spawn()?,
                    });
                    pending.owns_child = true;
                }
                !alive
            };
            if !spawned {
                tokio::time::sleep_until(
                    deadline.min(tokio::time::Instant::now() + Duration::from_millis(250)),
                )
                .await;
            }
        }
    }

    fn launch(
        endpoint: &str,
        install: Option<&PlamoInstallInfo>,
    ) -> Result<Box<dyn ServerProcess + Send>, String> {
        let info = install.ok_or_else(|| {
            "Local PLaMoTranslate runtime/model not found under %LOCALAPPDATA%\\LocalTools\\PlamoTranslate".to_string()
        })?;
        let port = Url::parse(endpoint)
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
        Ok(Box::new(child))
    }

    pub fn shutdown(&self) {
        let mut state = self.state();
        state.shutdown = true;
        state.reap();
    }

    pub fn stop_if_managed(&self) {
        let mut state = self.state();
        state.generation = state.generation.wrapping_add(1);
        state.reap();
    }

    pub async fn stop(&self, configured_endpoint: Option<&str>) -> TalkTranslateStatus {
        let _lock = self.lifecycle.lock().await;
        self.stop_if_managed();
        self.status(configured_endpoint).await
    }

    async fn run_completion(
        &self,
        endpoint: &str,
        prompt: &str,
        src: &str,
        dst: &str,
        text: &str,
    ) -> Result<String, String> {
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
                .run_completion(
                    &endpoint,
                    &prompt2,
                    "Japanese",
                    "easy Japanese",
                    &translated,
                )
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
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        future::{pending, poll_fn, ready},
        sync::Arc,
        task::Poll,
    };
    use tokio::time::Instant;

    const A: &str = DEFAULT_PLAMO_ENDPOINT;
    const B: &str = "http://127.0.0.1:18234";

    #[derive(Clone, Default)]
    struct Fake(Arc<Mutex<Vec<&'static str>>>);

    impl Fake {
        fn spawn(&self) -> Result<Box<dyn ServerProcess + Send>, String> {
            self.0.lock().unwrap().push("spawn");
            Ok(Box::new(self.clone()))
        }
    }

    impl ServerProcess for Fake {
        fn alive(&mut self) -> std::io::Result<bool> {
            match self.0.lock().unwrap().last() {
                Some(&"error") => Err(std::io::Error::other("fake process error")),
                Some(&"exit") => Ok(false),
                _ => Ok(true),
            }
        }
        fn kill(&mut self) {
            self.0.lock().unwrap().push("kill");
        }
        fn wait(&mut self) {
            self.0.lock().unwrap().push("wait");
        }
    }

    async fn assert_pending<F: Future>(mut f: std::pin::Pin<&mut F>) {
        poll_fn(|cx| {
            assert!(f.as_mut().poll(cx).is_pending());
            Poll::Ready(())
        })
        .await;
    }

    #[tokio::test]
    async fn shutdown_rejects_unpolled_start_and_cannot_be_reset_by_stop() {
        let manager = PlamoServerManager::new();
        let deadline = Instant::now() + Duration::from_secs(15);
        let accepted = manager.start_until(A, deadline, || ready(false), || panic!());
        manager.shutdown();
        manager.stop_if_managed();
        assert!(accepted.await.unwrap_err().contains("stopped"));
    }

    #[tokio::test]
    async fn shutdown_during_probe_blocks_spawn() {
        let manager = PlamoServerManager::new();
        let result = manager
            .start_until(
                A,
                Instant::now() + Duration::from_secs(15),
                || {
                    manager.shutdown();
                    ready(false)
                },
                || panic!(),
            )
            .await;
        assert!(result.unwrap_err().contains("stopped"));
    }

    #[tokio::test]
    async fn endpoint_switch_reaps_old_child_before_probe_and_tracks_only_owned_server() {
        for external in [false, true] {
            let manager = PlamoServerManager::new();
            let fake = Fake::default();
            let deadline = Instant::now() + Duration::from_secs(15);
            manager.stop_if_managed();
            let mut probes = [false, true].into_iter();
            assert_eq!(
                manager
                    .start_until(
                        A,
                        deadline,
                        || ready(probes.next().unwrap()),
                        || fake.spawn()
                    )
                    .await,
                Ok(true)
            );
            assert!(manager.managed_alive(A));
            assert!(!manager.managed_alive(B));
            let mut first = true;
            let result = manager
                .start_until(
                    B,
                    deadline,
                    || {
                        if std::mem::take(&mut first) {
                            assert_eq!(*fake.0.lock().unwrap(), ["spawn", "kill", "wait"]);
                            ready(external)
                        } else {
                            ready(true)
                        }
                    },
                    || fake.spawn(),
                )
                .await;
            assert_eq!(result, Ok(!external));
            assert!(!manager.managed_alive(A));
            assert_eq!(manager.managed_alive(B), !external);
            manager.shutdown();
            let cycle = ["spawn", "kill", "wait"];
            assert_eq!(
                *fake.0.lock().unwrap(),
                cycle.repeat(if external { 1 } else { 2 })
            );
        }
    }

    #[tokio::test]
    async fn concurrent_starts_share_one_ready_child() {
        let manager = PlamoServerManager::new();
        let fake = Fake::default();
        let deadline = Instant::now() + Duration::from_secs(15);
        let signal = tokio::sync::Notify::new();
        let mut initial = true;
        let mut first = Box::pin(manager.start_until(
            A,
            deadline,
            || {
                let first = std::mem::take(&mut initial);
                let notified = signal.notified();
                async move {
                    if first {
                        false
                    } else {
                        notified.await;
                        true
                    }
                }
            },
            || fake.spawn(),
        ));
        assert_pending(first.as_mut()).await;
        let mut second = Box::pin(manager.start_until(A, deadline, || ready(true), || panic!()));
        assert_pending(second.as_mut()).await;
        signal.notify_one();
        assert_eq!(first.await, Ok(true));
        assert_eq!(second.await, Ok(true));
        assert_eq!(*fake.0.lock().unwrap(), ["spawn"]);
        drop(manager);
        assert_eq!(*fake.0.lock().unwrap(), ["spawn", "kill", "wait"]);
    }

    #[tokio::test]
    async fn cancelled_start_reaps_before_queued_retry() {
        let manager = PlamoServerManager::new();
        let fake = Fake::default();
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut first =
            Box::pin(manager.start_until(A, deadline, || ready(false), || fake.spawn()));
        assert_pending(first.as_mut()).await;
        let mut responses = [false, true].into_iter();
        let mut retry = Box::pin(manager.start_until(
            A,
            deadline,
            || ready(responses.next().unwrap()),
            || fake.spawn(),
        ));
        assert_pending(retry.as_mut()).await;
        drop(first);
        assert_eq!(retry.await, Ok(true));
        let mut reuse = Box::pin(manager.start_until(A, deadline, || ready(false), || panic!()));
        assert_pending(reuse.as_mut()).await;
        drop(reuse);
        assert_eq!(*fake.0.lock().unwrap(), ["spawn", "kill", "wait", "spawn"]);
    }

    #[tokio::test]
    async fn deadline_includes_stalled_probe_and_reaps_child() {
        let manager = PlamoServerManager::new();
        let fake = Fake::default();
        let mut initial = true;
        let result = manager
            .start_until(
                A,
                Instant::now() + Duration::from_millis(100),
                || {
                    let first = std::mem::take(&mut initial);
                    async move { if first { false } else { pending().await } }
                },
                || fake.spawn(),
            )
            .await;
        assert!(result.unwrap_err().contains("timed out"));
        assert!(!manager.managed_alive(A));
        assert_eq!(*fake.0.lock().unwrap(), ["spawn", "kill", "wait"]);
    }

    #[tokio::test]
    async fn ready_does_not_mask_shutdown_or_process_failure() {
        for event in ["stop", "error", "exit"] {
            let manager = PlamoServerManager::new();
            let fake = Fake::default();
            let mut initial = true;
            let result = manager
                .start_until(
                    A,
                    Instant::now() + Duration::from_secs(15),
                    || {
                        if std::mem::take(&mut initial) {
                            return ready(false);
                        }
                        if event == "stop" {
                            manager.stop_if_managed();
                        } else {
                            fake.0.lock().unwrap().push(event);
                        }
                        ready(true)
                    },
                    || fake.spawn(),
                )
                .await;
            assert!(result.is_err());
            assert!(!manager.managed_alive(A));
            let expected: &[&str] = match event {
                "stop" => &["spawn", "kill", "wait"],
                "error" => &["spawn", "error", "kill", "wait"],
                _ => &["spawn", "exit"],
            };
            assert_eq!(*fake.0.lock().unwrap(), expected);
        }
    }

    #[tokio::test]
    async fn external_server_is_never_owned() {
        let manager = PlamoServerManager::new();
        assert_eq!(
            manager
                .start_until(
                    A,
                    Instant::now() + Duration::from_secs(15),
                    || ready(true),
                    || panic!()
                )
                .await,
            Ok(false)
        );
        manager.stop_if_managed();
        assert!(!manager.managed_alive(A));
    }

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
