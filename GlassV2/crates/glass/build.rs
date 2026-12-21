fn main() -> std::io::Result<()> {
    println!("cargo::rerun-if-changed=glass.ico");
    println!("cargo::rerun-if-changed=glass.manifest");
    winresource::WindowsResource::new()
        .set_icon("glass.ico")
        .set_manifest_file("glass.manifest")
        .compile()
}
