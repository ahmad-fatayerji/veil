#![windows_subsystem = "windows"]

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let _args = veil_setup::cli::parse(&args);
}
