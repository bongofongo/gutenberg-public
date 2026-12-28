//! The cover tooling of the gutenberg-library.
//!
//! Every book already carries one cover inside its EPUB. These commands gather alternatives from
//! free sources so that a reader can choose: the result is an index in `covers/*.jsonl` (kept in
//! git, one [`library_core::covers::CoverRecord`] per line) and the image files under
//! `data/covers/img/` (kept out of git and published on the `covers` branch).
//!
//! * [`gutenberg`]        the covers already inside the EPUBs
//! * [`standard_ebooks`]  Standard Ebooks covers, rendered from their SVG sources by [`svg`]
//! * [`wikimedia`]        images Wikidata links to the work
//! * [`archive`]          bindings and title pages of early editions on the Internet Archive
//! * [`thumbs`]           previews of everything
//! * [`readme`]           `covers/README.md`
//! * [`publish`]          mirroring the images into the covers branch
//!
//! [`store`] is where files and indexes are written, [`imaging`] the pixel work, [`http`] the
//! network, [`text`] the normal form titles are matched in.
pub mod archive;
pub mod gutenberg;
pub mod http;
pub mod imaging;
pub mod publish;
pub mod readme;
pub mod standard_ebooks;
pub mod store;
pub mod svg;
pub mod text;
pub mod thumbs;
pub mod wikimedia;

use anyhow::Result;
use library_core::Library;
use std::path::PathBuf;
use std::time::Duration;

/// Where a command works. Both default to the library's own folders.
#[derive(clap::Args, Debug, Clone, Default)]
pub struct Dirs {
    /// Working folder with img/, thumbs/ and the harvest caches [default: <library>/data/covers]
    #[arg(long, value_name = "DIR")]
    pub work: Option<PathBuf>,
    /// Folder the <source>.jsonl indexes and README.md are written to [default: <library>/covers]
    #[arg(long, value_name = "DIR")]
    pub index: Option<PathBuf>,
}

/// How a collector reaches its source.
#[derive(clap::Args, Debug, Clone, Default)]
pub struct Network {
    /// Do not use the network: work from what is already in the working folder
    #[arg(long)]
    pub offline: bool,
}

/// What may be deleted.
#[derive(clap::Args, Debug, Clone, Default)]
pub struct Removal {
    /// Change nothing; say what would be written and removed (implies no network)
    #[arg(long)]
    pub dry_run: bool,
    /// Remove files even when more than a quarter of them would go
    #[arg(long)]
    pub force: bool,
}

impl From<&Removal> for store::Pruning {
    fn from(r: &Removal) -> Self { store::Pruning { dry_run: r.dry_run, force: r.force } }
}

/// Collect, index, preview and publish candidate covers.
#[derive(clap::Subcommand, Debug, Clone)]
pub enum Cmd {
    /// Index the covers already inside the EPUBs, where they are real scans
    ///
    /// Writes gutenberg.jsonl. Project Gutenberg's generated placeholder covers are left out.
    /// A book is examined once per version of its EPUB; unchanged books keep their line.
    Gutenberg {
        #[command(flatten)]
        dirs: Dirs,
        /// Examine every EPUB again, also those that have not changed
        #[arg(long)]
        rescan: bool,
    },
    /// Collect Standard Ebooks covers, rendered from its public GitHub repositories
    ///
    /// Writes standard-ebooks.jsonl. Editions are matched to our books by their Project Gutenberg
    /// source or by title and author; each cover's SVG source is fetched once and rendered to a
    /// 1000x1500 JPEG.
    StandardEbooks {
        #[command(flatten)]
        dirs: Dirs,
        #[command(flatten)]
        network: Network,
    },
    /// Collect the images Wikidata links to a work, where Commons marks them public domain
    ///
    /// Writes wikimedia.jsonl, with up to three images per book.
    Wikimedia {
        #[command(flatten)]
        dirs: Dirs,
        #[command(flatten)]
        network: Network,
    },
    /// Collect bindings and title pages of pre-1931 editions scanned by the Internet Archive
    ///
    /// Writes internet-archive.jsonl and removes stored scans that are no longer in it. Only a
    /// library's own scan of its copy is used. Covers books in a collection or in tier 1 unless
    /// --all is given. Answers are cached, so a run only asks for what it does not know yet.
    Archive {
        #[command(flatten)]
        dirs: Dirs,
        /// Every book in the catalog, not only those in a collection or in tier 1
        #[arg(long)]
        all: bool,
        #[command(flatten)]
        network: Network,
        #[command(flatten)]
        removal: Removal,
    },
    /// Make the small previews that are missing, and remove those of images no longer indexed
    ///
    /// Previews fit in 400x300 and sit under thumbs/ in the working folder. Existing ones are left alone.
    Thumbs {
        #[command(flatten)]
        dirs: Dirs,
        #[command(flatten)]
        removal: Removal,
    },
    /// Rewrite README.md beside the indexes with current counts
    Readme {
        #[command(flatten)]
        dirs: Dirs,
    },
    /// Mirror the images into the covers branch, commit in batches and push
    ///
    /// Copies img/ (without the covers already inside the EPUBs) and thumbs/ from the working
    /// folder into a checkout of the orphan `covers` branch, and removes what is no longer there.
    /// Author initials are committed in groups and every commit is pushed on its own, with
    /// retries, so no push is very large. Run it again to continue after an interruption.
    Publish {
        #[command(flatten)]
        dirs: Dirs,
        /// Commit message; each batch adds its initials to the first line
        #[arg(short, long, default_value = "Update cover images")]
        message: String,
        /// Checkout of the covers branch, created when missing [default: <library>/../covers-branch]
        #[arg(long, value_name = "DIR")]
        checkout: Option<PathBuf>,
        /// Repository to push to (URL or path) [default: the checkout's origin, else the library's]
        #[arg(long, value_name = "URL")]
        remote: Option<String>,
        /// Commit, but do not push
        #[arg(long)]
        no_push: bool,
        /// Commit initials together until their new files reach about this many megabytes
        #[arg(long, value_name = "MB", default_value_t = 150)]
        batch_mb: u64,
        /// How many times each push is tried
        #[arg(long, value_name = "N", default_value_t = 5)]
        tries: u32,
        /// Seconds to wait after a failed push; doubled, tripled... on later attempts
        #[arg(long, value_name = "SECONDS", default_value_t = 30)]
        retry_wait: u64,
        #[command(flatten)]
        removal: Removal,
    },
}

/// The network for a run, or its absence.
enum Net {
    Web(http::Web),
    Offline(http::Offline),
}

impl Net {
    fn new(network: &Network, dry_run: bool) -> Self {
        if network.offline || dry_run { Net::Offline(http::Offline::default()) } else { Net::Web(http::Web::new()) }
    }
    fn fetch(&self) -> &dyn http::Fetch {
        match self { Net::Web(web) => web, Net::Offline(offline) => offline }
    }
    /// After an offline run, say whether the network would have been used.
    fn report(&self) {
        if let Net::Offline(offline) = self {
            if offline.refused() > 0 { println!("offline: {} requests were not made; run without --offline to fetch what is missing", offline.refused()); }
        }
    }
}

/// Run one cover command against a library.
pub fn run(cmd: Cmd, lib: &Library) -> Result<()> {
    let workspace = |dirs: Dirs| store::Workspace::new(lib, dirs.work, dirs.index);
    match cmd {
        Cmd::Gutenberg { dirs, rescan } => gutenberg::run(&workspace(dirs), rescan),
        Cmd::StandardEbooks { dirs, network } => {
            let net = Net::new(&network, false);
            standard_ebooks::run(&workspace(dirs), net.fetch()).inspect(|_| net.report())
        }
        Cmd::Wikimedia { dirs, network } => {
            let net = Net::new(&network, false);
            wikimedia::run(&workspace(dirs), net.fetch()).inspect(|_| net.report())
        }
        Cmd::Archive { dirs, all, network, removal } => {
            let net = Net::new(&network, removal.dry_run);
            archive::run(&workspace(dirs), net.fetch(), archive::Options { everything: all, pruning: (&removal).into() }).inspect(|_| net.report())
        }
        Cmd::Thumbs { dirs, removal } => thumbs::run(&workspace(dirs), (&removal).into()),
        Cmd::Readme { dirs } => readme::run(&workspace(dirs)),
        Cmd::Publish { dirs, message, checkout, remote, no_push, batch_mb, tries, retry_wait, removal } => {
            let checkout = checkout.unwrap_or_else(|| lib.root.parent().unwrap_or(&lib.root).join("covers-branch"));
            publish::run(&workspace(dirs), &publish::Options {
                message, checkout, remote, push: !no_push, batch_bytes: batch_mb * 1_000_000, tries,
                retry_wait: Duration::from_secs(retry_wait), dry_run: removal.dry_run, force: removal.force,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[derive(Parser)]
    struct Cli {
        #[command(subcommand)]
        cmd: Cmd,
    }

    #[test]
    fn the_command_line_is_well_formed() {
        use clap::CommandFactory;
        Cli::command().debug_assert();
        let cli = Cli::parse_from(["covers", "archive", "--all", "--offline", "--work", "/tmp/w", "--dry-run"]);
        assert!(matches!(cli.cmd, Cmd::Archive { all: true, network: Network { offline: true }, removal: Removal { dry_run: true, force: false }, .. }));
        let cli = Cli::parse_from(["covers", "publish", "-m", "Add", "--checkout", "/tmp/c", "--remote", "/tmp/r.git", "--no-push"]);
        assert!(matches!(cli.cmd, Cmd::Publish { no_push: true, batch_mb: 150, tries: 5, .. }));
        assert!(Cli::try_parse_from(["covers", "standard-ebooks", "--index", "/tmp/i"]).is_ok());
    }
}
