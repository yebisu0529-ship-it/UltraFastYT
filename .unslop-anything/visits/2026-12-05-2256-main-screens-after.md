# Dr. Unslopovich's diagnosis

Verdict: All static findings, accessibility probe defects, narrow-window overflows, contrast failures, and review regressions are cleared; remaining structural layout choices stay unchanged under Ask-first rules.

Stack: Rust and Axum HTTP/WebSocket with a vanilla HTML, CSS, and JavaScript client (Desktop WebView2 and `--web` loopback shell).

Reviewed: Listen Now, Explore, Lyrics Stage, EQ Studio, Settings, Queue Drawer, and AI Copilot in a live portable release build (`UltraFastYT.exe`) across Studio Noir (`#0e0f12` / `#e5a94c`) and Kyoto Washi (`#f5f1e8` / `#ab3a24`) at `1280x820` and Home at `768x820`, paired with independent Fresh-Look visual review, multi-lab code review, and Playwright keyboard/DOM regression checks.

Score: 20/24 Outpatient · Task path 3 · Truth 3 · Native fit 3 · States 3 · Access 4 · Specificity 4

- `Task path 3 -> 3`
- `Truth 3 -> 3`
- `Native fit 2 -> 3`
- `States and input 2 -> 3`
- `Access 1 -> 4`
- `Specificity 4 -> 4`

Performance: Not profiled.

Capture: 2026-12-05T22:56:01+09:00 · Base commit `4c1ca8249dbb248777219c55c5cf00ba4b726a9d` · `unslop-anything 3.4.1` (`28550552d153192d0258c0100be9e25ceb9d9337`) · Microsoft Edge `158.0.4370.45` (`dom-probe.js` `--minTarget 24`). All 15 served UI assets matched the working tree after CRLF normalization. Temporary `--portable` processes exited and temp directories were removed after each run.

## Before vs After metrics

| Gate / Metric | Baseline (`2026-12-05-2111`) | After (`2026-12-05-2256`) | Verification command |
|---|---:|---:|---|
| Static detector (`unslop-check.ps1 --json`) | 35 findings (exit `2`) | 0 findings (exit `0`, 15 files) | `pwsh -File scripts/unslop-check.ps1 --json` |
| JS syntax check | not part of baseline | 13 / 13 passed | `node --check ui/js/*.js` (per file) |
| Cargo workspace tests | not run in Stage 1 | 528 passed, 0 failed (`rytm-server` 1 ignored doctest) | `cargo test --workspace` |
| Live `dom-probe` scenarios (`13` total) | `noName` up to `19`, `small` up to `16`, `clickNonCtrl` up to `82`, `contrastFails` up to `50`, `home@768` width `814.33px` (`22` elements) | `0 / 0 / 0 / 0 / 0` across all 13 scenarios | Playwright + `dom-probe.js --minTarget 24` |
| Chromium AX empty names | 16 unnamed Settings/EQ/Smart Radio controls | 0 empty AX names across all 13 scenarios | CDP `Accessibility.getPartialAXTree` |
| Runtime errors across 13 captures | 0 | 0 (`console`, `pageerror`, `requestfailed`, HTTP `>=400`) | Playwright listener check |

## Changes by screen

- **Shell, titlebar, dock, queue (`ui/index.html`, `ui/styles/kodama.css`, `ui/js/app.js`, `ui/js/i18n.js`)**: Constrained `.titlebar`, `.workspace`, and `#mainContent` so Home at `768px` fits strictly within `[0, 768]`; compacted narrow titlebar utility labels visually while retaining accessible names; wrapped `#dockArt` and `#dockTitle` in semantic `#dockTrackBtn`; sized `.ctrl-btn` (`min-width: 28px`, `.vol-slider` fixed `96px`) and `.switch` (`42x24px` with solid accent ON fill and `--text-on-accent` thumb); kept `#queueDrawer` closed with `display: none`, `aria-hidden="true"`, and `inert`; added `role="img"` + localized status labels on `#connDot` and `#cloudNavDot`; replaced Discovery Lab's duplicate compass SVG with a sparkle icon; kept `Space` for play/pause after mouse clicks or arrow/navigation keys (`lastFocusViaKeyboard` tracks `Tab` only).
- **Listen Now (`ui/js/app.js`, `ui/styles/kodama.css`)**: Converted `.media-card` and `.quick-row` titles to stretched semantic `<button>` triggers (`.media-card-trigger`, `.track-row-trigger`) while keeping interactive `.thumb-like-fab` and `button.thumb-play-fab` visible and reachable in forward `Tab`; replaced decorative `span.thumb-play-fab` visibility at rest with hover/focus reveal; gave playlist Play buttons playlist-specific `aria-label` strings; removed blank `—` duration dashes on Quick Picks rows lacking duration; replaced signed-out Premium upsell inside empty `マイプレイリスト` with `create_new_playlist`; normalized hero kicker casing (`UltraFast Acoustic Engine`) and removed `tracked-caps-label` uppercase transforms.
- **Explore (`ui/js/app.js`, `ui/styles/kodama.css`)**: Applied `.track-row-trigger` and `.media-card-trigger` controls with z-layered secondary action buttons (`z-index: 2`), eliminating 82 `clickableNonControls` hits.
- **Lyrics Stage (`ui/js/lyrics.js`, `ui/styles/kodama.css`, `ui/js/i18n.js`)**: Converted `.lyric-item` entries to native `<button type="button">` rows with button CSS reset; raised minimum heights (`>= 26px`) on waveform scrubber, repeat segments, and lyric control chips; differentiated font-scale and offset `aria-label` strings; honored `prefers-reduced-motion` in `syncActive()` and injected styles; displayed an idle `lyrics_idle` prompt when no track is loaded instead of `"no lyrics found"`.
- **EQ Studio (`ui/js/eq-studio.js`, `ui/styles/kodama.css`)**: Added `<label for>` / `aria-label` associations for all 17 EQ switches, presets, and sliders; added `#eqSvg [data-band]:focus-visible` accent ring (`solid` outline + node stroke) and a bounded `1200ms` keyboard echo lock so rapid arrow adjustments do not drop steps or lose focus.
- **Settings & Theme Studio (`ui/js/app.js`, `ui/styles/kodama.css`)**: Paired all 17 Settings controls with semantic `<label for>` / `aria-label` names; removed Theme Studio range `height: 4px` override; removed duplicate `未ログイン` pill and raw `none` token when signed out; adjusted Kyoto Washi (`--accent-luminous: #ab3a24`, `--warn`, `--danger`, `--accent-secondary`) and Braun Atelier tokens for >= 4.5:1 text contrast.
- **AI Copilot & DOM Bridge (`ui/js/ai-agent.js`, `ui/js/dom-bridge.js`, `ui/js/api.js`, `ui/js/youtube-axis.js`)**: Added explicit `.sr-only` labels and focus rings in `ai-agent.js` and `youtube-axis.js`; removed `resize: vertical` and double focus border on `.rytm-ai-textarea`; replaced `glow-shadow` in `dom-bridge.js`, `slop-gradient` in `youtube-axis.js`, and `buzzword-copy` (`seamlessly` / `Seamless Audio Handoff`); updated `dom-bridge.js` `snapshot()` priority so shell/dock controls are preserved under the 120-element cap and narrowed `runClick()` container delegation to card/row containers.

## Independent review & triage

- **Fresh-Look visual review (Gemini `gemini-4-neon`)**: Flagged duplicate compass icons in the sidebar rail, ambiguous EQ switch ON/OFF styling, `未ログイン`/`none` Settings header clutter, `"lyrics not found"` idle copy on Stage, 12 repeated `—` durations on Quick Picks, unrelated Premium upsell in empty My Playlists, and double textarea border + resize grip in AI Copilot — all resolved. Structural layout observations (AI drawer overlay vs reflow, 33 genre chips in Explore, dual Stage/Dock transport, developer label `codex_cli`, empty live artwork) remain unchanged under Ask-first / existing-product-scope boundaries.
- **Code & regression reviews (Claude `claude-sonnet-5-5`, passes 4B & 4C)**: Caught and led directly to fixes for C1 (`dom-bridge.js` container click delegation), C2 (`Space` after mouse clicks and arrow keys), M1 (forward `Tab` visibility on `.thumb-like-fab` / `button.thumb-play-fab`), M2 (`#eqSvg [data-band]:focus-visible` + echo protection), M3 (`#cloudNavDot` semantics + `#connDot` i18n), Minor 1–4 (`snapshot` 120-element priority on Home/Stage, queue artist-line click wrapper, bounded EQ keyboard lock, playlist Play names, Theme Studio slider height, Stage reduced-motion scroll).

## Waived

- `glow-shadow` at `ui/js/visualizer.js:606` (`ctx.shadowColor`): kept for bass-reactive audio visualizer canvas energy (`chart.md` Accepted).
- `glass-everywhere` at `ui/styles/kodama.css:1021`: kept only under `html[data-has-wallpaper="on"]` (`backdrop-filter: blur(12px)`) for readability over custom user wallpapers (`chart.md` Accepted).
- `status-dot` at `ui/styles/kodama.css:1100, 1278, 1420, 1491, 1940`: kept on functional connection (`#connDot`, `role="img"`), cloud status (`#cloudNavDot`, `role="img"` with hollow/filled distinction), and palette swatch miniature dots (`chart.md` Accepted).

## Worth keeping

- 20-theme token system (`Studio Noir`, `Kyoto Washi`, etc.), dual Music/Cinema shell, persistent playback dock, 10-band EQ + Signal Path + EBU R128 studio, and 4-mode reactive visualizer.
- Full keyboard traversal (`105` Tab stops verified across titlebar, sidebar, cards, likes, dock; `Ctrl+K`, `Ctrl+J`, Settings, and Queue `inert`/focus restoration).

## Not checked

- Signed-in YouTube Music Cloud views, live audio/video playback decoding, Discovery Lab interactive flows, custom wallpaper upload mode, mini-player window, WebView2 desktop shell host chrome, 200% browser zoom, and runtime performance profiling.

## Self-check

1. **Cover the logo:** The 10-band parametric EQ SVG + Signal Path + EBU R128 studio, 4-mode audio visualizer stage, Music/Cinema axis tabs, and Kyoto Washi palette still identify UltraFastYT uniquely without its brand mark.
2. **The neighbor test:** Kept UltraFastYT's domain-specific Studio Noir / Kyoto Washi craft and live audiophile DSP telemetry rather than flattening into generic gray SaaS cards.
3. **Count the containers:** Removed extra redundant Settings account status/raw-enum pills and bare `—` placeholder cells without adding card wrappers around rows or cards.
4. **Count the colors:** Accent vermilion/brass now maps consistently to active states, primary actions, active switches, EQ curves, and visible focus outlines.
5. **Find the dots:** `#connDot` carries `role="img"` + localized connection label, `#cloudNavDot` pairs `role="img"` + signed-in label with hollow vs filled styling, and theme swatches preview real theme palettes.
6. **Find the task:** Listen Now play/card actions, Explore tracks, EQ sliders, Stage controls, and Dock playback controls stay in their primary positions and remain reachable by pointer, Tab navigation, and `dom-bridge`.
7. **Run the detector:** `pwsh -File scripts/unslop-check.ps1 --json` returned `0` findings across all `15` UI files with empty `ignoreRules` in `.unslop-anything/config.json`; only the three documented inline waivers in `chart.md` remain.
8. **The fresh look:** `gemini-4-neon` reviewed the 8 updated screenshots cold and flagged icon duplication, switch contrast, idle Stage/Playlists/Settings copy, and Quick Picks dashes; every non-structural item was fixed before sign-off.
9. **Say what you did not check:** Signed-in cloud routes, live desktop WebView2 host windowing, wallpaper/mini-player modes, live external CDN thumbnails, 200% zoom, and performance profiling remain unverified.
