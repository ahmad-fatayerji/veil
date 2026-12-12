//! The Lucide icons the app uses (selected, not the whole catalog), over
//! gpui-component's own icons.

use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString};

gpui_kit_assets::icon_assets!(
    pub VeilIcons,
    [
        ArrowLeft, Bold, Bug, Check, ChevronDown, ChevronRight, ChevronUp, CircleAlert, CircleCheck, Code, Copy, Crown, Download, Ellipsis, ExternalLink, Eye, EyeOff,
        FileCode, FilePlusCorner, FolderOpen, Globe, House, Info, Italic, Keyboard, Link, Link2, List,
        ListOrdered, ListTodo, LogOut, Minus, Monitor, Move, MoveDiagonal, MoveDiagonal2,
        MoveHorizontal, MoveVertical, Pencil, PictureInPicture2, Plus, Quote, Radio, RefreshCw,
        RotateCcw, Save, Server, Settings, Share2, ShieldCheck, Sparkles, SquareCode, Strikethrough, Unlink2, UserPlus,
        ArrowDownToLine, CircleArrowUp, CirclePause, CirclePlus, CircleStop, Link2Off,
        Users, Wrench, X,
    ]
);

pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let custom: Option<&'static [u8]> = match path {
            "veil.svg" => Some(include_bytes!("../assets/veil.svg")),
            "github.svg" => Some(include_bytes!("../assets/github.svg")),
            "discord.svg" => Some(include_bytes!("../assets/discord.svg")),
            _ => None,
        };
        if let Some(bytes) = custom {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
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
