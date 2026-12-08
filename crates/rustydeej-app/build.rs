fn main() {
    #[cfg(windows)]
    {
        // assets/rustydeej.ico lives at the repo root; build.rs runs from the
        // crate manifest directory (crates/rustydeej-app).
        let ico = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/rustydeej.ico");
        let mut res = winres::WindowsResource::new();
        res.set_icon(ico.to_string_lossy().as_ref());
        res.set("ProductName", "RustyDeej");
        res.set("FileDescription", "RustyDeej hardware audio mixer");
        if let Err(err) = res.compile() {
            // Never fail the build over a missing icon toolchain (rc.exe).
            println!("cargo:warning=failed to embed Windows icon: {err}");
        }
    }
}
