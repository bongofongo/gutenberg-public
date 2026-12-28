//! Rendering Standard Ebooks covers. A cover's source is a self-contained SVG: the painting as an
//! embedded JPEG, the title box, and the lettering as outlines (no fonts are needed). It is drawn
//! at its own size, so the painting is not resampled by the renderer, and then reduced.
use crate::imaging::{self, Filter, Pixels};
use anyhow::{anyhow, bail, Result};
use resvg::{tiny_skia, usvg};

/// The size covers are rendered to.
pub const SIZE: (u32, u32) = (1000, 1500);
const JPEG_QUALITY: u8 = 86;
/// A cover source is a megabyte or two; anything much larger is not one.
const MAX_SVG_BYTES: usize = 24 * 1024 * 1024;

/// Render an SVG onto a white page of `width` x `height`, scaled to fit and centred.
pub fn render(svg: &[u8], width: u32, height: u32) -> Result<Pixels> {
    if svg.len() > MAX_SVG_BYTES { bail!("the SVG is implausibly large ({} bytes)", svg.len()); }
    let mut options = usvg::Options::default();
    // only what is embedded in the file is drawn: references to other files are not followed
    options.image_href_resolver.resolve_string = Box::new(|_, _| None);
    let tree = usvg::Tree::from_data(svg, &options).map_err(|e| anyhow!("parsing the SVG: {e}"))?;
    let natural = tree.size();
    let fit = (width as f32 / natural.width()).min(height as f32 / natural.height());
    let fitted = (((natural.width() * fit).round() as u32).clamp(1, width), ((natural.height() * fit).round() as u32).clamp(1, height));
    // when shrinking, draw at the SVG's own size and reduce afterwards, unless that would be enormous
    let oversample = fit < 1.0 && natural.width() <= 4.0 * width as f32 && natural.height() <= 4.0 * height as f32;
    let drawn = if oversample { (natural.width().ceil() as u32, natural.height().ceil() as u32) } else { fitted };
    let scale = if oversample { 1.0 } else { fit };
    let mut pixmap = tiny_skia::Pixmap::new(drawn.0, drawn.1).ok_or_else(|| anyhow!("the SVG has no size"))?;
    pixmap.fill(tiny_skia::Color::WHITE);
    resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    // the page is opaque, so premultiplied colour is plain colour
    let mut picture = Pixels::new(drawn.0 as usize, drawn.1 as usize, 3, pixmap.data().chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect());
    if drawn != fitted { picture = imaging::resize(&picture, fitted.0 as usize, fitted.1 as usize, Filter::Lanczos); }
    if fitted == (width, height) { return Ok(picture); }
    let mut page = Pixels::new(width as usize, height as usize, 3, vec![255; width as usize * height as usize * 3]);
    let (left, top) = ((width - fitted.0) as usize / 2, (height - fitted.1) as usize / 2);
    for y in 0..picture.height {
        let row = &picture.data[y * picture.width * 3..(y + 1) * picture.width * 3];
        let at = ((top + y) * page.width + left) * 3;
        page.data[at..at + row.len()].copy_from_slice(row);
    }
    Ok(page)
}

/// A Standard Ebooks cover as a JPEG of [`SIZE`].
pub fn render_cover(svg: &[u8]) -> Result<Vec<u8>> { imaging::encode_jpeg(&render(svg, SIZE.0, SIZE.1)?, JPEG_QUALITY) }

#[cfg(test)]
mod tests {
    use super::*;

    const COVER: &str = r##"<?xml version="1.0" encoding="utf-8"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" version="1.1" viewBox="0 0 1400 2100">
	<style type="text/css">
		path{ fill: #fff; }
		.title-box{ fill: #000; fill-opacity: .75; }
	</style>
	<rect width="1400" height="2100" fill="#f00"/>
	<image height="2100" width="1400" x="0" y="0" xlink:href="/etc/hostname"/>
	<path class="title-box" d="M 50,1620 1350,1620 1350,2050 50,2050 Z"/>
	<path d="M 600,1700 800,1700 800,1900 600,1900 Z"/>
</svg>"##;

    fn at(p: &Pixels, x: usize, y: usize) -> [u8; 3] { let i = (y * p.width + x) * 3; [p.data[i], p.data[i + 1], p.data[i + 2]] }

    #[test]
    fn styles_apply_and_the_page_is_filled() {
        let page = render(COVER.as_bytes(), 1000, 1500).unwrap();
        assert_eq!((page.width, page.height), (1000, 1500));
        assert_eq!(at(&page, 500, 300), [255, 0, 0]);               // the background
        assert_eq!(at(&page, 100, 1250), [64, 0, 0]);               // the title box: black at 75% over it
        assert_eq!(at(&page, 500, 1290), [255, 255, 255]);          // lettering is white
        assert_eq!(at(&page, 10, 1250), [255, 0, 0]);               // left of the box
    }

    #[test]
    fn other_shapes_are_centred_on_white() {
        let page = render(COVER.as_bytes(), 600, 300).unwrap();
        assert_eq!((page.width, page.height), (600, 300));
        assert_eq!(at(&page, 10, 150), [255, 255, 255]);
        assert_eq!(at(&page, 300, 20), [255, 0, 0]);
        assert_eq!(at(&page, 590, 150), [255, 255, 255]);
        assert!(render(b"<html/>", 100, 100).is_err());
    }

    #[test]
    fn covers_are_jpegs_of_the_fixed_size() {
        let jpeg = render_cover(COVER.as_bytes()).unwrap();
        let img = imaging::decode(&jpeg).unwrap();
        assert_eq!((img.width(), img.height()), SIZE);
    }
}
