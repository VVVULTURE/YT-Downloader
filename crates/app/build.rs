fn main() {
    let target = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    // Material has the larger touch targets a phone needs.
    let style = if target == "android" { "material-dark" } else { "fluent-dark" };
    let config = slint_build::CompilerConfiguration::new().with_style(style.into());
    slint_build::compile_with_config("ui/app.slint", config).expect("the interface compiles");
    if target == "windows" {
        println!("cargo:rerun-if-changed=../../assets/YT-Downloader.ico");
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon("../../assets/YT-Downloader.ico");
        resource.set("ProductName", "YT Downloader");
        resource.set("FileDescription", "YT Downloader");
        resource.compile().expect("the Windows icon embeds");
    }
}
