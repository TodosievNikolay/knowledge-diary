# Knowledge Diary

**A small Windows app for writing down what you learn: in your own words, with photos, and with a mark for
how well you know it.**

Written in Rust with [egui](https://github.com/emilk/egui). It is a single exe with no account and no server:
everything stays on your computer. The interface is in Russian.

![The main window: sections and entries on the left, an open entry with its text and a photo on the right](docs/main.png)

## What it does

- **Entries** with a title, text, tags and a score from 1 to 5 for how well you know the topic.
- **Sections** to group entries. Drag an entry into a section, rename, reorder or collapse sections. Deleting a
  section keeps its entries.
- **Photos.** Pick files, drop them from Explorer or press Ctrl+V. JPG, PNG, WebP, GIF and BMP work, and phone
  photos are turned the right way up. A click opens the photo large, the arrow keys go through them.
- **Search** through titles, text and tags, plus a filter by tag.
- **A random entry** at one click, to go back to something old.

![A photo opened large over the window](docs/viewer.png)

## How it looks after your notes

- It saves by itself about a second after a change. A save is written to a temporary file first and then put in
  place of the old one, so a crash in the middle doesn't leave half a file.
- If a data file can't be read, the app puts a copy of it aside and says so, instead of saving over it.
- A removed photo is moved to a `removed` folder, and a button brings it back.
- A second copy of the app refuses to start, because two of them would overwrite each other's entries.
- Photos are decoded on a background thread, so large pictures don't freeze the window.

The data is plain JSON and ordinary image files in `%APPDATA%\ZnaniyaDnevnik`:

| File | What's inside |
| --- | --- |
| `entries.json` | the entries |
| `sections.json` | the sections and their order |
| `photos\` | copies of the photos you added |

## Build

I build it with Rust's GNU toolchain and [w64devkit](https://github.com/skeeto/w64devkit), so Visual Studio isn't
needed. In PowerShell, with w64devkit unpacked to `C:\w64devkit`:

```powershell
rustup toolchain install stable-x86_64-pc-windows-gnu
$env:PATH = "C:\w64devkit\bin;$env:PATH"

# Rust asks the linker for libgcc_eh, which w64devkit doesn't ship. An empty one is enough.
mkdir C:\w64devkit\stubs
ar rcs C:\w64devkit\stubs\libgcc_eh.a
$env:RUSTFLAGS = "-L C:\w64devkit\stubs"

cargo +stable-x86_64-pc-windows-gnu build --release
```

The app is then in `target\release\diary.exe`.

## Tests

```powershell
cargo +stable-x86_64-pc-windows-gnu test
```

The tests open the real interface without a screen ([egui_kittest](https://crates.io/crates/egui_kittest)): they
click, drag an entry into a section, drop and paste photos, close the diary and open it again. They also check that
files from the first version still open, that a broken file is kept, and that nothing is cut off at the smallest
window size.
