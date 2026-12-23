use std::sync::LazyLock;

pub use gpui_component::Icon;
pub use gpui_kit_assets::IconName;

/// The heart of the icon set with its inside filled. The set itself has only outlines.
const FULL_HEART: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M2 9.5a5.5 5.5 0 0 1 9.591-3.676.56.56 0 0 0 .818 0A5.49 5.49 0 0 1 22 9.5c0 2.29-1.5 4-3 5.5l-5.492 5.313a2 2 0 0 1-3 .019L5 15c-1.5-1.5-3-3.2-3-5.5"/></svg>"#;

pub fn icon(name: IconName) -> Icon {
    Icon::new(name)
}

/// The heart of a song. It is full once the song is liked, so the state does not rest on colour
/// alone.
pub fn heart(liked: bool) -> Icon {
    static FULL: LazyLock<Icon> = LazyLock::new(|| Icon::default().data(FULL_HEART));
    if liked {
        FULL.clone()
    } else {
        icon(IconName::Heart)
    }
}

#[cfg(test)]
mod tests {
    use gpui::AssetSource as _;
    use gpui_kit_assets::{AllAssets, IconName};

    #[test]
    fn all_assets_bundles_required_shell_icons() {
        for name in [
            IconName::House,
            IconName::ListPlus,
            IconName::ListMusic,
            IconName::Clapperboard,
            IconName::Shuffle,
            IconName::SkipBack,
            IconName::SkipForward,
            IconName::Volume2,
            IconName::Sparkles,
            IconName::X,
        ] {
            let asset = AllAssets
                .load(&name.path())
                .expect("asset lookup should succeed");
            assert!(asset.is_some(), "missing bundled SVG asset for {:?}", name);
        }
    }
}
