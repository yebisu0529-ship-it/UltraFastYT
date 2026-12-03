# UltraFastYT (`YT & YTM UltraFast`)

Lightweight native Windows desktop client for YouTube Music & YouTube Cinema, written in Rust (`UltraFastYT.exe`, `rytm.exe`, `ryt.exe`). Audiophile-grade playback, Zero-Gap Synced HD/4K Cinema, 12 Themes Studio, and a bilingual EN/JA WebView2 shell.

日本語 README: [README.ja.md](README.ja.md)

## What is UltraFastYT?

UltraFastYT (`rytm`) is a native Windows YouTube Music & YouTube Cinema client. The audio pipeline runs in native Rust, and the UI runs in an ultra-light WebView2 shell.

- **Audiophile native audio engine**: `symphonia` + `rusty-opus` SIMD 48 kHz Opus decoding (`1:1` bit-exact pass-through at 48 kHz or `Rubato` FFT64 resampling), 10-band `f64` parametric EQ with 5 Hz DC blocker, BS2B Crossfeed, ITU-R BS.1770-4 Annex 2 48-tap (12x4 polyphase) FIR 4x True-Peak Limiter (`-1.0 dBTP`), Momentary/Short-Term LUFS + True-Peak metering, 60 dB perceptual logarithmic volume curve, live Signal Path inspector, Sleep Timer with smooth fade-out, local audio file drop playback, and gapless / equal-power crossfade playback.
- **WASAPI Exclusive + live Device Switcher**: opt-in event-driven Windows WASAPI Exclusive Mode (`IAudioClient`) with automatic fallback to WASAPI Shared Mode, plus live audio output device switching without restarting the app.
- **Discovery Lab & Popular Mixes**: dedicated Discovery Lab (`Unheard Radar`, `New Artists Only`, `Taste Bridge`, 8 mood pills, 1-click "Dive Into Unknown", and Popular Mixes with unheard percentage badges).
- **Zero-Gap Synced HD/4K Cinema**: separate YouTube video cinema axis (`ryt.exe` / `--youtube`) with adaptive HD/4K streams up to 2160p (H.264 / VP9 / AV1), closed captions (`WEBVTT`), Home Feed, Auto-Resume Progress bars, YouTube Comments drawer, Channel Videos pages, Corner Mini-Cinema PiP while browsing Music, and `SyncedNative` audio mode so pressing `M` hands off Music <-> YouTube on the same media ID with zero audio interruption.
- **Shorts Default-Off**: YouTube Shorts are filtered out by default (`hide_shorts = true`) across search, Home Feed, related videos, channel pages, and subscriptions, toggleable anytime.
- **12 WCAG-verified Themes + UI Density**: `studio-noir` (default), `kyoto-washi`, `oled-ink`, `braun-atelier`, `mcintosh-blue`, `nord-frost`, `tokyo-rain`, `sakura-dusk`, `matcha-zen`, `amber-tape`, `swiss-gallery`, and `catppuccin-mocha`, paired with `compact | standard | comfortable` UI density (`ui_density`), automatic migration from legacy theme IDs, and opt-in `album_art_adaptive_tint` (off by default).
- **Official YouTube Music login**: isolated WebView2 sign-in window (`accounts.google.com` to `music.youtube.com`), Windows DPAPI encrypted session (`session.dpapi`), `SAPISIDHASH` authentication, Cloud Library (`Liked`, `Playlists`, `History`), and 2-way like sync. External browser cookies are never accessed.
- **Synced lyrics & SponsorBlock**: line-by-line LRCLIB lyrics on the Lyrics Stage and automatic SponsorBlock segment skipping.
- **Offline cache & Windows integration**: SQLite WAL + LRU cache for streams and artwork, SMTC media controls, system tray, global hotkeys, WebView2 tray hibernation, Discord RPC, and a 360x112 Mini-Player.

## The YouTube cinema axis (`ryt`)

`ryt` / `UltraFastYT --youtube` launches the dedicated YouTube video cinema axis:

- Enabled by default via the `rustyoutube` cargo feature (`--features rustyoutube`).
- Toggleable at runtime with `youtube_axis_enabled`.
- Launch it directly with `ryt.exe`, or from Music with `UltraFastYT --youtube` / `rytm --youtube`.
- Synced native 48 kHz Opus audio alongside up to 4K video (`SyncedNative`), automatic `MuxedBrowser` fallback, codec/quality selector, caption tracks, chapter timeline, SponsorBlock segment skip, Shorts Default-Off filter, and Subscriptions RSS.
- One press of `M` hands off between Music and YouTube while keeping your timestamp, queue, and A-B loop intact.

## Build

Requirements: Windows 10 or 11, Rust stable with the MSVC toolchain, and the WebView2 runtime.

Music only build:

```powershell
cargo build --release --no-default-features -p rytm-app --bin rytm
```

Full dual axis build (produces `rytm.exe`, `ryt.exe`, and `UltraFastYT.exe` when staged):

```powershell
cargo build --release --workspace
```

## Install

One line install from GitHub Releases:

```powershell
irm https://github.com/yebisu0529-ship-it/RustYouTubeMusic/releases/latest/download/install.ps1 | iex
```

Or download `install.ps1` and run it with options:

```powershell
.\install.ps1                        # full install with PATH and startup entry
.\install.ps1 -MusicOnly             # music only binaries
.\install.ps1 -NoPath -NoStartup     # no PATH edit, no startup entry
.\install.ps1 -InstallDir D:\Apps\rytm
.\install.ps1 -Version 0.1.0
.\install.ps1 -Uninstall             # remove an existing install
```

Binaries land in `%LOCALAPPDATA%\RustYouTubeMusic\bin` (user data remains in `%APPDATA%\RustYouTubeMusic` for 100% upgrade compatibility). `install.ps1` verifies the download against `SHA256SUMS.txt` from the release. `uninstall.ps1` removes the binaries, the PATH entry, and the startup registry key.

## CLI

(`UltraFastYT`, `rytm`, and `ryt` share the same CLI flags; `ryt` defaults to the YouTube axis.)

| Command | Action |
| --- | --- |
| `UltraFastYT` / `rytm` | Open the Music app |
| `rytm --youtube` | Open the YouTube cinema axis |
| `rytm --axis <music\|youtube>` | Explicit startup axis (`music` or `youtube`) |
| `rytm --mini` | Open the 360x112 Mini-Player |
| `rytm --web [--port <PORT>]` | Serve the headless web UI (`--port <PORT>` defaults to `0`) |
| `rytm --portable` | Store config/DB/cache in `rytm-portable` next to the binary |
| `rytm --no-tray` | Disable the system tray icon |
| `rytm --print-url` | Print the authenticated localhost URL (`http://127.0.0.1:<port>/?token=<token>`) |
| `rytm play [QUERY_OR_URL]` | Resume playback, or play a search query or URL |
| `rytm pause` | Pause playback |
| `rytm next` | Next track |
| `rytm prev` | Previous track |
| `rytm status` | Print playback status |
| `rytm search <QUERY>` | Search YouTube Music through the running instance |
| `rytm yt [QUERY_OR_URL]` | Switch to the YouTube axis (optionally searching a query) |
| `ryt [QUERY_OR_URL]` | Launch the YouTube cinema directly |

## Keyboard shortcuts

| Key | Action |
| --- | --- |
| `Space` | Play / Pause (Cinema-scoped when on YouTube axis) |
| `Ctrl+K` or `/` | Command Palette |
| `M` | Seamless Music / YouTube handoff |
| `L` | Lyrics Stage |
| `E` | EQ Studio |
| `J` / `L` (or `Left` / `Right`) | Seek -10s / +10s (Cinema) |
| `F` / `C` | Fullscreen / Captions CC (Cinema) |
| `[` / `]` | Speed -0.25x / +0.25x |
| `Alt+M` | Mini-Player |
| `Ctrl+Alt+Space` | Global play / pause |
| `Ctrl+Alt+Left` | Global previous track |
| `Ctrl+Alt+Right` | Global next track |
| `Ctrl+Alt+M` | Global Mini-Player |
| `?` | Help overlay |

## Architecture

```mermaid
flowchart LR
    UI["UltraFastYT UI<br>WebView2"] <--> SRV["rytm-server<br>Axum + WS"]
    SRV <--> AUD["rytm-audio<br>Symphonia + rusty-opus + Rubato + WASAPI"]
    SRV <--> ITB["rytm-innertube<br>InnerTube / yt-dlp / Invidious"]
    SRV <--> DB["rytm-db<br>SQLite WAL + LRU Cache"]
    SRV <--> SVC["rytm-services<br>LRCLIB / SponsorBlock / Discord RPC"]
    SRV <--> WIN["rytm-win<br>SMTC / Tray / DWM / Hotkeys"]
```

- `rytm-core`: pure domain types (`PlaybackSnapshot`, `SignalPath`, `LoudnessMeterSnapshot`, `VideoStreamCatalog`, `AppConfig`), state reducer, Oklab palette extraction, config, and i18n.
- `rytm-server`: Axum HTTP + WebSocket server, authenticated media proxy with Range/403 self-healing, and device/stream/caption routes.
- `rytm-audio`: Symphonia + `rusty-opus` decoding, Rubato FFT64 resampler, 10-band `f64` EQ, BS2B crossfeed, 4x true-peak limiter, ITU-R BS.1770-4 loudness meter, gapless/crossfade engine, and cpal / WASAPI Exclusive output.
- `rytm-innertube`: resilient multi-client InnerTube resolver (streams, catalogs, VTT captions, Home Feed), yt-dlp, and Invidious.
- `rytm-db`: SQLite in WAL mode plus the LRU offline cache.
- `rytm-services`: LRCLIB lyrics, SponsorBlock segments, Discord RPC.
- `rytm-win`: SMTC, tray, DWM, and global hotkeys.

CLI and IPC details: [docs/API_CONTRACT.md](docs/API_CONTRACT.md)

## Packaging and release

`scripts/package.ps1` builds the release binaries, stages `README.md`, `README.ja.md`, `LICENSE`, `install.ps1`, and `uninstall.ps1`, then creates `dist/RustYouTubeMusic-v0.1.0-x86_64-pc-windows-msvc.zip` and `dist/SHA256SUMS.txt`. Add `-MusicOnly` to package the music only build, or `-SkipBuild` to reuse existing `target\release` binaries.

Pushing a `v*` tag runs `.github/workflows/release.yml` on `windows-latest`: `cargo test --workspace`, `scripts/package.ps1`, and upload of the release ZIP plus `SHA256SUMS.txt`.

## License

MIT. See [LICENSE](LICENSE).
