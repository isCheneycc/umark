//! Unified embedded assets for Umark and GPUI Component controls.

use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString};
use gpui_component_assets::Assets as ComponentAssets;

const SIDEBAR_LEFT_PATH: &str = "icons/umark-sidebar-left.svg";
const SIDEBAR_RIGHT_PATH: &str = "icons/umark-sidebar-right.svg";
const SIDEBAR_LEFT: &[u8] = include_bytes!("../assets/icons/umark-sidebar-left.svg");
const SIDEBAR_RIGHT: &[u8] = include_bytes!("../assets/icons/umark-sidebar-right.svg");

/// One fail-fast asset source for Umark-owned and GPUI Component SVGs.
pub struct UmarkAssets {
    component: ComponentAssets,
}

impl Default for UmarkAssets {
    fn default() -> Self {
        Self {
            component: ComponentAssets,
        }
    }
}

impl AssetSource for UmarkAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match path {
            SIDEBAR_LEFT_PATH => Ok(Some(Cow::Borrowed(SIDEBAR_LEFT))),
            SIDEBAR_RIGHT_PATH => Ok(Some(Cow::Borrowed(SIDEBAR_RIGHT))),
            _ => self.component.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut assets = self.component.list(path)?;
        assets.extend(
            [SIDEBAR_LEFT_PATH, SIDEBAR_RIGHT_PATH]
                .into_iter()
                .filter(|asset| asset.starts_with(path))
                .map(SharedString::from),
        );
        assets.sort_unstable();
        assets.dedup();
        Ok(assets)
    }
}

#[cfg(test)]
mod tests {
    use gpui::AssetSource as _;

    use super::{SIDEBAR_LEFT, SIDEBAR_LEFT_PATH, SIDEBAR_RIGHT, UmarkAssets};

    #[test]
    fn unified_assets_load_umark_and_component_icons() {
        let assets = UmarkAssets::default();
        assert!(matches!(assets.load(SIDEBAR_LEFT_PATH), Ok(Some(_))));
        assert!(matches!(assets.load("icons/eye.svg"), Ok(Some(_))));
    }

    #[test]
    fn sidebar_icons_fill_the_standard_title_bar_glyph_height() {
        let left = str::from_utf8(SIDEBAR_LEFT)
            .unwrap_or_else(|error| panic!("left sidebar icon must be UTF-8 SVG: {error}"));
        let right = str::from_utf8(SIDEBAR_RIGHT)
            .unwrap_or_else(|error| panic!("right sidebar icon must be UTF-8 SVG: {error}"));

        for icon in [left, right] {
            assert!(icon.contains("x=\"2\" y=\"3\" width=\"20\" height=\"18\""));
            assert!(icon.contains("stroke-width=\"2\""));
        }
        assert!(left.contains("M9 3v18"));
        assert!(right.contains("M15 3v18"));
    }
}
