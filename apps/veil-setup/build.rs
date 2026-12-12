fn main() {
    // The same version rule as apps/veil/build.rs, so setup and the app it
    // carries always agree.
    println!("cargo:rerun-if-env-changed=VEIL_RELEASE_VERSION");
    println!("cargo:rerun-if-env-changed=VEIL_SETUP_PREVIEW_ID");
    let version = std::env::var("VEIL_RELEASE_VERSION")
        .unwrap_or_else(|_| env!("CARGO_PKG_VERSION").to_owned());
    let version = semver::Version::parse(&version).expect("valid Veil release version");
    println!("cargo:rustc-env=VEIL_SETUP_VERSION={version}");
    #[cfg(feature = "payload")]
    payload();
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=windows.rc");
        println!("cargo:rerun-if-changed=../../crates/veil-platform/icons/dark.ico");
        let defines = [
            format!("VEIL_VERSION=\"{version}\""),
            format!("VEIL_MAJOR={}", version.major),
            format!("VEIL_MINOR={}", version.minor),
            format!("VEIL_PATCH={}", version.patch),
        ];
        embed_resource::compile_for("windows.rc", ["veil-setup"], defines)
            .manifest_optional()
            .expect("Windows setup resources");
    }
}

/// Compresses the files setup carries into OUT_DIR: `veil.exe` (installed as
/// veil-desktop.exe) and the payload-free build of this crate (uninstall.exe).
#[cfg(feature = "payload")]
fn payload() {
    use std::path::PathBuf;
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    // Release downloads are worth the slow, strong setting; previews are not.
    let level = if std::env::var("PROFILE").as_deref() == Ok("release") {
        19
    } else {
        3
    };
    for (var, name) in [
        ("VEIL_SETUP_APP", "app.zst"),
        ("VEIL_SETUP_UNINSTALLER", "uninstall.zst"),
    ] {
        println!("cargo:rerun-if-env-changed={var}");
        let source = std::env::var(var).unwrap_or_else(|_| {
            panic!("{var} must name the file to embed (see scripts/build-gpui-installer.mjs)")
        });
        println!("cargo:rerun-if-changed={source}");
        let bytes = std::fs::read(&source).unwrap_or_else(|e| panic!("{source}: {e}"));
        if name == "app.zst" {
            println!("cargo:rustc-env=VEIL_SETUP_APP_SIZE={}", bytes.len());
        }
        let packed = zstd::bulk::compress(&bytes, level).expect("compress payload");
        std::fs::write(out.join(name), packed).expect("write payload");
    }
}
