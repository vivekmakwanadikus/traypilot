fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/traypilot.res");
    // The MSVC linker takes .res files directly, so no resource compiler is needed.
    let root = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rustc-link-arg-bin=traypilot={root}/assets/traypilot.res");
}
