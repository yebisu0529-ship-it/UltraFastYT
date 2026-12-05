<p align="center"><img src="assets/cover.png" alt="UltraFastYT Early Alpha. Lightweight, Hi-Fi YouTube Music &amp; 4K Synced YouTube Cinema" width="100%"></p>

**[Download UltraFastYT](https://yebisu0529-ship-it.github.io/UltraFastYT/)**

# UltraFastYT (`YT & YTM UltraFast`)

**Lightweight, Hi-Fi YouTube Music & 4K Synced YouTube Cinema** for Windows, macOS, and Linux. [App icon](assets/icon-512.png) · [Features](#what-is-ultrafastyt)

> [!WARNING]
> **Early Alpha (`v0.1.0-alpha.1`).** This pre-release is under active development. Expect rough edges and breaking changes. Bug reports and feedback are welcome on [GitHub Issues](https://github.com/yebisu0529-ship-it/UltraFastYT/issues).

日本語 README: [README.ja.md](README.ja.md)

## What is UltraFastYT?

UltraFastYT (`rytm`) is a desktop client for YouTube Music and YouTube. Its native Rust audio engine uses WSOLA to preserve pitch when you change playback speed. YouTube Cinema syncs native audio with up to 4K video and keeps playback controls and browsing in the same view. AI Copilot shows its actions in a compact trace. The three-column Lyrics Stage shows synced lyrics and the queue in playback order. You can also enable Official MV playback.

- **Native Windows GUI & single-instance guard**: `UltraFastYT.exe` builds with an embedded multi-resolution icon (`ultrafastyt.ico`) and the Windows GUI subsystem (`windows_subsystem = "windows"` in release) so desktop launches pop zero console windows, while CLI flags (`--help`, `--version`, `--web`, `--print-url`) and subcommands (`play`, `pause`, `next`, `prev`, `status`, `search`, `yt`) attach to the parent console (also callable via `rytm.cmd` and `ryt.cmd`). Re-launching while already running focuses the existing window instead of spawning a duplicate (`--web` servers can run alongside).
- **Audiophile native audio engine**: `symphonia` + `rusty-opus` SIMD 48 kHz Opus decoding (`1:1` bit-exact pass-through at 48 kHz or `Rubato` FFT64 resampling), 10-band `f64` parametric EQ with 5 Hz DC blocker, BS2B Crossfeed, ITU-R BS.1770-4 Annex 2 48-tap (12x4 polyphase) FIR 4x True-Peak Limiter (`-1.0 dBTP`), Momentary/Short-Term LUFS + True-Peak metering, 60 dB perceptual logarithmic volume curve, live Signal Path inspector, Sleep Timer with smooth fade-out, local audio file drop playback, repeat mode cycling (`off -> all -> one`), and gapless / equal-power crossfade playback.
- **WASAPI Exclusive + live Device Switcher**: opt-in event-driven Windows WASAPI Exclusive Mode (`IAudioClient`) with automatic fallback to WASAPI Shared Mode, plus live audio output device switching without restarting the app.
- **Discovery Lab, Explore Charts & Home Playlists**: dedicated Discovery Lab (`Unheard Radar`, `New Artists Only`, `Taste Bridge`, 8 mood pills, 1-click "Dive Into Unknown", Popular Mixes with unheard percentage badges, and 60s TTL feed caching), Explore & Global Charts (`Top Tracks`, trending music videos, and genres), plus Quick Picks, Featured Playlists, and Local/Cloud Playlists.
- **Fast Synced HD/4K YouTube Cinema**: separate YouTube video cinema axis (`ryt` / `UltraFastYT.exe --youtube`) with hover/focus stream prefetching, instant adaptive HD/4K quality & codec switching up to 2160p (H.264 / VP9 / AV1), closed captions (`WEBVTT`), infinite Home Feed paging (`continuation`), `Shift+L` single-video loop, Auto-Resume Progress bars, YouTube Comments drawer, Channel Videos pages, Corner Mini-Cinema PiP while browsing Music, and `SyncedNative` audio mode so pressing `M` hands off Music <-> YouTube on the same media ID with zero audio interruption.
- **Shorts Default-Off**: YouTube Shorts are filtered out by default (`hide_shorts = true`) across search, Home Feed, related videos, channel pages, and subscriptions, toggleable anytime.
- **12 WCAG-verified Themes + Custom Wallpaper Studio**: `studio-noir` (default), `kyoto-washi`, `oled-ink`, `braun-atelier`, `mcintosh-blue`, `nord-frost`, `tokyo-rain`, `sakura-dusk`, `matcha-zen`, `amber-tape`, `swiss-gallery`, and `catppuccin-mocha`, paired with `compact | standard | comfortable` UI density (`ui_density`), automatic migration from legacy theme IDs, opt-in `album_art_adaptive_tint`, and a `Custom & Wallpaper` tab (`CustomThemeConfig`) supporting translucent custom wallpapers (up to 15 MiB via `/api/theme/wallpaper` or URL/path), blur, panel opacity, hex color overrides, custom CSS, and JSON export/import.
- **Official YouTube Music login & Premium filtering**: isolated WebView2 sign-in window (`accounts.google.com` to `music.youtube.com`) with Google `AccountChooser` account switching, Windows DPAPI encrypted session (`session.dpapi`), `SAPISIDHASH` authentication, Cloud Library (`Liked`, `Playlists`, `History`), 2-way like sync, Premium account detection (`is_premium`), and automatic filtering of Premium-only/unplayable items when signed out or on a non-Premium account. External browser cookies are never accessed.
- **Lyrics Stage & SponsorBlock**: synced/plain LRCLIB lyrics with font-scale, timing offset (`±0.25s`), and Focus mode on the Lyrics Stage, native YouTube Music lyrics (`MPLYt`) parser in `rytm-innertube`, plus automatic SponsorBlock segment skipping.
- **Offline cache, Command Palette & Windows integration**: SQLite WAL + LRU cache for streams and artwork, `Ctrl+K` / `/` Command Palette (with URL timestamp auto-play, queue/repeat/account/theme actions), SMTC media controls, system tray, global hotkeys, WebView2 tray hibernation, Discord RPC, and a 360x112 Mini-Player.
- **Built-in AI Copilot (`Ctrl+J`)**. Open it from the pinned sidebar entry or the titlebar button. It can find tracks and curate the queue without opening search popups, create local and cloud playlists, and change EQ and themes.
- **MCP Server & AI-friendly CLI (`--json`)**: newline-delimited JSON-RPC 2.0 MCP stdio server (`UltraFastYT.exe mcp`) supporting protocols `2025-03-26` & `2024-11-05`, plus authenticated `POST /mcp` HTTP JSON-RPC, exposing 19 tools and 4 `ultrafastyt://` resources (`state`, `queue`, `playlists`, `ui/tree`), alongside `--json`-capable CLI commands (`mcp`, `ai`, `playlist`, `queue`, `axis`, `ui`).

## The YouTube cinema axis (`ryt`)

`ryt` / `UltraFastYT --youtube` launches the dedicated YouTube video cinema axis:

- Enabled by default via the `rustyoutube` cargo feature (`--features rustyoutube`).
- Toggleable at runtime with `youtube_axis_enabled`.
- Launch it directly with `ryt` (`ryt.cmd`), or via `UltraFastYT --youtube` / `rytm --youtube`.
- Synced native 48 kHz Opus audio alongside up to 4K video (`SyncedNative`), automatic `MuxedBrowser` fallback, codec/quality selector, caption tracks, chapter timeline, SponsorBlock segment skip, Shorts Default-Off filter, and Subscriptions RSS.
- One press of `M` hands off between Music and YouTube while keeping your timestamp, queue, and A-B loop intact.

## Build

Use stable Rust. Windows 10/11 needs the MSVC toolchain and WebView2. On Debian or Ubuntu, install the desktop and audio development libraries first.

```sh
sudo apt-get install pkg-config libgtk-3-dev libwebkit2gtk-4.1-dev libayatana-appindicator3-dev libasound2-dev libdbus-1-dev
```

```sh
cargo build --release --workspace
cargo build --release --no-default-features --features desktop -p rytm-app --bin UltraFastYT
```

The first command builds both axes. The second builds Music only.

## Install and uninstall

### Windows

**One-line installer for Early Alpha**

```powershell
& ([scriptblock]::Create((irm 'https://raw.githubusercontent.com/yebisu0529-ship-it/UltraFastYT/main/install.ps1'))) -Version v0.1.0-alpha.1
```

You can also install from a local build, a downloaded ZIP, or the standalone executable.

```powershell
.\install.ps1 -Local
.\install.ps1 -Archive .\UltraFastYT-v0.1.0-alpha.1-windows-x86_64.zip
.\UltraFastYT.exe install
```

`-Local` uses `target\release`. Add `-SourceDir <DIR>` to use another build folder. The standalone executable can install itself with `install`. The PowerShell installer supports `-MusicOnly`, `-Version`, `-InstallDir`, `-NoPath`, `-NoStartup`, and `-NoDesktop`. It verifies release ZIPs against `SHA256SUMS.txt`.

Uninstall **UltraFastYT** from Windows Installed apps, or run `& "$env:LOCALAPPDATA\RustYouTubeMusic\uninstall.ps1"`. For a custom location, pass `-InstallDir <DIR>` to `uninstall.ps1`. Uninstall keeps your settings and library.

### macOS and Linux

**One-line installer for Early Alpha**

```sh
curl -fsSL https://raw.githubusercontent.com/yebisu0529-ship-it/UltraFastYT/main/install.sh | bash -s -- --version v0.1.0-alpha.1
```

You can also install from a local build or a downloaded archive.

```sh
bash install.sh --local
bash install.sh --archive ./UltraFastYT-v0.1.0-alpha.1-x86_64-unknown-linux-gnu.tar.gz
```

`--local` uses `target/release` from the repository. You can pass a build or extracted package directory with `--local DIR`. Choose the archive for your system and CPU. The installer verifies downloads against `SHA256SUMS.txt` and also accepts `--version`, `--install-dir`, `--musiconly`, `--no-startup`, and `--no-path`.

On macOS the app appears in `~/Applications`. On Linux the launcher appears in the applications menu. On both platforms, the installer places the `rytm` CLI shim and, in the full build, the `ryt` shim in `~/.local/bin` by default.

Run `bash "${XDG_DATA_HOME:-$HOME/.local/share}/ultrafastyt/uninstall.sh"` to uninstall. If you used `--install-dir`, run `bash <DIR>/uninstall.sh`, or pass the same directory to `bash install.sh --uninstall --install-dir <DIR>`. Uninstall keeps your settings and library.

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
| `rytm --json <SUBCOMMAND>` | Emit machine-readable JSON output for CLI subcommands (global flag) |
| `rytm play [QUERY_OR_URL]` | Resume playback, or play a search query or URL |
| `rytm pause` | Pause playback |
| `rytm next` | Next track |
| `rytm prev` | Previous track |
| `rytm status` | Print playback status |
| `rytm search <QUERY>` | Search YouTube Music through the running instance |
| `rytm yt [QUERY_OR_URL]` | Switch to the YouTube axis (optionally searching a query) |
| `rytm mcp [--url <URL>] [--token <TOKEN>]` | Start the MCP stdio JSON-RPC 2.0 server |
| `rytm ai <PROMPT>...` | Run a natural-language task via the built-in AI assistant |
| `rytm playlist list` | List local and YouTube Music cloud playlists |
| `rytm playlist create <NAME> [--description <TEXT>] [--cloud] [--privacy <private\|unlisted\|public>] [--video-id <ID>] [--query <QUERY>]` | Create a local or YouTube Music cloud playlist |
| `rytm playlist add <PLAYLIST_ID> [--cloud] [--video-id <ID>] [--query <QUERY>]` | Add tracks by video ID or search query to a playlist |
| `rytm playlist remove <PLAYLIST_ID> <TRACK_ID> [--cloud] [--set-video-id <ID>]` | Remove a track from a local or cloud playlist |
| `rytm playlist delete <PLAYLIST_ID>` | Delete a local playlist |
| `rytm queue list` | Print the current playback queue |
| `rytm queue clear` | Clear all items from the playback queue |
| `rytm axis <music\|youtube>` | Switch the active application axis |
| `rytm ui snapshot [--max-elements <N>]` | Capture an interactive DOM snapshot with numeric `data-ai-ref` IDs |
| `rytm ui click [--ref <N>] [--selector <CSS>]` | Click a visible UI element by `ref` or CSS selector |
| `rytm ui type [--ref <N>] [--selector <CSS>] <TEXT> [--submit]` | Type text into an input element (optionally submitting) |
| `rytm ui select [--ref <N>] [--selector <CSS>] <VALUE>` | Choose an option in a `<select>` element |
| `rytm ui scroll [--delta-y <PX>] [--selector <CSS>]` | Scroll the active view or target container vertically |
| `rytm ui navigate [--view <VIEW>] [--axis <music\|youtube>]` | Navigate to a UI view and/or switch the active axis |
| `ryt [QUERY_OR_URL]` | Launch the YouTube cinema directly |

## AI Copilot & MCP Server

### Built-in AI Copilot (`Ctrl+J`)

Open the drawer from the pinned **AI Copilot** entry in the sidebar, the **AI Copilot** button in the titlebar, or `Ctrl+J` (`Cmd+J` on macOS). You can also select **Open AI Copilot** from the Command Palette (`Ctrl+K`).

- **Streamlined, safe setup options**:
  - **OpenRouter One-Click OAuth PKCE (`openrouter`)**: browser login with zero Client ID setup (plus an optional manual API key section).
  - **Local Ollama (`ollama`)**: free, 100% offline execution at `http://127.0.0.1:11434/v1` with automatic installed-model discovery (`GET /api/ai/ollama/models`).
  - **Official OpenAI API Key (`openai_api`)**: encrypted locally via Windows DPAPI (`ai-secrets.dpapi`).
  - **Local / Custom OpenAI-Compatible (`custom_openai_compatible`)**: connect LM Studio, `llama.cpp` server, vLLM, or any OpenAI-compatible endpoint.
  - **Zero-Auth MCP (`UltraFastYT.exe mcp` / `POST /mcp`)**: connect Claude Desktop, Cursor, VS Code, or Codex CLI without configuring API keys inside the app.
- **Connection testing & DPAPI security**: verify any configured provider with `POST /api/ai/test`. OAuth flows use OS CSPRNG + SHA-256 `S256` PKCE + CSRF `state` with an ephemeral `127.0.0.1` `/callback` listener. Credentials are persisted locally via Windows DPAPI in `ai-secrets.dpapi` (preserving compatibility with existing saved configs while keeping legacy provider key forms hidden from setup); external CLI or browser auth caches are never accessed.
- **Headless DJ**. AI Copilot uses direct tools to search, queue, and play tracks. The Codex CLI integration starts MCP with `mcp --no-ui-tools` to disable UI automation and keep search popups closed during queue curation. AI Copilot can also create playlists, switch playback axes, and change the 10-band EQ or theme.

### MCP Server (`UltraFastYT.exe mcp` & `POST /mcp`)

UltraFastYT exposes an MCP JSON-RPC 2.0 server over both newline-delimited stdio (`UltraFastYT.exe mcp` / `rytm mcp`, protocol versions `2025-03-26` and `2024-11-05`) and authenticated HTTP (`POST /mcp` with `X-Rytm-Token` or `?token=`). By default, stdio mode discovers the running instance from `instance.json` (or accepts `--url` and `--token`).

- **19 MCP tools**: `get_player_state`, `control_playback`, `search_music`, `play_music`, `enqueue_tracks`, `search_youtube`, `play_youtube_video`, `get_charts`, `get_lyrics`, `list_playlists`, `create_playlist`, `add_to_playlist`, `remove_from_playlist`, `delete_playlist`, `set_eq`, `set_theme`, `ui_snapshot`, `ui_act`, `run_ai_task`.
- Use `enqueue_tracks` to queue multiple tracks in one call. Pass `append_queue: true` to `play_music` to add a track to Up Next without replacing the current playback.
- **4 `ultrafastyt://` resources**: `ultrafastyt://state`, `ultrafastyt://queue`, `ultrafastyt://playlists`, `ultrafastyt://ui/tree`.

Claude Desktop / Cursor (`mcpServers`):

```json
{
  "mcpServers": {
    "ultrafastyt": {
      "command": "UltraFastYT.exe",
      "args": ["mcp"]
    }
  }
}
```

VS Code (`.vscode/mcp.json`):

```json
{
  "servers": {
    "ultrafastyt": {
      "type": "stdio",
      "command": "UltraFastYT.exe",
      "args": ["mcp"]
    }
  }
}
```

## Keyboard shortcuts

| Key | Action |
| --- | --- |
| `Space` | Play / Pause (Cinema-scoped when on YouTube axis) |
| `Ctrl+K` or `/` | Command Palette |
| `Ctrl+J` / `Cmd+J` | Toggle AI Copilot Drawer |
| `M` | Seamless Music / YouTube handoff |
| `L` | Lyrics Stage (Music) / Seek +10s (Cinema) |
| `Shift+L` | Single-video loop (Cinema) |
| `E` | EQ Studio (Music) |
| `Q` | Queue Drawer |
| `J` / `K` / `Left` / `Right` | Seek -10s / Play-Pause / Seek -5s / +5s (Cinema) |
| `F` | Mini-Player (Music) / Fullscreen (Cinema) |
| `T` / `C` / `0-9` | Theater / Captions CC / Jump % (Cinema) |
| `Shift+M` | Mute |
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
- `rytm-services`: LRCLIB lyrics, SponsorBlock segments, Discord RPC, and multi-provider AI client with PKCE S256 OAuth + DPAPI `ai-secrets.dpapi` credential storage (`ai`).
- `rytm-win`: SMTC, tray, DWM, and global hotkeys.
- `rytm-app`: desktop WebView2 shell, `LiveBackend`, AI Copilot tool-calling loop (`ai_agent`), MCP JSON-RPC 2.0 server (`mcp`), and CLI (`cli`).

CLI and IPC details: [docs/API_CONTRACT.md](docs/API_CONTRACT.md)

## Packaging and release

Use `scripts/package.ps1` on Windows or `bash scripts/package-unix.sh` on macOS and Linux. They write the release archive and `SHA256SUMS.txt` under `dist/`. Use `-MusicOnly` or `--musiconly` to package the Music build.

Pushing a `v*` tag builds full and Music-only archives for Windows x64, macOS Apple silicon and Intel, and Linux x64. The release job publishes the archives, the merged checksums, and standalone installer scripts.

## License, copyright, and unofficial status

Copyright © 2026 yebisu0529-ship-it / UltraFastYT Contributors — MIT License. See [LICENSE](LICENSE).

UltraFastYT is an independent, unofficial client. It is not affiliated with YouTube, YouTube Music, or Google LLC.
