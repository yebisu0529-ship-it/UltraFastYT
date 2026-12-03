# RustYouTubeMusic

Lightweight native Windows desktop client for YouTube Music, written in Rust. Audiophile-grade playback, a bilingual KODAMA UI, and an optional YouTube video cinema axis.

日本語 README: [README.ja.md](README.ja.md)

## What is `rytm`?

`rytm` is a native Windows YouTube Music client. The audio pipeline is native Rust, and the UI runs in a WebView2 shell.

- **Audio engine**: `symphonia` decoding with `cpal` output, a 10-band parametric EQ, and a 64-band FFT visualizer.
- **Official YouTube Music login**: isolated WebView2 sign-in window (`accounts.google.com` to `music.youtube.com`), Windows DPAPI encrypted session (`session.dpapi`), `SAPISIDHASH` authentication, Cloud Library (`Liked`, `Playlists`, `History`), and 2-way like sync. External browser cookies are never accessed.
- **Synced lyrics**: line by line LRCLIB lyrics on the Lyrics Stage.
- **SponsorBlock**: `music_offtopic` segments are skipped automatically.
- **Offline cache**: LRU cache for streams and artwork.
- **Windows integration**: SMTC media controls, system tray, global hotkeys, and WebView2 tray hibernation.
- **KODAMA UI**: EN/JA bilingual interface, 4 themes, and a 360x112 Mini-Player.
- **Discord RPC**: the current track shows up as Rich Presence.

Measured on Windows 11 x86_64 MSVC:

| Metric | Value |
| --- | --- |
| `rytm.exe` size | 15.61 MiB (16,364,544 bytes) |
| `ryt.exe` size | 15.61 MiB (16,364,544 bytes) |
| Headless `--web` RAM | 19.37 MiB at boot, 25.40 MiB after live E2E |
| Desktop Rust process RAM | 49.95 MiB (`rytm.exe`, plus 135.39 MiB WebView2) |
| Cold startup | 347 ms desktop, 257 ms `--web` |
| Test count | 262 passed, 0 failed across 8 crates |

## The YouTube cinema axis (`ryt`)

`ryt` is a separate, optional YouTube video cinema axis.

- Enabled by default via the `rustyoutube` cargo feature (`--features rustyoutube`).
- Toggleable at runtime with `youtube_axis_enabled`.
- Launch it directly with `ryt.exe`, or from Music with `rytm --youtube`.
- Ambient Cinema Glow, chapter timeline, SponsorBlock segment skip, Shorts filter, and Subscriptions RSS.
- One press of `M` hands the timestamp over between Music and Video.

## Build

Requirements: Windows 10 or 11, Rust stable with the MSVC toolchain, and the WebView2 runtime.

Music only build:

```powershell
cargo build --release --no-default-features -p rytm-app --bin rytm
```

Full dual axis build. Produces `rytm.exe` and `ryt.exe`:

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

Binaries land in `%LOCALAPPDATA%\RustYouTubeMusic\bin`. `install.ps1` verifies the download against `SHA256SUMS.txt` from the release. `uninstall.ps1` removes the binaries, the PATH entry, and the startup registry key.

## CLI

| Command | Action |
| --- | --- |
| `rytm` | Open the Music app |
| `rytm --youtube` | Open the YouTube cinema axis |
| `rytm --mini` | Open the 360x112 Mini-Player |
| `rytm --web [--port <PORT>]` | Serve the web UI. `--port <PORT>` is optional |
| `rytm --portable` | Run in portable mode |
| `rytm --no-tray` | Disable the system tray icon |
| `rytm play <QUERY_OR_URL>` | Play a search query or URL |
| `rytm pause` | Pause playback |
| `rytm next` | Next track |
| `rytm prev` | Previous track |
| `rytm status` | Print playback status |
| `rytm yt <QUERY_OR_URL>` | Hand a query or URL to the YouTube axis |
| `ryt [QUERY_OR_URL]` | Launch the YouTube cinema directly |

## Keyboard shortcuts

| Key | Action |
| --- | --- |
| `Space` | Play / Pause |
| `Ctrl+K` or `/` | Command Palette |
| `M` | Music / YouTube handoff |
| `L` | Lyrics Stage |
| `E` | EQ Studio |
| `J` / `K` | Seek -10s / +10s |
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
    UI["KODAMA UI<br>WebView2"] <--> SRV["rytm-server<br>Axum + WS"]
    SRV <--> AUD["rytm-audio<br>Symphonia + cpal + FFT"]
    SRV <--> ITB["rytm-innertube<br>InnerTube / yt-dlp / Invidious"]
    SRV <--> DB["rytm-db<br>SQLite WAL + LRU Cache"]
    SRV <--> SVC["rytm-services<br>LRCLIB / SponsorBlock / Discord RPC"]
    SRV <--> WIN["rytm-win<br>SMTC / Tray / DWM / Hotkeys"]
```

- `rytm-server`: the Axum HTTP and WebSocket server the KODAMA UI talks to.
- `rytm-audio`: Symphonia decoding, cpal output, EQ, FFT.
- `rytm-innertube`: InnerTube, yt-dlp, and Invidious as YouTube data sources.
- `rytm-db`: SQLite in WAL mode plus the LRU offline cache.
- `rytm-services`: LRCLIB lyrics, SponsorBlock segments, Discord RPC.
- `rytm-win`: SMTC, tray, DWM, and global hotkeys.

CLI and IPC details: [docs/API_CONTRACT.md](docs/API_CONTRACT.md)

## Packaging and release

`scripts/package.ps1` builds the release binaries, stages `README.md`, `README.ja.md`, `LICENSE`, `install.ps1`, and `uninstall.ps1`, then creates `dist/RustYouTubeMusic-v0.1.0-x86_64-pc-windows-msvc.zip` and `dist/SHA256SUMS.txt`. Add `-MusicOnly` to package the music only build, or `-SkipBuild` to reuse existing `target\release` binaries.

Pushing a `v*` tag runs `.github/workflows/release.yml` on `windows-latest`: `cargo test --workspace`, `scripts/package.ps1`, and upload of the release ZIP plus `SHA256SUMS.txt`.

## License

MIT. See [LICENSE](LICENSE).
