use std::{env, fs, path::Path};

/// What SDL's own projects for these systems compile, too. Each file leaves itself out
/// where its part is turned off.
struct System {
    /// Its parts of SDL, besides those of every system. Some only have a file of a folder.
    folders: &'static [&'static str],
    kinds: &'static [&'static str],
    flags: &'static [&'static str],
    /// What it has already.
    libraries: &'static [&'static str],
}
const FOLDERS: &[&str] = &[
    "",
    "atomic",
    "audio",
    "audio/dummy",
    "camera",
    "camera/dummy",
    "core",
    "cpuinfo",
    "dialog",
    "dialog/dummy",
    "dynapi",
    "events",
    "filesystem",
    "gpu",
    "haptic",
    "haptic/dummy",
    "hidapi",
    "io",
    "io/generic",
    "joystick",
    "joystick/dummy",
    "locale",
    "main",
    "main/generic",
    "misc",
    "power",
    "process",
    "render",
    "render/software",
    "sensor",
    "sensor/dummy",
    "stdlib",
    "storage",
    "storage/generic",
    "thread",
    "time",
    "timer",
    "tray",
    "tray/dummy",
    "video",
    "video/dummy",
    "video/yuv2rgb",
];
const MAC: System = System {
    folders: &[
        "audio/coreaudio",
        "core/unix",
        "filesystem/cocoa",
        "filesystem/posix",
        "loadso/dlopen",
        "locale/macos",
        "misc/macos",
        "power/macos",
        "process/posix",
        "render/metal",
        "thread/pthread",
        "time/unix",
        "timer/unix",
        "video/cocoa",
    ],
    kinds: &["c", "m"],
    flags: &["-fobjc-arc", "-Wno-unused-command-line-argument"],
    libraries: &[
        "framework=AudioToolbox",
        "framework=Carbon",
        "framework=Cocoa",
        "framework=CoreAudio",
        "framework=CoreVideo",
        "framework=IOKit",
        "framework=Metal",
        "framework=QuartzCore",
        "framework=UniformTypeIdentifiers",
    ],
};
const WINDOWS: System = System {
    folders: &[
        "audio/wasapi",
        "core/windows",
        "filesystem/windows",
        "io/windows",
        "libm",
        "loadso/windows",
        "locale/windows",
        "main/windows",
        "misc/windows",
        "power/windows",
        "process/windows",
        "render/direct3d11",
        "thread/generic/SDL_syscond.c",
        "thread/generic/SDL_sysrwlock.c",
        "thread/windows",
        "time/windows",
        "timer/windows",
        "video/windows",
    ],
    kinds: &["c"],
    flags: &[],
    libraries: &[
        "advapi32", "cfgmgr32", "gdi32", "imm32", "ole32", "oleaut32", "setupapi", "shell32",
        "user32", "uuid", "version", "winmm",
    ],
};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=SDL_build_config.h");
    // A build script runs where the compiler does.
    let system = env::var("CARGO_CFG_TARGET_OS").unwrap();
    match system.as_str() {
        "macos" => build(&MAC),
        "windows" => build(&WINDOWS),
        _ => {}
    }
}

fn build(system: &System) {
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
        .warnings(false);
    for flag in system.flags {
        cc.flag(flag);
    }
    let mut plus = cc.clone();
    for folder in FOLDERS.iter().chain(system.folders) {
        let folder = sdl.join("src").join(folder);
        let mut files = if folder.is_file() {
            vec![folder]
        } else {
            let entries = fs::read_dir(&folder);
            let entries = entries.unwrap_or_else(|e| panic!("{}: {e}", folder.display()));
            entries.map(|entry| entry.unwrap().path()).collect()
        };
        files.sort();
        for file in files {
            let kind = file.extension().and_then(|kind| kind.to_str());
            match kind {
                Some("cpp") => plus.file(file),
                Some(kind) if system.kinds.contains(&kind) => cc.file(file),
                _ => continue,
            };
        }
    }
    cc.compile("SDL3");
    if plus.get_files().next().is_some() {
        // They only are in this language because of their headers.
        plus.cpp(true).cpp_link_stdlib(None);
        plus.flag("-fno-exceptions")
            .flag("-fno-rtti")
            .compile("SDL3plus");
    }
    for library in system.libraries {
        println!("cargo:rustc-link-lib={library}");
    }
    println!("cargo:include={}", include.display());
}
