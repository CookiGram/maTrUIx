//! Le pont Swift (crate `polish`) s'appuie sur le moteur Swift fourni par macOS :
//! le programme doit savoir le trouver (`/usr/lib/swift`).

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
    }
}
