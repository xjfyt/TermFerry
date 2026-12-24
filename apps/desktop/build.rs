fn main() {
    // Wry imports Network.framework proxy APIs added in macOS 14. The
    // browser checks availability before requesting a per-view proxy.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-arg=-Wl,-weak_framework,Network");
    }
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=../../assets/TermFerry.ico");
        let icon =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/TermFerry.ico");
        winresource::WindowsResource::new()
            .set("ProductName", "TermFerry")
            .set("FileDescription", "TermFerry")
            .set_icon(icon.to_str().expect("UTF-8 icon path"))
            .compile()
            .expect("compile TermFerry Windows resources");
    }
}
