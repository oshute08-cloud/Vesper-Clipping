#[path = "src/mark.rs"]
mod mark;

use image::codecs::ico::{IcoEncoder, IcoFrame};
use std::{env, fs, path::PathBuf};

fn pixel(x: f32, y: f32) -> u8 {
    let inside = mark::FACETS.iter().any(|points| {
        (0..3).all(|i| {
            let (a, b) = points[i];
            let (c, d) = points[(i + 1) % 3];
            (x - a) * (d - b) <= (y - b) * (c - a)
        })
    });
    if inside { 248 } else { 23 }
}

fn icon(size: u32) -> Vec<u8> {
    // Supersample the narrow gap between facets and the rounded graphite tile.
    let mut out = Vec::new();
    for y in 0..size {
        for x in 0..size {
            let (mut total, mut count) = (0_u32, 0_u32);
            for j in 0..4 {
                for i in 0..4 {
                    let coord = |n: u32| (n as f32 + 0.5) * 16. / size as f32;
                    let (u, v) = (coord(4 * x + i), coord(4 * y + j));
                    if (u - u.clamp(14., 50.)).powi(2) + (v - v.clamp(14., 50.)).powi(2) <= 196. {
                        total += u32::from(pixel(u, v));
                        count += 1;
                    }
                }
            }
            let gray = (total / count.max(1)) as u8;
            out.extend_from_slice(&[gray, gray, gray, ((255 * count + 8) / 16) as u8]);
        }
    }
    out
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed=src/mark.rs");
    println!("cargo:rerun-if-changed=build.rs");
    let dir = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(dir.join("vesper.rgba"), icon(128))?;
    if env::var("CARGO_CFG_TARGET_OS")? == "windows" {
        println!("cargo:rerun-if-changed=src/player.cpp");
        println!("cargo:rerun-if-changed=src/decoder.h");
        println!("cargo:rerun-if-changed=src/joined.h");
        println!("cargo:rerun-if-changed=../lab/framing.h");
        println!("cargo:rerun-if-changed=src/listen.cpp");
        println!("cargo:rerun-if-changed=src/preview.cpp");
        println!("cargo:rerun-if-changed=../lab/preview_link.h");
        println!("cargo:rerun-if-changed=src/camera.cpp");
        println!("cargo:rerun-if-changed=src/live_surface.h");
        cc::Build::new()
            .cpp(true)
            .flag("/std:c++17")
            .file("src/player.cpp")
            .file("src/listen.cpp")
            .file("src/preview.cpp")
            .file("src/camera.cpp")
            .compile("vesper_media");
        for lib in [
            "mf",
            "mfplat",
            "mfreadwrite",
            "d3d11",
            "d3dcompiler",
            "dxgi",
            "opengl32",
            "winmm",
            "oleaut32",
            "mfuuid",
            "ole32",
            "shell32",
            "uuid",
            "gdi32",
            "user32",
        ] {
            println!("cargo:rustc-link-lib={lib}");
        }
        let path = dir.join("vesper.ico");
        let mut frames = Vec::new();
        for n in [16, 20, 24, 32, 40, 48, 64, 128, 256] {
            frames.push(IcoFrame::as_png(
                &icon(n),
                n,
                n,
                image::ExtendedColorType::Rgba8,
            )?);
        }
        IcoEncoder::new(fs::File::create(&path)?).encode_images(&frames)?;
        winresource::WindowsResource::new()
            .set_icon(path.to_str().unwrap())
            .set("FileDescription", "Vesper")
            .set("ProductName", "Vesper")
            .set("OriginalFilename", "Vesper.exe")
            .compile()?;
    }
    Ok(())
}
