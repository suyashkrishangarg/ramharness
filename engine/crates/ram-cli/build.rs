//! Gives `ramharness.exe` its icon and the product details Windows shows under Properties.

fn main() -> std::io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    #[cfg(windows)]
    {
        const ICON: &str = "../../../desktop/src-tauri/icons/icon.ico";
        println!("cargo:rerun-if-changed={ICON}");
        let mut resource = winresource::WindowsResource::new();
        resource
            .set_icon(ICON)
            .set("ProductName", "ramharness")
            .set("FileDescription", "ramharness")
            .set("CompanyName", "ramharness")
            .set("LegalCopyright", "Apache-2.0, ramharness contributors")
            .set("OriginalFilename", "ramharness.exe");
        resource.compile()?;
    }
    Ok(())
}
