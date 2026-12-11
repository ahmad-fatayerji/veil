#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let prefs = veil_app::prefs::load_prefs();
    gpui_platform::application()
        .with_assets(veil_app::assets::AppAssets)
        .run(move |cx| {
            veil_app::app::init(prefs, cx);
            let opening = veil_app::app::open_main_window(cx);
            cx.spawn(async move |cx| {
                if opening.await.is_err() {
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
        });
}
