//! The few things playback asks YouTube for, in one place so tests can answer them.

use std::time::Duration;

use rytm_core::Track;
use rytm_innertube::{InnerTubeError, ResolvedStream};

use super::LiveBackend;

const REACHABILITY_URL: &str = "https://www.youtube.com/generate_204";
const REACHABILITY_TIMEOUT: Duration = Duration::from_secs(4);

type Answer<T> = Result<T, InnerTubeError>;

impl LiveBackend {
    /// The audio stream behind one video ID.
    pub(super) async fn ask_audio(&self, id: &str) -> Answer<ResolvedStream> {
        #[cfg(test)]
        if let Some(fake) = self.fake_youtube() {
            while *fake.streams_hang.lock() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            return fake.audio(id);
        }
        self.innertube().resolve_audio(id).await
    }

    /// Songs YouTube Music would play after this one.
    pub(super) async fn ask_radio(&self, id: &str) -> Answer<Vec<Track>> {
        #[cfg(test)]
        if let Some(fake) = self.fake_youtube() {
            while *fake.radio_hangs.lock() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            return fake.radio(id);
        }
        self.innertube().music_radio(id).await
    }

    pub(super) async fn ask_songs(&self, query: &str) -> Answer<Vec<Track>> {
        #[cfg(test)]
        if let Some(fake) = self.fake_youtube() {
            return fake.songs(query);
        }
        let results = self.innertube().music_search(query).await?;
        Ok(results.tracks)
    }

    /// Whether YouTube answers at all. Costs one tiny request, so it can be asked again and
    /// again while the connection is down.
    pub(super) async fn youtube_answers(&self) -> bool {
        #[cfg(test)]
        if let Some(fake) = self.fake_youtube() {
            return fake.online();
        }
        let request = self.inner.http.get(REACHABILITY_URL);
        let response = request.timeout(REACHABILITY_TIMEOUT).send().await;
        response.is_ok_and(|response| !response.status().is_server_error())
    }

    #[cfg(test)]
    fn fake_youtube(&self) -> Option<std::sync::Arc<fake::FakeYouTube>> {
        self.inner.fake_youtube.lock().clone()
    }
}

#[cfg(test)]
pub(super) mod fake {
    use std::collections::{HashMap, HashSet};
    use std::sync::Arc;

    use parking_lot::Mutex;

    use super::*;

    /// A YouTube that knows only what a test told it. Every request is written down.
    #[derive(Default)]
    pub(crate) struct FakeYouTube {
        pub offline: Mutex<bool>,
        pub no_radio: Mutex<bool>,
        pub radio_hangs: Mutex<bool>,
        pub gone: Mutex<HashSet<String>>,
        pub streams_hang: Mutex<bool>,
        /// Songs that YouTube answers with a bot check.
        pub bot_check: Mutex<HashSet<String>>,
        /// Songs whose stream host does not answer, although YouTube does.
        pub dead_hosts: Mutex<HashSet<String>>,
        pub radios: Mutex<HashMap<String, Vec<Track>>>,
        pub songs: Mutex<Vec<Track>>,
        pub audio_url: Mutex<String>,
        pub asked: Mutex<Vec<String>>,
    }

    impl FakeYouTube {
        pub fn install(backend: &LiveBackend) -> Arc<Self> {
            let fake = Arc::new(Self::default());
            *backend.inner.fake_youtube.lock() = Some(fake.clone());
            fake
        }

        pub fn asked_for(&self, what: &str) -> usize {
            let asked = self.asked.lock();
            asked.iter().filter(|entry| entry.starts_with(what)).count()
        }

        pub fn online(&self) -> bool {
            !*self.offline.lock()
        }

        fn note(&self, what: String) -> Answer<()> {
            self.asked.lock().push(what);
            if self.online() {
                Ok(())
            } else {
                Err(InnerTubeError::Unreachable("no route to host".into()))
            }
        }

        pub fn audio(&self, id: &str) -> Answer<ResolvedStream> {
            self.note(format!("audio {id}"))?;
            if self.bot_check.lock().contains(id) {
                return Err(InnerTubeError::BotCheck);
            }
            if self.dead_hosts.lock().contains(id) {
                return Err(InnerTubeError::Unreachable("stream timed out".into()));
            }
            if self.gone.lock().contains(id) {
                return Err(InnerTubeError::NoStream(format!(
                    "{id} (UNPLAYABLE: Video unavailable)"
                )));
            }
            Ok(ResolvedStream {
                url: self.audio_url.lock().clone(),
                mime_type: "audio/wav".into(),
                content_length: None,
                bitrate: 0,
                codec: "pcm".into(),
                is_video: false,
                sample_rate: None,
                loudness_lkfs: Some(Self::loudness(id)),
                itag: None,
                is_hls: false,
                user_agent: None,
            })
        }

        /// Every song is the same silence. Its stated loudness tells which one the engine got.
        pub fn loudness(id: &str) -> f32 {
            let sum = id.bytes().fold(7_u32, |sum, b| (sum * 31 + u32::from(b)) % 1_009);
            -10.0 - sum as f32 / 100.0
        }

        pub fn radio(&self, id: &str) -> Answer<Vec<Track>> {
            self.note(format!("radio {id}"))?;
            if *self.no_radio.lock() {
                return Err(InnerTubeError::HttpStatus(500));
            }
            Ok(self.radios.lock().get(id).cloned().unwrap_or_default())
        }

        pub fn songs(&self, query: &str) -> Answer<Vec<Track>> {
            self.note(format!("songs {query}"))?;
            Ok(self.songs.lock().clone())
        }
    }
}

/// A backend with a fake YouTube, a headless audio engine and a real local audio stream.
#[cfg(test)]
pub(super) mod bench {
    use std::io::{Read as _, Write as _};
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::Duration;

    use parking_lot::Mutex;
    use rytm_core::config::ConfigManager;
    use rytm_core::{AppAxis, PlaybackSnapshot, Track, WsEvent};
    use rytm_server::ServerState;
    use tokio::sync::broadcast::{Receiver, error::TryRecvError};

    use super::LiveBackend;
    use super::fake::FakeYouTube;

    pub(crate) struct Bench {
        pub backend: LiveBackend,
        pub youtube: Arc<FakeYouTube>,
        pub dir: PathBuf,
        events: Mutex<Receiver<WsEvent>>,
        heard: Mutex<Heard>,
        _server: Arc<ServerState>,
    }

    #[derive(Default)]
    struct Heard {
        toasts: Vec<String>,
        skips: Vec<u64>,
    }

    impl Bench {
        /// Every song streams the same `seconds` of silence.
        pub fn new(seconds: usize) -> Self {
            let dir = std::env::temp_dir().join(format!("rytm-bench-{}", uuid::Uuid::new_v4()));
            Self::open(dir, seconds)
        }

        pub fn open(dir: PathBuf, seconds: usize) -> Self {
            let backend = LiveBackend::new(
                ConfigManager::from_dir(&dir),
                dir.clone(),
                AppAxis::Music,
                false,
            )
            .unwrap();
            {
                let mut config = backend.inner.config.write();
                config.locale = "ja".into();
                config.sheetsage.enabled = false;
                config.sponsorblock_music_skip = false;
                config.discord_rpc_enabled = false;
            }
            let youtube = FakeYouTube::install(&backend);
            let server = Arc::new(ServerState::new(Arc::new(backend.clone()), "test"));
            backend.attach_server_state(&server);
            let bench = Self {
                events: Mutex::new(server.ws.subscribe()),
                backend,
                youtube,
                dir,
                heard: Mutex::default(),
                _server: server,
            };
            bench.stream(silent_wav(seconds));
            bench
        }

        /// From now on every song streams `audio`.
        pub fn stream(&self, audio: Vec<u8>) {
            let origin = serve_audio(audio);
            *self.youtube.audio_url.lock() = format!("{origin}/song");
            self.backend.inner.config.write().invidious_url = Some(origin);
        }

        /// Everything the listener was told so far.
        pub fn toasts(&mut self) -> &[String] {
            self.listen();
            &self.heard.get_mut().toasts
        }

        /// The milliseconds that every automatic skip so far has saved.
        pub fn skips(&mut self) -> &[u64] {
            self.listen();
            &self.heard.get_mut().skips
        }

        fn listen(&self) {
            let (mut events, mut heard) = (self.events.lock(), self.heard.lock());
            loop {
                match events.try_recv() {
                    Ok(WsEvent::Toast { message, .. }) => heard.toasts.push(message),
                    Ok(WsEvent::SponsorSkipped { saved_ms, .. }) => heard.skips.push(saved_ms),
                    Ok(_) => {}
                    Err(TryRecvError::Lagged(lost)) => panic!("{lost} events went unheard"),
                    Err(_) => return,
                }
            }
        }

        /// Runs the player's own clock until `done`, or fails after ten seconds.
        pub async fn until(&self, what: &str, done: impl Fn(&PlaybackSnapshot) -> bool) {
            for tick in 1..=400u64 {
                self.backend.ticker_step(tick).await;
                self.listen();
                if done(&self.backend.current_snapshot()) {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            let snap = self.backend.current_snapshot();
            panic!(
                "never happened: {what}. status={:?} position={} current={:?} queue={:?}",
                snap.status,
                snap.position_ms,
                snap.current_track.map(|track| track.id),
                snap.queue.items.iter().map(|t| &t.id).collect::<Vec<_>>(),
            );
        }
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            self.backend.stop_playback();
        }
    }

    pub(crate) fn song(id: &str, title: &str, artist: &str, seconds: u64) -> Track {
        Track {
            id: id.into(),
            title: title.into(),
            artist: artist.into(),
            duration_ms: seconds * 1_000,
            thumbnail_url: "about:blank".into(),
            ..Track::default()
        }
    }

    pub(crate) fn silent_wav(seconds: usize) -> Vec<u8> {
        const RATE: u32 = 8_000;
        let data = vec![0_u8; RATE as usize * seconds * 4];
        let len = data.len() as u32;
        let mut wav = Vec::with_capacity(data.len() + 44);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + len).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16_u32.to_le_bytes());
        wav.extend_from_slice(&1_u16.to_le_bytes());
        wav.extend_from_slice(&2_u16.to_le_bytes());
        wav.extend_from_slice(&RATE.to_le_bytes());
        wav.extend_from_slice(&(RATE * 4).to_le_bytes());
        wav.extend_from_slice(&4_u16.to_le_bytes());
        wav.extend_from_slice(&16_u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&len.to_le_bytes());
        wav.extend(data);
        wav
    }

    fn serve_audio(body: Vec<u8>) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let body = body.clone();
                std::thread::spawn(move || {
                    let _ = stream.read(&mut [0; 4096]);
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(head.as_bytes());
                    let _ = stream.write_all(&body);
                });
            }
        });
        origin
    }
}
