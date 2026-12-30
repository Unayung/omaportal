#[path = "../../windows/resources.rs"]
mod resources;

fn main() {
    match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("macos") => objective_c(),
        Ok("windows") => resources::add(),
        // Elsewhere, all of it is Rust.
        _ => {}
    }
}

fn objective_c() {
    println!("cargo:rerun-if-changed=mac");
    println!("cargo:rerun-if-changed=../omaportal-proto/protocol.h");
    println!("cargo:rerun-if-env-changed=OPUS_PREFIX");
    let prefix = std::env::var("OPUS_PREFIX")
        .ok()
        .or_else(|| {
            let result = std::process::Command::new("brew")
                .args(["--prefix", "opus"])
                .output()
                .ok()?;
            result
                .status
                .success()
                .then(|| String::from_utf8_lossy(&result.stdout).trim().to_owned())
        })
        .expect("Install Opus with brew install opus or set OPUS_PREFIX");
    let mut cc = cc::Build::new();
    cc.include(format!("{prefix}/include")).flag("-fobjc-arc");
    for name in [
        "Awake",
        "Front",
        "Host",
        "Setup",
        "Audio",
        "Input",
        "Menu",
        "Video",
        "Cursor",
        "Windows",
        "Catalog",
        "Clipboard",
        "Notifications",
        "Scroll",
        "Unlock",
    ] {
        cc.file(format!("mac/{name}.m"));
    }
    cc.compile("omaportal_mac");
    // Apple's linker can prefer the neighboring dylib even for -l static=opus.
    println!("cargo:rerun-if-changed={prefix}/lib/libopus.a");
    println!("cargo:rustc-link-arg={prefix}/lib/libopus.a");
    for lib in [
        "SystemConfiguration",
        "IOKit",
        "QuartzCore",
        "Cocoa",
        "ScreenCaptureKit",
        "VideoToolbox",
        "CoreMedia",
        "CoreVideo",
    ] {
        println!("cargo:rustc-link-lib=framework={lib}");
    }
}
