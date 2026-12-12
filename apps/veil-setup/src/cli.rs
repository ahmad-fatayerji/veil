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
}
