//! Runs the program itself on a tiny library made for the test: `setup`, and a collection name with a filter.
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A folder of its own for each test, removed afterwards.
struct Dir(PathBuf);
impl Dir {
    fn new(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("library-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Dir(d.canonicalize().unwrap())
    }
}
impl Drop for Dir { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }

fn git(dir: &Path, args: &[&str]) {
    let o = Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false"]).args(args).output().unwrap();
    assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
}

/// Four books: 1 and 2 by Ann (tier 1 and 3), 3 by Bob (tier 1), 4 by Cy (tier 1, in no collection).
fn library(at: &Path) {
    let books: Vec<_> = [(1, "Ann", 1), (2, "Ann", 3), (3, "Bob", 1), (4, "Cy", 1)].iter().map(|(id, author, tier)| {
        let path = format!("books/{}/{author}/Book {id}.epub", &author[..1]);
        std::fs::create_dir_all(at.join(&path).parent().unwrap()).unwrap();
        std::fs::write(at.join(&path), format!("book {id}")).unwrap();
        serde_json::json!({"id": id, "title": format!("Book {id}"), "author": author, "author_sort": author, "author_dates": null, "year": 1800 + id, "form": "novel",
            "tradition": "British", "period": "", "tier": tier, "volume": null, "note": "", "language": "en", "path": path, "bytes": 6, "sha256": "", "illustrated_build": false,
            "epub_version": 3, "source_url": "", "gutenberg_page": "", "gutenberg_title": "", "public_domain_life_plus_70": *id != 2, "fetched": null})
    }).collect();
    std::fs::write(at.join("catalog.json"), serde_json::json!({"_comment": "", "count": books.len(), "books": books}).to_string()).unwrap();
    std::fs::write(at.join("packs.json"), r#"{"repository": "owner/name"}"#).unwrap();
    std::fs::create_dir_all(at.join("collections")).unwrap();
    std::fs::write(at.join("collections/01.jsonl"), concat!(
        r#"{"slug":"ann","group":"G","title":"Ann","description":"","books":[[1,""],[2,""]]}"#, "\n",
        r#"{"slug":"bob","group":"G","title":"Bob","description":"","books":[[3,""]]}"#, "\n")).unwrap();
    git(at, &["init", "-q", "-b", "main"]);
    git(at, &["add", "-A"]);
    git(at, &["commit", "-q", "-m", "a library"]);
}

struct Run { program: PathBuf, config: PathBuf, cwd: PathBuf }
impl Run {
    /// The program looks for a library in the folders above itself, so it is run from a copy outside
    /// this repository: a test must never act on the real library.
    fn new(d: &Dir) -> Run {
        let built = Path::new(env!("CARGO_BIN_EXE_library"));
        let run = Run { program: d.0.join(built.file_name().unwrap()), config: d.0.join("config"), cwd: d.0.join("elsewhere") };
        std::fs::copy(built, &run.program).unwrap();
        std::fs::create_dir_all(&run.cwd).unwrap();
        assert!(!run.raw(&["status"]).status.success(), "found a library before the test made one");
        run
    }
    fn raw(&self, args: &[&str]) -> Output {
        Command::new(&self.program).args(args).current_dir(&self.cwd).env("XDG_CONFIG_HOME", &self.config).env_remove("GUTENBERG_LIBRARY").output().unwrap()
    }
    fn ok(&self, args: &[&str]) -> String {
        let o = self.raw(args);
        assert!(o.status.success(), "library {args:?}: {}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    }
    /// The numbers of the books a selection gives.
    fn paths(&self, args: &[&str]) -> Vec<u32> {
        self.ok(&[&["paths"], args].concat()).lines().map(|l| l.rsplit("Book ").next().unwrap().trim_end_matches(".epub").parse().unwrap()).collect()
    }
}
fn books_in(dir: &Path) -> usize {
    std::fs::read_dir(dir).map(|rd| rd.flatten().map(|e| e.path()).map(|p| if p.is_dir() { books_in(&p) } else { p.extension().is_some_and(|x| x == "epub") as usize }).sum()).unwrap_or(0)
}

/// Sets up a small clone and returns a runner that finds it from an unrelated folder.
fn small_clone(d: &Dir) -> (Run, PathBuf) {
    let source = d.0.join("source");
    std::fs::create_dir_all(&source).unwrap();
    library(&source);
    let run = Run::new(d);
    let clone = d.0.join("clone");
    run.ok(&["setup", source.to_str().unwrap(), clone.to_str().unwrap()]);
    (run, clone)
}

#[test]
fn setup_makes_a_small_clone_and_remembers_it() {
    let d = Dir::new("setup");
    let (run, clone) = small_clone(&d);
    assert_eq!(books_in(&clone.join("books")), 0);
    assert_eq!(run.ok(&["list", "--slugs"]), "ann\nbob\n");
    let source = d.0.join("source");
    let (source, clone) = (source.to_str().unwrap(), clone.to_str().unwrap());
    assert!(run.ok(&["setup", source, clone]).contains("already a copy"));
    let busy = run.raw(&["setup", source, run.config.to_str().unwrap()]);
    assert_eq!(busy.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&busy.stderr).contains("not empty"));
}

#[test]
fn setup_full_brings_the_books_and_names_the_folder() {
    let d = Dir::new("setup-full");
    let source = d.0.join("source");
    std::fs::create_dir_all(&source).unwrap();
    library(&source);
    let run = Run::new(&d);
    run.ok(&["setup", source.to_str().unwrap(), "--full"]);
    assert_eq!(books_in(&run.cwd.join("source/books")), 4);
}

#[test]
fn a_filter_narrows_what_is_listed() {
    let d = Dir::new("narrow");
    let (run, _) = small_clone(&d);
    assert_eq!(run.paths(&["ann"]), [1, 2]);
    assert_eq!(run.paths(&["ann", "--tier", "1"]), [1]);
    assert_eq!(run.paths(&["ann", "bob", "--tier", "1"]), [1, 3]);
    assert_eq!(run.paths(&["ann", "--worldwide"]), [1]);
    assert_eq!(run.paths(&["ann", "--author", "bob"]), [0u32; 0]);
    assert_eq!(run.paths(&["--tier", "1"]), [1, 3, 4]);
    let shown: serde_json::Value = serde_json::from_str(&run.ok(&["--json", "show", "ann", "--tier", "1"])).unwrap();
    assert_eq!((shown[0]["selection"].as_str(), shown[0]["title"].as_str(), shown[0]["books"].as_array().unwrap().len()), (Some("ann --tier 1"), Some("Ann"), 1));
}

#[test]
fn a_filter_narrows_what_is_got_dropped_and_exported() {
    let d = Dir::new("get");
    let (run, clone) = small_clone(&d);
    run.ok(&["get", "ann", "--tier", "1"]);
    assert_eq!(books_in(&clone.join("books")), 1);
    assert!(run.ok(&["status"]).contains("ann --tier 1"));
    run.ok(&["get", "bob"]);
    assert_eq!(books_in(&clone.join("books")), 2);
    run.ok(&["drop", "ann", "--tier", "1"]);
    assert_eq!(books_in(&clone.join("books")), 1);
    assert!(clone.join("books/B/Bob/Book 3.epub").is_file());

    let out = d.0.join("reader");
    run.ok(&["export", "ann", "--worldwide", "--to", out.to_str().unwrap()]);
    assert_eq!(books_in(&out), 1);
    // the folder remembers the narrowed selection
    assert!(run.ok(&["sync"]).contains("0 books"));
    assert_eq!(books_in(&out), 1);
}

/// The numbers of the books in an exported folder, in order.
fn exported(dir: &Path) -> Vec<u32> {
    let mut v = Vec::new();
    for p in std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
        if p.is_dir() { v.extend(exported(&p)); }
        else if p.extension().is_some_and(|x| x == "epub") { v.push(p.file_stem().unwrap().to_str().unwrap().rsplit("Book ").next().unwrap().parse().unwrap()); }
    }
    v.sort();
    v
}

#[test]
fn export_leaves_out_the_collections_given_with_except() {
    let d = Dir::new("except");
    let (run, _) = small_clone(&d);
    let to = |name: &str| d.0.join(name).to_str().unwrap().to_string();
    let export = |name: &str, args: &[&str]| {
        let said = run.ok(&[&["export", "--to", &to(name)], args].concat());
        (exported(&d.0.join(name)), said)
    };
    run.ok(&["my", "add", "mixed", "1", "3"]);

    let (got, said) = export("one", &["ann", "--except", "mixed"]);
    assert_eq!(got, [2]);
    assert!(said.contains("Left out 1 book that is in"), "{said}");
    assert_eq!(export("names", &["ann", "bob", "--except", "mixed"]).0, [2]);
    assert_eq!(export("filter", &["--tier", "1", "--except", "ann"]).0, [3, 4]);
    assert_eq!(export("commas", &["--tier", "1", "--except", "ann,bob"]).0, [4]);
    assert_eq!(export("repeated", &["--tier", "1", "--except", "ann", "--except", "bo"]).0, [4]);   // part of a name will do
    let (got, said) = export("nothing-shared", &["ann", "--except", "bob"]);
    assert_eq!(got, [1, 2]);
    assert!(!said.contains("Left out"), "{said}");

    let json: serde_json::Value = serde_json::from_str(&run.ok(&["--json", "export", "ann", "--except", "mixed", "--to", &to("none"), "--dry-run"])).unwrap();
    assert_eq!((json["written"].as_u64(), json["left_out"].as_u64()), (Some(1), Some(1)));
    assert!(!d.0.join("none").exists());

    for bad in [&["export", "ann", "--except", "nowhere", "--to", &to("none")][..], &["export", "--except", "ann", "--to", &to("none")], &["get", "ann", "--except", "bob"]] {
        assert!(!run.raw(bad).status.success(), "{bad:?}");
    }
    assert!(!d.0.join("none").exists());
}

#[test]
fn sync_keeps_leaving_out_what_except_named() {
    let d = Dir::new("except-sync");
    let (run, _) = small_clone(&d);
    let (out, to) = (d.0.join("reader"), d.0.join("reader").to_str().unwrap().to_string());
    run.ok(&["my", "add", "mixed", "1", "3"]);
    run.ok(&["export", "ann", "--except", "mixed", "--to", &to]);
    assert!(run.ok(&["sync"]).contains("[ann --except mixed]"));
    assert_eq!(exported(&out), [2]);
    // it follows the list as the list changes
    run.ok(&["my", "remove", "mixed", "1"]);
    run.ok(&["sync"]);
    assert_eq!(exported(&out), [1, 2]);
    run.ok(&["my", "add", "mixed", "2"]);
    run.ok(&["sync"]);
    assert_eq!(exported(&out), [1]);

    // asking for the other collection too brings its books in, and sync leaves them there
    run.ok(&["export", "mixed", "--to", &to]);
    run.ok(&["sync"]);
    assert_eq!(exported(&out), [1, 2, 3]);

    // --except alone removes nothing from a folder that has the books; with --prune it does
    run.ok(&["export", "ann", "--except", "mixed", "--to", &to]);
    assert_eq!(exported(&out), [1, 2, 3]);
    run.ok(&["export", "ann", "--except", "mixed", "--to", &to, "--prune"]);
    assert_eq!(exported(&out), [1]);

    // the list is gone: say so and leave the folder as it is
    run.ok(&["my", "delete", "mixed"]);
    assert!(run.ok(&["sync"]).contains("no collection called mixed"));
    assert_eq!(exported(&out), [1]);
}
