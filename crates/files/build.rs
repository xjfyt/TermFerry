fn main() {
    println!("cargo:rerun-if-changed=native");
    let mut build = cc::Build::new();
    match std::env::var("CARGO_CFG_TARGET_OS").unwrap().as_str() {
        "macos" => {
            build
                .file("native/drag_macos.m")
                .file("native/icon_macos.m")
                .flag("-fobjc-arc")
                .flag("-fblocks")
                .compile("tf_drag");
            println!("cargo:rustc-link-lib=framework=AppKit");
            println!("cargo:rustc-link-lib=framework=UniformTypeIdentifiers");
        }
        "windows" => {
            build
                .cpp(true)
                .std("c++17")
                .flag_if_supported("/EHsc")
                .file("native/drag_windows.cpp")
                .file("native/icon_windows.cpp")
                .compile("tf_drag");
            for lib in ["ole32", "shell32", "uuid", "user32", "gdi32"] {
                println!("cargo:rustc-link-lib={lib}");
            }
        }
        "linux" => {
            build.file("native/drag_x11.c").compile("tf_drag");
            println!("cargo:rustc-link-lib=X11");
        }
        _ => {}
    }
}
