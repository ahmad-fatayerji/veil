#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use veil_platform::{
    instance::{self, Instance},
    startup,
};

fn launch_args(raw: Vec<std::ffi::OsString>) -> (Vec<String>, bool) {
    let background = startup::is_background_launch(&raw);
    // Resolve paths here, before crossing the process boundary. The primary
    // may have started in a completely different working directory.
    let args: Vec<String> = raw
        .into_iter()
        .filter_map(|arg| {
            let text = arg.to_str()?;
            if text.starts_with("veil://join/") || (background && text == startup::FLAG) {
                return Some(text.into());
            }
            let path = std::path::Path::new(text);
            if text.starts_with('-')
                || text.contains("://")
                || !path.extension()?.eq_ignore_ascii_case("md")
            {
                return None;
            }
            std::path::absolute(path)
                .ok()?
                .into_os_string()
                .into_string()
                .ok()
        })
        .collect();
    (args, background)
}
// The preview installer puts both the default and custom install folders
// under VeilPackagingPreview-<id>. Use the same profile after a folder change.
#[cfg(all(windows, debug_assertions))]
fn preview_profile(exe: &std::path::Path) -> Option<std::path::PathBuf> {
    let root = exe.parent()?.parent()?;
    let id = root
        .file_name()?
        .to_str()?
        .strip_prefix("VeilPackagingPreview-")?;
    if id.is_empty() || exe.file_name()? != "veil-desktop.exe" {
        return None;
    }
    Some(root.join("Profile"))
}

fn main() {
    // Set before instance acquisition, settings reads or starting any threads.
    #[cfg(all(windows, debug_assertions))]
    if let Some(profile) = std::env::current_exe()
        .ok()
        .and_then(|exe| preview_profile(&exe))
    {
        std::env::set_var("VEIL_TEST_SETTINGS_DIR", profile);
        std::env::set_var("VEIL_TEST_SINGLE_INSTANCE", "1");
    }
    let raw: Vec<_> = std::env::args_os().skip(1).collect();
    let (args, background) = launch_args(raw);
    let mut launches = match instance::acquire(&args) {
        Instance::Forwarded => return,
        Instance::Failed(error) => {
            rfd::MessageDialog::new()
                .set_title("Veil")
                .set_description(format!("Could not open Veil. {error}"))
                .set_level(rfd::MessageLevel::Error)
                .show();
            return;
        }
        Instance::Primary(rx) => rx,
    };
    let dirs = veil_app::app::AppDirs::from_env();
    let prefs = veil_app::prefs::load_prefs_from(&dirs.config);
    gpui_platform::application()
        .with_assets(veil_app::assets::AppAssets)
        .run(move |cx| {
            veil_app::app::init(prefs, dirs, cx);
            let opening = veil_app::app::open_main_window(args, background, cx);
            cx.spawn(async move |cx| {
                if opening.await.is_err() {
                    cx.update(|cx| cx.quit());
                    return;
                }
                while let Some(args) = launches.recv().await {
                    cx.update(|cx| {
                        veil_app::lifecycle::show_main(cx);
                        let main = cx.global::<veil_app::app::MainWindow>();
                        let (handle, workspace) = (main.window, main.workspace.clone());
                        let _ = handle.update(cx, |_, window, cx| {
                            let _ =
                                workspace.update(cx, |w, cx| w.receive_launch(&args, window, cx));
                        });
                    });
                }
            })
            .detach();
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(all(windows, debug_assertions))]
    #[test]
    fn preview_profile_is_per_installer() {
        use std::path::Path;
        let root = Path::new(r"C:\Temp\VeilPackagingPreview-example");
        for folder in ["Veil", "Custom Veil"] {
            assert_eq!(
                preview_profile(&root.join(folder).join("veil-desktop.exe")),
                Some(root.join("Profile"))
            );
        }
        assert_eq!(
            preview_profile(Path::new(r"C:\Apps\Veil\veil-desktop.exe")),
            None
        );
        assert_eq!(preview_profile(&root.join("debug").join("veil.exe")), None);
    }

    #[test]
    fn autostart_does_not_focus() {
        let (args, background) = launch_args(vec!["--autostart".into()]);
        assert_eq!(background, cfg!(windows));
        if cfg!(windows) {
            assert_eq!(args, ["--autostart"]);
        }
        let (args, background) = launch_args(vec!["--autostart".into(), "veil://join/test".into()]);
        assert!(!background);
        assert_eq!(args, ["veil://join/test"]);
    }
    #[test]
    fn resolve_in_senders_directory() {
        let (args, background) =
            launch_args(vec!["notes.md".into(), "--flag".into(), "other.txt".into()]);
        assert!(!background);
        assert_eq!(
            args,
            [std::env::current_dir()
                .unwrap()
                .join("notes.md")
                .to_str()
                .unwrap()]
        );
    }
}
