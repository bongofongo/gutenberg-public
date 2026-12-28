# Browse and choose covers in your browser

*For anyone who would rather click than type.*

**1. Start it.** From the library's folder:

```bash
./library serve
```

Your browser opens on the library. Nothing leaves your computer.

![The collections](img/serve-home.jpg)

**2. Open a collection.** Search at the top, or pick from the list on the left. The **Covers** menu sets which cover every book gets: the best available, designed covers, period bindings and title pages, or the books as published.

![A collection](img/serve-collection.jpg)

**3. Take it.** *Download as a zip* gives you the whole collection with those covers. *Copy to a folder…* writes it straight to an e-reader or any folder.

**4. Choose a cover yourself.** Click a book, then click the cover you want. Your choice wins over every cover set, here and on the command line, until you click it again.

![Choosing a cover](img/serve-covers.jpg)

**5. Read on a phone or tablet.** Let other devices on your network in:

```bash
./library serve --lan
```

It prints an address. Open it in the phone's browser, or add `<that address>/opds` as an OPDS catalog in a reading app (KOReader, Thorium, Moon+ Reader and others) to browse and download from inside the app. Other devices can browse and download; only this computer can change covers and lists.
