use std::{
    env, fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use reqwest::{Client, Url};
use rytm_core::{
    DEFAULT_SHEETSAGE_ENDPOINT, DEFAULT_SHEETSAGE_IDLE_UNLOAD_SECS, DEFAULT_SHEETSAGE_PORT,
    SHEETSAGE_ENGINE_LABEL, SHEETSAGE_LICENSE_LABEL, SheetSageConfig, SheetSageStatus,
    TrackChordChart, format_sheetsage_chord_label, format_sheetsage_key_label,
};
use serde::Deserialize;

use crate::lyrics::read_bounded_json;

fn default_install_hint() -> &'static str {
    if cfg!(windows) {
        "powershell -NoProfile -ExecutionPolicy Bypass -File scripts/install-sheetsage2.ps1"
    } else {
        "bash scripts/install-sheetsage2.sh"
    }
}

const STDERR_LIMIT: usize = 8 * 1024;

#[derive(Debug, Deserialize)]
pub struct SheetSageInstallInfo {
    pub python: PathBuf,
    pub server: PathBuf,
    pub model_dir: PathBuf,
    pub endpoint: Option<String>,
    pub device: Option<String>,
    pub threads: Option<u8>,
    pub model_name: Option<String>,
}

fn read_manifest(path: &Path) -> Option<SheetSageInstallInfo> {
    let info: SheetSageInstallInfo = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    (info.python.is_file()
        && info.server.is_file()
        && info.model_dir.is_dir()
        && info
            .device
            .as_deref()
            .is_none_or(|device| matches!(device, "auto" | "cpu" | "cuda" | "mps")))
    .then_some(info)
}

pub fn discover_sheetsage_installation() -> Option<SheetSageInstallInfo> {
    if let Some(info) =
        env::var_os("RYTM_SHEETSAGE_SETTINGS").and_then(|path| read_manifest(Path::new(&path)))
    {
        return Some(info);
    }
    read_manifest(&default_sheetsage_install_dir()?.join("data/settings.json"))
}

pub fn default_sheetsage_install_dir() -> Option<PathBuf> {
    let data_dir = if cfg!(windows) {
        env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        env::var_os("HOME").map(|home| PathBuf::from(home).join("Library/Application Support"))
    } else {
        env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
    }?;
    Some(data_dir.join("LocalTools/SheetSage2"))
}

pub fn discover_ffmpeg() -> Option<PathBuf> {
    env::var_os("RYTM_FFMPEG_PATH")
        .map(PathBuf::from)
        .filter(|path| path.is_file())
        .or_else(|| {
            env::var_os("USERPROFILE")
                .map(|home| PathBuf::from(home).join(".raea/bin/ffmpeg.exe"))
                .filter(|path| path.is_file())
        })
        .or_else(|| {
            let path = env::var_os("PATH")?;
            let executable = if cfg!(windows) {
                "ffmpeg.exe"
            } else {
                "ffmpeg"
            };
            env::split_paths(&path)
                .map(|dir| dir.join(executable))
                .find(|path| path.is_file())
        })
}

fn endpoint(
    config: &SheetSageConfig,
    install: Option<&SheetSageInstallInfo>,
) -> Result<String, String> {
    let configured = config.endpoint.trim();
    let manifest = install.and_then(|info| info.endpoint.as_deref());
    let value = if configured.is_empty() || configured == DEFAULT_SHEETSAGE_ENDPOINT {
        manifest.unwrap_or(DEFAULT_SHEETSAGE_ENDPOINT)
    } else {
        configured
    };
    validate_sheetsage_endpoint(value).map(|address| {
        if let Some(port) = address.strip_prefix("http://localhost:") {
            format!("http://127.0.0.1:{port}")
        } else {
            address
        }
    })
}

pub fn validate_sheetsage_endpoint(raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(DEFAULT_SHEETSAGE_ENDPOINT.into());
    }
    let (host, port) = rytm_core::config::parse_sheetsage_loopback_endpoint(raw)
        .ok_or("SheetSage2 endpoint must be an http:// loopback URL with a valid port")?;
    Ok(format!("http://{host}:{}", port.unwrap_or(DEFAULT_SHEETSAGE_PORT)))
}

#[derive(Deserialize)]
struct Health {
    ok: bool,
    #[serde(default)]
    busy: bool,
    device: Option<String>,
    #[serde(alias = "model_name")]
    model: Option<String>,
}

#[derive(Deserialize)]
struct Transcript {
    chart: TrackChordChart,
}

fn normalize_chart(mut response: Transcript) -> TrackChordChart {
    for chord in &mut response.chart.chords {
        chord.label = format_sheetsage_chord_label(&chord.label);
    }
    response.chart.key_label = response
        .chart
        .key_label
        .map(|label| format_sheetsage_key_label(&label));
    response.chart.sanitize();
    response.chart
}

pub struct SheetSageServerManager {
    client: Client,
    probe_client: Client,
    stderr_tail: Arc<Mutex<String>>,
    process: Arc<ManagedProcess>,
}

struct ManagedProcess {
    managed_child: Mutex<Option<(Child, String, u8)>>,
    auth_token: Mutex<Option<String>>,
    lifecycle: tokio::sync::Mutex<()>,
    generation: Arc<AtomicU64>,
    stop_epoch: AtomicU64,
    active_requests: Arc<AtomicU64>,
    base_instant: Instant,
    last_activity_ms: Arc<AtomicU64>,
    idle_unload_secs: Arc<AtomicU64>,
}

struct ActiveRequest<'a> {
    process: &'a ManagedProcess,
    reached: bool,
}

impl Drop for ActiveRequest<'_> {
    fn drop(&mut self) {
        if self.reached {
            self.process.touch();
        }
        self.process.active_requests.fetch_sub(1, Ordering::AcqRel);
    }
}

struct StartingProcess<'a> {
    process: &'a ManagedProcess,
    generation: u64,
    ready: bool,
}

impl Drop for StartingProcess<'_> {
    fn drop(&mut self) {
        if !self.ready {
            let mut child = self.process.managed_child.lock().unwrap();
            if self.process.generation.load(Ordering::Acquire) == self.generation {
                self.process.reap_child(&mut child);
            }
        }
    }
}

impl ManagedProcess {
    fn now_ms(&self) -> u64 {
        self.base_instant.elapsed().as_millis() as u64
    }

    fn touch(&self) {
        self.last_activity_ms
            .fetch_max(self.now_ms(), Ordering::AcqRel);
    }

    fn begin_request(&self) -> ActiveRequest<'_> {
        // Serialize admission with the reaper's final check and process exit.
        let _child = self.managed_child.lock().unwrap();
        self.active_requests.fetch_add(1, Ordering::AcqRel);
        ActiveRequest { process: self, reached: false }
    }

    fn is_idle(&self) -> bool {
        let secs = self.idle_unload_secs.load(Ordering::Acquire);
        secs != 0
            && self.active_requests.load(Ordering::Acquire) == 0
            && self
                .now_ms()
                .saturating_sub(self.last_activity_ms.load(Ordering::Acquire))
                >= secs * 1000
    }

    fn spawn_idle_reaper(self: &Arc<Self>, generation: u64) {
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            loop {
                let delay = match weak.upgrade() {
                    Some(process) => match process.idle_unload_secs.load(Ordering::Acquire) {
                        0 => 5_000,
                        secs => (secs * 1000 / 2).clamp(250, 5_000),
                    },
                    None => break,
                };
                tokio::time::sleep(Duration::from_millis(delay)).await;
                let Some(process) = weak.upgrade() else { break };
                let _lifecycle = process.lifecycle.lock().await;
                let mut child = process.managed_child.lock().unwrap();
                if process.generation.load(Ordering::Acquire) != generation {
                    break;
                }
                if !child
                    .as_mut()
                    .is_some_and(|(child, _, _)| matches!(child.try_wait(), Ok(None)))
                    || process.is_idle()
                {
                    process.reap_child(&mut child);
                    break;
                }
            }
        });
    }

    fn reap_child(&self, managed: &mut Option<(Child, String, u8)>) {
        self.auth_token.lock().unwrap().take();
        if let Some((mut child, _, _)) = managed.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Default for SheetSageServerManager {
    fn default() -> Self {
        Self::new()
    }
}

impl SheetSageServerManager {
    pub fn new() -> Self {
        let client = |timeout| {
            Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(timeout)
                .build()
                .expect("build SheetSage HTTP client")
        };
        Self {
            client: client(Duration::from_secs(360)),
            probe_client: client(Duration::from_millis(1500)),
            stderr_tail: Arc::default(),
            process: Arc::new(ManagedProcess {
                managed_child: Mutex::new(None),
                auth_token: Mutex::new(None),
                lifecycle: tokio::sync::Mutex::new(()),
                generation: Arc::default(),
                stop_epoch: AtomicU64::default(),
                active_requests: Arc::default(),
                base_instant: Instant::now(),
                last_activity_ms: Arc::default(),
                idle_unload_secs: Arc::new(AtomicU64::new(
                    DEFAULT_SHEETSAGE_IDLE_UNLOAD_SECS.into(),
                )),
            }),
        }
    }

    pub fn set_idle_unload_secs(&self, secs: u32) {
        let _child = self.process.managed_child.lock().unwrap();
        self.process
            .idle_unload_secs
            .store(secs.into(), Ordering::Release);
    }

    fn managed_alive(&self) -> bool {
        let mut child = self.process.managed_child.lock().unwrap();
        if child
            .as_mut()
            .is_some_and(|(child, _, _)| matches!(child.try_wait(), Ok(None)))
        {
            return true;
        }
        if let Some((mut exited, _, _)) = child.take() {
            let _ = exited.kill();
            let _ = exited.wait();
        }
        self.process.auth_token.lock().unwrap().take();
        false
    }

    async fn health(&self, endpoint: &str) -> Option<Health> {
        let response = self
            .probe_client
            .get(format!("{endpoint}/health"))
            .send()
            .await
            .ok()?;
        let health: Health = read_bounded_json(response.error_for_status().ok()?, 8192)
            .await
            .ok()?;
        health.ok.then_some(health)
    }

    pub async fn status(&self, config: &SheetSageConfig) -> SheetSageStatus {
        let install = discover_sheetsage_installation();
        self.status_with_install(config, install.as_ref()).await
    }

    async fn status_with_install(
        &self,
        config: &SheetSageConfig,
        install: Option<&SheetSageInstallInfo>,
    ) -> SheetSageStatus {
        let address = endpoint(config, install);
        let health = match &address {
            Ok(address) => self.health(address).await,
            Err(_) => None,
        };
        let managed_by_app = self.managed_alive();
        let tail = self.stderr_tail.lock().unwrap().clone();
        let error = address.as_ref().err().cloned().or_else(|| {
            (health.is_none() && !managed_by_app && !tail.trim().is_empty()).then_some(tail)
        });
        SheetSageStatus {
            installed: install.is_some(),
            running: health.is_some(),
            busy: health.as_ref().is_some_and(|health| health.busy),
            managed_by_app,
            endpoint: address.unwrap_or_else(|_| config.endpoint.clone()),
            device: health
                .as_ref()
                .and_then(|health| health.device.clone())
                .or_else(|| install.and_then(|info| info.device.clone())),
            model_name: health
                .and_then(|health| health.model)
                .or_else(|| install.and_then(|info| info.model_name.clone())),
            engine_label: SHEETSAGE_ENGINE_LABEL.into(),
            license: SHEETSAGE_LICENSE_LABEL.into(),
            install_hint: default_install_hint().into(),
            error,
        }
    }

    pub fn stop_epoch(&self) -> u64 {
        self.process.stop_epoch.load(Ordering::Acquire)
    }

    pub async fn start(&self, config: &SheetSageConfig) -> Result<SheetSageStatus, String> {
        self.start_at_epoch(config, self.stop_epoch(), || Ok(())).await
    }

    pub async fn start_at_epoch(
        &self,
        config: &SheetSageConfig,
        stop_epoch: u64,
        validate: impl Fn() -> Result<(), String>,
    ) -> Result<SheetSageStatus, String> {
        let install = discover_sheetsage_installation();
        self.start_with_install(config, install.as_ref(), stop_epoch, validate)
            .await
    }

    async fn start_with_install(
        &self,
        config: &SheetSageConfig,
        install: Option<&SheetSageInstallInfo>,
        stop_epoch: u64,
        validate: impl Fn() -> Result<(), String>,
    ) -> Result<SheetSageStatus, String> {
        let _guard = self.process.lifecycle.lock().await;
        validate()?;
        let endpoint = endpoint(config, install)?;
        let threads = if config.threads == 0 {
            install.and_then(|info| info.threads).unwrap_or(0)
        } else {
            config.threads
        };
        {
            let mut managed = self.process.managed_child.lock().unwrap();
            if self.process.stop_epoch.load(Ordering::Acquire) != stop_epoch {
                return Err("SheetSage2 startup was stopped".into());
            }
            if managed.as_mut().is_some_and(|(child, address, live_threads)| {
                address != &endpoint || *live_threads != threads || !matches!(child.try_wait(), Ok(None))
            }) {
                self.process.reap_child(&mut managed);
            }
        }
        let status = self.status_with_install(config, install).await;
        if self.process.stop_epoch.load(Ordering::Acquire) != stop_epoch {
            return Err("SheetSage2 startup was stopped".into());
        }
        if status.running {
            self.process.touch();
            return Ok(status);
        }
        if status.managed_by_app {
            return Err("Managed SheetSage2 sidecar is not responding".into());
        }
        let install = install.ok_or_else(|| {
            format!("SheetSage2 is not installed. Run {}", default_install_hint())
        })?;
        let url = Url::parse(&endpoint).map_err(|err| err.to_string())?;
        let host = match url.host_str() {
            Some("[::1]") => "::1",
            Some(host) => host,
            None => return Err("Missing SheetSage host".into()),
        };
        let port = url
            .port_or_known_default()
            .ok_or("Missing SheetSage port")?;
        let token = uuid::Uuid::new_v4().simple().to_string();
        let mut cmd = Command::new(&install.python);
        cmd.arg(&install.server)
            .arg("--model-dir")
            .arg(&install.model_dir)
            .args(["--host", host, "--port", &port.to_string()])
            .args([
                "--device",
                install.device.as_deref().unwrap_or("auto"),
                "--threads",
                &threads.to_string(),
            ])
            .args(["--parent-pid", &std::process::id().to_string()])
            .env("RYTM_SHEETSAGE_TOKEN", &token)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        hide_window(&mut cmd);
        if let Some(ffmpeg) = discover_ffmpeg()
            && let Some(dir) = ffmpeg.parent()
        {
            let path = env::var_os("PATH").unwrap_or_default();
            let path =
                env::join_paths(std::iter::once(dir.to_path_buf()).chain(env::split_paths(&path)))
                    .map_err(|err| err.to_string())?;
            cmd.env("PATH", path);
        }

        validate()?;
        let (mut stderr, generation) = {
            let mut managed = self.process.managed_child.lock().unwrap();
            if self.process.stop_epoch.load(Ordering::Acquire) != stop_epoch {
                return Err("SheetSage2 startup was stopped".into());
            }
            let mut child = cmd
                .spawn()
                .map_err(|err| format!("Could not start SheetSage2: {err}"))?;
            let stderr = child.stderr.take().expect("SheetSage stderr pipe");
            *self.process.auth_token.lock().unwrap() = Some(token);
            *managed = Some((child, endpoint.clone(), threads));
            let generation = self.process.generation.fetch_add(1, Ordering::AcqRel) + 1;
            (stderr, generation)
        };
        let mut starting = StartingProcess {
            process: &self.process,
            generation,
            ready: false,
        };
        let tail = Arc::clone(&self.stderr_tail);
        tail.lock().unwrap().clear();
        let current_generation = Arc::clone(&self.process.generation);
        let (finished, reader) = tokio::sync::oneshot::channel();
        std::thread::spawn(move || {
            let mut ring = Vec::with_capacity(STDERR_LIMIT);
            let mut chunk = [0; 1024];
            while let Ok(count) = stderr.read(&mut chunk) {
                if count == 0 {
                    break;
                }
                let excess = (ring.len() + count).saturating_sub(STDERR_LIMIT);
                ring.drain(..excess);
                ring.extend_from_slice(&chunk[..count]);
                let mut guard = tail.lock().unwrap();
                if current_generation.load(Ordering::Acquire) != generation {
                    break;
                }
                *guard = String::from_utf8_lossy(&ring).into_owned();
                if guard.len() > STDERR_LIMIT {
                    let index = guard.ceil_char_boundary(guard.len() - STDERR_LIMIT);
                    guard.drain(..index);
                }
            }
            let _ = finished.send(());
        });

        let ready = tokio::time::timeout(Duration::from_secs(90), async {
            while self.managed_alive() {
                if self.health(&endpoint).await.is_some() {
                    return true;
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
            false
        })
        .await;
        if matches!(ready, Ok(true)) && self.process.stop_epoch.load(Ordering::Acquire) == stop_epoch {
            starting.ready = true;
            self.process.touch();
            self.process.spawn_idle_reaper(generation);
            return Ok(self.status_with_install(config, Some(install)).await);
        }
        drop(starting);
        let _ = tokio::time::timeout(Duration::from_secs(1), reader).await;
        let stderr = self.stderr_tail.lock().unwrap();
        let reason = if ready.is_err() {
            "SheetSage2 startup timed out"
        } else {
            "SheetSage2 exited during startup"
        };
        if stderr.trim().is_empty() {
            Err(reason.into())
        } else {
            Err(format!("{reason}: {}", stderr.trim()))
        }
    }

    pub fn shutdown(&self) {
        let mut managed = self.process.managed_child.lock().unwrap();
        self.process.stop_epoch.fetch_add(1, Ordering::AcqRel);
        self.process.generation.fetch_add(1, Ordering::AcqRel);
        self.process.reap_child(&mut managed);
    }

    pub async fn stop(&self, config: &SheetSageConfig) -> SheetSageStatus {
        self.shutdown();
        self.status(config).await
    }

    pub async fn transcribe_bytes(
        &self,
        config: &SheetSageConfig,
        audio_bytes: Vec<u8>,
        content_type: &str,
    ) -> Result<TrackChordChart, String> {
        self.transcribe_bytes_if(config, audio_bytes, content_type, || Ok(true))
            .await
            .map(|chart| chart.expect("unconditional transcription"))
    }

    pub async fn transcribe_bytes_if(
        &self,
        config: &SheetSageConfig,
        audio_bytes: Vec<u8>,
        content_type: &str,
        before_send: impl FnOnce() -> Result<bool, String>,
    ) -> Result<Option<TrackChordChart>, String> {
        self.transcribe_checked(config, audio_bytes, content_type, || Ok(()), before_send)
            .await
    }

    pub async fn transcribe_checked(
        &self,
        config: &SheetSageConfig,
        audio_bytes: Vec<u8>,
        content_type: &str,
        validate: impl Fn() -> Result<(), String>,
        before_send: impl FnOnce() -> Result<bool, String>,
    ) -> Result<Option<TrackChordChart>, String> {
        let stop_epoch = self.stop_epoch();
        let mut active = self.process.begin_request();
        let install = discover_sheetsage_installation();
        let endpoint = endpoint(config, install.as_ref())?;
        if self.health(&endpoint).await.is_none() {
            validate()?;
            if !config.auto_start {
                return Err("SheetSage2 is not running".into());
            }
            self.start_with_install(config, install.as_ref(), stop_epoch, &validate)
                .await?;
        }
        active.reached = true;
        self.process.touch();
        let mut request = self
            .client
            .post(format!("{endpoint}/v1/transcribe"))
            .header(reqwest::header::CONTENT_TYPE, content_type);
        let token = {
            let managed = self.process.managed_child.lock().unwrap();
            managed
                .as_ref()
                .filter(|(_, address, _)| address == &endpoint)
                .and_then(|_| self.process.auth_token.lock().unwrap().clone())
        };
        if let Some(token) = token {
            let mut value =
                reqwest::header::HeaderValue::from_str(&token).map_err(|err| err.to_string())?;
            value.set_sensitive(true);
            request = request.header("X-Rytm-Sheetsage-Token", value);
        }
        let request = request.body(audio_bytes);
        validate()?;
        if self.stop_epoch() != stop_epoch {
            return Err("SheetSage2 transcription was stopped".into());
        }
        if !before_send()? {
            return Ok(None);
        }
        let response = request
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|err| err.to_string())?;
        let chart = read_bounded_json(response, 16 * 1024 * 1024)
            .await
            .map_err(|err| err.to_string())?;
        Ok(Some(normalize_chart(chart)))
    }
}

fn hide_window(_command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        _command.creation_flags(0x0800_0000);
    }
}

impl Drop for SheetSageServerManager {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn shutdown_during_failed_health_does_not_restart_transcription() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let config = SheetSageConfig {
            enabled: true,
            auto_start: true,
            endpoint: format!("http://{}", listener.local_addr().unwrap()),
            ..Default::default()
        };
        let manager = SheetSageServerManager::new();
        tokio::time::timeout(Duration::from_secs(5), async {
            let probe = async {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut buf = [0; 1024];
                assert!(socket.read(&mut buf).await.unwrap() > 0);
                manager.shutdown();
                socket
                    .write_all(b"HTTP/1.1 503 Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    .await
                    .unwrap();
                drop(socket);
                listener.accept().await.unwrap();
                panic!("stale request retried after shutdown");
            };
            tokio::select! {
                _ = probe => unreachable!(),
                result = manager.transcribe_bytes(&config, vec![1], "audio/mp4") => {
                    assert_eq!(result.unwrap_err(), "SheetSage2 startup was stopped");
                }
            }
        })
        .await
        .unwrap();
    }

    #[test]
    fn manifest_discovery_uses_environment_override() {
        if let Some(dir) = env::var_os("RYTM_TEST_SHEETSAGE_DIR") {
            let info = discover_sheetsage_installation().unwrap();
            assert_eq!(info.model_dir, PathBuf::from(dir).join("model"));
            assert_eq!(info.device.as_deref(), Some("cpu"));
            return;
        }
        let dir = env::temp_dir().join(format!(
            "rytm-sheetsage-manifest-test-{}",
            std::process::id()
        ));
        fs::create_dir_all(dir.join("model")).unwrap();
        let manifest = dir.join("settings.json");
        let python = dir.join("python.exe");
        let server = dir.join("server.py");
        fs::write(&python, []).unwrap();
        fs::write(&server, []).unwrap();
        fs::write(
            &manifest,
            serde_json::json!({
                "python": python, "server": server, "model_dir": dir.join("model"), "device": "cpu"
            })
            .to_string(),
        )
        .unwrap();
        let output = Command::new(env::current_exe().unwrap())
            .args([
                "--exact",
                "sheetsage::tests::manifest_discovery_uses_environment_override",
            ])
            .env("RYTM_SHEETSAGE_SETTINGS", manifest)
            .env("RYTM_TEST_SHEETSAGE_DIR", &dir)
            .output()
            .unwrap();
        fs::remove_dir_all(dir).unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stdout)
        );
    }

    #[tokio::test]
    async fn idle_sidecar_stays_alive_during_requests_and_reaps_after_timeout() {
        // A cold macOS machine needed more than six seconds to start this small server.
        const PATIENCE: Duration = Duration::from_secs(40);
        struct TempDir(PathBuf);
        impl Drop for TempDir {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        let python = ["python3", "python"]
            .iter()
            .find_map(|program| {
                let output = Command::new(program)
                    .args(["-I", "-c", "import sys; print(sys.executable)"])
                    .output()
                    .ok()?;
                output
                    .status
                    .success()
                    .then(|| PathBuf::from(String::from_utf8_lossy(&output.stdout).trim()))
            })
            .expect("Python 3 for dummy SheetSage2 sidecar");
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let root = TempDir(
            env::temp_dir().join(format!("rytm-sheetsage-idle-{}-{port}", std::process::id())),
        );
        fs::create_dir(&root.0).unwrap();
        let server = root.0.join("server.py");
        fs::write(&server, r#"
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import os
import sys
import time

root = Path(__file__).parent

class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path != "/health":
            self.send_error(404)
            return
        self.reply(b'{"ok":true}')

    def do_POST(self):
        if self.path != "/v1/transcribe" or self.headers.get("X-Rytm-Sheetsage-Token") != os.environ["RYTM_SHEETSAGE_TOKEN"]:
            self.send_error(403)
            return
        self.rfile.read(int(self.headers["Content-Length"]))
        (root / "request_started").touch()
        while not (root / "finish_request").exists():
            time.sleep(0.01)
        self.reply(b'{"chart":{"version":1,"duration_ms":100,"downbeats_ms":[],"chords":[],"melody":[],"sections":[]}}')

    def reply(self, body):
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(body)

ThreadingHTTPServer(("127.0.0.1", int(sys.argv[sys.argv.index("--port") + 1])), Handler).serve_forever()
"#).unwrap();
        let config = SheetSageConfig {
            endpoint: format!("http://127.0.0.1:{port}"),
            auto_start: false,
            ..Default::default()
        };
        let install = SheetSageInstallInfo {
            python,
            server,
            model_dir: root.0.clone(),
            endpoint: None,
            device: Some("cpu".into()),
            threads: None,
            model_name: None,
        };
        let manager = SheetSageServerManager::new();
        manager.set_idle_unload_secs(1);
        drop(listener);
        let start = tokio::time::timeout(
            PATIENCE,
            manager.start_with_install(&config, Some(&install), manager.stop_epoch(), || Ok(())),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(start.running && start.managed_by_app);
        let original_pid = manager.process.managed_child.lock().unwrap().as_ref().unwrap().0.id();
        let config = SheetSageConfig {
            endpoint: format!("http://localhost:{port}"),
            threads: 2,
            ..config
        };
        let restarted = tokio::time::timeout(
            PATIENCE,
            manager.start_with_install(&config, Some(&install), manager.stop_epoch(), || Ok(())),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(restarted.running && restarted.managed_by_app);
        {
            let managed = manager.process.managed_child.lock().unwrap();
            let (child, address, threads) = managed.as_ref().unwrap();
            assert_ne!(child.id(), original_pid);
            assert_eq!(address, &format!("http://127.0.0.1:{port}"));
            assert_eq!(*threads, 2);
        }

        let chart = tokio::time::timeout(PATIENCE, async {
            let transcribe = manager.transcribe_bytes(&config, vec![1], "audio/wav");
            let verify_busy = async {
                while !root.0.join("request_started").exists() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                tokio::time::sleep(Duration::from_millis(1_200)).await;
                assert!(manager.managed_alive());
                fs::write(root.0.join("finish_request"), []).unwrap();
            };
            tokio::join!(transcribe, verify_busy).0
        })
        .await
        .unwrap()
        .unwrap();
        assert_eq!(chart.duration_ms, 100);
        assert!(manager.managed_alive());
        tokio::time::timeout(PATIENCE, async {
            loop {
                if manager.process.managed_child.lock().unwrap().is_none() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("idle reaper removes the child");
        assert!(manager.health(&config.endpoint).await.is_none());
    }

    #[test]
    fn validates_configured_and_discovered_endpoints() {
        let mut config = SheetSageConfig::default();
        let mut install = SheetSageInstallInfo {
            python: PathBuf::new(),
            server: PathBuf::new(),
            model_dir: PathBuf::new(),
            endpoint: Some("http://192.168.0.1:17862".into()),
            device: None,
            threads: None,
            model_name: None,
        };
        assert!(endpoint(&config, Some(&install)).is_err());
        install.endpoint = Some("http://[::1]:17863/".into());
        assert_eq!(
            endpoint(&config, Some(&install)).unwrap(),
            "http://[::1]:17863"
        );
        for invalid in ["https://127.0.0.1:17862", "http://127.0.0.1:0"] {
            config.endpoint = invalid.into();
            assert!(endpoint(&config, None).is_err());
        }
        assert_eq!(
            endpoint(&SheetSageConfig { endpoint: "http://localhost:17863/".into(), ..config }, None).unwrap(),
            "http://127.0.0.1:17863"
        );
    }

    #[test]
    fn parses_and_normalizes_live_transcription_shape() {
        let response = serde_json::from_value(serde_json::json!({
            "ok": true,
            "device": "cpu",
            "elapsed_ms": 220,
            "chart": {
                "version": 1, "duration_ms": 3200, "bpm": 75,
                "key_label": "A:major", "meter_label": "4/4",
                "downbeats_ms": [0, 3200],
                "chords": [{"start_ms": 0, "end_ms": 3200, "label": "C#:min/5"}],
                "melody": [{"start_ms": 400, "end_ms": 800, "pitch": 73}],
                "sections": [{"start_ms": 0, "end_ms": 3200, "label": "intro"}]
            }
        }))
        .unwrap();
        let chart = normalize_chart(response);
        assert_eq!(chart.key_label.as_deref(), Some("A major"));
        assert_eq!(chart.chords[0].label, "C♯m/G♯");
        assert_eq!(chart.melody[0].pitch, 73);
        assert_eq!(chart.sections[0].label, "intro");
    }
}
