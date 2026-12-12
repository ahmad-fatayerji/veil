#![windows_subsystem = "windows"]

use veil_setup::cli::{self, Exit};
use veil_setup::layout::{Layout, VERSION};
use veil_setup::log::Log;
use veil_setup::{payload, run};

fn main() {
    let raw: Vec<_> = std::env::args_os().skip(1).collect();
    let args = cli::parse(&raw);
    let layout = Layout::current();
    let log = Log::open();
    log.line(&format!(
        "Veil setup {VERSION}, arguments {}",
        cli::loggable(&raw)
    ));
    let exit = match payload::embedded() {
        Some(payload) if args.silent => run::run_silent(&layout, payload, &args, &log),
        Some(payload) => interactive(layout, Some(payload), None, log),
        None => {
            let dir = match &args.in_place {
                Some(dir) => dir.clone(),
                None => {
                    let here = std::env::current_exe()
                        .ok()
                        .and_then(|exe| exe.parent().map(ToOwned::to_owned));
                    let relaunched = here.map(|dir| run::relaunch_from_temp(&dir, &args));
                    if let Some(Err(e)) = &relaunched {
                        log.line(&format!("Couldn't start the uninstaller: {e}"));
                    }
                    std::process::exit(match relaunched {
                        Some(Ok(())) => Exit::Ok,
                        _ => Exit::Failed,
                    } as i32);
                }
            };
            if args.silent {
                run::run_uninstall_silent(&layout, &dir, &log)
            } else {
                interactive(layout, None, Some(dir), log)
            }
        }
    };
    std::process::exit(exit as i32);
}

fn interactive(
    layout: Layout,
    payload: Option<&'static dyn veil_setup::engine::install::Payload>,
    uninstall: Option<std::path::PathBuf>,
    log: Log,
) -> Exit {
    use veil_setup::ui::{open, Start};
    let start = match (payload, uninstall) {
        (Some(payload), _) => Start::Setup(payload),
        (None, Some(dir)) => Start::Uninstall(dir),
        (None, None) => return Exit::Failed,
    };
    open(layout, start, log)
}
