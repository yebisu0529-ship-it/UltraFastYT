# Chart

Stack: Rust and Axum HTTP/WebSocket with a vanilla HTML/CSS/JavaScript client.
Platforms: Windows desktop via WebView2, and loopback web mode in a browser.
Visits: on

## Top tasks

1. Find music and start a track from Listen Now, Explore or the command palette. Keep playback, position and queue controls available in the dock.
2. Read synchronized lyrics and use the audio visualizer in Lyrics Stage, or tune playback in the 10-band EQ Studio.
3. Move between Music and YouTube Cinema with the axis switch and preserve the existing track/video handoff.

## Users and context

Desktop listeners use a pointer and keyboard alongside playback. Keep the compact Music sidebar, persistent playback dock and independent Cinema controls. Retain Space (play/pause), Ctrl+K or / (palette), Ctrl+J (Copilot), M (axis handoff), L (Music Stage), E (Music EQ), Q (queue) and the context-specific Cinema bindings.

## Brand

- Color: Studio Noir is the default of 20 themes. The favicon uses graphite #0f1218 and brass #e8b24c. The live Studio Noir CSS uses #0e0f12 canvas and #e5a94c accent. Kyoto Washi uses #f5f1e8 canvas, #ab3a24 accent and #8c4d00 warn. Both hold at least 4.5:1 as text on its panel and well surfaces.
- Tokens: use canvas, elevated, panel, well, hover and active surfaces; hairline, strong and accent borders; primary, secondary, muted and on-accent text; luminous/secondary accent, danger and warn. Keep per-theme radius grammar. Studio Noir uses 2–6px radii and Kyoto Washi uses 4–10px.
- Type: reuse the Segoe UI Variable Display / Segoe UI stack with Yu Gothic UI, Hiragino Sans and system fallbacks. Use the Cascadia Code / JetBrains Mono stack for timers, numeric values and technical labels.
- Layout: preserve the 44px titlebar, 208px workspace sidebar and 72px playback dock tokens. At 980px the sidebar becomes a 60px rail and the hero, Stage and Cinema grids stack. At 640px the dock reflows and hides auxiliary controls. Check that the titlebar and workspace fit the viewport.
- Keep: the dual Music/Cinema shell, album artwork, theme catalog and four reactive visualizer modes (Silk, Bars, Vinyl, Prism), with Off available.
- Style: existing UltraFastYT theme system.

## Accessibility

Give pointer targets at least 24 × 24 CSS px. Meet WCAG AA at 4.5:1 for ordinary text and 3:1 for large text, meaningful icons and control boundaries. Provide a visible palette-based keyboard focus ring, logical tab order and accessible names for icon buttons, switches, ranges and selects. Keep browser zoom available, labels visible on forms, reduced motion supported and state conveyed in text or semantics as well as color.

## Accepted

- `glow-shadow` at `ui/js/visualizer.js:606` only. The canvas shadow reacts to bass and communicates audio energy in the visualizer. The detector still checks glow in `dom-bridge.js` and `kodama.css`.
- `glass-everywhere` at `ui/styles/kodama.css:1021` (`html[data-has-wallpaper="on"] ... backdrop-filter: blur(12px)`) only, for legibility over a user-supplied wallpaper.
- `status-dot` only where the dot communicates a real status or previews a theme swatch. A `.cloud-status-dot` needs a corresponding text/semantic status, and theme miniature dots need to preview real palette choices. Review every hit before granting a line-local waiver. Remove decorative dots or make the actual status explicit.

Scope recorded for Stage 2 in the Stage 1 brief on 2026-12-05. Leave project-wide rule and path exclusions empty.

## Off limits

- Stage 1 covers the chart, configuration, detector wrapper and baseline evidence. Treatment and rule-specific source waivers belong to Stage 2.
