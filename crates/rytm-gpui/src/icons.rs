pub use gpui_component::Icon;
pub use gpui_kit_assets::IconName;

pub fn icon(name: IconName) -> Icon {
    Icon::new(name)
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
