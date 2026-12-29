# About the library

{{books}} Project Gutenberg EPUBs by {{authors}} authors, {{gigabytes}} GB: literature written in English from *Beowulf* to 1930, the world's classics in English translation, and a few Greek classics in Greek. Each book is the edition a curator judged the best one Gutenberg has: complete, unabridged, in a single file where possible, and illustrated where the original illustrations matter.

Commands are in [COMMANDS.md](COMMANDS.md); this page describes what the library holds.

## Finding a book

| If you know… | Look in |
|---|---|
| the author | `books/<initial>/<Surname, Forename>/<Title>.epub`, e.g. `books/D/Dickens, Charles/Great Expectations.epub` |
| roughly who or what | [INDEX.md](../INDEX.md): every author A–Z, each linking to their folder; or `./library search` |
| only that you want something good | [indexes/essentials.md](../indexes/essentials.md): the {{tier1}} core-canon books in chronological order |
| the period | [indexes/by-period](../indexes/by-period/README.md) |
| the kind of book | [indexes/by-form](../indexes/by-form/README.md): novels, poetry, drama, essays, children's books… |
| the country | [indexes/by-tradition](../indexes/by-tradition/README.md): American, British, Irish, other Anglophone, world literature in translation |
| a Gutenberg number, or you are a program | [catalog.json](../catalog.json) / [catalog.csv](../catalog.csv) |

File and folder names are plain ASCII (`Bronte, Charlotte`) so they survive FAT-formatted e-reader cards; the catalog and indexes keep the proper spelling (Brontë). Multi-volume works are numbered `Title - Vol 1.epub`. Where two texts of one work are both worth having (*Frankenstein* 1818 and 1831, *Dorian Gray* 1890 and 1891) the title says which is which.

## What is here

| Tier | Meaning | Books |
|---|---|---|
| 1 ★ | Core canon: what everyone means by "the classics" | {{tier1}} |
| 2 | Important, well regarded, often referenced | {{tier2}} |
| 3 | Completeness: minor works of major authors, period landmarks | {{tier3}} |

| Tradition | Books |
|---|---|
{{tradition_table}}

| Period (by first publication) | Books |
|---|---|
{{period_table}}

| Form | Books |
|---|---|
{{form_table}}

Most-represented authors: {{top_authors}}.

## How the books were chosen

The catalog was divided into fifteen domains (Dickens; Shakespeare; British literature by period; American literature by period; Irish writing; children's and genre classics; other Anglophone literatures and the reference shelf). For each, a curator worked through Project Gutenberg's catalog and picked one edition per work, preferring in order: the author's complete text; one file for the whole work; the best-proofread transcription; original illustrations.{{curation}}

- **Translations.** Works written in other languages are here in the English translation a curator judged best, under the tradition `World`; `original_language` and `translator` are in the catalog. A second translation is kept where it is a classic in its own right (Pope's Homer, Dryden's Virgil) or where the best one is by a translator who died after 1955, so that an edition free everywhere exists too. A few Greek classics are also here in Greek (`language` other than `en`).
- **Not everything exists.** Some notable works are missing because Project Gutenberg does not have them, or has them only in part.{{gaps}}
- **Multi-volume sets** are included whole where Gutenberg has every volume, and flagged in `note` where it does not.

## The files

- Byte-identical to what Project Gutenberg served on the `fetched` date in the catalog, with the Gutenberg licence pages intact. `sha256` and `bytes` are recorded per file, and `./library verify` checks them. Gutenberg regenerates its EPUBs from time to time, so a fresh download may differ.
- {{illustrated}} books are Gutenberg's EPUB 3 build with cover and images (`illustrated_build: true`). The rest are the text-only EPUB 2 build, used where the illustrated file was large relative to the book's importance. The illustrated version of any book is one click away at its `gutenberg_page`.
- Exporting with `--covers` changes the cover in the copy you take, never the file here.

## Collections as zips

Every collection is also packaged as a zip (the EPUBs, a reading list and a manifest) and attached to a release, where size and bandwidth are not limited. `./library download NAME` fetches one; `--covers` chooses the cover set.

| Cover set | Release | Zip name |
|---|---|---|
{{pack_table}}

## The catalog

`catalog.json` has one entry per file:

```json
{"id": 1400, "title": "Great Expectations", "author": "Charles Dickens", "author_sort": "Dickens, Charles",
 "author_dates": "1812–1870", "year": 1861, "form": "novel", "tradition": "British",
 "period": "Victorian Era & Later Nineteenth Century (1837–1900)", "tier": 1, "volume": null, "note": "...",
 "language": "en", "path": "books/D/Dickens, Charles/Great Expectations.epub", "bytes": 14385491,
 "sha256": "...", "illustrated_build": true, "epub_version": 3,
 "source_url": "https://www.gutenberg.org/ebooks/1400.epub3.images",
 "gutenberg_page": "https://www.gutenberg.org/ebooks/1400", "gutenberg_title": "Great Expectations",
 "public_domain_life_plus_70": true, "fetched": "2026-12-27"}
```

`id` is the Project Gutenberg ebook number, and `id`, `title`, `author`, `language` and `sha256` mean the same as in Bookmole's `corpus/manifest.json`. Some recipes:

```bash
# the core canon, as paths
jq -r '.books[] | select(.tier == 1) | .path' catalog.json
```

```bash
# the files of one collection, for a script
./library paths american-19th-century-classics
```

```bash
# anything the tools print, as JSON
./library --json show dickens-essentials
```

## Copyright

{{copyright}}
