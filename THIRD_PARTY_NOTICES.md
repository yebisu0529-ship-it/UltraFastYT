# Third-Party Notices

This project incorporates or adapts algorithms and libraries from the following open-source projects:

- **`fast_image_resize` 6.2.0** — `MIT OR Apache-2.0`
  - Repository: <https://github.com/Cykooz/fast_image_resize>
  - Context: High-quality SIMD image downscaling/resampling for cover art.

- **`spanda`** — `MIT OR Apache-2.0`
  - Repository: <https://github.com/aarambh-darshan/spanda>
  - Context: Spring solver math adaptation in `crates/rytm-gpui/src/components/motion.rs`.

- **`Blinc` (`blinc_animation`)** — `Apache-2.0`
  - Repository: <https://github.com/project-blinc/Blinc>
  - Context: Spring damping and settle-threshold adaptation in `crates/rytm-gpui/src/components/motion.rs`.

- **`okmain`** — `MIT OR Apache-2.0`
  - Repository: <https://github.com/si14/okmain>
  - Context: Center-weighted Oklab K-means clustering adaptation in `crates/rytm-core/src/palette.rs`.

- **`tonal-oklch`** — `MIT`
  - Repository: <https://github.com/SashimiEthan/tonal-oklch>
  - Context: WCAG luminance contrast math adaptation in `crates/rytm-core/src/palette.rs`.

- **`lrc_rs`** — `MIT`
  - Repository: <https://github.com/tpaau/lrc_rs>
  - Context: Enhanced LRC `[offset:]` and A2 `<mm:ss.xx>` format semantics reference in `crates/rytm-services/src/lyrics.rs`.

- **`rtrb`** — `MIT OR Apache-2.0`
  - Repository: <https://github.com/mgeier/rtrb>
  - Context: Lock-free wait-free SPSC PCM ring buffer backing `RingBuffer` in `crates/rytm-audio/src/gapless.rs`.

- **`sha2`** — `MIT OR Apache-2.0`
  - Repository: <https://github.com/RustCrypto/hashes>
  - Context: SHA-256 content addressing for encrypted fallback envelopes, disk artwork cache keys, and PKCE challenges.

- **`windows-core`** — `MIT OR Apache-2.0`
  - Repository: <https://github.com/microsoft/windows-rs>
  - Context: Windows COM/WinRT error handling and interface bindings in `crates/rytm-win`.
