//! The NSIS-compatible command line.

use std::ffi::OsString;
use std::path::PathBuf;

/// What the command line asked for.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Args {
    /// `/S` or `/P`: no window at all.
    pub silent: bool,
    /// `/UPDATE`: only replace an existing installation.
    pub update: bool,
    /// `/R`: start Veil afterwards.
    pub relaunch: bool,
    /// `/D=<dir>`: install here.
    pub dir: Option<PathBuf>,
    /// `_?=<dir>`: uninstall this directory in place.
    pub in_place: Option<PathBuf>,
}

/// The NSIS exit codes Veil's updater and tests rely on.
#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exit {
    Ok = 0,
    Failed = 1,
    NoInstall = 2,
    Busy = 32,
}

/// Parses the arguments after the program name. The updater appends the
/// previous launch's arguments after `/ARGS`; those are never interpreted.
/// `/D=` and `_?=` take the rest of the line, so paths may contain spaces.
pub fn parse(args: &[OsString]) -> Args {
    let tokens: Vec<String> = args
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let mut out = Args::default();
    for (i, token) in tokens.iter().enumerate() {
        let rest = || -> PathBuf { tokens[i..].join(" ").into() };
        if token.eq_ignore_ascii_case("/ARGS") {
            break;
        } else if token == "/S" || token.eq_ignore_ascii_case("/P") {
            out.silent = true;
        } else if token.eq_ignore_ascii_case("/UPDATE") {
            out.update = true;
        } else if token.eq_ignore_ascii_case("/R") {
            out.relaunch = true;
        } else if token.starts_with("/D=") {
            out.dir = Some(PathBuf::from(&rest().to_string_lossy()[3..]));
            break;
        } else if token.starts_with("_?=") {
            out.in_place = Some(PathBuf::from(&rest().to_string_lossy()[3..]));
            break;
        }
    }
    out
}

/// The arguments for the log. The updater forwards Veil 1.x's own launch
/// arguments after `/ARGS`, which can be invitation links carrying keys, so
/// those are only counted.
pub fn loggable(args: &[OsString]) -> String {
    let split = args
        .iter()
        .position(|a| a.to_string_lossy().eq_ignore_ascii_case("/ARGS"))
        .unwrap_or(args.len());
    let mut line = format!("{:?}", &args[..split]);
    if split < args.len() {
        line.push_str(&format!(
            " and {} forwarded after /ARGS",
            args.len() - split - 1
        ));
    }
    line
}

/// What the uninstaller passes to its copy in %TEMP%: only silence and the
/// folder, so nothing it was given can hide `_?=` from the copy.
pub fn relaunch_args(args: &Args, dir: &std::path::Path) -> Vec<OsString> {
    let mut place = OsString::from("_?=");
    place.push(dir.as_os_str());
    let silent = args.silent.then(|| OsString::from("/S"));
    silent.into_iter().chain([place]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    fn os<const N: usize>(args: [&str; N]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    #[test]
    fn updater_flags() {
        let a = parse(&os(["/P", "/UPDATE", "/R", "/ARGS"]));
        assert!(a.silent && a.update && a.relaunch && a.dir.is_none());
    }

    #[test]
    #[allow(non_snake_case)]
    fn args_after_ARGS_are_ignored() {
        let a = parse(&os(["/P", "/ARGS", "/UPDATE", "/D=C:\\x"]));
        assert!(a.silent && !a.update && a.dir.is_none());
    }

    #[test]
    fn dir_with_spaces() {
        assert_eq!(
            parse(&os(["/S", "/D=C:\\My", "Apps\\Veil"])).dir,
            Some("C:\\My Apps\\Veil".into())
        );
        assert_eq!(
            parse(&os(["/S", "_?=C:\\T\\Custom", "Veil"])).in_place,
            Some("C:\\T\\Custom Veil".into())
        );
    }

    #[test]
    fn exit_codes_match_nsis() {
        assert_eq!(
            [Exit::Ok, Exit::Failed, Exit::NoInstall, Exit::Busy].map(|e| e as i32),
            [0, 1, 2, 32]
        );
    }

    #[test]
    fn forwarded_arguments_are_not_logged() {
        let line = loggable(&os(["/P", "/UPDATE", "/ARGS", "veil://join/secret-key"]));
        assert!(!line.contains("secret"), "{line}");
        assert!(
            line.contains("/UPDATE") && line.contains("1 forwarded"),
            "{line}"
        );
    }

    #[test]
    fn relaunch_keeps_its_folder_whatever_it_was_given() {
        let given = parse(&os(["/S", "/ARGS", "/D=C:\\x"]));
        let again = parse(&relaunch_args(
            &given,
            std::path::Path::new("C:\\T\\Custom Veil"),
        ));
        assert!(again.silent);
        assert_eq!(again.in_place, Some("C:\\T\\Custom Veil".into()));
        let quiet = parse(&relaunch_args(&parse(&[]), std::path::Path::new("C:\\V")));
        assert!(!quiet.silent && quiet.in_place.is_some());
    }
}
