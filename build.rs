fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    // Debug builds can exhaust the default main stack when an edit validates
    // and serializes an entire project. Reserve 8 MiB in the executable header.
    // Windows commits pages as needed. Library consumers keep their own limits.
    match std::env::var("CARGO_CFG_TARGET_ENV").as_deref() {
        Ok("msvc") => println!("cargo::rustc-link-arg-bin=liris=/STACK:8388608"),
        Ok("gnu") => println!("cargo::rustc-link-arg-bin=liris=-Wl,--stack,8388608"),
        _ => {}
    }
}
