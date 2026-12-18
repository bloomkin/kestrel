use std::{env, path::PathBuf, process::Command};

fn main() {
    let source = "packaging/macos/tunnel/Host.swift";
    println!("cargo:rerun-if-changed={source}");
    if env::var_os("CARGO_FEATURE_SYSTEM_TUNNEL").is_none()
        || env::var("CARGO_CFG_TARGET_OS").unwrap() != "macos"
    {
        return;
    }

    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let swift = Command::new("xcrun")
        .args(["--find", "swiftc"])
        .output()
        .unwrap();
    assert!(swift.status.success(), "Xcode Swift compiler required");
    let swift = PathBuf::from(String::from_utf8(swift.stdout).unwrap().trim());
    let runtime = swift.parent().unwrap().join("../lib/swift/macosx");
    let arch = match env::var("CARGO_CFG_TARGET_ARCH").unwrap().as_str() {
        "aarch64" => "arm64",
        "x86_64" => "x86_64",
        _ => panic!("Unsupported macOS architecture"),
    };
    let status = Command::new("xcrun")
        .arg("swiftc")
        .args([
            "-swift-version",
            "5",
            "-target",
            &format!("{arch}-apple-macosx12.0"),
        ])
        .args(["-O", "-emit-library", "-static", source, "-o"])
        .arg(out.join("libKestrelHost.a"))
        .status()
        .unwrap();
    assert!(status.success(), "Failed to compile Kestrel tunnel host");
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-search=native={}", runtime.display());
    println!("cargo:rustc-link-search=native=/usr/lib/swift");
    println!("cargo:rustc-link-lib=static=KestrelHost");
}
