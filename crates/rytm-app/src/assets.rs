//! Embedded static UI asset provider backed by `rust-embed`.
//!
//! Serves everything inside `ui/` directly from the compiled binary with zero
//! filesystem dependencies at runtime.

use std::sync::Arc;

use rust_embed::RustEmbed;
use rytm_server::StaticAssetFn;

#[derive(RustEmbed)]
#[folder = "../../ui"]
struct UiAssets;

/// Resolve a request path to `(bytes, content_type)` from the embedded UI bundle.
///
/// Maps empty paths and `"/"` to `"index.html"`, normalizes path separators,
/// and rejects any path traversal (`..`) or null bytes.
pub fn lookup(raw_path: &str) -> Option<(Vec<u8>, String)> {
    let normalized = normalize_path(raw_path)?;
    if let Some(asset) = UiAssets::get(&normalized) {
        let mime = detect_mime(&normalized);
        return Some((asset.data.into_owned(), mime));
    }
    if normalized == "favicon.ico" {
        let asset = UiAssets::get("favicon.svg")?;
        let mime = detect_mime("favicon.svg");
        return Some((asset.data.into_owned(), mime));
    }
    None
}

/// Construct the [`StaticAssetFn`] expected by `rytm_server::ServerState`.
pub fn static_assets_provider() -> StaticAssetFn {
    Arc::new(lookup)
}

fn normalize_path(raw_path: &str) -> Option<String> {
    if raw_path.contains('\0') {
        return None;
    }

    let trimmed = raw_path
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .trim_start_matches(['/', '\\']);

    if trimmed.is_empty() {
        return Some("index.html".to_string());
    }

    let mut segments = Vec::new();
    for segment in trimmed.split(['/', '\\']) {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            return None;
        }
        segments.push(segment);
    }

    if segments.is_empty() {
        Some("index.html".to_string())
    } else {
        Some(segments.join("/"))
    }
}

fn detect_mime(path: &str) -> String {
    let guess = mime_guess::from_path(path).first_or_octet_stream();
    let essence = guess.essence_str();
    match essence {
        "text/html" | "text/css" | "text/plain" | "text/javascript" | "application/javascript"
        | "application/json" | "image/svg+xml" => format!("{essence}; charset=utf-8"),
        _ => essence.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_root_and_index_to_html() {
        let (root_bytes, root_mime) = lookup("/").expect("root index.html must be embedded");
        let (idx_bytes, idx_mime) = lookup("index.html").expect("index.html must be embedded");
        assert_eq!(root_bytes, idx_bytes);
        assert!(root_mime.starts_with("text/html"), "got {root_mime}");
        assert_eq!(root_mime, idx_mime);
        assert!(!root_bytes.is_empty());
    }

    #[test]
    fn resolves_css_and_js_with_expected_mime() {
        let (css, css_mime) = lookup("styles/kodama.css").expect("kodama.css embedded");
        assert!(!css.is_empty());
        assert!(css_mime.starts_with("text/css"), "got {css_mime}");

        let (js, js_mime) = lookup("/js/api.js").expect("api.js embedded");
        assert!(!js.is_empty());
        assert!(
            js_mime.contains("javascript"),
            "expected javascript MIME, got {js_mime}"
        );
    }

    #[test]
    fn rejects_path_traversal_and_missing_files() {
        assert!(lookup("../Cargo.toml").is_none());
        assert!(lookup("js/../../Cargo.toml").is_none());
        assert!(lookup("..\\Cargo.toml").is_none());
        assert!(lookup("index.html\0.png").is_none());
        assert!(lookup("does-not-exist.xyz").is_none());
    }

    #[test]
    fn resolves_favicon_svg_and_ico_fallback() {
        let (svg_bytes, svg_mime) = lookup("/favicon.svg").expect("favicon.svg must be embedded");
        assert!(!svg_bytes.is_empty());
        assert!(svg_mime.contains("svg"), "got {svg_mime}");

        let (ico_bytes, ico_mime) = lookup("/favicon.ico").expect("favicon.ico fallback must resolve");
        assert_eq!(ico_bytes, svg_bytes);
        assert_eq!(ico_mime, svg_mime);
    }
}
