fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=SDL_build_config.h");
    #[cfg(target_os = "macos")]
    mac::build();
}

#[cfg(target_os = "macos")]
mod mac {
    use std::{fs, path::Path};

    // SDL's own project for Xcode compiles these too. Each file leaves itself out
    // where its part is turned off.
    const FOLDERS: &[&str] = &[
        "",
        "atomic",
        "audio",
        "audio/coreaudio",
        "audio/dummy",
        "camera",
        "camera/dummy",
        "core",
        "core/unix",
        "cpuinfo",
        "dialog",
        "dialog/dummy",
        "dynapi",
        "events",
        "filesystem",
        "filesystem/cocoa",
        "filesystem/posix",
        "gpu",
        "haptic",
        "haptic/dummy",
        "hidapi",
        "io",
        "io/generic",
        "joystick",
        "joystick/dummy",
        "loadso/dlopen",
        "locale",
        "locale/macos",
        "main",
        "main/generic",
        "misc",
        "misc/macos",
        "power",
        "power/macos",
        "process",
        "process/posix",
        "render",
        "render/metal",
        "render/software",
        "sensor",
        "sensor/dummy",
        "stdlib",
        "storage",
        "storage/generic",
        "thread",
        "thread/pthread",
        "time",
        "time/unix",
        "timer",
        "timer/unix",
        "tray",
        "tray/dummy",
        "video",
        "video/cocoa",
        "video/dummy",
        "video/yuv2rgb",
    ];
    const FRAMEWORKS: &[&str] = &[
        "AudioToolbox",
        "Carbon",
        "Cocoa",
        "CoreAudio",
        "CoreVideo",
        "IOKit",
        "Metal",
        "QuartzCore",
        "UniformTypeIdentifiers",
    ];

    pub fn build() {
        let sdl = Path::new(sdl3_src::SOURCE_DIR);
        let include = sdl.join("include");
        let mut cc = cc::Build::new();
        // Ours comes before SDL's file of the same name.
        cc.include(env!("CARGO_MANIFEST_DIR"))
            .include(&include)
            .include(include.join("build_config"))
            .include(sdl.join("src"))
            .define("USING_GENERATED_CONFIG_H", None)
            .define("SDL_STATIC_LIB", None)
            .flag("-fobjc-arc")
            .flag("-Wno-unused-command-line-argument")
            .warnings(false);
        for folder in FOLDERS {
            let folder = sdl.join("src").join(folder);
            let entries = fs::read_dir(&folder);
            let entries = entries.unwrap_or_else(|e| panic!("{}: {e}", folder.display()));
            let mut files: Vec<_> = entries.map(|entry| entry.unwrap().path()).collect();
            files.retain(|file| {
                file.extension()
                    .is_some_and(|kind| kind == "c" || kind == "m")
            });
            files.sort();
            cc.files(files);
        }
        cc.compile("SDL3");
        for framework in FRAMEWORKS {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
        println!("cargo:include={}", include.display());
    }
}
