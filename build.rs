fn main() {
    // Lets the app start on PCs without the Visual C++ runtime installed.
    static_vcruntime::metabuild();
    // Some editions of Windows come without this one. Loading it only when it is used lets the app say so.
    println!("cargo:rustc-link-arg-bins=/DELAYLOAD:mfplat.dll");
    println!("cargo:rustc-link-arg-bins=delayimp.lib");
    // Take the libraries needed at the start from Windows' own folder only. Otherwise Windows looks next to the
    // .exe first, which is usually the Downloads folder: a bad file there would run as part of the app.
    println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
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
