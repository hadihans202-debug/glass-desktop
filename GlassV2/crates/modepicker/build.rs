use std::{env, path::PathBuf, process::Command};

fn main() {
    const SHADER: &str = "src/ui/fold.hlsl";
    println!("cargo:rerun-if-changed={SHADER}");
    let sdk = PathBuf::from(env::var_os("ProgramFiles(x86)").expect("Windows SDK"))
        .join("Windows Kits/10/bin");
    let fxc = std::fs::read_dir(sdk)
        .expect("Windows SDK bin")
        .flatten()
        .map(|e| e.path().join("x64/fxc.exe"))
        .filter(|p| p.is_file())
        .max()
        .expect("install the Windows SDK shader compiler");
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("cargo"));
    for stage in ["vs", "ps"] {
        assert!(
            Command::new(&fxc)
                .args([
                    "/nologo",
                    "/O3",
                    "/WX",
                    "/T",
                    &format!("{stage}_5_0"),
                    "/E",
                    stage,
                    "/Fo"
                ])
                .arg(out.join(format!("fold.{stage}")))
                .arg(SHADER)
                .status()
                .expect("shader compiler")
                .success(),
            "failed to compile ModePicker {stage}"
        );
    }
    println!("cargo::rerun-if-changed=../glass/glass.ico");
    winresource::WindowsResource::new()
        .set_icon("../glass/glass.ico")
        .set("FileDescription", "ModePicker")
        .compile()
        .expect("icon");
}
