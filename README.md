# UltraFastYT (`YT & YTM UltraFast`)

Lightweight native Windows desktop client for YouTube Music & YouTube Cinema, written in Rust (`UltraFastYT.exe`, plus `rytm.cmd` / `ryt.cmd` CLI shims). Audiophile-grade playback, Zero-Gap Synced HD/4K Cinema, 12 Themes Studio, and a bilingual EN/JA WebView2 shell.

日本語 README: [README.ja.md](README.ja.md)

## What is UltraFastYT?

UltraFastYT (`rytm`) is a native Windows YouTube Music & YouTube Cinema client. The audio pipeline runs in native Rust, and the UI runs in an ultra-light WebView2 shell.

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
- **Built-in AI Copilot (`Ctrl+J` & header pill button)**: slide-over assistant drawer (`#aiCopilotBtn` / `Ctrl+J` / `Cmd+J`) with a beginner-friendly 4-option onboarding flow (**OpenRouter One-Click OAuth PKCE** without Client IDs, **Local Ollama** with automatic model discovery, **Official OpenAI API Key** encrypted via Windows DPAPI, and **Local / Custom OpenAI-Compatible** endpoints, plus **Zero-Auth MCP** for external AI clients), connection testing (`POST /api/ai/test`), Windows DPAPI secret storage (`ai-secrets.dpapi`, never reading external CLI or browser auth caches), automated local & official YouTube Music cloud playlist creation (`create_playlist`, `add_to_playlist`, `remove_from_playlist`), queue curation, EQ/theme switching (`set_eq`, `set_theme`), and Browser-Use DOM automation (`RYTM.domBridge` `data-ai-ref` snapshot & `.rytm-ai-highlight` visual highlight actions).
- **MCP Server & AI-friendly CLI (`--json`)**: newline-delimited JSON-RPC 2.0 MCP stdio server (`UltraFastYT.exe mcp`) supporting protocols `2025-03-26` & `2024-11-05`, plus authenticated `POST /mcp` HTTP JSON-RPC, exposing 18 tools and 4 `ultrafastyt://` resources (`state`, `queue`, `playlists`, `ui/tree`), alongside `--json`-capable CLI commands (`mcp`, `ai`, `playlist`, `queue`, `axis`, `ui`).

## The YouTube cinema axis (`ryt`)

`ryt` / `UltraFastYT --youtube` launches the dedicated YouTube video cinema axis:

- Enabled by default via the `rustyoutube` cargo feature (`--features rustyoutube`).
- Toggleable at runtime with `youtube_axis_enabled`.
- Launch it directly with `ryt` (`ryt.cmd`), or via `UltraFastYT --youtube` / `rytm --youtube`.
- Synced native 48 kHz Opus audio alongside up to 4K video (`SyncedNative`), automatic `MuxedBrowser` fallback, codec/quality selector, caption tracks, chapter timeline, SponsorBlock segment skip, Shorts Default-Off filter, and Subscriptions RSS.
- One press of `M` hands off between Music and YouTube while keeping your timestamp, queue, and A-B loop intact.

## Build

Requirements: Windows 10 or 11, Rust stable with the MSVC toolchain, and the WebView2 runtime.

Music only build (`UltraFastYT.exe`):

```powershell
cargo build --release --no-default-features --features desktop -p rytm-app --bin UltraFastYT
```

Full dual axis build (`UltraFastYT.exe`):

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

Binaries land in `%LOCALAPPDATA%\RustYouTubeMusic\bin` (user data remains in `%APPDATA%\RustYouTubeMusic` for upgrade compatibility). `install.ps1` (canonical source in `scripts/install.ps1`) stages and unpacks inside `%LOCALAPPDATA%\RustYouTubeMusic\.staging-*` (never writing executables to `%TEMP%`), verifies `SHA256SUMS.txt`, gracefully closes running `UltraFastYT`/`rytm`/`ryt` processes before upgrading, creates Desktop and Start Menu `UltraFastYT.lnk` shortcuts with a normal visible window (never hidden or minimized), and registers `UltraFastYT.exe` for startup unless `-NoStartup` is passed. `uninstall.ps1` removes the binaries, shortcuts, PATH entry, and startup registry key.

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

Press `Ctrl+J` (`Cmd+J`), click the **AI Copilot** pill button (`#aiCopilotBtn`) in the titlebar, or select **Open AI Copilot** from the Command Palette (`Ctrl+K`) to open the slide-over AI Copilot drawer (`ui/js/ai-agent.js`).

- **Streamlined, safe setup options**:
  - **OpenRouter One-Click OAuth PKCE (`openrouter`)**: browser login with zero Client ID setup (plus an optional manual API key section).
  - **Local Ollama (`ollama`)**: free, 100% offline execution at `http://127.0.0.1:11434/v1` with automatic installed-model discovery (`GET /api/ai/ollama/models`).
  - **Official OpenAI API Key (`openai_api`)**: encrypted locally via Windows DPAPI (`ai-secrets.dpapi`).
  - **Local / Custom OpenAI-Compatible (`custom_openai_compatible`)**: connect LM Studio, `llama.cpp` server, vLLM, or any OpenAI-compatible endpoint.
  - **Zero-Auth MCP (`UltraFastYT.exe mcp` / `POST /mcp`)**: connect Claude Desktop, Cursor, VS Code, or Codex CLI without configuring API keys inside the app.
- **Connection testing & DPAPI security**: verify any configured provider with `POST /api/ai/test`. OAuth flows use OS CSPRNG + SHA-256 `S256` PKCE + CSRF `state` with an ephemeral `127.0.0.1` `/callback` listener. Credentials are persisted locally via Windows DPAPI in `ai-secrets.dpapi` (preserving compatibility with existing saved configs while keeping legacy provider key forms hidden from setup); external CLI or browser auth caches are never accessed.
- **Capabilities**: Automated local & official YouTube Music cloud playlist creation (`POST /api/library/cloud-playlists`), queue curation, playback and `Music <-> YouTube` axis control, 10-band EQ & theme switching, and Browser-Use DOM automation (`RYTM.domBridge` `data-ai-ref` snapshots with `.rytm-ai-highlight` visual feedback).

### MCP Server (`UltraFastYT.exe mcp` & `POST /mcp`)

UltraFastYT exposes an MCP JSON-RPC 2.0 server over both newline-delimited stdio (`UltraFastYT.exe mcp` / `rytm mcp`, protocol versions `2025-03-26` and `2024-11-05`) and authenticated HTTP (`POST /mcp` with `X-Rytm-Token` or `?token=`). By default, stdio mode discovers the running instance from `instance.json` (or accepts `--url` and `--token`).

- **18 MCP tools**: `get_player_state`, `control_playback`, `search_music`, `play_music`, `search_youtube`, `play_youtube_video`, `get_charts`, `get_lyrics`, `list_playlists`, `create_playlist`, `add_to_playlist`, `remove_from_playlist`, `delete_playlist`, `set_eq`, `set_theme`, `ui_snapshot`, `ui_act`, `run_ai_task`.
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

`scripts/package.ps1` builds the release binaries, stages `README.md`, `README.ja.md`, `LICENSE`, `install.ps1`, and `uninstall.ps1`, then creates `dist/RustYouTubeMusic-v0.1.0-x86_64-pc-windows-msvc.zip` and `dist/SHA256SUMS.txt`. Add `-MusicOnly` to package the music only build, or `-SkipBuild` to reuse existing `target\release` binaries.

Pushing a `v*` tag runs `.github/workflows/release.yml` on `windows-latest`: `cargo test --workspace`, `scripts/package.ps1`, and upload of the release ZIP plus `SHA256SUMS.txt`.

## License

MIT. See [LICENSE](LICENSE).
