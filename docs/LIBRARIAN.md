# Command reference: librarian

Every command and flag of `librarian`, the program for whoever looks after the repository. This page is generated from the program itself (`librarian docs`). Readers want [COMMANDS.md](COMMANDS.md).

Run it from a full clone with `cargo run --release -p librarian -- COMMAND`, or install it with `cargo install --path crates/librarian`.

| To… | Do this |
|---|---|
| add or replace a book | add a line to a file in `curation/` (`librarian pg` searches Project Gutenberg's catalog for the right edition), then `librarian rebuild` |
| add or change a collection | edit a `collections/*.jsonl` file, `librarian lists check FILE`, then `librarian lists build` |
| refresh the covers | `librarian covers gutenberg`, `standard-ebooks`, `archive`, then `thumbs`, `readme` and `publish` |
| publish the zips | `librarian pack publish all`, or run the *Publish packs* workflow |
| publish the public edition | `librarian edition publish public` |
| refresh these pages | `librarian docs` |

Working files that are not part of the library live in `data/` and `downloads/`, which git ignores.

| Command | What it does |
|---|---|
| [`librarian index`](#librarian-index) | Index Project Gutenberg's catalog feed (rdf-files.tar.bz2) into data/pg.db |
| [`librarian pg author`](#librarian-pg-author) | Books whose author field contains the text, e.g. "Dickens, Charles" |
| [`librarian pg title`](#librarian-pg-title) | Books whose title contains all the words |
| [`librarian pg any`](#librarian-pg-any) | Books whose title, authors, subjects, bookshelves or contributors contain all the words |
| [`librarian pg id`](#librarian-pg-id) | The full record of one or more ebooks |
| [`librarian pg check`](#librarian-pg-check) | Validate a selection file such as curation/dickens.jsonl |
| [`librarian merge`](#librarian-merge) | Combine curation/*.jsonl into data/merged.json, applying curation/fixups.json, and report conflicts |
| [`librarian download`](#librarian-download) | Download the selected EPUBs into downloads/ (resumable; safe to re-run) |
| [`librarian verify`](#librarian-verify) | Check that every downloaded EPUB opens, has real text and is in English |
| [`librarian build`](#librarian-build) | Lay out books/ and write catalog.json, catalog.csv, INDEX.md and indexes/ |
| [`librarian readme`](#librarian-readme) | Write README.md from catalog.json |
| [`librarian lists check`](#librarian-lists-check) | Validate a collections file and print its lists for proofreading |
| [`librarian lists build`](#librarian-lists-build) | Write collections/README.md, collections/collections.json and one page per list |
| [`librarian rebuild`](#librarian-rebuild) | Run the whole pipeline after editing curation/: merge, download, verify, build, lists build, readme |
| [`librarian covers gutenberg`](#librarian-covers-gutenberg) | Index the covers already inside the EPUBs, where they are real scans |
| [`librarian covers standard-ebooks`](#librarian-covers-standard-ebooks) | Collect Standard Ebooks covers, rendered from its public GitHub repositories |
| [`librarian covers wikimedia`](#librarian-covers-wikimedia) | Collect the images Wikidata links to a work, where Commons marks them public domain |
| [`librarian covers archive`](#librarian-covers-archive) | Collect bindings and title pages of pre-1931 editions scanned by the Internet Archive |
| [`librarian covers thumbs`](#librarian-covers-thumbs) | Make the small previews that are missing, and remove those of images no longer indexed |
| [`librarian covers readme`](#librarian-covers-readme) | Rewrite README.md beside the indexes with current counts |
| [`librarian covers publish`](#librarian-covers-publish) | Mirror the images into the covers branch, commit in batches and push |
| [`librarian pack build`](#librarian-pack-build) | Build the zips into data/dist/KIND/ and record their sizes and checksums in packs.json |
| [`librarian pack publish`](#librarian-pack-publish) | Create or update the release of each kind: upload what is new or changed, remove what is gone |
| [`librarian edition list`](#librarian-edition-list) | The editions defined in editions/, and what each would hold |
| [`librarian edition build`](#librarian-edition-build) | Generate an edition into a folder without pushing anything |
| [`librarian edition publish`](#librarian-edition-publish) | Build an edition and push it to its repository: branch main, and branch covers for the images |
| [`librarian docs`](#librarian-docs) | Rewrite docs/COMMANDS.md and docs/LIBRARIAN.md from the programs themselves |

## Options that work everywhere

| Argument | Meaning |
|---|---|
| `--repo PATH` | The copy of the library to work in [default: the one you are in] |


## `librarian index`

Index Project Gutenberg's catalog feed (rdf-files.tar.bz2) into data/pg.db

Download the feed once with: curl -o data/rdf-files.tar.bz2 https://www.gutenberg.org/cache/epub/feeds/rdf-files.tar.bz2

```
librarian index [OPTIONS] [SOURCE]
```

| Argument | Meaning |
|---|---|
| `SOURCE` | The feed archive [default: data/rdf-files.tar.bz2] |
| `--db FILE` | The index to write [default: data/pg.db] |


## `librarian pg author`

Books whose author field contains the text, e.g. "Dickens, Charles"

```
librarian pg author <NAME>
```

| Argument | Meaning |
|---|---|
| `NAME` |  |


## `librarian pg title`

Books whose title contains all the words

```
librarian pg title <WORDS>...
```

| Argument | Meaning |
|---|---|
| `WORDS...` |  |


## `librarian pg any`

Books whose title, authors, subjects, bookshelves or contributors contain all the words

```
librarian pg any <WORDS>...
```

| Argument | Meaning |
|---|---|
| `WORDS...` |  |


## `librarian pg id`

The full record of one or more ebooks

```
librarian pg id <IDS>...
```

| Argument | Meaning |
|---|---|
| `IDS...` |  |


## `librarian pg check`

Validate a selection file such as curation/dickens.jsonl

```
librarian pg check <FILE>
```

| Argument | Meaning |
|---|---|
| `FILE` |  |


## `librarian merge`

Combine curation/*.jsonl into data/merged.json, applying curation/fixups.json, and report conflicts

```
librarian merge [OPTIONS]
```

| Argument | Meaning |
|---|---|
| `--all` | Merge every selection file, not only the domains listed in data/done.txt |


## `librarian download`

Download the selected EPUBs into downloads/ (resumable; safe to re-run)

Small files come from the pglaf.org mirror, larger ones from www.gutenberg.org, two at a time with a pause between requests.

```
librarian download [IDS]...
```

| Argument | Meaning |
|---|---|
| `IDS...` | Project Gutenberg ids to fetch [default: every book in data/merged.json] |


## `librarian verify`

Check that every downloaded EPUB opens, has real text and is in English

Findings are kept in data/verify.json; only new or changed files are read again.

```
librarian verify
```


## `librarian build`

Lay out books/ and write catalog.json, catalog.csv, INDEX.md and indexes/

Books already in books/ and catalog.json are kept when downloads/ has no newer copy, so this is safe in a fresh clone after adding a few lines to curation/.

```
librarian build [OPTIONS]
```

| Argument | Meaning |
|---|---|
| `--out DIR` | Build the library in this folder [default: the repository] |


## `librarian readme`

Write README.md from catalog.json

```
librarian readme [OPTIONS]
```

| Argument | Meaning |
|---|---|
| `--out DIR` | The folder holding catalog.json, where README.md is written [default: the repository] |


## `librarian lists check`

Validate a collections file and print its lists for proofreading

```
librarian lists check <FILE>
```

| Argument | Meaning |
|---|---|
| `FILE` | A file such as collections/04-genres.jsonl |


## `librarian lists build`

Write collections/README.md, collections/collections.json and one page per list

```
librarian lists build
```


## `librarian rebuild`

Run the whole pipeline after editing curation/: merge, download, verify, build, lists build, readme

```
librarian rebuild
```


## `librarian covers gutenberg`

Index the covers already inside the EPUBs, where they are real scans

Writes gutenberg.jsonl. Project Gutenberg's generated placeholder covers are left out. A book is examined once per version of its EPUB; unchanged books keep their line.

```
librarian covers gutenberg [OPTIONS]
```

| Argument | Meaning |
|---|---|
| `--work DIR` | Working folder with img/, thumbs/ and the harvest caches [default: <library>/data/covers] |
| `--index DIR` | Folder the <source>.jsonl indexes and README.md are written to [default: <library>/covers] |
| `--rescan` | Examine every EPUB again, also those that have not changed |


## `librarian covers standard-ebooks`

Collect Standard Ebooks covers, rendered from its public GitHub repositories

Writes standard-ebooks.jsonl. Editions are matched to our books by their Project Gutenberg source or by title and author; each cover's SVG source is fetched once and rendered to a 1000x1500 JPEG.

```
librarian covers standard-ebooks [OPTIONS]
```

| Argument | Meaning |
|---|---|
| `--work DIR` | Working folder with img/, thumbs/ and the harvest caches [default: <library>/data/covers] |
| `--index DIR` | Folder the <source>.jsonl indexes and README.md are written to [default: <library>/covers] |
| `--offline` | Do not use the network: work from what is already in the working folder |


## `librarian covers wikimedia`

Collect the images Wikidata links to a work, where Commons marks them public domain

Writes wikimedia.jsonl, with up to three images per book.

```
librarian covers wikimedia [OPTIONS]
```

| Argument | Meaning |
|---|---|
| `--work DIR` | Working folder with img/, thumbs/ and the harvest caches [default: <library>/data/covers] |
| `--index DIR` | Folder the <source>.jsonl indexes and README.md are written to [default: <library>/covers] |
| `--offline` | Do not use the network: work from what is already in the working folder |


## `librarian covers archive`

Collect bindings and title pages of pre-1931 editions scanned by the Internet Archive

Writes internet-archive.jsonl and removes stored scans that are no longer in it. Only a library's own scan of its copy is used. Covers books in a collection or in tier 1 unless --all is given. Answers are cached, so a run only asks for what it does not know yet.

```
librarian covers archive [OPTIONS]
```

| Argument | Meaning |
|---|---|
| `--work DIR` | Working folder with img/, thumbs/ and the harvest caches [default: <library>/data/covers] |
| `--index DIR` | Folder the <source>.jsonl indexes and README.md are written to [default: <library>/covers] |
| `--all` | Every book in the catalog, not only those in a collection or in tier 1 |
| `--offline` | Do not use the network: work from what is already in the working folder |
| `--dry-run` | Change nothing; say what would be written and removed (implies no network) |
| `--force` | Remove files even when more than a quarter of them would go |


## `librarian covers thumbs`

Make the small previews that are missing, and remove those of images no longer indexed

Previews fit in 400x300 and sit under thumbs/ in the working folder. Existing ones are left alone.

```
librarian covers thumbs [OPTIONS]
```

| Argument | Meaning |
|---|---|
| `--work DIR` | Working folder with img/, thumbs/ and the harvest caches [default: <library>/data/covers] |
| `--index DIR` | Folder the <source>.jsonl indexes and README.md are written to [default: <library>/covers] |
| `--dry-run` | Change nothing; say what would be written and removed (implies no network) |
| `--force` | Remove files even when more than a quarter of them would go |


## `librarian covers readme`

Rewrite README.md beside the indexes with current counts

```
librarian covers readme [OPTIONS]
```

| Argument | Meaning |
|---|---|
| `--work DIR` | Working folder with img/, thumbs/ and the harvest caches [default: <library>/data/covers] |
| `--index DIR` | Folder the <source>.jsonl indexes and README.md are written to [default: <library>/covers] |


## `librarian covers publish`

Mirror the images into the covers branch, commit in batches and push

Copies img/ (without the covers already inside the EPUBs) and thumbs/ from the working folder into a checkout of the orphan `covers` branch, and removes what is no longer there. Author initials are committed in groups and every commit is pushed on its own, with retries, so no push is very large. Run it again to continue after an interruption.

```
librarian covers publish [OPTIONS]
```

| Argument | Meaning |
|---|---|
| `--work DIR` | Working folder with img/, thumbs/ and the harvest caches [default: <library>/data/covers] |
| `--index DIR` | Folder the <source>.jsonl indexes and README.md are written to [default: <library>/covers] |
| `-m`, `--message MESSAGE` | Commit message; each batch adds its initials to the first line |
| `--checkout DIR` | Checkout of the covers branch, created when missing [default: <library>/../covers-branch] |
| `--remote URL` | Repository to push to (URL or path) [default: the checkout's origin, else the library's] |
| `--no-push` | Commit, but do not push |
| `--batch-mb MB` | Commit initials together until their new files reach about this many megabytes |
| `--tries N` | How many times each push is tried |
| `--retry-wait SECONDS` | Seconds to wait after a failed push; doubled, tripled... on later attempts |
| `--dry-run` | Change nothing; say what would be written and removed (implies no network) |
| `--force` | Remove files even when more than a quarter of them would go |


## `librarian pack build`

Build the zips into data/dist/KIND/ and record their sizes and checksums in packs.json

```
librarian pack build <KIND>
```

| Argument | Meaning |
|---|---|
| `KIND` |  One of `collections`, `collections-designed`, `collections-original`, `covers`, `all`. |


## `librarian pack publish`

Create or update the release of each kind: upload what is new or changed, remove what is gone

Builds one zip at a time, so little disk is needed. Needs the GitHub CLI (gh) signed in with write access; the "Publish packs" workflow runs this.

```
librarian pack publish <KIND>
```

| Argument | Meaning |
|---|---|
| `KIND` |  One of `collections`, `collections-designed`, `collections-original`, `covers`, `all`. |


## `librarian edition list`

The editions defined in editions/, and what each would hold

```
librarian edition list
```


## `librarian edition build`

Generate an edition into a folder without pushing anything

The folder must be empty or hold an earlier build of an edition. Books are hard-linked from this library where the filesystem allows, so a build takes little extra space.

```
librarian edition build [OPTIONS] <NAME>
```

| Argument | Meaning |
|---|---|
| `NAME` | The edition: editions/NAME.json |
| `--to DIR` | Where to build [default: data/editions/NAME] |


## `librarian edition publish`

Build an edition and push it to its repository: branch main, and branch covers for the images

Large pushes go in several commits so that none is too big for GitHub; a run that is interrupted can simply be started again.

```
librarian edition publish [OPTIONS] <NAME>
```

| Argument | Meaning |
|---|---|
| `NAME` |  |
| `--to DIR` |  |
| `--no-push` | Commit but do not push |
| `--batch-mb MB` | Largest amount to send in one push |
| `--note TEXT` | Text to add to the end of each commit message |
| `--remote URL` | Push to this git URL or folder instead of the edition's repository on GitHub |


## `librarian docs`

Rewrite docs/COMMANDS.md and docs/LIBRARIAN.md from the programs themselves

```
librarian docs
```

