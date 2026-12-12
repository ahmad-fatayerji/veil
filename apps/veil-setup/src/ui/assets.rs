//! The brand glyph, over gpui-component's own icons (checkbox ticks).

use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString};

pub struct SetupAssets;

impl AssetSource for SetupAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path == "veil.svg" {
            return Ok(Some(Cow::Borrowed(include_bytes!(
                "../../../veil/assets/veil.svg"
            ))));
        }
        gpui_kit_assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        gpui_kit_assets::Assets.list(path)
    }
}
