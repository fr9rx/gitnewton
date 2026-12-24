//! Draws `assets/logo.svg` in every size Windows asks for, into `assets/icon.ico`. Run it
//! after changing the logo:
//!
//! `cargo run --release -p gitnewton --example icon`

use std::{fs, path::PathBuf};

use anyhow::{Context as _, Result};
use resvg::{
    tiny_skia::{Pixmap, Transform},
    usvg::{Options, Tree},
};

/// The sizes of small and large icons at display scales from 100% to 400%.
const SIZES: [u32; 10] = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256];

fn main() -> Result<()> {
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let logo = Tree::from_data(&fs::read(assets.join("logo.svg"))?, &Options::default())?;
    let mut pictures = Vec::new();
    for size in SIZES {
        let mut picture = Pixmap::new(size, size).context("no memory for the picture")?;
        let scale = size as f32 / logo.size().width();
        resvg::render(
            &logo,
            Transform::from_scale(scale, scale),
            &mut picture.as_mut(),
        );
        pictures.push(picture.encode_png()?);
    }

    // The header, one entry of 16 bytes per picture, then the pictures.
    let mut icon = Vec::new();
    for number in [0, 1, SIZES.len() as u16] {
        icon.extend(number.to_le_bytes());
    }
    let mut place = 6 + 16 * SIZES.len();
    for (size, picture) in SIZES.iter().zip(&pictures) {
        // 0 stands for 256.
        let size = *size as u8;
        icon.extend([size, size, 0, 0]);
        icon.extend(1u16.to_le_bytes());
        icon.extend(32u16.to_le_bytes());
        icon.extend((picture.len() as u32).to_le_bytes());
        icon.extend((place as u32).to_le_bytes());
        place += picture.len();
    }
    icon.extend(pictures.concat());
    fs::write(assets.join("icon.ico"), &icon)?;
    println!("{} sizes, {} bytes", SIZES.len(), icon.len());
    Ok(())
}
