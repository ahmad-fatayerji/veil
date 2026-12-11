#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let dirs = veil_app::app::AppDirs::from_env();
    let prefs = veil_app::prefs::load_prefs_from(&dirs.config);
    gpui_platform::application()
        .with_assets(veil_app::assets::AppAssets)
        .run(move |cx| {
            veil_app::app::init(prefs, dirs, cx);
            let paths = std::env::args_os()
                .skip(1)
                .map(std::path::PathBuf::from)
                .collect();
            let opening = veil_app::app::open_main_window(paths, false, cx);
            cx.spawn(async move |cx| {
                if opening.await.is_err() {
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
        });
}
