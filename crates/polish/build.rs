//! Compile le pont Swift (Foundation Models) en bibliothèque statique.
//! Sans macOS, sans `swiftc` ou sans le framework dans le SDK, la fonction est
//! simplement absente (`cfg(polish)` non défini) : le reste du client compile.

use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=swift/polish.swift");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rustc-check-cfg=cfg(polish)");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let lib = out.join("libmatruix_polish.a");
    let built = Command::new("xcrun")
        .args(["swiftc", "-emit-library", "-static", "-parse-as-library"])
        .args(["-swift-version", "5", "-O", "-module-name", "MatruixPolish"])
        .arg("swift/polish.swift")
        .arg("-o")
        .arg(&lib)
        .status();
    if !matches!(built, Ok(s) if s.success()) {
        println!(
            "cargo:warning=Relire/Réécrire désactivés : pont Swift non compilé (Foundation Models absent du SDK ?)"
        );
        return;
    }
    let sdk = output(&["--show-sdk-path"]);
    let swiftc = output(&["--find", "swiftc"]);
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=matruix_polish");
    if let Some(sdk) = sdk {
        println!("cargo:rustc-link-search=native={sdk}/usr/lib/swift");
    }
    if let Some(swiftc) = swiftc
        && let Some(bin) = PathBuf::from(swiftc).parent()
    {
        let runtime = bin.join("../lib/swift/macosx");
        println!("cargo:rustc-link-search=native={}", runtime.display());
    }
    println!("cargo:rustc-link-search=native=/usr/lib/swift");
    // Le moteur Swift (libswiftCore, _Concurrency…) est fourni par macOS.
    println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
    println!("cargo:rustc-link-lib=framework=FoundationModels");
    println!("cargo:rustc-link-lib=framework=Foundation");
    println!("cargo:rustc-link-lib=dylib=swiftCore");
    println!("cargo:rustc-cfg=polish");
}

fn output(args: &[&str]) -> Option<String> {
    let out = Command::new("xcrun").args(args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}
