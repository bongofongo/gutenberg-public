//! Ready-made zips from the repository's releases: one per collection, in three cover sets.
use crate::{say, Ctx};
use anyhow::{anyhow, bail, Context, Result};
use library_core::lists::Collections;
use library_core::mb;
use std::path::{Path, PathBuf};
use std::process::Command;

const AGENT: &str = "gutenberg-library";

fn http() -> ureq::Agent { ureq::AgentBuilder::new().try_proxy_from_env(true).user_agent(AGENT).build() }

fn save(resp: ureq::Response, out: &Path) -> Result<()> {
    let part = out.with_extension("zip.part");
    std::io::copy(&mut resp.into_reader(), &mut std::fs::File::create(&part)?)?;
    std::fs::rename(part, out)?;
    Ok(())
}

/// Download one release asset: with the GitHub CLI if it is installed and signed in (it handles a
/// private repository), else with a token from the environment, else as a public download.
fn fetch_asset(repo: &str, tag: &str, name: &str, dest: &Path) -> Result<PathBuf> {
    std::fs::create_dir_all(dest)?;
    let out = dest.join(name);
    let mut why = String::new();
    match Command::new("gh").args(["release", "download", tag, "-R", repo, "-p", name, "-D"]).arg(dest).arg("--clobber").output() {
        Ok(r) if r.status.success() => return Ok(out),
        Ok(r) => why = String::from_utf8_lossy(&r.stderr).lines().next().unwrap_or("").to_string(),
        Err(_) => {}
    }
    let token = std::env::var("GH_TOKEN").or_else(|_| std::env::var("GITHUB_TOKEN")).ok();
    let direct = || -> Result<()> {
        match &token {
            Some(t) => {
                let rel: serde_json::Value = serde_json::from_reader(http().get(&format!("https://api.github.com/repos/{repo}/releases/tags/{tag}")).set("Authorization", &format!("Bearer {t}")).call()?.into_reader())?;
                let url = rel["assets"].as_array().and_then(|a| a.iter().find(|x| x["name"] == name)).and_then(|x| x["url"].as_str())
                    .ok_or_else(|| anyhow!("the release has no file called {name}"))?.to_string();
                save(http().get(&url).set("Authorization", &format!("Bearer {t}")).set("Accept", "application/octet-stream").call()?, &out)
            }
            None => save(http().get(&format!("https://github.com/{repo}/releases/download/{tag}/{name}")).call()?, &out),
        }
    };
    direct().map(|_| out).map_err(|e| {
        let first = if why.is_empty() { e.to_string() } else { why.clone() };
        anyhow!("Could not download {name} from release {tag} ({}).\nIf the release does not exist yet, run the \"Publish packs\" workflow in the repository's Actions tab. \
                 For a private repository, install the GitHub CLI (gh) and sign in, or set GH_TOKEN.\n\
                 `library export NAME --to FILE.zip` builds the same zip from this clone.", first.lines().next().unwrap_or("").chars().take(160).collect::<String>())
    })
}

fn unzip(file: &Path, dest: &Path) -> Result<()> {
    let mut z = zip::ZipArchive::new(std::fs::File::open(file)?)?;
    for i in 0..z.len() {
        let mut f = z.by_index(i)?;
        let Some(rel) = f.enclosed_name() else { bail!("{} has an entry that would land outside the folder; not unpacked", file.display()) };
        let out = dest.join(rel);
        if f.is_dir() { std::fs::create_dir_all(&out)?; continue; }
        if let Some(d) = out.parent() { std::fs::create_dir_all(d)?; }
        std::io::copy(&mut f, &mut std::fs::File::create(&out)?)?;
    }
    Ok(())
}

pub fn run(ctx: &Ctx, a: &crate::DownloadArgs) -> Result<()> {
    let cols = Collections::load(&ctx.lib)?;
    let style = match a.covers {
        None => None,
        Some(s @ (library_core::covers::Style::Designed | library_core::covers::Style::Original)) => Some(s.name()),
        Some(s) => bail!("Ready-made zips come three ways: as Gutenberg published them (no --covers), --covers designed, or --covers original.\n\
                          For any other mix, or your own picks, use: library export NAME --to FILE.zip --covers {s}"),
    };
    let kind = match style { Some(s) => format!("collections-{s}"), None => "collections".to_string() };
    let packs: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(ctx.lib.path("packs.json")).context("packs.json is missing")?)?;
    let tag = packs[&kind]["tag"].as_str().map(String::from).unwrap_or(format!("{kind}-v1"));
    let repo = packs["repository"].as_str().unwrap_or_default();
    let dest = crate::export::expand(&a.to);
    for n in &a.names {
        let name = format!("{}{}.zip", cols.find(n)?.slug, style.map(|s| format!("-{s}")).unwrap_or_default());
        let size = packs[&kind]["assets"][&name]["bytes"].as_u64();
        say!("Downloading {name}{}...", size.map(|b| format!(" ({})", mb(b))).unwrap_or_default());
        let f = fetch_asset(repo, &tag, &name, &dest)?;
        if a.unzip {
            unzip(&f, &dest)?;
            std::fs::remove_file(&f)?;
            say!("  unpacked into {}", dest.join(name.trim_end_matches(".zip")).display());
        } else {
            say!("  saved {}", f.display());
        }
    }
    Ok(())
}
