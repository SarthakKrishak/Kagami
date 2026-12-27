fn main() {
    // Lets the app start on PCs without the Visual C++ runtime installed.
    static_vcruntime::metabuild();
    println!("cargo:rerun-if-changed=assets/app.ico");
    println!("cargo:rerun-if-changed=assets/app.manifest");
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/app.ico")
        .set_manifest_file("assets/app.manifest")
        .set("ProductName", "Kagami")
        .set("FileDescription", "Kagami");
    if let Err(e) = res.compile() {
        println!("cargo:warning=icon and manifest not embedded: {e}");
    }
}
