fn main() {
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
