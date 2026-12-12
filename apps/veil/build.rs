fn main() {
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=windows.rc");
        println!("cargo:rerun-if-changed=../../crates/veil-platform/icons/dark.ico");
        let defines = [
            format!("VEIL_VERSION=\"{}\"", env!("CARGO_PKG_VERSION")),
            format!("VEIL_MAJOR={}", env!("CARGO_PKG_VERSION_MAJOR")),
            format!("VEIL_MINOR={}", env!("CARGO_PKG_VERSION_MINOR")),
            format!("VEIL_PATCH={}", env!("CARGO_PKG_VERSION_PATCH")),
        ];
        embed_resource::compile_for("windows.rc", ["veil"], defines)
            .manifest_required()
            .expect("Windows application resources");
    }
}
