fn main() {
    println!("cargo:rerun-if-changed=app.manifest");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("app.manifest");
        println!("cargo:rustc-link-arg-bin=DesktopGridPanel=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bin=DesktopGridPanel=/MANIFESTINPUT:{}",
            manifest.display()
        );
    }
}
