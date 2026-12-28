# Look after the library

*For whoever maintains the repository. Works in a full clone, with Rust installed.*

```bash
cargo install --path crates/librarian
```

**Add or replace a book.** Find the right edition, add a line for it to a file in `curation/`, rebuild.

```bash
librarian pg title middlemarch
```

```bash
librarian rebuild
```

`rebuild` merges the selections, downloads what is new, checks every file, lays out `books/` and rewrites the catalog, indexes, collection pages and README.

**Add or change a collection.** Edit a `collections/*.jsonl` file: one collection per line, each book an id and a sentence on why it is there.

```bash
librarian lists check collections/04-genres.jsonl
```

```bash
librarian lists build
```

**Refresh the covers.** Each collector rewrites its own index under `covers/`; `publish` sends new images to the `covers` branch.

```bash
librarian covers archive
```

```bash
librarian covers thumbs && librarian covers publish
```

**Publish the zips.** Run the *Publish packs* workflow from the Actions tab, or:

```bash
librarian pack publish all
```

**Publish the public edition.** `editions/public.json` selects the books; this regenerates that repository from this one and pushes it. Never edit the edition itself.

```bash
librarian edition publish public
```

**Keep the documentation honest.** The command pages are generated from the programs:

```bash
librarian docs
```

Then commit and push. Every command and flag: [LIBRARIAN.md](../LIBRARIAN.md).
