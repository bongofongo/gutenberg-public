# Gutenberg Library: public domain edition

Project Gutenberg english-language literature epubs from *Beowulf* to the early twentieth century, also offering "collections," packs of books to handle fewer at a time. Only books by authors dead by the end of 1955. A generated mirror of a larger private library with some books not yet public outside the US. It's paired here with an inuitive CLI interface for easy interfacing with collections, files, and covers.

**7614 books · 1592 authors · 327 collections · 3.7 GB.** EPUBs byte-identical to Project Gutenberg's.

## Start

```bash
git clone --filter=blob:none --sparse https://github.com/bongofongo/gutenberg-public.git
```

```bash
cd gutenberg-public && ./library get essentials
```

A small clone: indexes and tools but no books until `get`. First run of `./library`: a one-minute build with [Rust](https://rustup.rs).

## Commands

| | |
|---|---|
| `./library list` | all collections |
| `./library search whale` | books by title or author or description |
| `./library show dickens-essentials` | one collection with a note per book |
| `./library get dickens-essentials` | download into `books/` |
| `./library export NAME --to /path/to/ereader --covers best` | a copy with covers · `--flat` for a single folder |
| `./library sync` | exported folders up to date again |
| `./library serve` | the library in a browser: covers by click · zips · OPDS for reading apps |
| `./library download NAME --covers original` | one ready-made zip from the releases |

`NAME`: a collection by any unambiguous part of its name (`dickens`) or a filter: `--author Austen` · `--tier 1` · `--form poetry` · `--from 1850 --until 1900` · `--worldwide`. Several at once too.

**Every command and flag: [docs/COMMANDS.md](docs/COMMANDS.md).**

One-page guides: [e-reader](docs/guides/ereader.md) · [browser](docs/guides/browser.md) · [scripting](docs/guides/scripting.md) · [maintaining](docs/guides/maintaining.md).

## Bookmole

[Bookmole](https://github.com/bongofongo/bookmole): CLI and TUI. Catalog fields `id` · `title` · `author` · `language` · `sha256` as in its `corpus/manifest.json`.

## Layout

| | |
|---|---|
| `books/<Initial>/<Author>/<Title>.epub` | the books |
| [`collections/`](collections/README.md) | curated reading lists |
| [`INDEX.md`](INDEX.md) · [`indexes/`](indexes/essentials.md) | every book by author · period · form · tradition |
| [`catalog.json`](catalog.json) · [`catalog.csv`](catalog.csv) | one record per book for programs |
| [`covers/`](covers/README.md) | alternative covers · images on the `covers` branch |
| [`docs/`](docs/) | [commands](docs/COMMANDS.md) · [about the library](docs/ABOUT.md) · [maintenance](docs/LIBRARIAN.md) |

## Rights

Every book by authors dead by the end of 1955: public domain in the United States and under terms of life plus 70 years or less. Longer terms in a few countries. A guide and not legal advice: [details](docs/ABOUT.md#copyright).
