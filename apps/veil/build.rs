fn main() {
    // The release coordinator owns the version in package.json. Only its
    // unsigned build job sets this variable. Developer builds default to 0.0.0.
    println!("cargo:rerun-if-env-changed=VEIL_RELEASE_VERSION");
    let version = std::env::var("VEIL_RELEASE_VERSION")
        .unwrap_or_else(|_| env!("CARGO_PKG_VERSION").to_owned());
    let version = semver::Version::parse(&version).expect("valid Veil release version");
    println!("cargo:rustc-env=VEIL_APP_VERSION={version}");
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=windows.rc");
        println!("cargo:rerun-if-changed=../../crates/veil-platform/icons/dark.ico");
        let defines = [
            format!("VEIL_VERSION=\"{}\"", version),
            format!("VEIL_MAJOR={}", version.major),
            format!("VEIL_MINOR={}", version.minor),
            format!("VEIL_PATCH={}", version.patch),
        ];
        embed_resource::compile_for("windows.rc", ["veil"], defines)
            .manifest_required()
            .expect("Windows application resources");
    }
}
