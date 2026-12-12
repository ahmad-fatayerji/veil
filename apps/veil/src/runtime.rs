//! The single tokio runtime that runs networking. Results come back to GPUI
//! through `cx.spawn` and channels.

use std::sync::OnceLock;

pub fn runtime() -> &'static tokio::runtime::Handle {
    static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .thread_name("veil-net")
                .enable_all()
                .build()
                .expect("tokio runtime")
        })
        .handle()
}
