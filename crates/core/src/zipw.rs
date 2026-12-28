//! Reproducible zip files: stored (EPUBs are already compressed), fixed timestamp, sorted names.
//! The same members always give the same bytes.
use crate::Result;
use std::io::{Seek, Write};
use zip::write::SimpleFileOptions;

/// The timestamp every member carries.
pub fn stamp() -> zip::DateTime { zip::DateTime::from_date_and_time(2026, 1, 1, 0, 0, 0).unwrap() }

pub fn stored() -> SimpleFileOptions {
    SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored).last_modified_time(stamp()).unix_permissions(0o644)
}

pub struct Writer<W: Write + Seek> {
    z: zip::ZipWriter<W>,
}
impl<W: Write + Seek> Writer<W> {
    pub fn new(w: W) -> Self { Writer { z: zip::ZipWriter::new(w) } }
    /// Add one member. Call in sorted name order for a reproducible file.
    pub fn add(&mut self, name: &str, data: &[u8]) -> Result<()> {
        let opts = if data.len() as u64 >= u32::MAX as u64 { stored().large_file(true) } else { stored() };
        self.z.start_file(name, opts)?;
        self.z.write_all(data)?;
        Ok(())
    }
    pub fn finish(self) -> Result<W> { Ok(self.z.finish()?) }
}
