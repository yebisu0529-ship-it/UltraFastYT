<div align="center">

<img src="assets/cover.png" alt="UltraFastYT Early Alpha" width="100%">

# UltraFastYT

**Lightweight, Hi-Fi YouTube Music & 4K Synced YouTube Cinema.**

[Download Site](https://yebisu0529-ship-it.github.io/UltraFastYT/) · [Releases](https://github.com/yebisu0529-ship-it/UltraFastYT/releases) · [日本語](README.ja.md) · [Feedback (no account needed)](https://yebisu0529-ship-it.github.io/UltraFastYT/#feedback) · [GitHub Issues](https://github.com/yebisu0529-ship-it/UltraFastYT/issues) · [App icon](assets/icon-512.png)

</div>

> [!WARNING]
> **Early Alpha (`v0.2.5`)** is under active development. Expect rough edges and breaking changes. Use the [feedback form](https://yebisu0529-ship-it.github.io/UltraFastYT/#feedback) without a GitHub account or post on [GitHub Issues](https://github.com/yebisu0529-ship-it/UltraFastYT/issues). Both publish your report, so leave out personal information.

## What is UltraFastYT?

UltraFastYT (`YT & YTM UltraFast`) is a desktop client for Windows, macOS, and Linux with a native Rust audio engine (`rytm`) and synced 4K YouTube Cinema (`ryt`).
Lyrics Stage shows the queue beside the lyrics when there is room. In Focus mode, press `Q` to bring up the queue without leaving the song.
Pick a task in AI Copilot. Run 44 actions on-device, including EQ suggestions based on the playing audio.

### At a Glance

| Area | Highlights |
| --- | --- |
| Audio | Native 48 kHz Opus, pitch-preserving speed, 10-band EQ, WASAPI Exclusive |
| 4K Cinema | Synced native audio, captions, chapters, seamless Music / YouTube handoff |
| Lyrics & Discovery | Three-column Lyrics Stage, Discovery Lab, global charts |
| UI & Integration | 20 themes, custom wallpaper, offline cache, Mini-Player |
| AI & MCP | [68 Copilot samples](docs/COPILOT.md), 21 MCP tools, headless DJ |

### Audio Engine

- **Decode and resample** · `symphonia` + `rusty-opus` SIMD 48 kHz Opus decoding, with bit-exact `1:1` pass-through at 48 kHz or `Rubato` FFT64 resampling.
- **EQ and crossfeed** · 10-band `f64` parametric EQ with a 5 Hz DC blocker, plus BS2B Crossfeed.
- **Playback speed** · WSOLA preserves pitch as you change speed.
- **True-Peak Limiter** · ITU-R BS.1770-4 Annex 2, 4x oversampling via a 48-tap (12x4 polyphase) FIR, with a normal ceiling of `−1 dBTP`. Bluetooth music mode reserves an extra 1 dB on detected stereo Bluetooth outputs when the limiter is active.
- **Metering and volume** · Momentary/Short-Term LUFS and True-Peak metering, a 60 dB perceptual logarithmic volume curve, and a live Signal Path inspector.
- **Playback options** · Sleep Timer with smooth fade-out, drag-and-drop for local audio files, and repeat cycling (`off -> all -> one`).
- **Track transitions** · Gapless playback and equal-power crossfade.
- **Resume music** · The app saves the queue, track, playback position, volume, and mute setting on this device. After restart, press **Resume** on Home or `Space` to pick up where you left off. Playback stays stopped until you choose to resume.
- **Continuous playback** · When your queue runs out, similar songs follow. The queue marks where the added songs begin. Turn off Autoplay in the queue to stop when your picks end.
- **Fine volume control** · Hover over the volume slider in the music dock or video player to see the percentage. Each mouse wheel notch changes the volume by 1%. Scrolling keeps a muted player silent.
- **Find in queue** · Press `Ctrl+F` to filter by title, artist, or album. Track numbers and playback order stay the same. Use `↑` and `↓` to choose a match, `Enter` to play it, or `Esc` to clear the filter.
- **Share a moment** · Paste a YouTube or YouTube Music link into `Ctrl+K`, choose music or video, and press `Enter`. A link ending in `?t=1m23s` starts at 1 minute 23 seconds. The YouTube search field also accepts timestamped links. Press `Ctrl+Shift+C` to copy a link to the current moment in a streamed track or video.
- **Search** · Press `Ctrl+K` or `/`. Songs and videos appear as each service responds. In the native app, your own playlists whose names begin with the query come first. A row you moved to stays selected when more results arrive. Switch between Music, Videos and Playlists with `Ctrl+Tab` in the native app. Choose **Play next** to insert a track after this song, or **Add to end of queue** to keep everything ahead of it.
- **Undo a removal** · Select **Undo** after removing a song to put it back in its original slot. Undo expires when the queue is edited again. You keep listening from your current position.
- **Browse your library** · Sort by title, artist or length in the native app. Sorting changes the view only. The count and running time follow your filter.
- **Windows output** · Opt-in, event-driven WASAPI Exclusive (`IAudioClient`) with automatic WASAPI Shared fallback when unavailable or busy.
- **Audio & output** · Open Settings, or select the output badge on a wide native player. Check the current device, PCM sample rate, channel count and exclusive mode. If another application has released the device, press Play or Refresh devices to reconnect.

### Bluetooth music mode

On by default for native playback. When the Windows default is a low-rate mono Bluetooth output, the player checks for a single stereo endpoint on the same headset. You can pin a particular device in **Settings → Audio & output**. The player remembers that choice across disconnects. When Bluetooth audio would move to another device unexpectedly, playback pauses. Check the output and press Play to resume.

The displayed rate describes the app’s PCM output. The operating system and headset handle wireless encoding. If the sound narrows during a call, try using a separate microphone. [Microsoft explains when Windows switches profiles](https://learn.microsoft.com/en-us/windows-hardware/drivers/bluetooth/bluetooth-classic-audio). Pure Direct bypasses the peak limiter.

### Reading lyrics

In a small native window, open Lyrics Stage with `L` to put lyrics first. Select the artwork to expand the visualizer. The app remembers the text size, lyric styles and visualizer. On the web, scroll to read ahead and use **Back to current line** or `Esc` to resume following.

### 4K YouTube Cinema (`ryt`)

- **Dedicated video axis** · Launch with `ryt` (`ryt.cmd`), `UltraFastYT --youtube` (`UltraFastYT.exe --youtube` on Windows), or `rytm --youtube`.
- **Availability** · Enabled by default through the Cargo feature `rustyoutube` (`--features rustyoutube`). Toggle it at runtime with `youtube_axis_enabled`.
- **Video streams** · Hover or focus to prefetch. Instant adaptive HD/4K quality and codec switching up to 2160p (H.264 / VP9 / AV1), with a quality/codec picker.
- **Audio sync** · `SyncedNative` pairs native 48 kHz Opus audio with video, with automatic `MuxedBrowser` fallback.
- **Handoff** · Press `V` during a streamed song to open its video, then `Shift+M` to return to Music. When the native audio stream carries over, playback position, pause state, queue, and A–B repeat stay intact.
- **Continue watching** · Return to a video from YouTube Home. The native player saves your position on this device from five seconds in until you reach 95% of the video. It skips live streams and videos of unknown length. Use the × on a card to clear its saved position.
- **Player controls** · Closed captions (`WEBVTT`), chapters, video looping, and SponsorBlock skipping. Press `?` while watching for video shortcuts.
- **Browse while watching** · Browse and control playback in the same view, or use Corner Mini-Cinema PiP while browsing Music.
- **Video discovery** · Infinite Home Feed paging (`continuation`), YouTube Comments drawer, Channel Videos pages, and Subscriptions RSS.
- **Shorts Default-Off** · `hide_shorts = true` filters search, Home Feed, related videos, channel pages, and subscriptions. Change it anytime in settings.

### Lyrics Stage, Discovery & Account

- **Quick Picks** · Hover over a track and select the crossed-out eye to hide it from Music Home and Discover on this device. Select **Undo** immediately or restore tracks later under **Settings → Account & hidden songs**. Your likes, history, queue and playlists stay intact.
- **Lyrics Stage** · Press `L` to open the player. Switch between Scroll and Kinetic for synced lyrics. Adjust timing per song in 0.1-second steps, or hold `Shift` for 0.5-second steps.
- **Chorus jumps** · Markers lead to the estimated start of a repeated section. If there’s no reachable chorus before the song or A–B loop ends, the player marks reachable drops. The waveform combines each visible interval’s energy so that sustained and brief sounds look different.
- **Waveform & particles** · The cover stays still while particles around it follow the music. Choose Dynamic, Subtle, or Off in settings. On desktop, press `Ctrl+K` and search for “particles” to cycle through the modes.
- **Queue** · Select a row to start at that position, even when the same song appears twice. Click the count in the header to scroll back to the current song.
- **Music playback** · Native YouTube Music lyrics (`MPLYt`) via `rytm-innertube`, optional Official MV playback, and automatic SponsorBlock segment skipping.
- **Discovery Lab** · `Unheard Radar`, `New Artists Only`, `Taste Bridge`, 8 mood pills, and one-click **Dive Into Unknown**.
- **Popular Mixes** · Unheard percentage badges and a 60s TTL feed cache.
- **Explore & Global Charts** · `Top Tracks`, trending music videos, and genres.
- **Home and library** · Home uses what you’ve listened to on this device to suggest songs to revisit and music by similar artists. Switch between Local and YT Music in the library.
- **Artists and albums** · Find both in Music search or open a name from a song. Artist pages list popular songs and releases. Album pages let you play, shuffle, queue, or save the album to a playlist.
- **Track menu** · Right-click a song or choose `…` to play it next, add it to the queue or a playlist, start radio, like it, open its artist or album, or copy its link.
- **Official YouTube Music sign-in** · Isolated `--auth-window` sign-in subprocess from `accounts.google.com` to `music.youtube.com`, with Google `AccountChooser` for switching accounts.
- **Session and library** · Windows DPAPI stores `session.dpapi` (protected by a cross-process lock). `SAPISIDHASH` authenticates Cloud Library access (**Liked**, **Playlists**, **History**) and two-way like sync.
- **Premium filtering** · `is_premium` determines account tier. Signed-out and non-Premium sessions automatically filter Premium-only and unplayable items.
- **Cookie isolation** · The app isolates YouTube Music cookies inside its encrypted session store without accessing external browser cookies.

### Native GPU Shell, Themes, Cache & Windows Integration

- **Native GPU desktop UI** · Powered by `rytm-gpui` (`gpui-fast` + `gpui-component`) on DirectX 11, Metal, or Vulkan, with a native `libmpv` / `ffmpeg` 4K Cinema video engine. Use `--web` for browser mode or `--legacy-webview` for the WebView fallback.

- **20 themes** · Choose a base palette such as `studio-noir` (default), `kyoto-washi` or `aurora-glass`.
- **Glass mode** · Choose Clear Glass or Dark Glass from the theme menu or Settings. Off restores your base palette. The app draws the light effects locally and respects reduced motion.
- **Appearance** · `ui_density` supports `compact`, `standard`, and `comfortable`. Legacy theme IDs migrate automatically. `album_art_adaptive_tint` is opt-in.
- **Custom & Wallpaper** · Choose a local image or enter an image URL for your wallpaper.
- **Wallpaper controls** · Blur, panel opacity, hex color overrides, custom CSS, and JSON import/export.
- **Offline cache** · SQLite WAL and LRU caching for streams and artwork.
- **Command Palette** · Open with `Ctrl+K` or `/` to play from a URL timestamp or manage the queue, repeat, account, and themes.
- **Windows GUI** · `UltraFastYT.exe` embeds the multi-resolution `ultrafastyt.ico` (including 256px). Release builds use `windows_subsystem = "windows"` for console-free desktop launches.
- **Console attach** · `--help`, `--version`, `--web`, `--print-url`, and commands such as `play`, `pause`, `next`, `prev`, `status`, `search`, and `yt` attach to the parent console. Shims are `rytm.cmd` and `ryt.cmd`.
- **Single instance** · Relaunching focuses the existing window. Separate `--web` servers can run alongside it.
- **Desktop controls** · SMTC media controls, system tray, global hotkeys, Discord RPC, and a 360x112 Mini-Player.
- **Tray hibernation** · When the app rests in the tray, it can release UI caches while audio keeps playing.
- **First launch** · The native app opens without a setup dialog. A card on Home explains the sound settings and asks before enabling exclusive output.
- **Logs** · The app keeps recent logs in `logs/ultrafastyt.log` and its rotated copies. Open the log folder from **Settings → Updates & help**.

### AI Copilot (`Ctrl+J`) and MCP

- **Pick a task** · Press `Ctrl+J` or select **AI Copilot** in the title bar. Open **Samples** to search or browse sound, mixes, playback, listening history, discovery and video.
- **Match the sound** · Play a few seconds in the desktop player, then choose **Match this track**. Audition the 10-band suggestion for 20 seconds or keep it for this track. Saving applies it to all tracks.
- **Listen or ask** · The 25-minute focus mix drafts a playlist locally for review. Send or edit a guided AI prompt, then select an answer to ask a follow-up. [See every sample and the CLI guide](docs/COPILOT.md).

| Provider | Setup |
| --- | --- |
| Codex CLI (`codex_cli`) | Use automatic selection or choose a model such as GPT-6.3 Astra if your account has access |
| OpenRouter (`openrouter`) | One-click OAuth PKCE in the browser, with no Client ID setup and an optional manual API key |
| Local Ollama (`ollama`) | Free, fully offline at `http://127.0.0.1:11434/v1`, with automatic model discovery via `GET /api/ai/ollama/models` |
| OpenAI (`openai_api`) | Official API key stored in Windows DPAPI-encrypted `ai-secrets.dpapi` |
| OpenAI-compatible (`custom_openai_compatible`) | Connect to LM Studio, a `llama.cpp` server, vLLM, or another compatible endpoint |

- **Connection test** · Verify the configured provider with `POST /api/ai/test`.
- **OAuth** · OS CSPRNG, SHA-256 `S256` PKCE, and CSRF `state` with an ephemeral `127.0.0.1` `/callback` listener.
- **Credential storage** · Windows DPAPI encrypts `ai-secrets.dpapi`. Existing saved configs remain compatible, and setup hides legacy provider key forms. External CLI and browser auth caches stay untouched.

#### MCP connections

Claude Desktop, Cursor, VS Code, and Codex CLI can connect without an AI provider key in UltraFastYT.

- **Stdio** · `UltraFastYT.exe mcp` / `rytm mcp` uses newline-delimited JSON-RPC 2.0 and MCP protocols `2025-03-26` and `2024-11-05`.
- **Instance discovery** · Stdio reads `instance.json` by default. Use `--url` and `--token` to connect explicitly.
- **HTTP** · Authenticated JSON-RPC via `POST /mcp` with `X-Rytm-Token` or `?token=`.
- **CLI automation** · Use the global `--json` flag with subcommands such as `mcp`, `ai`, `playlist`, `queue`, `axis`, and `ui`.

#### 21 MCP tools

| Area | Tools |
| --- | --- |
| Playback and queue | `get_player_state`, `control_playback`, `play_music`, `enqueue_tracks` |
| Search and discovery | `search_music`, `search_youtube`, `play_youtube_video`, `get_charts`, `get_lyrics` |
| Playlists | `list_playlists`, `propose_playlist`, `create_playlist`, `add_to_playlist`, `remove_from_playlist`, `delete_playlist` |
| Settings | `set_eq`, `set_theme` |
| UI and AI | `ui_snapshot`, `ui_act`, `copilot_action`, `run_ai_task` |

`mcp --no-ui-tools` exposes 19 tools and 3 resources. `copilot_action` takes one local action ID. EQ and playlist proposals wait for your approval.

- Use `enqueue_tracks` to queue multiple tracks in one call.
- Pass `append_queue: true` to `play_music` to add a track to Up Next without replacing current playback.
- **4 MCP resources** · `ultrafastyt://state`, `ultrafastyt://queue`, `ultrafastyt://playlists`, `ultrafastyt://ui/tree`.

#### MCP client configuration

**Claude Desktop / Cursor (`mcpServers`)**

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

**VS Code (`.vscode/mcp.json`)**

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

## Install and uninstall

### Windows

**Install Early Alpha from GitHub**

```powershell
& ([scriptblock]::Create((irm 'https://raw.githubusercontent.com/yebisu0529-ship-it/UltraFastYT/main/install.ps1'))) -Version v0.2.5
```

Use `-MusicOnly` to install the Music-Only edition.

```powershell
& ([scriptblock]::Create((irm 'https://raw.githubusercontent.com/yebisu0529-ship-it/UltraFastYT/main/install.ps1'))) -MusicOnly
```

By default, `install.ps1` adds a `Run` registry entry for the current user so UltraFastYT starts when you sign in to Windows. To disable auto-start, pass `-NoStartup`. This also removes any existing UltraFastYT entry.

```powershell
& ([scriptblock]::Create((irm 'https://raw.githubusercontent.com/yebisu0529-ship-it/UltraFastYT/main/install.ps1'))) -NoStartup
```

**Install from a local build, downloaded ZIP, or standalone executable**

```powershell
.\install.ps1 -Local
.\install.ps1 -Archive .\UltraFastYT-v0.2.5-windows-x86_64.zip
.\UltraFastYT.exe install
```

- `-Local` uses `target\release`. Use `-SourceDir <DIR>` to choose another build folder.
- Other installer flags include `-Version`, `-InstallDir`, `-NoPath`, and `-NoDesktop`.
- The installer verifies release ZIPs against `SHA256SUMS.txt`.
- If the Windows update fails, the installer tries to restore the previous files. If it reports a registration failure, check PATH, shortcuts and registry entries before retrying. If it reports an incomplete rollback, keep the backups at the path in the error.

**Uninstall**

- Remove **UltraFastYT** from Windows Installed apps or run the script at `%LOCALAPPDATA%\RustYouTubeMusic\uninstall.ps1`.
- If you used a custom location, pass `-InstallDir <DIR>` to `uninstall.ps1`.
- Uninstall keeps your settings and library.

```powershell
& "$env:LOCALAPPDATA\RustYouTubeMusic\uninstall.ps1"
```

### macOS / Linux

**Install Early Alpha from GitHub**

```sh
curl -fsSL https://raw.githubusercontent.com/yebisu0529-ship-it/UltraFastYT/main/install.sh | bash -s -- --version v0.2.5
```

**Install from a local build or downloaded archive**

```sh
bash install.sh --local
bash install.sh --archive ./UltraFastYT-v0.2.5-x86_64-unknown-linux-gnu.tar.gz
```

- `--local` uses the repository's `target/release`. Use `--local DIR` for a different build or extracted package directory.
- Pick an archive for your OS and CPU. The installer verifies downloads against `SHA256SUMS.txt`.
- Linux needs glibc 2.35 or later, as in Ubuntu 22.04 and Debian 12. When `ldd` is available, the installer checks for missing glibc versions before replacing the executable and reports missing shared libraries. Without `ldd` it skips these checks. On Debian and Ubuntu, `sudo apt install libwebkit2gtk-4.1-0 libxkbcommon-x11-0` adds the usual libraries. The tray icon also needs `libayatana-appindicator3-1`.
- Other installer flags include `--version`, `--install-dir`, `--musiconly`, `--no-startup`, and `--no-path`.
- Open the app from `~/Applications` on macOS or the applications menu on Linux. CLI shims go in `~/.local/bin` by default (`rytm` and, in the full build, `ryt`).

**Uninstall**

```sh
bash "${XDG_DATA_HOME:-$HOME/.local/share}/ultrafastyt/uninstall.sh"
```

- For a custom install directory, run `bash <DIR>/uninstall.sh` or pass the same `--install-dir` value to `bash install.sh --uninstall --install-dir <DIR>`.
- Uninstall keeps your settings and library.

### In-app and CLI self-update

Open **Settings > Check for Updates** or click the update badge in the title bar. The app checks GitHub Releases and verifies the downloaded archive's SHA-256 checksum against `SHA256SUMS.txt`. After verification, it safely replaces the executable and restarts automatically. Your settings and library are kept.

The update check includes pre-releases by default. You can change this in Settings.

Check for an update from the terminal with the first command. Run the second to install an available update.

```sh
rytm update --check
rytm update
```

## Build

Use stable Rust on all platforms.

- **Windows 10/11** · Install the MSVC toolchain (WebView2 runtime is already included on Windows 11 for `--auth-window` and `--legacy-webview`).
- **Debian / Ubuntu** · Install the desktop, Vulkan/Wayland/X11, and audio development libraries.

```sh
sudo apt-get install pkg-config libgtk-3-dev libwebkit2gtk-4.1-dev libayatana-appindicator3-dev libasound2-dev libdbus-1-dev libxkbcommon-dev libxkbcommon-x11-dev libfontconfig1-dev libxcb1-dev libxcb-shape0-dev libxcb-xfixes0-dev libwayland-dev libvulkan-dev
```

```sh
cargo build --release --workspace
cargo build --release --no-default-features --features desktop -p rytm-app --bin UltraFastYT
```

The first command builds both axes. The second builds Music only.

## CLI

`UltraFastYT`, `rytm`, and `ryt` share the same CLI flags. `ryt` defaults to the YouTube axis.

| Command | Action |
| --- | --- |
| `UltraFastYT` / `rytm` | Open the Music app |
| `rytm --youtube` | Open the YouTube cinema axis |
| `rytm --mini` | Open the 360x112 Mini-Player |
| `rytm --web [--port <PORT>]` | Serve the headless web UI (`--port <PORT>` defaults to `0`) |
| `rytm --legacy-webview` | Open the legacy WebView2 / WebKit desktop shell |
| `rytm play [QUERY_OR_URL]` | Resume playback, or play a search query or URL |
| `rytm pause` | Pause playback |
| `rytm next` | Next track |
| `rytm prev` | Previous track |
| `rytm status` | Print playback status |
| `rytm update [--check]` | Install an available update or check availability with `--check` |
| `rytm search <QUERY>` | Search YouTube Music through the running instance |
| `rytm yt [QUERY_OR_URL]` | Switch to the YouTube axis (optionally searching a query) |
| `rytm mcp [--url <URL>] [--token <TOKEN>]` | Start the MCP stdio JSON-RPC 2.0 server |
| `rytm ai --samples --lang en` | Browse the English catalog, even when the player is closed |
| `rytm ai --sample focus_25` | Draft a mix up to 25 minutes long |
| `rytm ai <PROMPT>...` | Run a natural-language task via the built-in AI assistant |
| `ryt [QUERY_OR_URL]` | Open YouTube Cinema. Supply a video URL or a search phrase in quotes to play a result. |

<details>
<summary>Extended CLI and automation</summary>

| Command | Action |
| --- | --- |
| `rytm --axis <music\|youtube>` | Explicit startup axis (`music` or `youtube`) |
| `rytm --portable` | Store config/DB/cache in `rytm-portable` next to the binary |
| `rytm --no-tray` | Disable the system tray icon |
| `rytm --print-url` | Print the authenticated localhost URL (`http://127.0.0.1:<port>/?token=<token>`) |
| `rytm --json <SUBCOMMAND>` | Emit machine-readable JSON output for CLI subcommands (global flag) |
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
| `rytm ui type [--ref <N>] [--selector <CSS>] <TEXT> [--submit]` | Type text and optionally submit it (Web renderer) |
| `rytm ui select [--ref <N>] [--selector <CSS>] <VALUE>` | Choose an option in a `<select>` element (Web renderer) |
| `rytm ui scroll [--delta-y <PX>] [--selector <CSS>]` | Scroll the active view or specified container (Web renderer) |
| `rytm ui navigate [--view <VIEW>] [--axis <music\|youtube>]` | Navigate to a UI view and/or switch the active axis |

</details>

## Keyboard shortcuts

In the native macOS app, you can also use `Cmd` in place of `Ctrl` for the Command Palette, Copilot, the queue filter, glass mode, Talk translation, and timestamped links. In Web Music, `F` toggles fullscreen and `Shift+F` opens the mini player.

| Key | Action |
| --- | --- |
| `Space` | Play / Pause (Cinema-scoped when on YouTube axis) |
| `Ctrl+K` or `/` | Command Palette |
| `Ctrl+F` | Find in queue |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Next / previous search filter (native) |
| `Alt+←` / `Alt+→`, mouse Back / Forward buttons | Previous / next page (native). `Cmd+[` / `Cmd+]` also work on macOS. |
| `Shift+P` / `Shift+N` | Previous / next track in Music or previous / next video in Cinema |
| `←` / `→` | Seek back / forward 5 seconds in Cinema (native and Web) and native Music, or 10 seconds in Web Music |
| `Ctrl+←` / `Ctrl+→` | Previous / next chapter in Cinema. On macOS, use `Option+←` / `Option+→` instead. |
| `Ctrl+Shift+G` | Cycle glass mode in the native app (Standard → Clear Glass → Dark Glass). On macOS, `Cmd+Shift+G` also works. |
| `Ctrl+Shift+C` | Copy link at current playback time |
| `Ctrl+J` / `Cmd+J` | Toggle AI Copilot Drawer |
| `M` | Mute |
| `Shift+M` | Continue listening in Music |
| `V` | Open the streamed song as a video or switch to Cinema |
| `L` | Lyrics Stage (Music) / Seek +10s (Cinema) |
| `Shift+L` | Single-video loop (Cinema) |
| `Ctrl+Shift+L` | Toggle Talk translation in Cinema |
| `E` | EQ Studio (Music) |
| `Q` | Show or hide the queue |
| `J` / `K` | Seek back 10 seconds / play or pause (Cinema) |
| `F` | Toggle fullscreen |
| `Esc` | Close the top panel or exit fullscreen, theater, or focus mode |
| `T` / `C` / `0-9` | Theater / Captions / Jump to 0–90% of the video |
| `Ctrl+Alt+Space` | Global play / pause |
| `Ctrl+Alt+Left` | Global previous track |
| `Ctrl+Alt+Right` | Global next track |
| `Ctrl+Alt+M` | Global Mini-Player |
| `?` | Help overlay |

## Architecture

```mermaid
flowchart LR
    UI["UltraFastYT Native UI<br>rytm-gpui (GPUI · DX11/Metal/Vulkan)"] <--> SRV["rytm-server<br>Axum + WS"]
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
- `rytm-win`: SMTC, tray, DWM, DPAPI session storage, and global hotkeys.
- `rytm-gpui`: native GPU desktop shell (`gpui-fast` + `gpui-component`) and two-tier native 4K Cinema engine (`libmpv` + `ffmpeg`).
- `rytm-app`: desktop host (native GPUI default, `--legacy-webview` fallback, `--auth-window` sign-in subprocess), `LiveBackend`, AI Copilot tool-calling loop (`ai_agent`), MCP JSON-RPC 2.0 server (`mcp`), and CLI (`cli`).

CLI and IPC details: [docs/API_CONTRACT.md](docs/API_CONTRACT.md)

Layout rules for pages: [docs/LAYOUT.md](docs/LAYOUT.md)

## Packaging and release

Use `scripts/package.ps1` on Windows or `bash scripts/package-unix.sh` on macOS and Linux. They write the release archive and `SHA256SUMS.txt` under `dist/`. Use `-MusicOnly` or `--musiconly` to package the Music build.

Pushing a `v*` tag builds full and Music-only archives for Windows x64, macOS Apple silicon and Intel, and Linux x64. The release job publishes the archives, the merged checksums, and standalone installer scripts.

## Contributors

[@MaryCache](https://github.com/MaryCache) reviewed the [native player](https://github.com/yebisu0529-ship-it/UltraFastYT/issues/1), [audio engine and storage](https://github.com/yebisu0529-ship-it/UltraFastYT/issues/2), and [Web UI and documentation](https://github.com/yebisu0529-ship-it/UltraFastYT/issues/3). Their reports helped us find playback, synchronization, and usability problems.

## License, copyright, and trademarks

Copyright © 2026-2027 Studio Yebisu / Yebisu (yebisu0529-ship-it) and UltraFastYT Contributors · Source code is licensed under the GNU General Public License v3.0 only (`GPL-3.0-only`). See [LICENSE](LICENSE).

`UltraFastYT` and `Studio Yebisu`, along with the project wordmarks and application icons, are brand identifiers of Studio Yebisu. `GPL-3.0-only` grants copyright permissions for the software (including verbatim redistribution under GPL-3.0) and does not grant trademark rights to market or present modified forks as official `UltraFastYT` or `Studio Yebisu` releases beyond uses permitted by applicable law.

UltraFastYT is an independent, unofficial client. It is not affiliated with YouTube, YouTube Music, or Google LLC.
