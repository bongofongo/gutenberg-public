//! Pixels: decoding, resizing, JPEG encoding, and the two measures the collectors decide by.
//!
//! [`blank_score`] and [`detail`] were first computed with Pillow, and scores computed then are kept
//! in the harvest cache and the index. So that new images are judged alike, resizing, blurring and
//! edge finding here follow Pillow's arithmetic step for step (its fixed-point resampling with
//! bicubic or Lanczos windows, its three-pass box approximation of a Gaussian blur, its 3x3
//! kernel). What remains different is the JPEG decoder underneath.
use anyhow::{anyhow, bail, Context, Result};
use image::DynamicImage;
use std::io::Cursor;

/// The most memory a single decoded image may take.
const MAX_DECODED_BYTES: u64 = 768 * 1024 * 1024;

/// An 8-bit image, rows top to bottom, `channels` bytes per pixel.
#[derive(Debug, Clone, PartialEq)]
pub struct Pixels {
    pub width: usize,
    pub height: usize,
    pub channels: usize,
    pub data: Vec<u8>,
}

impl Pixels {
    pub fn new(width: usize, height: usize, channels: usize, data: Vec<u8>) -> Self {
        assert_eq!(data.len(), width * height * channels, "pixel buffer does not match its dimensions");
        Pixels { width, height, channels, data }
    }
    fn row(&self, y: usize) -> &[u8] { &self.data[y * self.width * self.channels..(y + 1) * self.width * self.channels] }
}

/// What kind of file the bytes are, if it is one this crate can decode.
pub fn format(data: &[u8]) -> Option<image::ImageFormat> { image::guess_format(data).ok() }

/// Whether a JPEG runs to its end: the end-of-image marker comes after the last scan begins.
/// (Decoders differ in what they make of a file cut short; such a download is not kept.)
fn jpeg_complete(data: &[u8]) -> bool {
    let last = |marker: u8| data.windows(2).rposition(|w| w == [0xFF, marker]);
    matches!((last(0xDA), last(0xD9)), (Some(scan), Some(end)) if end > scan)
}

/// Decode an image completely, so that a truncated or corrupt file is an error.
pub fn decode(data: &[u8]) -> Result<DynamicImage> {
    if format(data) == Some(image::ImageFormat::Jpeg) && !jpeg_complete(data) { bail!("the JPEG is cut short"); }
    let mut reader = image::ImageReader::new(Cursor::new(data)).with_guessed_format().context("reading the image header")?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(MAX_DECODED_BYTES);
    reader.limits(limits);
    reader.decode().context("decoding the image")
}

/// The image as 8-bit RGB; transparency is dropped.
pub fn rgb(img: &DynamicImage) -> Pixels {
    let buf = img.to_rgb8();
    Pixels::new(buf.width() as usize, buf.height() as usize, 3, buf.into_raw())
}

/// The image as 8-bit greyscale, weighting colours by ITU-R 601-2 luma in 16-bit fixed point.
pub fn grey(img: &DynamicImage) -> Pixels {
    if let DynamicImage::ImageLuma8(buf) = img {
        return Pixels::new(buf.width() as usize, buf.height() as usize, 1, buf.as_raw().clone());
    }
    let rgb = rgb(img);
    let data = rgb.data.chunks_exact(3).map(|p| ((p[0] as u32 * 19595 + p[1] as u32 * 38470 + p[2] as u32 * 7471 + 0x8000) >> 16) as u8).collect();
    Pixels::new(rgb.width, rgb.height, 1, data)
}

/// The window a resize weighs source pixels with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    /// Cubic convolution with a = -0.5 (Catmull-Rom).
    Bicubic,
    /// Sinc windowed by sinc, three lobes.
    Lanczos,
}

impl Filter {
    fn support(self) -> f64 {
        match self { Filter::Bicubic => 2.0, Filter::Lanczos => 3.0 }
    }
    fn weight(self, x: f64) -> f64 {
        match self {
            Filter::Bicubic => {
                const A: f64 = -0.5;
                let x = x.abs();
                if x < 1.0 { ((A + 2.0) * x - (A + 3.0)) * x * x + 1.0 } else if x < 2.0 { (((x - 5.0) * x + 8.0) * x - 4.0) * A } else { 0.0 }
            }
            Filter::Lanczos => {
                fn sinc(x: f64) -> f64 {
                    if x == 0.0 { 1.0 } else { let x = x * std::f64::consts::PI; x.sin() / x }
                }
                if (-3.0..3.0).contains(&x) { sinc(x) * sinc(x / 3.0) } else { 0.0 }
            }
        }
    }
}

/// Bits of fraction in the fixed-point weights.
const PRECISION: u32 = 32 - 8 - 2;

/// For each output position along one axis: where its window starts in the source and its weights.
struct Windows {
    size: usize,
    starts: Vec<usize>,
    lengths: Vec<usize>,
    weights: Vec<i32>,
}

impl Windows {
    fn new(in_size: usize, out_size: usize, filter: Filter) -> Self {
        let scale = in_size as f64 / out_size as f64;
        let filter_scale = scale.max(1.0);
        let support = filter.support() * filter_scale;
        let size = support.ceil() as usize * 2 + 1;
        let inverse_scale = 1.0 / filter_scale;
        let (mut starts, mut lengths, mut weights) = (Vec::with_capacity(out_size), Vec::with_capacity(out_size), vec![0i32; out_size * size]);
        let mut window = vec![0f64; size];
        for (xx, fixed) in weights.chunks_exact_mut(size).enumerate() {
            let center = (xx as f64 + 0.5) * scale;
            let start = ((center - support + 0.5) as i64).max(0) as usize;
            let end = ((center + support + 0.5) as i64).min(in_size as i64) as usize;
            let len = end.saturating_sub(start);
            let mut total = 0.0;
            for (x, w) in window[..len].iter_mut().enumerate() {
                *w = filter.weight((x as f64 + start as f64 - center + 0.5) * inverse_scale);
                total += *w;
            }
            for (w, f) in window[..len].iter().zip(fixed.iter_mut()) {
                let w = if total != 0.0 { w / total } else { *w };
                let scaled = w * (1u32 << PRECISION) as f64;
                *f = if w < 0.0 { (scaled - 0.5) as i32 } else { (scaled + 0.5) as i32 };
            }
            starts.push(start);
            lengths.push(len);
        }
        Windows { size, starts, lengths, weights }
    }
    fn at(&self, i: usize) -> (usize, &[i32]) { (self.starts[i], &self.weights[i * self.size..i * self.size + self.lengths[i]]) }
}

fn clip8(v: i32) -> u8 { (v >> PRECISION).clamp(0, 255) as u8 }

fn resize_horizontal(src: &Pixels, width: usize, filter: Filter) -> Pixels {
    let c = src.channels;
    let windows = Windows::new(src.width, width, filter);
    let mut data = Vec::with_capacity(width * src.height * c);
    for y in 0..src.height {
        let row = src.row(y);
        for xx in 0..width {
            let (start, weights) = windows.at(xx);
            for ch in 0..c {
                let mut sum = 1i32 << (PRECISION - 1);
                for (x, w) in weights.iter().enumerate() { sum += row[(start + x) * c + ch] as i32 * w; }
                data.push(clip8(sum));
            }
        }
    }
    Pixels::new(width, src.height, c, data)
}

fn resize_vertical(src: &Pixels, height: usize, filter: Filter) -> Pixels {
    let c = src.channels;
    let stride = src.width * c;
    let windows = Windows::new(src.height, height, filter);
    let mut data = Vec::with_capacity(stride * height);
    for yy in 0..height {
        let (start, weights) = windows.at(yy);
        for i in 0..stride {
            let mut sum = 1i32 << (PRECISION - 1);
            for (y, w) in weights.iter().enumerate() { sum += src.data[(start + y) * stride + i] as i32 * w; }
            data.push(clip8(sum));
        }
    }
    Pixels::new(src.width, height, c, data)
}

/// Resize to exactly `width` x `height`. When shrinking, every source pixel under the window counts,
/// so the result is smooth rather than sampled.
pub fn resize(src: &Pixels, width: usize, height: usize, filter: Filter) -> Pixels {
    assert!(width > 0 && height > 0 && src.width > 0 && src.height > 0, "cannot resize to or from nothing");
    let (shrink_x, shrink_y) = (src.width as i64 - width as i64, src.height as i64 - height as i64);
    // the axis that shrinks most goes first, as the second pass then has less to read
    let horizontal_first = !(shrink_y > 0 && shrink_y > shrink_x * 2);
    let horizontal = |p: &Pixels| if p.width != width { resize_horizontal(p, width, filter) } else { p.clone() };
    let vertical = |p: &Pixels| if p.height != height { resize_vertical(p, height, filter) } else { p.clone() };
    if horizontal_first { vertical(&horizontal(src)) } else { horizontal(&vertical(src)) }
}

/// One pass of a box blur along a line, with a box of `2 * radius + 1` whole pixels of weight `ww`
/// and one more pixel at each end of weight `fw` (both in 24-bit fixed point).
fn box_blur_line(line: &[u8], out: &mut [u8], radius: usize, ww: u32, fw: u32) {
    let last = line.len() - 1;
    let edge_a = (radius + 1).min(line.len());
    let edge_b = line.len().saturating_sub(radius + 1);
    let px = |i: usize| line[i] as u32;
    let mut acc = px(0) * (radius as u32 + 1);
    for x in 0..edge_a - 1 { acc += px(x); }
    acc += px(last) * (radius + 1 - edge_a) as u32;
    let mut step = |x: usize, leave: usize, enter: usize, far_left: usize, far_right: usize| {
        acc = acc.wrapping_add(px(enter)).wrapping_sub(px(leave));
        let bulk = acc.wrapping_mul(ww).wrapping_add((px(far_left) + px(far_right)).wrapping_mul(fw));
        out[x] = (bulk.wrapping_add(1 << 23) >> 24) as u8;
    };
    if edge_a <= edge_b {
        for x in 0..edge_a { step(x, 0, x + radius, 0, x + radius + 1); }
        for x in edge_a..edge_b { step(x, x - radius - 1, x + radius, x - radius - 1, x + radius + 1); }
        for x in edge_b..=last { step(x, x - radius - 1, last, x - radius - 1, last); }
    } else {
        for x in 0..edge_b { step(x, 0, x + radius, 0, x + radius + 1); }
        for x in edge_b..edge_a { step(x, 0, last, 0, last); }
        for x in edge_a..=last { step(x, x - radius - 1, last, x - radius - 1, last); }
    }
}

/// The box radius whose three passes approximate a Gaussian of this radius
/// (Gwosdek et al., "Theoretical foundations of Gaussian convolution by extended box filtering").
fn gaussian_box_radius(radius: f32, passes: u32) -> f32 {
    let sigma2 = radius * radius / passes as f32;
    let length = (12.0 * sigma2 as f64 + 1.0).sqrt() as f32;
    let whole = ((length as f64 - 1.0) / 2.0).floor() as f32;
    let fraction = (2.0 * whole + 1.0) * (whole * (whole + 1.0) - 3.0 * sigma2) / (6.0 * (sigma2 - (whole + 1.0) * (whole + 1.0)));
    whole + fraction
}

/// Gaussian blur of a greyscale image, as three box-blur passes along each axis.
pub fn gaussian_blur(src: &Pixels, radius: f32) -> Pixels {
    const PASSES: u32 = 3;
    assert_eq!(src.channels, 1, "blur works on greyscale");
    let box_radius = gaussian_box_radius(radius, PASSES);
    let whole = box_radius as usize;
    let ww = ((1u32 << 24) as f32 / (box_radius * 2.0 + 1.0)) as u32;
    let fw = ((1u32 << 24) - (whole as u32 * 2 + 1) * ww) / 2;
    let (w, h) = (src.width, src.height);
    let mut data = src.data.clone();
    if w == 0 || h == 0 || box_radius == 0.0 { return src.clone(); }
    let mut line = vec![0u8; w.max(h)];
    let mut out = vec![0u8; w.max(h)];
    for _ in 0..PASSES {
        for row in data.chunks_exact_mut(w) {
            box_blur_line(row, &mut out[..w], whole, ww, fw);
            row.copy_from_slice(&out[..w]);
        }
    }
    for _ in 0..PASSES {
        for x in 0..w {
            for y in 0..h { line[y] = data[y * w + x]; }
            box_blur_line(&line[..h], &mut out[..h], whole, ww, fw);
            for y in 0..h { data[y * w + x] = out[y]; }
        }
    }
    Pixels::new(w, h, 1, data)
}

/// Outlines of a greyscale image: each pixel times eight minus its eight neighbours, clamped to
/// 0..=255. The outermost pixels are left as they are.
pub fn find_edges(src: &Pixels) -> Pixels {
    assert_eq!(src.channels, 1, "edge finding works on greyscale");
    let (w, h) = (src.width, src.height);
    let mut data = src.data.clone();
    for y in 1..h.saturating_sub(1) {
        for x in 1..w.saturating_sub(1) {
            let at = |dx: usize, dy: usize| src.data[(y + dy - 1) * w + x + dx - 1] as i32;
            let around = at(0, 0) + at(1, 0) + at(2, 0) + at(0, 1) + at(2, 1) + at(0, 2) + at(1, 2) + at(2, 2);
            data[y * w + x] = (8 * at(1, 1) - around).clamp(0, 255) as u8;
        }
    }
    Pixels::new(w, h, 1, data)
}

/// Below this spread of tone a scan is an empty page or plain board.
pub const BLANK_BELOW: f64 = 9.0;

/// The spread of tone in an image: the standard deviation of its greys, measured on a 60x90 reduction.
pub fn blank_score(img: &DynamicImage) -> f64 {
    let small = resize(&grey(img), 60, 90, Filter::Bicubic);
    let n = small.data.len() as f64;
    let mean = small.data.iter().map(|&p| p as f64).sum::<f64>() / n;
    (small.data.iter().map(|&p| (p as f64 - mean).powi(2)).sum::<f64>() / n).sqrt()
}

/// True for a scan that is an empty page or plain board (or not an image at all): almost no variation in tone.
pub fn blank(data: &[u8]) -> bool { decode(data).map(|img| blank_score(&img) < BLANK_BELOW).unwrap_or(true) }

/// How much of a binding is covered by lettering or ornament, 0 to 1 in sixtieths rounded to two
/// decimals: the share of 15x15 blocks, away from the edges of a 120x180 reduction, with strong outlines.
pub fn detail(img: &DynamicImage) -> f64 {
    let edges = find_edges(&gaussian_blur(&resize(&grey(img), 120, 180, Filter::Bicubic), 1.0));
    let mut busy = 0u32;
    for by in 1..11 {
        for bx in 1..7 {
            let sum: u32 = (0..15).flat_map(|y| (0..15).map(move |x| (x, y))).map(|(x, y)| edges.data[(by * 15 + y) * 120 + bx * 15 + x] as u32).sum();
            if sum as f64 / 225.0 > 10.0 { busy += 1; }
        }
    }
    round2(busy as f64 / 60.0)
}

/// Round to two decimals, landing on the same float as the decimal text would parse to.
pub fn round2(v: f64) -> f64 { format!("{v:.2}").parse().unwrap_or(v) }

/// The size an image gets to fit inside a box without changing shape, or `None` if it already fits.
/// Of the two whole sizes on either side of the exact one, the one closer to the original shape is taken.
pub fn fit_within(width: u32, height: u32, box_width: u32, box_height: u32) -> Option<(u32, u32)> {
    if box_width >= width && box_height >= height { return None; }
    fn closest(number: f64, error: impl Fn(f64) -> f64) -> u32 {
        let (low, high) = (number.floor(), number.ceil());
        (if error(high) < error(low) { high } else { low }).max(1.0) as u32
    }
    let (bw, bh) = (box_width as f64, box_height as f64);
    let aspect = width as f64 / height as f64;
    if bw / bh >= aspect {
        Some((closest(bh * aspect, |n| (aspect - n / bh).abs()), box_height))
    } else {
        Some((box_width, closest(bw / aspect, |n| if n == 0.0 { 0.0 } else { (aspect - bw / n).abs() })))
    }
}

/// Encode RGB pixels as a baseline JPEG with 4:2:0 chroma and Huffman tables fitted to the image.
pub fn encode_jpeg(rgb: &Pixels, quality: u8) -> Result<Vec<u8>> {
    assert_eq!(rgb.channels, 3, "JPEG encoding takes RGB");
    let width = u16::try_from(rgb.width).map_err(|_| anyhow!("image too wide for JPEG"))?;
    let height = u16::try_from(rgb.height).map_err(|_| anyhow!("image too tall for JPEG"))?;
    let mut out = Vec::new();
    let mut encoder = jpeg_encoder::Encoder::new(&mut out, quality);
    encoder.set_sampling_factor(jpeg_encoder::SamplingFactor::F_2_2);
    encoder.set_optimized_huffman_tables(true);
    encoder.encode(&rgb.data, width, height, jpeg_encoder::ColorType::Rgb).map_err(|e| anyhow!("encoding JPEG: {e}"))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ramp(width: usize, height: usize) -> Pixels {
        Pixels::new(width, height, 1, (0..width * height).map(|i| ((i % width) * 255 / (width - 1)) as u8).collect())
    }

    #[test]
    fn resize_keeps_flat_colour_and_size() {
        let flat = Pixels::new(50, 40, 3, vec![200; 50 * 40 * 3]);
        for filter in [Filter::Bicubic, Filter::Lanczos] {
            let out = resize(&flat, 17, 23, filter);
            assert_eq!((out.width, out.height, out.channels), (17, 23, 3));
            assert!(out.data.iter().all(|&p| p == 200));
        }
        let same = resize(&ramp(8, 8), 8, 8, Filter::Bicubic);
        assert_eq!(same, ramp(8, 8));
    }

    #[test]
    fn resize_halves_a_ramp_smoothly() {
        let out = resize(&ramp(120, 4), 60, 2, Filter::Bicubic);
        assert!(out.data[..60].windows(2).all(|w| w[0] <= w[1]));
        assert!(out.data[0] <= 3 && out.data[59] >= 252);
    }

    #[test]
    fn gaussian_radius_one_is_a_quarter_pixel_box() {
        assert!((gaussian_box_radius(1.0, 3) - 0.25).abs() < 1e-6);
    }

    #[test]
    fn blur_and_edges() {
        let flat = Pixels::new(20, 30, 1, vec![77; 600]);
        assert_eq!(gaussian_blur(&flat, 1.0), flat);
        let mut spot = Pixels::new(9, 9, 1, vec![0; 81]);
        spot.data[40] = 255;
        let blurred = gaussian_blur(&spot, 1.0);
        assert!(blurred.data[40] < 255 && blurred.data[40] > blurred.data[41] && blurred.data[41] > 0);
        assert_eq!(blurred.data[41], blurred.data[39]);
        assert_eq!(blurred.data[41], blurred.data[31]);
        // a flat field has no edges away from the border; a lone bright pixel is one
        assert!(find_edges(&flat).data.iter().enumerate().all(|(i, &p)| p == if (1..19).contains(&(i % 20)) && (1..29).contains(&(i / 20)) { 0 } else { 77 }));
        assert_eq!(find_edges(&spot).data[40], 255);
    }

    #[test]
    fn plain_images_are_blank_and_without_detail() {
        let plain = DynamicImage::ImageLuma8(image::GrayImage::from_pixel(300, 450, image::Luma([180])));
        assert_eq!(blank_score(&plain), 0.0);
        assert_eq!(detail(&plain), 0.0);
        let checks = DynamicImage::ImageLuma8(image::GrayImage::from_fn(600, 900, |x, y| image::Luma([if (x / 20 + y / 20) % 2 == 0 { 20 } else { 230 }])));
        assert!(blank_score(&checks) > 50.0);
        assert_eq!(detail(&checks), 1.0);
        assert!(blank(b"not an image"));
    }

    #[test]
    fn rounding() {
        assert_eq!(round2(20.0 / 60.0), 0.33);
        assert_eq!(round2(19.0 / 60.0), 0.32);
        assert_eq!(round2(3.0 / 60.0), 0.05);
        assert_eq!(round2(1.0), 1.0);
    }

    #[test]
    fn boxes() {
        assert_eq!(fit_within(1000, 1500, 400, 300), Some((200, 300)));
        assert_eq!(fit_within(989, 1600, 400, 300), Some((185, 300)));
        assert_eq!(fit_within(1600, 900, 400, 300), Some((400, 225)));
        assert_eq!(fit_within(300, 200, 400, 300), None);
        assert_eq!(fit_within(5000, 3, 400, 300), Some((400, 1)));
    }

    #[test]
    fn truncated_jpegs_are_errors() {
        let rgb = Pixels::new(64, 48, 3, (0..64 * 48 * 3).map(|i| (i % 251) as u8).collect());
        let bytes = encode_jpeg(&rgb, 84).unwrap();
        assert!(decode(&bytes[..bytes.len() - 2]).is_err());
        assert!(decode(&bytes[..bytes.len() / 2]).is_err());
        assert!(decode(&[bytes.as_slice(), b"\0\0trailing"].concat()).is_ok());
    }

    #[test]
    fn jpeg_round_trip() {
        let rgb = Pixels::new(64, 48, 3, (0..64 * 48 * 3).map(|i| (i % 251) as u8).collect());
        let bytes = encode_jpeg(&rgb, 84).unwrap();
        let back = decode(&bytes).unwrap();
        assert_eq!((back.width(), back.height()), (64, 48));
        assert_eq!(format(&bytes), Some(image::ImageFormat::Jpeg));
    }
}
