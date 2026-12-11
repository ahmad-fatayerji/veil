//! The Lucide icons the app uses (selected, not the whole catalog), over
//! gpui-component's own icons.

use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString};

gpui_kit_assets::icon_assets!(
    pub VeilIcons,
    [
        ArrowLeft, Bold, Check, ChevronDown, Code, Ellipsis, Eye, EyeOff, FilePlusCorner,
        FolderOpen, House, Italic, Link, Link2, List, ListOrdered, ListTodo, LogOut, Minus,
        Pencil, Plus, Quote, Radio, Save, Settings, SquareCode, Strikethrough, UserPlus, Users, X,
    ]
);

pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(bytes) = VeilIcons.load(path)? {
            return Ok(Some(bytes));
        }
        gpui_kit_assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = gpui_kit_assets::Assets.list(path)?;
        paths.extend(VeilIcons.list(path)?);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}
