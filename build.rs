//! Packs the FFmpeg libraries into the program, which unpacks them at the first start. Adds the icon and the version.
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=ffmpeg");
    println!("cargo:rerun-if-changed=build.rs");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    // In the order in which they depend on each other.
    let mut list = String::from("pub const FILES: &[(&str, u32, &[u8])] = &[\n");
    for name in ["avutil-61.dll", "swresample-7.dll", "avcodec-63.dll"] {
        let data = std::fs::read(format!("ffmpeg/{name}")).unwrap_or_else(|_| panic!("ffmpeg/{name} is missing"));
        let mut sum = flate2::Crc::new();
        sum.update(&data);
        let mut packed = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        packed.write_all(&data).unwrap();
        std::fs::write(out.join(name), packed.finish().unwrap()).unwrap();
        writeln!(list, "    ({name:?}, {}, include_bytes!(concat!(env!(\"OUT_DIR\"), \"/{name}\"))),", sum.sum()).unwrap();
    }
    list.push_str("];\n");
    std::fs::write(out.join("ffmpeg.rs"), list).unwrap();

    println!("cargo:rerun-if-changed=res");
    let made = std::process::Command::new(resource_compiler()).args(["/nologo", "/fo"]).arg(out.join("app.res"))
        .arg("app.rc").current_dir("res").status();
    assert!(made.is_ok_and(|status| status.success()), "rc.exe failed");
    println!("cargo:rustc-link-arg-bin=OpenMirroring={}", out.join("app.res").display());
}

/// The newest rc.exe of the Windows SDK, which linking needs anyway.
fn resource_compiler() -> PathBuf {
    let base = std::env::var_os("ProgramFiles(x86)").map(PathBuf::from).unwrap_or_default();
    let versions = std::fs::read_dir(base.join(r"Windows Kits\10\bin")).expect("the Windows SDK is missing");
    let mut found: Vec<PathBuf> = versions.flatten().map(|e| e.path().join(r"x64\rc.exe")).filter(|p| p.exists()).collect();
    found.sort();
    found.pop().expect("rc.exe is missing")
}
