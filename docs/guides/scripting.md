# Use the library from a program

*For anyone building on the books: a corpus, an index, a reading app.*

**1. Read the catalog.** `catalog.json` has one record per book; `catalog.csv` is the same as a table. `id` is the Project Gutenberg number.

```bash
jq -r '.books[] | select(.tier == 1 and .form == "novel") | [.id, .author, .title] | @tsv' catalog.json
```

**2. Ask the tool for JSON.** `--json` works on `list`, `show`, `search`, `info`, `status`, `covers` and more.

```bash
./library --json show short-classics
```

```json
[{"selection": "short-classics", "title": "Short classics",
  "books": [{"id": 46, "title": "A Christmas Carol", "author": "Charles Dickens",
             "year": 1843, "form": "stories", "tier": 1, "path": "books/D/…", "sha256": "…"}]}]
```

**3. Select, then fetch.** A selection is collection names, filters, or both: filters then keep only the matching books of those collections.

```bash
./library get --tradition American --form poetry --until 1900
```

```bash
./library paths --tradition American --form poetry --until 1900
```

`get` downloads into `books/`; `paths` prints one file path per line for the next program. `--worldwide` keeps only books whose authors died in or before 1955.

**4. Or copy out without touching the clone.**

```bash
./library export essentials --to ./corpus --flat
```

Run it again later and only changes are copied; `--prune` also removes what left the selection. `--except NAME[,NAME...]` leaves out the books of other collections.

**5. Check integrity.** Files are byte-identical to Project Gutenberg's; the catalog records each `sha256`.

```bash
./library verify
```

**6. Serve it.** `./library serve` also answers plain HTTP: `/book/2701.epub`, `/zip?c=essentials`, `/api/search?q=whale`, and an OPDS catalog at `/opds`.

Work from any folder with `--repo PATH`, or set `GUTENBERG_LIBRARY`.
