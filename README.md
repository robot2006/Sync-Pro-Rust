<div align="center">

<img src="icon.png" alt="Sync Pro icon" width="112" />

# Sync Pro

**Smart Sync Engine — a fast, native desktop file comparison, mirror sync and duplicate finder written in Rust.**

[![CI](https://github.com/robot2006/Sync-Pro-Rust/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/robot2006/Sync-Pro-Rust/actions/workflows/ci.yml)
[![Latest release](https://img.shields.io/github/v/release/robot2006/Sync-Pro-Rust?color=2a9fd6)](https://github.com/robot2006/Sync-Pro-Rust/releases/latest)
[![License: MIT](https://img.shields.io/badge/license-MIT-2a9fd6.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-2021-orange?logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![Platform: Windows](https://img.shields.io/badge/platform-Windows%2010%2F11-0078d4?logo=windows&logoColor=white)](#english)

**English** · [Magyar](#magyar)

</div>

---

## English

![Sync Pro main window — English UI](docs/screenshot-en.png)

### What is Sync Pro?

Sync Pro is a standalone Windows desktop utility that helps you keep folders in sync, inspect differences before touching anything, and find duplicate files. The original Python/Tkinter tool was ported to Rust with the `egui`/`eframe` toolkit, producing a single native executable with no runtime dependencies.

It has three modes:

| Mode | What it does | Modifies files? |
|---|---|---|
| **Compare** | Lists missing, extra, modified and renamed files and folders between a source and a target folder. | No — read-only report |
| **Mirror Sync** | Makes the target folder an exact mirror of the source: copies, updates, renames and deletes extras. | Yes |
| **Duplicate finder** | Finds identical files by size + content hash inside a single folder tree and moves unwanted copies to the Recycle Bin. | Only when you confirm deletion |

### Highlights

- **Fast and native** — Rust + `egui`, statically linked CRT, a single `.exe`, no installer, no console window.
- **Bilingual UI** — Hungarian (default) and English toggle for controls and dialogs, saved between launches.
- **Three powerful modes** — read-only compare, one-way mirror sync and duplicate finder.
- **Rename detection** — recognizes a file that was renamed in the target instead of re-copying and deleting it.
- **Smart content hashing** — BLAKE2b-256; strict full-hash mode for paranoid comparisons, fast fingerprinting in duplicate mode.
- **Live progress** — file-count progress plus byte-level progress with speed and ETA for large files.
- **Parallel hashing** — uses `rayon` with up to `min(2 × CPU, 16)` worker threads.
- **Safe copying** — writes to a temporary sibling file, verifies size, preserves modification time, then atomically replaces the target.
- **Result list tools** — search/filter, select all/none, open in Explorer, save log, export CSV.
- **Recursive or top-level only** — choose whether subfolders are included.
- **Hidden files are skipped** — dot-prefixed and Windows hidden/system files are ignored; symlinked folders are not followed.
- **Portable configuration** — optionally keep `syncpro.cfg` next to the executable; otherwise settings live in `%APPDATA%\SyncPro`.
- **Crash log** — unexpected panics are appended to `error_log.txt` next to the executable.
- **Dark "cyborg" theme** with embedded Orbitron, Inter and Chivo Mono fonts.

### Download

Prebuilt Windows binaries are published on the [Releases page](https://github.com/robot2006/Sync-Pro-Rust/releases/latest).

### Building from source

**Requirements:** Windows 10/11 x64 and a current stable [Rust](https://rustup.rs/) toolchain (MSVC target). The repo includes `.cargo/config.toml`, which statically links the C runtime for `x86_64-pc-windows-msvc`.

```powershell
git clone https://github.com/robot2006/Sync-Pro-Rust.git
cd Sync-Pro-Rust

# Run from source
cargo run --release

# Build a standalone executable
cargo build --release --locked

# Run the test suite
cargo test --locked
```

The release build is written to `target\release\sync_pro_v3.exe`. You can rename it to `Sync Pro Rust.exe`; it is fully self-contained.

> Windows is the primary and tested target. A few helpers have non-Windows fallbacks, but Linux/macOS are not officially supported.

### How the modes work

#### Compare

Compares the source and target folder without modifying anything:

- **MISSING / HIÁNYZIK** — file exists only in the source.
- **TO DELETE / TÖRÖLHETŐ** — file exists only in the target.
- **DIFFERS / ELTÉR** — same relative path, different content.
- **TO RENAME / ÁTNEVEZENDŐ** — the target contains the same content under a different name.
- **Missing / deletable folders** are also reported when recursive mode is on.

By default, a file with the same size is hashed when its modification time differs by more than 2 seconds. Enabling **Strict Hash** hashes every same-size file regardless of timestamps. Enabling **Rename detection** performs a full-hash search for renamed counterparts among copy candidates.

#### Mirror Sync

Applies the plan: copies missing files, updates changed ones, renames detected renames, deletes files that exist only in the target, and mirrors the folder structure (recursive mode mirrors all subfolders; non-recursive mode only the top level).

> **Warning:** extra files and folders removed by Mirror Sync are deleted permanently — they do **not** go to the Recycle Bin. Always run **Compare** first and keep a backup of anything you cannot afford to lose. Sync asks for confirmation if the source and target folder names differ, as a guard against typos.

#### Duplicate finder

1. Scans the source folder and groups files by size.
2. Files larger than 1 MiB are fingerprinted with BLAKE2b-256 over their first 512 KiB, last 512 KiB and size; smaller files are hashed in full.
3. Groups with more than one matching fingerprint are shown, with the full hash as the group ID.
4. **Auto Delete Duplicates** keeps the oldest file of each group (creation time, falling back to modification time) and moves the rest to the Recycle Bin. You can also select individual rows and delete only those.

> Because files over 1 MiB use a partial fingerprint in duplicate mode, a false match is theoretically possible (though extremely unlikely). Keep a backup or verify candidates before deleting irreplaceable data. Deletions go to the Recycle Bin; if that fails, Sync Pro falls back to a permanent delete.

### Files and settings

| What | Where |
|---|---|
| Language setting | `%APPDATA%\SyncPro\syncpro.cfg` (or `~/.config/syncpro/syncpro.cfg` on Unix-like systems) |
| Portable override | `syncpro.cfg` next to the executable (takes priority when present) |
| Crash / panic log | `error_log.txt` next to the executable |
| Saved log | Any path chosen via **Save log** |
| CSV export | Any path chosen via **CSV export**; columns: `name;path;status` (semicolon-separated, UTF-8) |

### Project structure

```text
src/
  main.rs      Entry point, window/icon setup, panic hook, error log
  app.rs       egui application state and UI rendering
  worker.rs    Compare / mirror sync / duplicate engine (runs on a worker thread)
  events.rs    Events sent from the worker to the UI
  scan.rs      Directory walker (hidden files, symlinks, recursion)
  hash.rs      BLAKE2b-256 hashing (full and partial) with stop support
  rename.rs    Rename detection by size + full-content hash
  fsutil.rs    Atomic copy, readonly-safe delete, path utilities
  i18n.rs      Hungarian / English strings and config persistence
  theme.rs     Dark cyborg theme and embedded fonts
assets/        Bundled fonts (SIL OFL 1.1)
build.rs       Embeds the Windows icon and version resources
docs/          Screenshots (English and Hungarian UI) and documentation assets
.github/       CI, release workflow, issue templates
```

### Testing

```powershell
cargo test --locked
```

The test suite covers hashing, scanning, atomic copy, config/language handling and end-to-end worker runs for compare, sync, rename detection, strict hashing and duplicate finding.

### Contributing

Pull requests and issue reports are welcome. See [CONTRIBUTING.md](CONTRIBUTING.md).

### License

Sync Pro is released under the [MIT License](LICENSE). Bundled fonts are licensed under the SIL Open Font License 1.1 — see [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

---

## Magyar

![A Sync Pro főablaka — magyar felület](docs/screenshot-hu.png)

### Mi az a Sync Pro?

A Sync Pro egy önálló Windows asztali segédprogram, amellyel mappákat szinkronizálhatsz, módosítás előtt áttekintheted a különbségeket, és megtalálhatod a duplikált fájlokat. Az eredeti Python/Tkinter változat Rustra lett portolva az `egui`/`eframe` eszközkészlettel, így egyetlen natív, futtatókörnyezet-függőség nélküli `.exe` lett belőle.

Három módot kínál:

| Mód | Mit csinál | Módosít fájlokat? |
|---|---|---|
| **Összehasonlítás** | Kilistázza a hiányzó, felesleges, eltérő és átnevezett fájlokat és mappákat a forrás és a cél között. | Nem — csak olvas, jelentést készít |
| **Tükör Szinkronizálás** | A célmappát a forrás pontos tükrévé teszi: másol, frissít, átnevez, törli a feleslegeket. | Igen |
| **Duplikátum keresés** | Egy mappafában azonos méret és tartalmi hash alapján megtalálja az azonos fájlokat, a feleslegeket a Lomtárba helyezi. | Csak jóváhagyott törlésnél |

### Főbb tulajdonságok

- **Gyors és natív** — Rust + `egui`, statikusan linkelt CRT, egyetlen `.exe`, telepítő és konzolablak nélkül.
- **Kétnyelvű felület** — magyar (alapértelmezett) és angol váltógomb a vezérlőkhöz és párbeszédablakokhoz; a választás újraindítás után is megmarad.
- **Három hatékony mód** — csak olvasó összehasonlítás, egyirányú tükör szinkron és duplikátumkereső.
- **Átnevezés-felismerés** — észreveszi, ha egy fájlt átneveztek a célmappában, így nem kell újramásolni és törölni.
- **Okos tartalom-hash** — BLAKE2b-256; szigorú teljes hash mód az alapos ellenőrzéshez, gyors ujjlenyomat a duplikátumkeresőben.
- **Élő előrehaladás** — fájlszám alapú folyamatjelző, valamint nagy fájloknál bájt alapú sáv sebességgel és hátralévő idővel (ETA).
- **Párhuzamos hashelés** — `rayon` akár `min(2 × CPU, 16)` munkaszálon.
- **Biztonságos másolás** — ideiglenes testvérfájlba ír, ellenőrzi a méretet, megőrzi a módosítási időt, majd atomikusan cseréli a célt.
- **Eredménylista funkciók** — keresés/szűrés, mindent kijelöl /semmit, megnyitás az Intézőben, log mentése, CSV export.
- **Rekurzív vagy csak legfelső szint** — eldöntheted, hogy az almappák is számítsanak-e.
- **Rejtett fájlok kihagyása** — a ponttal kezdődő és a Windows rejtett/rendszer fájlok kimaradnak; a szimbolikus linkes mappákat nem követi.
- **Hordozható beállítás** — a `syncpro.cfg` opcionálisan az exe mellé tehető; egyébként a beállítás a `%APPDATA%\SyncPro` mappában van.
- **Hibanapló** — a nem várt pánikok az exe mellé írt `error_log.txt` fájlba kerülnek.
- **Sötét „cyborg” téma** beágyazott Orbitron, Inter és Chivo Mono betűtípusokkal.

### Letöltés

A kész Windows binárisok a [Releases oldalon](https://github.com/robot2006/Sync-Pro-Rust/releases/latest) érhetők el.

### Fordítás forrásból

**Követelmények:** Windows 10/11 x64 és aktuális stabil [Rust](https://rustup.rs/) eszközlánc (MSVC cél). A repó tartalmazza a `.cargo/config.toml` fájlt, amely az `x86_64-pc-windows-msvc` célon statikusan linkeli a C futtatókörnyezetet.

```powershell
git clone https://github.com/robot2006/Sync-Pro-Rust.git
cd Sync-Pro-Rust

# Futtatás forrásból
cargo run --release

# Önálló futtatható fájl készítése
cargo build --release --locked

# Tesztek futtatása
cargo test --locked
```

A release build a `target\release\sync_pro_v3.exe` fájlba kerül. Átnevezheted `Sync Pro Rust.exe`-re; teljesen önállóan működik.

> A fő és tesztelt célplatform a Windows. Néhány segédfüggvénynek van nem Windows-os tartalék megoldása, de a Linux/macOS nem hivatalosan támogatott.

### Hogyan működnek a módok?

#### Összehasonlítás

Módosítás nélkül veti össze a forrás- és a célmappát:

- **HIÁNYZIK / MISSING** — a fájl csak a forrásban van.
- **TÖRÖLHETŐ / TO DELETE** — a fájl csak a célban van.
- **ELTÉR / DIFFERS** — azonos relatív útvonal, eltérő tartalom.
- **ÁTNEVEZENDŐ / TO RENAME** — a célban más néven ugyanaz a tartalom található.
- Rekurzív módban a **hiányzó és törölhető mappák** is megjelennek.

Alapértelmezés szerint az azonos méretű fájlt akkor hash-eli, ha a módosítási ideje több mint 2 másodperccel eltér. A **Szigorú Hash** bekapcsolásával minden azonos méretű fájlt hash-el, függetlenül az időbélyegtől. Az **Átnevezés detektálás** teljes hash segítségével keresi a másolásra váró fájlok átnevezett párját a célban.

#### Tükör Szinkronizálás

Végrehajtja a tervet: másolja a hiányzó fájlokat, frissíti az eltérőeket, átnevezi a felismert átnevezéseket, törli a csak a célban létező fájlokat, és tükrözi a mappaszerkezetet (rekurzív módban minden almappát, nem rekurzív módban csak a legfelső szintet).

> **Figyelem!** A Tükör Szinkronizálás által törölt felesleges fájlok és mappák **véglegesen** törlődnek, nem a Lomtárba kerülnek. Előbb mindig futtass **Összehasonlítást**, és készíts biztonsági mentést mindenről, amit nem engedhetsz elveszíteni. Ha a forrás- és a célmappa neve eltér, a Sync megerősítést kér, hogy elkerülje az elgépelésből eredő hibákat.

#### Duplikátum keresés

1. Beolvassa a forrásmappát és méret szerint csoportosítja a fájlokat.
2. Az 1 MiB-nál nagyobb fájlokról BLAKE2b-256 ujjlenyomatot készít az első 512 KiB, az utolsó 512 KiB és a méret alapján; a kisebb fájlokat teljes egészében hash-eli.
3. Megjeleníti azokat a csoportokat, amelyekben egynél több egyező ujjlenyomat van; a csoport azonosítója a teljes hash.
4. Az **Auto. Duplikátum Törlés** minden csoportból a legrégebbi fájlt tartja meg (létrehozási idő, ennek hiányában módosítási idő), a többit a Lomtárba helyezi. Egyes sorokat külön is kijelölhetsz és törölhetsz.

> Mivel az 1 MiB-nál nagyobb fájlok a duplikátumkeresőben részleges ujjlenyomatot kapnak, elméletileg előfordulhat téves egyezés (bár rendkívül valószínűtlen). Pótolhatatlan adatok törlése előtt készíts mentést, vagy ellenőrizd a jelölteket. A törlés a Lomtárba kerül; ha ez nem sikerül, a Sync Pro végleges törléssel próbálkozik.

### Fájlok és beállítások

| Mi | Hol |
|---|---|
| Nyelvi beállítás | `%APPDATA%\SyncPro\syncpro.cfg` (Unix-szerű rendszereken `~/.config/syncpro/syncpro.cfg`) |
| Hordozható felülbírálás | `syncpro.cfg` az exe mellett (ha létezik, ez élvez elsőbbséget) |
| Összeomlás-/pániknapló | `error_log.txt` az exe mellett |
| Mentett log | Bármely útvonal a **Log mentése** gombbal |
| CSV export | Bármely útvonal a **CSV export** gombbal; oszlopok: `name;path;status` (pontosvesszővel elválasztva, UTF-8) |

### Projekt szerkezete

```text
src/
  main.rs      Belépési pont, ablak/ikon beállítás, panic hook, hibanapló
  app.rs       egui alkalmazásállapot és felületi renderelés
  worker.rs    Összehasonlítás / tükör szinkron / duplikátum motor (munkaszálon)
  events.rs    A munkaszálból a felület felé küldött események
  scan.rs      Mappabejárás (rejtett fájlok, symlinkek, rekurzió)
  hash.rs      BLAKE2b-256 hashelés (teljes és részleges), leállítással
  rename.rs    Átnevezés-felismerés méret + teljes tartalom-hash alapján
  fsutil.rs    Atomikus másolás, csak olvasható fájlok kezelése, útvonal-segédek
  i18n.rs      Magyar / angol szövegek és a beállítás mentése
  theme.rs     Sötét cyborg téma és beágyazott betűtípusok
assets/        Beágyazott betűtípusok (SIL OFL 1.1)
build.rs       Windows ikon és verzióinformáció beágyazása
docs/          Képernyőkép és dokumentációs mellékletek
.github/       CI, kiadási munkafolyamat, hibajegy-sablonok
```

### Tesztelés

```powershell
cargo test --locked
```

A tesztek lefedik a hashelést, a bejárást, az atomikus másolást, a beállítás/nyelv kezelését, valamint végponttól végpontig futtatják a motort összehasonlítás, szinkronizálás, átnevezés-felismerés, szigorú hash és duplikátumkeresés esetén.

### Közreműködés

Hibajegyeket és pull requesteket szívesen fogadunk. Részletek: [CONTRIBUTING.md](CONTRIBUTING.md).

### Licenc

A Sync Pro az [MIT Licenc](LICENSE) alatt érhető el. A beágyazott betűtípusok a SIL Open Font License 1.1 hatálya alá tartoznak — lásd [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
