fn main() {
    println!("cargo:rerun-if-changed=native");
    let mut cc = cc::Build::new();
    // A build script runs where the compiler does, and there is no other way to
    // build this.
    #[cfg(target_os = "linux")]
    linux(&mut cc);
    #[cfg(target_os = "macos")]
    mac(&mut cc);
    cc.file("native/icon.c").compile("omaportal_native");
}

#[cfg(target_os = "linux")]
fn linux(cc: &mut cc::Build) {
    // Use each package's matching include and link paths. Distros
    // can install FFmpeg under a versioned or multiarch prefix.
    for package in ["libavcodec", "libavutil", "sdl3"] {
        let mut config = pkg_config::Config::new();
        // An explicit /usr/lib64 from one dependency can shadow
        // another's private prefix, silently mixing FFmpeg majors.
        config.print_system_libs(false).print_system_cflags(false);
        if package == "sdl3" {
            config.atleast_version("3.2.0");
        }
        let lib = config.probe(package).unwrap_or_else(|e| panic!("{e}"));
        cc.includes(lib.include_paths);
    }
    cc.files(["native/linux/codec.c", "native/linux/gpu.c"]);
}

#[cfg(target_os = "macos")]
fn mac(cc: &mut cc::Build) {
    let sdl = std::env::var_os("DEP_OMAPORTAL_SDL_INCLUDE");
    cc.include(sdl.expect("omaportal-sdl says where SDL's headers are"))
        .flag("-fobjc-arc")
        .warnings(true)
        .extra_warnings(true)
        .warnings_into_errors(true)
        .files(
            ["clipboard", "codec", "desktop", "drag", "tray"]
                .map(|part| format!("native/mac/{part}.m")),
        );
    for framework in [
        "AppKit",
        "CoreFoundation",
        "CoreGraphics",
        "CoreMedia",
        "CoreText",
        "CoreVideo",
        "VideoToolbox",
    ] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
}
