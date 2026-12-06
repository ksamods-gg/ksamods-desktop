//! Windows gives the main thread a 1 MB stack, which deep UI trees overflow
//! in debug builds; GPUI apps (Zed among them) link with 8 MB instead.
//!
//! Windows also takes an app's icon (Start menu, taskbar, shortcuts, the
//! window) from the exe itself, so the ksamods.gg mark goes in as icon
//! resource 1, the one GPUI loads for its windows.

use std::path::Path;

fn main() {
    let windows = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    let msvc = std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    if windows && msvc {
        println!("cargo:rustc-link-arg-bins=/STACK:{}", 8 * 1024 * 1024);
        println!("cargo:rerun-if-changed=icons/512x512.png");
        let out = Path::new(&std::env::var("OUT_DIR").unwrap()).join("icon.res");
        let mark = image::open("icons/512x512.png")
            .expect("icons/512x512.png")
            .into_rgba8();
        std::fs::write(&out, icon_res(&mark)).expect("writes icon.res");
        // link.exe takes a compiled resource file as an input of its own.
        println!("cargo:rustc-link-arg-bins={}", out.display());
    }
}

const SIZES: [u32; 7] = [16, 24, 32, 48, 64, 128, 256];
const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;

/// A `.res` file with one icon group (id 1) of the mark at [`SIZES`].
fn icon_res(mark: &image::RgbaImage) -> Vec<u8> {
    let mut res = Vec::new();
    // A .res file starts with an empty entry.
    entry(&mut res, 0, 0, &[]);
    let mut group = vec![0, 0, 1, 0];
    group.extend_from_slice(&(SIZES.len() as u16).to_le_bytes());
    for (i, &size) in SIZES.iter().enumerate() {
        let image =
            image::imageops::resize(mark, size, size, image::imageops::FilterType::Lanczos3);
        let data = if size == 256 {
            png(&image)
        } else {
            dib(&image)
        };
        let id = i as u16 + 1;
        entry(&mut res, RT_ICON, id, &data);
        // 0 stands for 256 in the one-byte width and height.
        let side = if size == 256 { 0 } else { size as u8 };
        group.extend_from_slice(&[side, side, 0, 0]);
        group.extend_from_slice(&1u16.to_le_bytes());
        group.extend_from_slice(&32u16.to_le_bytes());
        group.extend_from_slice(&(data.len() as u32).to_le_bytes());
        group.extend_from_slice(&id.to_le_bytes());
    }
    entry(&mut res, RT_GROUP_ICON, 1, &group);
    res
}

/// One resource with a numeric type and name, padded to 4 bytes.
fn entry(res: &mut Vec<u8>, kind: u16, name: u16, data: &[u8]) {
    let header_size = 32u32;
    res.extend_from_slice(&(data.len() as u32).to_le_bytes());
    res.extend_from_slice(&header_size.to_le_bytes());
    res.extend_from_slice(&[0xFF, 0xFF]);
    res.extend_from_slice(&kind.to_le_bytes());
    res.extend_from_slice(&[0xFF, 0xFF]);
    res.extend_from_slice(&name.to_le_bytes());
    res.extend_from_slice(&0u32.to_le_bytes()); // data version
    // Moveable, pure, discardable; the empty first entry has no flags.
    let flags: u16 = if kind == 0 { 0 } else { 0x1030 };
    res.extend_from_slice(&flags.to_le_bytes());
    let language: u16 = if kind == 0 { 0 } else { 0x0409 };
    res.extend_from_slice(&language.to_le_bytes());
    res.extend_from_slice(&0u32.to_le_bytes()); // version
    res.extend_from_slice(&0u32.to_le_bytes()); // characteristics
    res.extend_from_slice(data);
    while !res.len().is_multiple_of(4) {
        res.push(0);
    }
}

fn png(image: &image::RgbaImage) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image
        .write_to(&mut out, image::ImageFormat::Png)
        .expect("encodes png");
    out.into_inner()
}

/// The classic icon image: a 32-bit BGRA bitmap, rows bottom up, then an
/// all-clear 1-bit mask (the alpha does the masking).
fn dib(image: &image::RgbaImage) -> Vec<u8> {
    let (w, h) = image.dimensions();
    let mask_row = (w.div_ceil(32) * 4) as usize;
    let mut out = Vec::new();
    for v in [40u32, w, h * 2] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&1u16.to_le_bytes()); // planes
    out.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
    out.extend_from_slice(&0u32.to_le_bytes()); // no compression
    let size = w * h * 4 + mask_row as u32 * h;
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&[0; 16]);
    for y in (0..h).rev() {
        for x in 0..w {
            let [r, g, b, a] = image.get_pixel(x, y).0;
            out.extend_from_slice(&[b, g, r, a]);
        }
    }
    out.resize(out.len() + mask_row * h as usize, 0);
    out
}
