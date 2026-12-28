use std::{env, path::PathBuf, process::Command};
fn main() {
    // Personal artwork is supplied locally, never tracked or downloaded.
    println!("cargo:rerun-if-env-changed=GLASS_VELVET_JPEG");
    let art = PathBuf::from(env::var_os("OUT_DIR").expect("cargo")).join("velvet.jpg");
    if let Some(source) = env::var_os("GLASS_VELVET_JPEG") {
        std::fs::copy(source, &art).expect("local Velvet artwork");
    } else {
        println!("cargo:warning=Velvet has no picture: GLASS_VELVET_JPEG is not set");
        std::fs::write(&art, []).expect("empty wallpaper fallback");
    }
    println!("cargo:rerun-if-changed=src/velvet/shader.hlsl");
    // Translate the same wave and colour equations for Wallpaper Engine.
    let source = std::fs::read_to_string("src/velvet/shader.hlsl").expect("Velvet shader");
    let body = source
        .split_once("float2 uv=v.uv;")
        .expect("Velvet UV")
        .1
        .split_once("return float4")
        .expect("Velvet output")
        .0
        .replace("float2", "vec2")
        .replace("float3", "vec3")
        .replace("lerp(", "mix(")
        .replace("frac(", "fract(")
        .replace("v.pos.xy", "gl_FragCoord.xy")
        .replace("tex.SampleLevel(samp,q,0)", "textureLod(tex,q,0.)")
        .replace("soft.SampleLevel(samp,q,.6)", "textureLod(tex,q,6.6)");
    std::fs::write(art.with_extension("glsl"), body).expect("Velvet WebGL");
    let sdk = PathBuf::from(env::var_os("ProgramFiles(x86)").expect("Windows SDK"))
        .join("Windows Kits/10/bin");
    let fxc = std::fs::read_dir(sdk)
        .expect("Windows SDK bin")
        .flatten()
        .map(|e| e.path().join("x64/fxc.exe"))
        .filter(|p| p.is_file())
        .max()
        .expect("install the Windows SDK shader compiler");
    println!("cargo:rerun-if-changed=src/velvet/scenes.hlsl");
    let scenes = [
        "ps_photo",
        "ps_sky",
        "ps_aurora",
        "ps_drift",
        "ps_ocean",
        "ps_fireflies",
        "ps_depth",
        "ps_wet",
        "ps_fade",
    ];
    let velvet = ["vs", "ps"].map(|entry| (entry, "src/velvet/shader.hlsl"));
    for (entry, file) in velvet
        .into_iter()
        .chain(scenes.map(|entry| (entry, "src/velvet/scenes.hlsl")))
    {
        let out = PathBuf::from(env::var_os("OUT_DIR").expect("cargo")).join(entry);
        assert!(
            Command::new(&fxc)
                .args([
                    "/nologo",
                    "/O3",
                    "/T",
                    &format!("{}_5_0", &entry[..2]),
                    "/E",
                    entry,
                    "/Fo"
                ])
                .arg(out)
                .arg(file)
                .status()
                .expect("shader compiler")
                .success()
        );
    }
}
