<!-- SPDX-FileCopyrightText: 2026 Varun Marimuthu -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
# Security and data safety

This file covers Imai 2 (Rust, in progress). Imai 1.x is described in
[legacy/SECURITY.md](legacy/SECURITY.md).

## Reporting a problem

Please open a private security advisory on GitHub (Security → Report a vulnerability) rather
than a public issue. Include the Imai version, your operating system and the steps to reproduce.

## What Imai reads

- The folder or card you open, read-only: `imai_raw::MappedFile` maps files read-only, and
  `GuardedWriter::copy_file` opens the file it copies read-only. Nothing opens them for writing.
  On a card, each file is read into memory once and the same bytes serve its metadata, previews
  and histogram (`imai_app::decoder::CardBytes`).
- The card you import from, read-only, in the same way: it is the writer's input.
- The folders the user adds to the searchable library, read-only, each photo once.
- Files Imai wrote earlier and may update: `imai-session.json`, `imai-imports.json` and the XMP
  sidecars next to its copies, read with an ordinary read before they are replaced.

## What Imai writes, and where

Nothing is ever written into the folder or card you are culling or importing from. This table
is every place Imai writes; nothing else in the app calls a file-system write. The viewer reads the folder
(listing, metadata, embedded previews and, for the RAW histogram, the raw data through
`rawler`; for the sharpness score, a reduced decode of the embedded preview) on worker threads; files on a removable card are copied into memory first. It asks the
system for free memory (to size the image cache) and the list of drives (for the folder
chooser) through `sysinfo`, which reads system information only.

| What | Where | Code |
| --- | --- | --- |
| Verified copies of picks (and of rejects, if chosen) with their sidecars (the camera's JPEG, an XMP from another program), in `Picks/` and `Rejects/`, each mirroring the opened folder's layout | the output folder you choose | `imai_cull::ledger` through `GuardedWriter::copy_file` |
| XMP sidecars next to those copies (`xmp:Rating`, `xmp:Label`; `DSC.xmp`, or `DSC.NEF.xmp` with `digiKam:ColorLabel` for digiKam, plus `photoshop:Urgency` for Capture One, as chosen in Settings → Image editors), merged into a copied XMP with every other tag kept | the output folder | `imai_cull::xmp` through `GuardedWriter::replace_own` |
| `imai-session.json`: schema version, settings, each marked photo's decision, rating and label (by relative path, size and capture time) and the ledger of files Imai wrote (path, size, xxHash3-128) | the output folder's top | `imai_cull::ledger::Ledger::save` through `GuardedWriter::replace_own` |
| `imai-checksums.csv` (path, size, xxHash3-128, how it was verified, UTC time; appended, never rewritten), for culled and imported copies | the output folder; the import's working and backup folders | `GuardedWriter::append_checksums` |
| The session scorecard as `imai-scorecard.csv` and `imai-scorecard.json` (counts by lens, body, settings, burst, time of day and sharpness; no paths, file names or GPS), only when you click Save; each under the first free name (`imai-scorecard-2.csv`), never replacing a file | the output folder's top | `imai_cull::worker` (`Command::Export`) through `GuardedWriter::next_free` and `write_bytes` |
| Removing Imai's own earlier copy when a decision changes or is cleared, and Imai's own XMP when it no longer holds a rating or label | the output folder | `GuardedWriter::remove_own` |
| Removing a folder Imai's own copies have just left, inside `Picks/` or `Rejects/`, only if nothing at all is in it (the system refuses otherwise) | the output folder | `GuardedWriter::tidy_empty` |
| Removing leftover temporary files (`.imai-tmp-*`, older than ten minutes) from a crash or a pulled drive | the output folder; the import's working folder | `GuardedWriter::clean_stale_temps` |
| Imported photos and their sidecars, renamed (`{date}_{seq}_{name}` by default) and filed by date; `imai-imports.json` (each import's card name, size, hash and new name, and the next sequence number) | the working folder you choose; the copies also in the backup folder, if chosen | `imai_cull::import` through `GuardedWriter` |
| A backup of a card, a folder or a drive: every file under its own name and folder, in `Card <first day>/` or `<its name>/`; where another file has the name, the next free number (`imai-checksums.csv` lists them) | the folder you choose for backups | `GuardedWriter::copy_file` (`imai_cull::backup`): never over an existing file |
| A new folder, or another name for one, only when you ask for it in the folder chooser | where you choose where keepers or imports go. Refused on a camera's card, in the opened folder and in the import's source (and for a folder that holds one of them), for a folder Imai is writing to, and when the name is taken | `GuardedWriter::new_folder` and `rename_folder` (`imai_cull`'s `folders`), on a worker thread |
| Settings (`settings.json`: theme, cache size, which panels are open, the right panel's and the filmstrip's share of the window, image editors, last folders, saving and import choices, and the town typed for naming) and the last scorecard of each folder (`scorecards/scorecard-<hash>.json`), each folder's measurements (`analysis/analysis-<hash>.json`: sharpness and clipping figures keyed by each photo's path within the folder, size and capture time; no pixels, no full paths, no GPS; failures are not kept, and entries for files no longer in the folder are dropped), the names given to its picks (`names/names-<hash>.json`: suggestions and confirmed names keyed by each photo's path within the folder and size, which of them the user has looked over, and an embedding per moment, a few hundred numbers saying what it looks like; no pixels, no GPS), what was measured for the scores and Field Notes (`notes/notes-<hash>.json`: sharpness, the animal's and its head's place in the frame and exposure, and which photos Autopick decided, keyed by each photo's path within the folder, size and capture time; `notes/ahead.json`: the same for photos just copied from a card, until their folder is opened, keyed by the copy's full path on this computer, 20,000 at most; `notes/history.json`: the day, score and counts of each session, and for bursts where the user picked some frames and not others, how those differed in the four parts of the score; no pixels, no GPS), the searchable library, only if the user adds folders to it (`search/search-<hash>.bin`: the folder's path, and for each photo in it the path within the folder, its size, what the animal does, and 512 small numbers saying what it looks like; no pixels, no GPS; emptied when the folder is taken out of the library), what was learned from confirmed names (`learned/learned.json`: names, embeddings, the photo's path within its folder and a hash of the folder's path; no pixels, no GPS, no full paths; can be forgotten from Settings; a damaged one is set aside as `learned-damaged.json`), what the user picks and rejects (`learned/culling.json`: for each decision eleven figures such as sharpness, light and size in the frame, whether it was kept, and the number of its moment, under a hash of the shoot; no pixels, names, paths or GPS; can be forgotten from Settings; a damaged one is set aside as `culling-damaged.json`), the faces the user showed (`learned/faces.json`: for each, two rows of a thousand small numbers saying what two spots of a photo look like, under a hash of the photo; no pixels, names, paths or GPS; can be forgotten from Settings; a damaged one is set aside as `faces-damaged.json`), and folder records (`sessions/session-<hash>.json`: each opened folder's output folder and its marks, kept until an output folder is chosen and as a spare copy; and the empty `imai.lock` and `sessions/session-<hash>.lock`, which keep a second Imai window from writing over the first's files) | `%APPDATA%\Imai` (Windows), `$XDG_CONFIG_HOME/imai` or `~/.config/imai` (Linux) | `imai_app::storage`: Imai-built ASCII names only, temporary file + `fsync` + rename, on its own thread |
| Model packs: `manifest.json` and the files of the groups you choose (ONNX models, species lists, text embeddings, country lists, the gazetteer), each checked against its SHA-256 before it replaces anything, the manifest last | `%LOCALAPPDATA%\Imai\models` (Windows), `~/Library/Caches/Imai/models` (macOS), `$XDG_CACHE_HOME/imai/models` or `~/.cache/imai/models` (Linux) | `imai_id::download` through `imai_id::own_files` (Imai-built ASCII names only, temporary file + `fsync` + rename; nothing kept from a failed download), only with `imai-cli models --download` (the app's installer comes in Part 8) |
| GBIF nearby lists (`gbif_<group>_<lat>_<lon>_<km>.json`: the species indices recorded within 100 km of a point rounded to 0.1°, kept 180 days), only when you opt in to online lists | the `gbif` folder beside the model folder | `imai_id::lists::nearby_list` through `imai_id::own_files` |
| Logs: `imai.*.log` (rolling daily, last 14 kept) and the error log `errors.*.jsonl` (warnings and errors as JSON lines, last 90 kept; file names only, never full paths or GPS; see docs/LOGGING.md), and the culling log `culling.*.jsonl` (each decided photo's file name, decision, measurements, camera settings and name; no folders, dates, serial numbers or GPS; last 90 kept) | `%LOCALAPPDATA%\Imai\logs` (Windows), `~/Library/Logs/Imai` (macOS), `$XDG_STATE_HOME/imai/logs` or `~/.local/state/imai/logs` (Linux and other Unix) | `imai_app::logging` |

Developer tools that are not shipped also write, only to paths given on their command line:
`imai-raw`'s `gen_fixtures` and `wrap_photos` examples (synthetic test files into the folder named; `wrap_photos` only into a new one) and its
`check_samples` example (the optional JSON report, and the CI step summary), and `imai-cull`'s
`verify_bench` example (synthetic 30 MB files and their copies in a temporary folder under the
folder named, deleted afterwards). None of them touches the files it reads.

**Verified copies.** Every keeper copy is hashed (xxHash3-128, `xxhash-rust`) as the source is
read, flushed, read back from the drive and compared before it gets its final name. To read
from the drive rather than the computer's memory, Imai drops the copy's cached pages on Linux
(`posix_fadvise(POSIX_FADV_DONTNEED)` through `rustix`, safe bindings) and opens it with
`FILE_FLAG_NO_BUFFERING` on Windows (no `unsafe`). On Linux only known local-drive file systems
(ext2/3/4, XFS, Btrfs, F2FS, FAT, exFAT, NTFS, HFS/HFS+, JFS, bcachefs) count as read from the
drive. Elsewhere (tmpfs and other in-memory file systems, ZFS, FUSE drivers such as ntfs-3g,
network shares, overlayfs, other systems), or if the bypass fails, the copy is still verified and
recorded as verified from cache, never as disk-verified, and the reason is logged. A copy is
refused if its source changes size or modification time while it is read. Before copying, each
keeper's original is checked against the size it had when the folder was read, so another card
put in at the same place is not saved in its stead. `imai-checksums.csv` is only appended to;
a link at that name (symbolic, or a hard link with another name) is refused, and a line left
incomplete by an interrupted write is ended before new rows are added.

`GuardedWriter` safeguards, all covered by `crates/imai-cull/tests/input_untouched.rs`:

- the output folder may not be, contain, or sit inside the input folder (checked after
  resolving symlinks, and by folder identity, so a case variant of the path on a FAT/exFAT card
  or a bind mount is caught);
- destinations must be relative paths of plain, portable names (no `..`, roots, drive
  prefixes, `:` streams, Windows device names or characters Windows and FAT refuse), and every
  folder on the way is re-checked after symlinks are resolved;
- files are written to a temporary name, flushed with `fsync`, then given their final name with
  a hard link, which fails if the name exists (check-then-rename only on file systems without
  hard links); a failed write leaves nothing behind;
- an existing file is never overwritten, with one exception the owner approved: Imai's own
  files, which it recorded with their hash (the session file, the import record, its XMP
  sidecars), are replaced (temporary file, `fsync`, rename over) or removed (Imai's earlier
  copies) only if they are plain files with no other name and still have the hash Imai
  recorded. A file changed by anything else since, or one that was already there when Imai went
  to copy (recorded as *found*), is left alone and reported. Photos from the card are never
  replaced;
- a name already taken by a different file gets the next free number (`DSC_0001-2.NEF`,
  `-3`, …), and the photo's sidecars follow the same number;
- before a copy, the photo is checked against the size it had when the folder was listed, so a
  second card with the same file names is not copied in its place;
- sorting into species folders moves Imai's own copies inside the output folder
  (`GuardedWriter::move_own`): the new name is made with a hard link, which fails if the name
  exists, before the old one goes (check-then-rename without hard links). Only a plain file of
  the recorded size with no other name is moved. A photo stays where it is if its sidecar was
  edited or another program's file lies beside it. A move cut short by a crash is recognised by
  its contents the next time. Where moving is not possible, a new verified copy is made first and
  the earlier one is then removed, unless both names turn out to be one file. Folder names keep
  only letters, digits, spaces and `'()-`, and pass the same checks as every destination;
- removals are confined to Imai's own copies under `Picks/` and `Rejects/` (and its own
  sidecars there), whatever the session file says;
- an output folder that is the mount point of a drive (on Linux, read from
  `/proc/self/mountinfo`) is refused, so a card mounted at the folder Imai last used is never
  written to;
- photos and their records are keyed by relative path and size, so a second card with the
  same names never inherits the first card's copies; if the size is the same too, the capture
  time tells them apart, and the first one's record and copies are set aside, never removed;
- after every operation, successful or refused, the input tree is byte-identical.

## Network

Imai 2 makes **no network connections** unless you opt in, with one exception the owner asked for
on 1 January 2027: it looks for a newer Imai at every start. The switch for that is on, and is shown
in the basic settings before the first time; nothing is asked before they were answered. Each
network feature is listed here before it ships:

| What | From | Sent | Checked by | Opt-in |
| --- | --- | --- | --- | --- |
| Whether there is a newer Imai | `https://api.github.com/repos/varunmarimuthu-alt/imai/releases?per_page=30` only (`imai_id::updates`) | nothing but the request; GitHub sees the computer's internet address, as with any page | HTTPS with the system's certificate store; at most 8 MB read; only the version, the installer's name and its size are taken from it, each checked to be just that, and every address is put together by Imai within its own releases. Imai neither downloads nor runs anything: its button opens the installer's address in the browser | on, after the basic settings at the first start, where it can be turned off; also in Settings |
| Species recorded near a place (GBIF occurrence facets), to weight identification towards local species | `https://api.gbif.org/v1/occurrence/search` only (`imai_id::download::Https` refuses any other URL) | the group's GBIF taxon keys and the place rounded to 0.1° (about 11 km); nothing about the photo, file or user | HTTPS with the system's certificate store (rustls, `rustls-platform-verifier`); at most 8 MB read; the reply must parse as JSON, only species already in the installed list are used, and fewer than 20 species means the offline country list is used instead | `--online` with `--place` in `imai-cli` (the app's setting comes in Part 7); cached 180 days per 0.1° square |
| Model packs (re)downloaded from Imai's own GitHub releases | `https://github.com/varunmarimuthu-alt/imai/releases/download/` only (and the GitHub download host it redirects to) | nothing but the request | HTTPS as above; each file's size and SHA-256 must match the manifest, or nothing of it is kept | `imai-cli models --download <groups>` (the installer comes in Part 8) |
| A second opinion on photos the offline engine is unsure of, from the one AI the user names, with the user's own key; and, only if the user also chose a second one, from that one when the first gives no answer | only the address of the AI chosen (`imai_id::ai::SERVICES`: Google, Anthropic, OpenAI, Mistral, xAI, OpenRouter, DeepInfra, Together, Groq), or the address the user gives with `--ai-url`. HTTPS only, except to this computer (`localhost`, `127.0.0.1`, `::1`); redirects are not followed | per unsure photo: a crop around the animal, at most 1,024 px, encoded afresh from pixels so it holds no metadata; the region and country; the month; Imai's own guesses. Never the photo, its name, its coordinates or the town. Not sent by itself: photos in which the detector saw no animal but perhaps a person. When the user presses Ask for one photo, it is sent whatever is in it; where no animal is found the crop is around the focus point, or the middle, never the whole photo. The key goes in a header and is never logged or printed. `imai-cli` reads it from the environment; the app keeps it in the system's password store (Windows Credential Manager, or the Secret Service on Linux) under "Imai", or only in memory where there is none, and never in a file of its own. A key for an address of the user's own is kept for that address only. Listing an AI's models sends only the key | HTTPS as above; at most 8 MB read; the reply must parse, and a name counts only if it is in the installed lists (`imai_id::second::hear`; `InTurn` for the second one). It never does more than change a suggestion | `--ai` in `imai-cli`, which first says who is asked and what is sent; in the app, Settings → Second opinion, off by default, which says the same beside the switch; or the window at the start while there is no key, which says the same and turns it on only when the user saves a key there with the box "Ask by itself" ticked. That window sends nothing: its button opens the page of Google, OpenAI or Anthropic for keys in the browser; and the Names window says so before a run and beside the Ask button |

**"Copy for an AI app"** sends nothing: Imai puts the same crop (pixels, no metadata) and then a question with the region,
country and month on the clipboard. What the user pastes where is up to them. The links beside it open
the address shown in the user's browser.

**ONNX Runtime's own telemetry is off.** Microsoft's official builds report usage. Imai turns that off as soon
as the library is loaded (`with_telemetry(false)`) and ships version 1.24.4, because later Linux builds (seen with
1.32) write a device ID and a usage record under `~/.cache/Microsoft` before a program can turn it off. The offline
package is tested with the network cut off, and the test fails if anything is written outside its folder.

Without these options identification is wholly offline: the models, species lists, country lists and
gazetteer are in the installed pack, or beside the program in the offline package, and no photo, embedding,
file name or location leaves the computer.

Continuous integration (not the app) downloads public-domain sample files from raw.pixls.us in
the manual `raw-samples` workflow, each checked against its published SHA-256.

## Unsafe code

The only `unsafe` code is in `crates/imai-raw/src/mmap.rs` (memory-mapping a file read-only).
Files on removable media (cards, card readers, USB sticks) are never mapped: what is needed of them is
copied into memory with ordinary reads, so pulling the card out mid-read gives an error, not a crash.
Removable media is detected from sysfs on Linux and from the system's disk list (the `sysinfo`
crate, disk feature only) elsewhere; that only reads system information and sends nothing.
The residual risk, for files on fixed disks: if another program changes a file in place while it
is mapped, Imai sees the bytes change (undefined behaviour in Rust terms), and if the file is
truncated, Imai crashes. The file cannot be corrupted through the mapping. See
docs/audits/part-1.md.

## Dependencies

Checked on every pull request by `cargo deny` (licences compatible with GPL-3.0-or-later,
advisories, sources) and `cargo audit`, and weekly by a scheduled audit that opens an issue on
findings. Dependabot proposes updates for Cargo and GitHub Actions.

## Programs Imai starts

- **The system's file manager**, only when you choose *Show output folder* (Ctrl+E), *Open log folder* or *Open in File Explorer* in the folder chooser: `explorer`
  on Windows, `xdg-open` on Linux, `open` on macOS, given that folder's path. Nothing
  else is passed. A worker thread waits for it to exit, so no finished process is left behind;
  the window never waits.

No part of Part 5 (sharpness, moments, the passes, peaking, clipping, the RAW render) uses the
network or writes outside Imai's data folder; the overlays only read pixels already decoded.
