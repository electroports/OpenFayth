fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // On iOS, ffx-play is linked as a staticlib (libmain.a) together with libSDL2.a and ios/main.m.
    // Because Cargo.toml lists both cdylib and staticlib (cdylib is used by Android), allow undefined
    // SDL2 / Obj-C symbols during the unused cdylib link on iOS so plain `cargo build --lib` succeeds.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("ios") {
        println!("cargo:rustc-cdylib-link-arg=-undefined");
        println!("cargo:rustc-cdylib-link-arg=dynamic_lookup");
    }
}
