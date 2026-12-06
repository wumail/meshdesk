fn main() {
    #[cfg(target_os = "macos")]
    {
        println!("cargo:rerun-if-changed=native/macos_native.m");
        cc::Build::new()
            .file("native/macos_native.m")
            .flag("-fobjc-arc")
            .flag("-ObjC")
            .flag("-Wno-unused-parameter")
            .compile("meshdesk_macos_native");
        println!("cargo:rustc-link-lib=framework=Cocoa");
        println!("cargo:rustc-link-lib=framework=QuartzCore");
    }

    tauri_build::build()
}
