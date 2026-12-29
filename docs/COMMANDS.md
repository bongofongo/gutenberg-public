# Command reference: library

Every command and flag of `library`, the program for readers. This page is generated from the program itself (`library reference`), so it matches what it accepts. The maintainer's tool has its own page: [LIBRARIAN.md](LIBRARIAN.md).

`NAME` is a collection such as `dickens-essentials`; any unambiguous part of the name works. Several names together take the books of all of them. Filters narrow that: of the books named, or of the whole library when none are, only those that meet every condition are taken.

| Command | What it does |
|---|---|
| [`library list`](#library-list) | The collections, optionally only those matching a word |
| [`library show`](#library-show) | The books in a collection, or matching a filter |
| [`library search`](#library-search) | Find books by words in the title, author, description or the notes in collections |
| [`library info`](#library-info) | Everything about one book: details, collections it is in, covers |
| [`library get`](#library-get) | Download books into books/ (adds to what you have) |
| [`library drop`](#library-drop) | Remove books from books/ again |
| [`library status`](#library-status) | What you have chosen so far |
| [`library none`](#library-none) | Remove all books (indexes and collections stay) |
| [`library all`](#library-all) | Download the entire library |
| [`library export`](#library-export) | Copy books to a folder or into a zip, optionally with covers, without changing books/ |
| [`library sync`](#library-sync) | Bring folders you exported to up to date with the library, your lists and your cover choices |
| [`library paths`](#library-paths) | Print the file paths of books, for scripts |
| [`library download`](#library-download) | Fetch a collection as one ready-made zip from the repository's releases |
| [`library covers`](#library-covers) | The covers available for books; pick one by hand |
| [`library covers browse`](#library-covers-browse) | See the candidates as pictures in your browser and click to choose |
| [`library covers pick`](#library-covers-pick) | Choose a cover by hand; it then wins over every cover set |
| [`library covers unpick`](#library-covers-unpick) | Forget a choice made by hand |
| [`library serve`](#library-serve) | Browse the library in your browser: collections, search, covers, one-click zips, and an OPDS feed for reading apps |
| [`library my list`](#library-my-list) | Your lists |
| [`library my add`](#library-my-add) | Add books to a list, creating it if needed: by number, collection name or filter |
| [`library my remove`](#library-my-remove) | Take books out of a list |
| [`library my delete`](#library-my-delete) | Delete a list (the books themselves are untouched) |
| [`library verify`](#library-verify) | Check downloaded books against the catalog's checksums |
| [`library setup`](#library-setup) | Make a small clone of the library (no books yet) and remember it, so `library` works from any folder |
| [`library completions`](#library-completions) | Print a completion script for your shell |

## Options that work everywhere

| Argument | Meaning |
|---|---|
| `--repo PATH` | The copy of the library to work in (default: the one you are in, or the one `library setup` made) |
| `--json` | Print JSON instead of text, for scripts (list, show, search, info, status, covers, my, verify, export) |


## `library list`

The collections, optionally only those matching a word

```
library list [OPTIONS] [WORD]
```

| Argument | Meaning |
|---|---|
| `WORD` | Show only collections whose name, title or group contains this |
| `--slugs` | Print just the names, one per line |


## `library show`

The books in a collection, or matching a filter

```
library show [OPTIONS] [NAME]...
```

| Argument | Meaning |
|---|---|
| `NAME...` | Collections, by name or any unambiguous part of one |
| `--author TEXT` | Author contains TEXT: --author dickens, --author "Eliot, George" |
| `--title TEXT` | Title contains TEXT |
| `--tier N` | Tier N or better: 1 core canon, 2 important, 3 completeness |
| `--form FORM` | novel, stories, poetry, drama, essays, nonfiction, life-writing, children, anthology, collected-works, scripture |
| `--tradition T` | British, American, Irish or Other |
| `--from YEAR` | First published in YEAR or later |
| `--until YEAR` | First published in YEAR or earlier |
| `--id N[,N...]` | Project Gutenberg ebook numbers |
| `--worldwide` | Only books in the public domain under life-plus-70 terms as well as in the USA (every catalogued creator died by 1955) |


## `library search`

Find books by words in the title, author, description or the notes in collections

```
library search [OPTIONS] [WORDS]...
```

| Argument | Meaning |
|---|---|
| `WORDS...` | Words that must all appear |
| `--author TEXT` | Author contains TEXT: --author dickens, --author "Eliot, George" |
| `--title TEXT` | Title contains TEXT |
| `--tier N` | Tier N or better: 1 core canon, 2 important, 3 completeness |
| `--form FORM` | novel, stories, poetry, drama, essays, nonfiction, life-writing, children, anthology, collected-works, scripture |
| `--tradition T` | British, American, Irish or Other |
| `--from YEAR` | First published in YEAR or later |
| `--until YEAR` | First published in YEAR or earlier |
| `--id N[,N...]` | Project Gutenberg ebook numbers |
| `--worldwide` | Only books in the public domain under life-plus-70 terms as well as in the USA (every catalogued creator died by 1955) |
| `--limit LIMIT` | How many to show |


## `library info`

Everything about one book: details, collections it is in, covers

```
library info <BOOK>...
```

| Argument | Meaning |
|---|---|
| `BOOK...` | The book's number, or words that match exactly one book |


## `library get`

Download books into books/ (adds to what you have)

```
library get [OPTIONS] [NAME]...
```

| Argument | Meaning |
|---|---|
| `NAME...` | Collections, by name or any unambiguous part of one |
| `--author TEXT` | Author contains TEXT: --author dickens, --author "Eliot, George" |
| `--title TEXT` | Title contains TEXT |
| `--tier N` | Tier N or better: 1 core canon, 2 important, 3 completeness |
| `--form FORM` | novel, stories, poetry, drama, essays, nonfiction, life-writing, children, anthology, collected-works, scripture |
| `--tradition T` | British, American, Irish or Other |
| `--from YEAR` | First published in YEAR or later |
| `--until YEAR` | First published in YEAR or earlier |
| `--id N[,N...]` | Project Gutenberg ebook numbers |
| `--worldwide` | Only books in the public domain under life-plus-70 terms as well as in the USA (every catalogued creator died by 1955) |
| `--dry-run` | Say what would be downloaded or removed, and change nothing |


## `library drop`

Remove books from books/ again

A book that another selection you have kept still needs stays; the command says which.

```
library drop [OPTIONS] [NAME]...
```

| Argument | Meaning |
|---|---|
| `NAME...` | Collections, by name or any unambiguous part of one |
| `--author TEXT` | Author contains TEXT: --author dickens, --author "Eliot, George" |
| `--title TEXT` | Title contains TEXT |
| `--tier N` | Tier N or better: 1 core canon, 2 important, 3 completeness |
| `--form FORM` | novel, stories, poetry, drama, essays, nonfiction, life-writing, children, anthology, collected-works, scripture |
| `--tradition T` | British, American, Irish or Other |
| `--from YEAR` | First published in YEAR or later |
| `--until YEAR` | First published in YEAR or earlier |
| `--id N[,N...]` | Project Gutenberg ebook numbers |
| `--worldwide` | Only books in the public domain under life-plus-70 terms as well as in the USA (every catalogued creator died by 1955) |
| `--dry-run` | Say what would be downloaded or removed, and change nothing |


## `library status`

What you have chosen so far

```
library status
```


## `library none`

Remove all books (indexes and collections stay)

```
library none
```


## `library all`

Download the entire library

```
library all
```


## `library export`

Copy books to a folder or into a zip, optionally with covers, without changing books/

```
library export [OPTIONS] --to <FOLDER|FILE.zip> [NAME]...
```

| Argument | Meaning |
|---|---|
| `NAME...` | Collections, by name or any unambiguous part of one |
| `--author TEXT` | Author contains TEXT: --author dickens, --author "Eliot, George" |
| `--title TEXT` | Title contains TEXT |
| `--tier N` | Tier N or better: 1 core canon, 2 important, 3 completeness |
| `--form FORM` | novel, stories, poetry, drama, essays, nonfiction, life-writing, children, anthology, collected-works, scripture |
| `--tradition T` | British, American, Irish or Other |
| `--from YEAR` | First published in YEAR or later |
| `--until YEAR` | First published in YEAR or earlier |
| `--id N[,N...]` | Project Gutenberg ebook numbers |
| `--worldwide` | Only books in the public domain under life-plus-70 terms as well as in the USA (every catalogued creator died by 1955) |
| `--except NAME[,NAME...]` | Leave out books that are in these collections or lists of yours  The folder remembers this for `library sync`. Books already in the folder stay unless --prune is given. |
| `--to FOLDER|FILE.zip` | Folder to copy into, or a file ending in .zip to write one zip |
| `--flat` | "Author - Title.epub" in one folder instead of a folder per author |
| `--covers SET` | Put covers on the copies; SET is best (default), designed, original or picked |
| `--tidy` | Write the catalog's title, author, first-publication year and series into each copy  Reading devices then shelve an author under one name, sort by the year the book came out and group the volumes of a set. Only the copy's description of itself changes, never its text; like a changed cover, it means the copy no longer matches the catalog checksum. |
| `--prune` | Also remove books this program put in the folder earlier that are no longer selected |
| `--dry-run` | Say what would happen without copying anything |

Cover sets: best (your picks, else Standard Ebooks, else the scan in the EPUB, else an early edition's decorated binding or title page), designed (your picks, else Standard Ebooks), original (your picks, else the scan in the EPUB, else an early edition), picked (only covers you picked by hand).

## `library sync`

Bring folders you exported to up to date with the library, your lists and your cover choices

```
library sync [OPTIONS] [DIRS]...
```

| Argument | Meaning |
|---|---|
| `DIRS...` | Folders to update (default: every folder exported to from this copy of the library) |
| `--dry-run` | Say what would happen without changing anything |


## `library paths`

Print the file paths of books, for scripts

```
library paths [OPTIONS] [NAME]...
```

| Argument | Meaning |
|---|---|
| `NAME...` | Collections, by name or any unambiguous part of one |
| `--author TEXT` | Author contains TEXT: --author dickens, --author "Eliot, George" |
| `--title TEXT` | Title contains TEXT |
| `--tier N` | Tier N or better: 1 core canon, 2 important, 3 completeness |
| `--form FORM` | novel, stories, poetry, drama, essays, nonfiction, life-writing, children, anthology, collected-works, scripture |
| `--tradition T` | British, American, Irish or Other |
| `--from YEAR` | First published in YEAR or later |
| `--until YEAR` | First published in YEAR or earlier |
| `--id N[,N...]` | Project Gutenberg ebook numbers |
| `--worldwide` | Only books in the public domain under life-plus-70 terms as well as in the USA (every catalogued creator died by 1955) |


## `library download`

Fetch a collection as one ready-made zip from the repository's releases

```
library download [OPTIONS] <NAME>...
```

| Argument | Meaning |
|---|---|
| `NAME...` | Collections to download |
| `--covers SET` | Take the zip with this cover set already applied: designed or original |
| `--to FOLDER` | Folder to save into |
| `--unzip` | Unpack the zip and delete it |
| `--merge` | Unpack every zip into the one folder as Author/Title.epub, keeping books already there  A collection whose books are all there is not downloaded at all. The folder can then be added to with `library export` and kept current with `library sync`. |
| `--from FOLDER` | Use zips already in this folder instead of downloading them |


## `library covers`

The covers available for books; pick one by hand

```
library covers [OPTIONS] [NAME]...
       library covers <COMMAND>
```

| Argument | Meaning |
|---|---|
| `NAME...` | Collections, by name or any unambiguous part of one |
| `--author TEXT` | Author contains TEXT: --author dickens, --author "Eliot, George" |
| `--title TEXT` | Title contains TEXT |
| `--tier N` | Tier N or better: 1 core canon, 2 important, 3 completeness |
| `--form FORM` | novel, stories, poetry, drama, essays, nonfiction, life-writing, children, anthology, collected-works, scripture |
| `--tradition T` | British, American, Irish or Other |
| `--from YEAR` | First published in YEAR or later |
| `--until YEAR` | First published in YEAR or earlier |
| `--id N[,N...]` | Project Gutenberg ebook numbers |
| `--worldwide` | Only books in the public domain under life-plus-70 terms as well as in the USA (every catalogued creator died by 1955) |
| `--covers SET` | Mark what this cover set would use |

Cover sets: best (your picks, else Standard Ebooks, else the scan in the EPUB, else an early edition's decorated binding or title page), designed (your picks, else Standard Ebooks), original (your picks, else the scan in the EPUB, else an early edition), picked (only covers you picked by hand).

## `library covers browse`

See the candidates as pictures in your browser and click to choose

```
library covers browse [OPTIONS] [NAME]...
```

| Argument | Meaning |
|---|---|
| `NAME...` | Collections, by name or any unambiguous part of one |
| `--author TEXT` | Author contains TEXT: --author dickens, --author "Eliot, George" |
| `--title TEXT` | Title contains TEXT |
| `--tier N` | Tier N or better: 1 core canon, 2 important, 3 completeness |
| `--form FORM` | novel, stories, poetry, drama, essays, nonfiction, life-writing, children, anthology, collected-works, scripture |
| `--tradition T` | British, American, Irish or Other |
| `--from YEAR` | First published in YEAR or later |
| `--until YEAR` | First published in YEAR or earlier |
| `--id N[,N...]` | Project Gutenberg ebook numbers |
| `--worldwide` | Only books in the public domain under life-plus-70 terms as well as in the USA (every catalogued creator died by 1955) |
| `--port PORT` | Port to listen on |
| `--lan` | Also answer other devices on your network (an e-reader or phone), read-only |
| `--no-open` | Do not open a browser window |
| `--covers SET` | Cover set to start with |
| `--tidy` | Hand out every book with the catalog's title, author, year and series written in (see export --tidy) |


## `library covers pick`

Choose a cover by hand; it then wins over every cover set

```
library covers pick <ID> <KEY>
```

| Argument | Meaning |
|---|---|
| `ID` | The book's number |
| `KEY` | The cover's key as `library covers NAME` shows it, or "embedded" to keep the EPUB's own |


## `library covers unpick`

Forget a choice made by hand

```
library covers unpick <ID>
```

| Argument | Meaning |
|---|---|
| `ID` | The book's number |


## `library serve`

Browse the library in your browser: collections, search, covers, one-click zips, and an OPDS feed for reading apps

```
library serve [OPTIONS] [NAME]...
```

| Argument | Meaning |
|---|---|
| `NAME...` | Collections, by name or any unambiguous part of one |
| `--author TEXT` | Author contains TEXT: --author dickens, --author "Eliot, George" |
| `--title TEXT` | Title contains TEXT |
| `--tier N` | Tier N or better: 1 core canon, 2 important, 3 completeness |
| `--form FORM` | novel, stories, poetry, drama, essays, nonfiction, life-writing, children, anthology, collected-works, scripture |
| `--tradition T` | British, American, Irish or Other |
| `--from YEAR` | First published in YEAR or later |
| `--until YEAR` | First published in YEAR or earlier |
| `--id N[,N...]` | Project Gutenberg ebook numbers |
| `--worldwide` | Only books in the public domain under life-plus-70 terms as well as in the USA (every catalogued creator died by 1955) |
| `--port PORT` | Port to listen on |
| `--lan` | Also answer other devices on your network (an e-reader or phone), read-only |
| `--no-open` | Do not open a browser window |
| `--covers SET` | Cover set to start with |
| `--tidy` | Hand out every book with the catalog's title, author, year and series written in (see export --tidy) |


## `library my list`

Your lists

```
library my list
```


## `library my add`

Add books to a list, creating it if needed: by number, collection name or filter

```
library my add [OPTIONS] <LIST> [NAME]...
```

| Argument | Meaning |
|---|---|
| `LIST` | The list's name |
| `--list-title TEXT` | A title to show for the list, if its name alone is not enough |
| `NAME...` | Collections, by name or any unambiguous part of one |
| `--author TEXT` | Author contains TEXT: --author dickens, --author "Eliot, George" |
| `--title TEXT` | Title contains TEXT |
| `--tier N` | Tier N or better: 1 core canon, 2 important, 3 completeness |
| `--form FORM` | novel, stories, poetry, drama, essays, nonfiction, life-writing, children, anthology, collected-works, scripture |
| `--tradition T` | British, American, Irish or Other |
| `--from YEAR` | First published in YEAR or later |
| `--until YEAR` | First published in YEAR or earlier |
| `--id N[,N...]` | Project Gutenberg ebook numbers |
| `--worldwide` | Only books in the public domain under life-plus-70 terms as well as in the USA (every catalogued creator died by 1955) |


## `library my remove`

Take books out of a list

```
library my remove [OPTIONS] <LIST> [NAME]...
```

| Argument | Meaning |
|---|---|
| `LIST` | The list's name |
| `NAME...` | Collections, by name or any unambiguous part of one |
| `--author TEXT` | Author contains TEXT: --author dickens, --author "Eliot, George" |
| `--title TEXT` | Title contains TEXT |
| `--tier N` | Tier N or better: 1 core canon, 2 important, 3 completeness |
| `--form FORM` | novel, stories, poetry, drama, essays, nonfiction, life-writing, children, anthology, collected-works, scripture |
| `--tradition T` | British, American, Irish or Other |
| `--from YEAR` | First published in YEAR or later |
| `--until YEAR` | First published in YEAR or earlier |
| `--id N[,N...]` | Project Gutenberg ebook numbers |
| `--worldwide` | Only books in the public domain under life-plus-70 terms as well as in the USA (every catalogued creator died by 1955) |


## `library my delete`

Delete a list (the books themselves are untouched)

```
library my delete <LIST>
```

| Argument | Meaning |
|---|---|
| `LIST` | The list's name |


## `library verify`

Check downloaded books against the catalog's checksums

```
library verify [OPTIONS] [NAME]...
```

| Argument | Meaning |
|---|---|
| `NAME...` | Collections, by name or any unambiguous part of one |
| `--author TEXT` | Author contains TEXT: --author dickens, --author "Eliot, George" |
| `--title TEXT` | Title contains TEXT |
| `--tier N` | Tier N or better: 1 core canon, 2 important, 3 completeness |
| `--form FORM` | novel, stories, poetry, drama, essays, nonfiction, life-writing, children, anthology, collected-works, scripture |
| `--tradition T` | British, American, Irish or Other |
| `--from YEAR` | First published in YEAR or later |
| `--until YEAR` | First published in YEAR or earlier |
| `--id N[,N...]` | Project Gutenberg ebook numbers |
| `--worldwide` | Only books in the public domain under life-plus-70 terms as well as in the USA (every catalogued creator died by 1955) |


## `library setup`

Make a small clone of the library (no books yet) and remember it, so `library` works from any folder

```
library setup [OPTIONS] <REPO> [DIR]
```

| Argument | Meaning |
|---|---|
| `REPO` | The repository: owner/name on GitHub, or a git URL |
| `DIR` | Where to put it (default: a folder named after the repository) |
| `--full` | Clone everything, books included |


## `library completions`

Print a completion script for your shell

```
library completions <SHELL>
```

| Argument | Meaning |
|---|---|
| `SHELL` |  One of `bash`, `elvish`, `fish`, `powershell`, `zsh`. |


