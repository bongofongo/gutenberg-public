//! Test helper: setcover EPUB IMAGE WIDTH HEIGHT OUT
fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let ext = if a[2].ends_with(".png") { "png" } else { "jpg" };
    let out = library_core::epub::set_cover(&std::fs::read(&a[1])?, &std::fs::read(&a[2])?, ext, Some((a[3].parse()?, a[4].parse()?)))?;
    std::fs::write(&a[5], out)?;
    Ok(())
}
