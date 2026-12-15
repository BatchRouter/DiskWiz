fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/diskwiz.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    winresource::WindowsResource::new()
        .set_icon("assets/diskwiz.ico")
        .set("CompanyName", "BatchRouter")
        .set("ProductName", "DiskWiz")
        .set("FileDescription", "DiskWiz")
        .compile()
        .expect("compile DiskWiz Windows resources");
}
