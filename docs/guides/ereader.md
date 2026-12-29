# Put books on an e-reader

*For anyone who wants a shelf of good books on a Kobo, a tablet or a phone.*

**1. Get the library.** Clone it as the [front page](../../README.md#start) shows. The clone is a few megabytes: no books yet.

**2. Choose a shelf.**

```bash
./library list
```

```bash
./library show short-classics
```

```
short-classics — Short classics
  Charles Dickens — A Christmas Carol (1843)  #46
      Four ghosts, one miser, one night.
  Robert Louis Stevenson — The Strange Case of Dr. Jekyll and Mr. Hyde (1886)  #43
      A respectable doctor has found a way to be someone else.
```

**3. Copy it to the device.** Plug the reader in and give its folder:

```bash
./library export short-classics --to /Volumes/KOBOeReader --flat --covers best --tidy
```

```
Copied 52 books (25 MB) to /Volumes/KOBOeReader
35 of them were given a different cover (best)
```

`--flat` writes `Author - Title.epub` into one folder. `--covers best` gives each book the best cover there is; `--tidy` writes the catalog's title, author, year of first publication and series into each copy, so the reader shelves an author under one name and groups the volumes of a set. Leave both out to keep the files exactly as Project Gutenberg made them.

**4. Add more, any time.** Name one collection or several, or use a filter such as an author. The folder keeps the covers and tidying it was first filled with.

```bash
./library export dickens-essentials melville-essentials --to /Volumes/KOBOeReader --flat
```

```bash
./library export --author "Austen, Jane" --to /Volumes/KOBOeReader --flat
```

To skip books you already have from another collection, name it with `--except`; for several, put commas between them:

```bash
./library export essentials --except short-classics,dickens-essentials --to /Volumes/KOBOeReader --flat
```

The folder remembers what to leave out. Books already in it stay; `--prune` removes everything this command does not select.

**5. Keep it current.** After the library updates (`git pull`) or you change a cover:

```bash
./library sync
```

Only what changed is copied.

No cable? [The browser guide](browser.md) shows how a phone or reading app can fetch books over Wi-Fi.
