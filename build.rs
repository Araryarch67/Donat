//! Windows: put the Donat icon and version details into the executables.

fn main() {
    println!("cargo:rerun-if-changed=assets/brand/icon.ico");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/brand/icon.ico").set("ProductName", "Donat").set("FileDescription", "Donat media downloader");
        res.compile().expect("embed Windows icon");
    }
}
