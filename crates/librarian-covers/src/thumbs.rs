//! Small previews of every indexed image, for the gallery.
use crate::http::parallel;
use crate::imaging::{self, Filter};
use crate::store::{self, Pruning, Workspace};
use anyhow::{bail, Context, Result};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

/// Previews fit in a box this wide and high.
pub const BOX: (u32, u32) = (400, 300);
const JPEG_QUALITY: u8 = 74;

/// Where the preview of an image sits under `thumbs/`: the same path, always `.jpg`.
pub fn thumb_of(file: &str) -> String {
    let dot = file.rfind('.').filter(|&d| !file[d..].contains('/') && d > file.rfind('/').map_or(0, |s| s + 1));
    format!("{}.jpg", dot.map_or(file, |d| &file[..d]))
}

/// A preview of an image: a JPEG that fits in [`BOX`]. A smaller image is not enlarged.
pub fn thumbnail(data: &[u8]) -> Result<Vec<u8>> {
    let img = imaging::decode(data)?;
    let mut rgb = imaging::rgb(&img);
    if let Some((w, h)) = imaging::fit_within(img.width(), img.height(), BOX.0, BOX.1) {
        rgb = imaging::resize(&rgb, w as usize, h as usize, Filter::Lanczos);
    }
    imaging::encode_jpeg(&rgb, JPEG_QUALITY)
}

fn make(src: &Path, dst: &Path) -> Result<()> {
    let data = std::fs::read(src).with_context(|| format!("reading {}", src.display()))?;
    store::write_file(dst, &thumbnail(&data).with_context(|| src.display().to_string())?)
}

/// Make the previews that are missing and remove those of images no longer indexed. Existing previews are left alone.
pub fn run(ws: &Workspace, pruning: Pruning) -> Result<()> {
    let (img_dir, thumbs_dir) = (ws.img(), ws.thumbs());
    // preview -> the image it is made from
    let mut wanted: BTreeMap<String, String> = BTreeMap::new();
    for (_, records) in store::read_indexes(&ws.index)? {
        for r in records { wanted.entry(thumb_of(&r.file)).or_insert(r.file); }
    }
    if wanted.is_empty() { bail!("no covers are indexed in {}; refusing to treat every preview as unwanted", ws.index.display()); }
    let missing: Vec<(&String, &String)> = wanted.iter().filter(|(thumb, file)| !thumbs_dir.join(thumb).exists() && img_dir.join(file).exists()).collect();
    let mut made = missing.len();
    if !pruning.dry_run {
        let results = parallel(&missing, std::thread::available_parallelism().map_or(2, |n| n.get()), |(thumb, file)| make(&img_dir.join(file), &thumbs_dir.join(thumb)));
        for ((_, file), result) in missing.iter().zip(results) {
            if let Err(e) = result { made -= 1; eprintln!("no preview of {file}: {e:#}"); }
        }
    }
    let wanted: HashSet<String> = wanted.into_keys().collect();
    let gone = store::prune(&thumbs_dir, &store::files_under(&thumbs_dir)?, &wanted, "previews", pruning)?;
    if pruning.dry_run { println!("would make {made} thumbnails, remove {gone}"); } else { println!("made {made} thumbnails, removed {gone}"); }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::testing::sample_jpeg;

    #[test]
    fn previews_are_named_after_their_image() {
        assert_eq!(thumb_of("D/Dickens, Charles/Great Expectations/standard-ebooks.jpg"), "D/Dickens, Charles/Great Expectations/standard-ebooks.jpg");
        assert_eq!(thumb_of("W/Wells, H. G/Kipps/gutenberg.png"), "W/Wells, H. G/Kipps/gutenberg.jpg");
        assert_eq!(thumb_of("W/Wells, H. G/Kipps/archive-1-cover"), "W/Wells, H. G/Kipps/archive-1-cover.jpg");
        assert_eq!(thumb_of("W/Wells, H. G/.hidden"), "W/Wells, H. G/.hidden.jpg");
    }

    #[test]
    fn previews_fit_the_box() {
        let size = |data: &[u8]| { let i = imaging::decode(data).unwrap(); (i.width(), i.height()) };
        assert_eq!(size(&thumbnail(&sample_jpeg(1000, 1500, 0)).unwrap()), (200, 300));
        assert_eq!(size(&thumbnail(&sample_jpeg(1600, 900, 0)).unwrap()), (400, 225));
        assert_eq!(size(&thumbnail(&sample_jpeg(180, 240, 0)).unwrap()), (180, 240));
        assert!(thumbnail(b"junk").is_err());
    }
}
