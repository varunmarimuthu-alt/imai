<!--
SPDX-FileCopyrightText: 2026 Varun Marimuthu
SPDX-License-Identifier: GPL-3.0-or-later
-->

# The culling workflow

How a session runs from the card to the scorecard, as the owner set it out on 2026-12-20. Each
part's prompt builds its piece of this; when a prompt and this page disagree, ask the owner and
update the page.

```
card ──▶ import ──▶ open folder ──▶ read every file ──▶ cull ──▶ copy keepers ──▶ scorecard
       (Part 4)                 (Part 3)            (imai-raw)       (Part 3-5)  (Part 3-4)   (grows later)
```

**The end of a cull** (as the owner set it out on 2026-12-27; `app/finish.rs`):

```
every photo decided ──▶ keepers saved ──▶ "Done", Field Notes ──▶ sort? ──▶ name, then sort into folders
 (or Save keepers)       by itself                                  └─▶ stop here: only culled
```

It waits a moment and a half, as the last decision may be taken back; it runs once a folder; Autopick's
choices end a cull only with Save keepers. Those Imai is not sure of go to `To name` in the folder of
what they seem to be, and what the
user names in the Names window afterwards is sorted when it is closed. A save that went wrong is
shown before anything else.

## 0. The card (Part 4; the owner's rules of 29 December 2026 and 1 January 2027)

**Two things, apart from each other.** *Only back up* (`imai_cull::backup`) copies everything on a card, in a folder or on a
drive under its own names and folders, into `Card <first day>` or a folder called as the one it is of. It starts only if all
of it fits (`imai_cull::space`) and has nothing to do with culling; once a card is safe the window says where the photos are
and asks whether to cull them. *Import to cull* renames and files them, as below. Either way the faces are
looked for while the copies come in (`app/ahead.rs`). **A card is culled itself only if the user says so** with *Cull from
the card, without a copy*; opening one brings up the window of the card first.

**Otherwise Imai does not cull from a camera's card.** A card (`imai_raw::media::is_camera_card`: a removable volume with a `DCIM`
folder, or a drive with `DCIM` at its top, as some fast readers show cards) is copied to the computer, and the copies are
culled. A card put in is noticed (`cards`) and the Import window opens for it, unless something else is going on: then the
status bar says *Card found: import it*. A folder on a card opened with File → Open folder brings up the import as well.
It is also at File → Import from a card (Ctrl+I) (`imai_cull::import`, reusable by Ferry):

- **everything is copied**: photos and their sidecars where the plan says, videos into `Videos` (named by the same
  template, numbered after the photos), anything else into `Others` under its own name. Left out: names starting with a dot
  and the folders Windows and macOS keep on a card for themselves;
- the card is the writer's input: read only, never written, renamed or deleted;
- each photo and its sidecars (same name: the camera's JPEG, an XMP) move together and share
  one sequence number; names follow a template, default `{date}_{seq}_{name}`
  (`2026-12-01_0001_DSC_0001.NEF`), filed in a folder per capture day if wanted;
- an optional backup folder gets a second, independently verified copy from the card;
- files imported before (same name and size, then the same xxHash3-128) are skipped, and
  sequence numbers are never reused in that working folder (`imai-imports.json`);
- every copy is verified as for keepers and listed in `imai-checksums.csv`; the window shows
  progress, speed and *Verified: N files copied and checked*, or what failed. A card pulled out
  part-way keeps everything already copied; importing again copies only the rest;
- when it is done the window shows the folder the photos are in (the day's, if they are all in one, or the working folder)
  with **Start culling**, or another folder can be chosen.

## 1. Open a folder (Part 3)

- File → Open folder, or the folder an import just filled. The input is read-only, always. **Every photo is read first**
  (time, focus point), with a bar; then they are shown in their order, and culling starts.
- **Where the files are from decides how they are read.** On a removable drive that is not a camera's card
  (`imai_raw::media::is_removable`, once per folder): what is needed of a file is read into
  memory (`ReadMode::Copied`: its headers, about 0.5 MB, for time and focus point; a picture inside it when it is
  shown or measured; all of it only for the RAW histogram and a render), and a banner says *Don't remove the card until the import
  finishes.* On a fixed disk: memory-mapped (`ReadMode::Mapped`).
- **A folder without photos but with folders inside** (an import filed by day, a card's top folder) opens with the
  photos in them, whatever the subfolder setting says.
- **Files that are not photos** (videos, documents, Imai's own lists) are left out and not mentioned. Only a photo that
  cannot be read, or a folder that cannot be looked into, is told, in a box with an OK.
- **What counts as one photo:**
  - a RAW file; a RAW + JPEG pair with the same name is one photo (the RAW is the original);
  - **a JPEG is never a photo to cull** (the owner, 29 December 2026: Imai culls RAW files). One with the name of a RAW
    belongs to it; one without is left out, and a folder with nothing else says so. Settings can show those without a RAW:
    always, or only pre-capture frames, which Nikon's Pre-Release Capture saves as JPEG alone.
- **The card is not backed up** by culling. When the input is a removable card, a quiet banner stays
  up during culling: *This card is not backed up. Imai copies only your keepers.* It can be
  dismissed for the session and returns for the next card. Imai never says a card is safe to
  format and offers no format or erase action.
- **Card pulled out while culling:** a failed thumbnail or preview read shows *Card removed. Put
  it back to continue.* Decisions are kept; nothing crashes.

## 2. Read every file fast (imai-raw, done in Part 2)

Per file, on worker threads, never on the UI thread: metadata, the embedded preview and
thumbnail, focus point, burst hints, AF-area mode and raw compression. Median on the owner's
Z 8 files: 1.4 ms per file to open, inspect and make a thumbnail.

- **Histogram.** `RawFile::histogram()` gives the true RAW histogram where the raw data decodes.
  Where it cannot (Nikon HE and HE*, whose licensed codec has no open decoder; a damaged file;
  a camera the decoder does not know yet), it gives the embedded JPEG's histogram instead and
  says why. The UI labels it: *RAW histogram* or *From the camera JPEG: reason*.
- **Unsupported raw data never blocks culling.** The embedded JPEG is shown and judged; the
  decision applies to the original file.

## 3. Cull (Parts 3–4; bursts, sharpness and aids later)

- **Decide:** P pick, X reject, U clear, moving on after each (auto-advance, in Settings).
  One press decides one photo: a deciding key held down does not go on to the next. The arrow keys do.
- **Rate and label:** 1–5 stars, 0 clears; 6–9 red, yellow, green, blue (the same key again
  clears). Both show in the toolbar (clickable) and on the filmstrip.
- **All keys** in one window: when Imai starts (a switch there and in Settings), with ? or F1, and from Settings.
  It comes before the question how to cull; nothing is decided while it is open.
- **With the mouse** (M; off at first; also in the toolbar, Options and Settings): on the photo a left click
  picks and a right click rejects, then the next photo as with the keys. In Compare, Survey and Burst the
  frame clicked on is decided and nothing moves. The wheel zooms at the pointer, its button goes to 100 % and back, dragging pans. A click counts only for
  the photo that was on screen when the button went down, not when it closes a menu, brings Imai to the
  front, or while a window is open over the photo; nor in a photo's first 0.15 seconds, so a double click decides one.
- **All photos, or group by group** (G; asked once, with the first folder; also in Options and Settings).
  A group is a burst, by the burst gap in Settings, or a single shot. Every photo is in the
  filmstrip, under the heading of its group, the open one lit up. A decision goes to the next undecided frame of the group,
  then to its earlier ones, then to the next group with something undecided, at its first such frame. At the last photo Imai tells what was
  passed over and, if wanted, brings it up photo by photo. J
  goes to the star, K keeps it and rejects the rest of the group (one undo; never frames a filter hides), Page Down and Page Up change group.
- **Undo and redo** (Ctrl+Z; Ctrl+Shift+Z or Ctrl+Y) for single marks and for batches ("mark all
  shown"), up to 1,000 steps. Undo shows the photo it changed.
- **Filters** in the toolbar with counts: All, Unmarked, Picks, Rejects, "n stars or more", a
  label. The filmstrip and arrow keys follow the filter; a photo that stops matching (picked
  while showing Unmarked) is left behind as you move on.
- A mark belongs to one file: its relative path, size and capture time. Another card's
  `DSC_0001.NEF` at the same path starts unmarked.

Bursts, compare and survey views, focus peaking and the like come in later parts.

Focus boxes are shown only where Imai is sure of them: not in automatic AF-area modes (Nikon
Auto, Canon Auto / Face + Tracking / Whole Area, Sony Wide), not for Canon compacts.

The right panel shows the animal's face for each photo, and the score. When the face or eye is soft and the
camera focused elsewhere, it shows both: the circle is the eye or face, the square where the camera focused.
Imai only warns and scores lower; it never suggests a reject for it. A folder with RAW files
shows those only; JPEGs without one are counted in the status bar and shown if Settings says so.

### A burst as faces (T; an option)

Every frame of a burst beside the others, cut to the animal's face. A click (or P) marks a frame to
keep, and Enter decides the burst: the marked are kept, the rest rejected, as one undoable step. With
nothing marked, Enter asks once more before it rejects them all. With the option on, the grid opens at
every burst that is not decided yet; T leaves it for that burst. D fills the window with the face
instead, from photo to photo.

### What is learned from the bursts

Every kept frame is compared with the rejected ones beside it (`imai_vision::keeper`): the sharpness
of the face, whether the eye is seen and how sharp it is, light, framing, size and behaviour. On
moments held back from learning it has to choose a kept frame more often than the sharpest face does,
by more than luck; until then the star stays with the sharpest face.

## 3b. Name the picks (Part 7)

Ctrl+N opens the Names window. **Name my picks** names them on this computer, one name for the
picks of a moment. Then: **Confirm the sure**, and for the rest 1, 2 or 3 for a guess, Enter for
the first, or search another name. Each choice goes on to the next moment that needs a look,
and photos that look like it get the same name first, now and in later folders.
**Sort into folders** then moves Imai's copies into `Picks/Birds/<species>` or
`Picks/Mammals/<species>`, every other animal into `Picks/Others` (`Picks/Others/<your name>` if you
typed one), and those still to check into `To name` in the one they seem to belong in (`Picks/Birds/To name`).
So a sorted shoot has three folders, `Birds`, `Mammals` and `Others`, and folders left empty go; **Undo sorting** puts
them back.

## 3c. Sort by species (Part 17; the owner's steps of 30 December 2026)

It follows a cull (Field Notes → *Continue to sorting*), or stands by itself: *Sort a folder…* on the start
page takes any folder, and one Imai put keepers in leads back to its shoot. A folder nobody culled is
copied whole to the keepers folder, once the user says so; the folder itself is only read.

1. **Where were they taken?** A park, sanctuary, town, state or country, spelled as well as one can
   (`imai_id::reserves`, `imai_id::places`). The answer is shown as Imai understood it, with others it may be,
   before anything is named. It decides how much each species counts: 1 if recorded in the country, ¼ if
   in a country within 800 km, 1/20 otherwise.
2. **Naming.** The sure ones go to their species folders, the others to `To name` beside them.
3. **The ones left**, by the user or an AI.
4. **Each species looked over**, all its photos beside each other. Right: accepted together (Enter). Wrong
   ones are marked and given their name, one file at a time or several; the rest of their burst keeps its.
5. **Done**, when every keeper is named and every species looked over.

Which step comes next is worked out from the names kept for the folder, not remembered, so it does
not matter what stopped it. A photo that gets another name than its burst is looked at once more, by itself,
in the background, so that Imai learns from the right picture.

## 4. Save (Parts 3–4)

The very first decision asks where keepers go, once; every shoot then gets a new folder in there, called
by its date and folder name ("(2)" is added if there is one already). Closing the chooser keeps the
marks and shows a banner until a folder is chosen; Output folder… chooses another for one shoot. From then on one writer thread per output folder
(`imai_cull::worker`) makes the folder match the marks:

- **As I cull** (default): each change is copied at once. **When I save** (Settings → Saving):
  marks are recorded and Save keepers (Ctrl+S) copies them all, with a summary.
- Picks go to `Picks/`, rejects to `Rejects/` if *Copy rejects too* is on, each mirroring the
  opened folder's layout. Keepers are **copied, never moved**, through `GuardedWriter`:
  - a RAW keeper copies the **RAW file**, even when only its JPEG could be shown (HE*, damaged
    raw data), with any XMP from another program. Its JPEG partner is copied only if Settings says so (off). While it is
    off, Imai's own unchanged copies of such JPEGs are taken out of the keepers folder, if the original is still there;
  - a pre-capture JPEG keeper copies the JPEG, also when Standalone JPEGs hides it.
- **XMP sidecars** next to each copy carry the stars (`xmp:Rating`) and label (`xmp:Label`),
  merged into a copied XMP with every other tag kept (keywords, develop settings). Imai's own
  XMP is removed again if the photo loses both.
- **Changing a decision** copies to the new folder first, then removes Imai's earlier copy, only
  if it still has the hash Imai recorded (`GuardedWriter::remove_own`); clearing a mark removes
  it. A file someone else changed, or that was already there, is left and reported.
- **The status line reports every write**; failures stay in a red banner until dismissed.
- **The session** (`imai-session.json` in the output folder: marks and the ledger of Imai's
  files, with a schema version) is resumed when the folder or card is opened again (Imai's
  settings folder remembers each input's output). Marks made while the output drive was away are
  copied when it is back.

**Every keeper copy is verified** (`GuardedWriter::copy_file`): the source is hashed with
xxHash3-128 as it is read (the card is read once), the copy is flushed, read back from the
drive (not the computer's memory) and compared; only a match gets its final name. **A file
under its final name always means verified.** While one keeper is written, the previous one is
read back, so verifying costs about as much time as not verifying (200 × 30 MB: ratio 0.90 on
the development machine; see the Part 3 audit). Where the drive cannot be read past the cache, the
copy is still checked and marked *verified from cache*.

- **Checksum list.** Each save appends to `imai-checksums.csv` in the output folder: relative
  path, size, xxh3-128, how it was verified, UTC time. Saving again appends; earlier rows are
  never rewritten. Ferry and other tools can re-check the keepers from it.
- **Saving again.** A keeper already in the output folder with the same size and hash counts as
  *already there* (recorded as found, never Imai's to remove). A different file under that name
  is never overwritten: the photo and its sidecars take the next free number (`DSC_0001-2.NEF`,
  then `-3`), never `-2-2`.
- **Save summary**, with numbers: *142 keepers copied and verified to D:\Photos\2026-12-20.
  1,388 other files (rejects, skipped files, videos) are only on the card.* It lists any keeper
  verified only from cache, and any keeper not copied.
- **Card pulled out mid-save.** A read error fails that photo (reported, nothing partial or
  unverified is left) and the marks stay. When the same card comes back (same files by name,
  size and capture time), opening it, or Save keepers, copies only what is missing. Leftover
  temporary files from a crash are removed at the next start (older than ten minutes).

## 5. The scorecard (after culling; first version in Part 4)

When culling is done, a **Session scorecard** window opens (and can be reopened from File).
Everything is computed from the session record, which keeps each photo's decision and a
snapshot of its metadata. Nothing leaves the computer.

**Totals:** photos, bursts, keepers, rejects, keeper rate; skipped files; time span of the
shoot.

**Kept vs rejected, side by side** (bars or histograms, keepers in the accent colour, rejects
muted), so patterns show:

| Group by | Why it helps |
| --- | --- |
| Lens, camera body | Which kit produces keepers |
| Focal length (bands) | Hit rate at 180 mm vs 600 mm |
| Shutter speed (stops) | The slowest speed that still gives sharp keepers at each focal length |
| Aperture, ISO, exposure compensation | Whether high ISO or wide apertures cost keepers |
| AF-area mode | Hit rate of Single vs 3D-tracking vs Auto |
| Burst vs single frame; burst length | How many frames a keeper costs |
| Pre-capture frames | How often pre-capture saved the shot |
| Time of day | Light and fatigue |

Later parts add columns as they gain data: sharpness at the focus point (Part 4), clipping
(Part 5), species (Part 7).

**Findings:** a few plain-language lines, each with its numbers, only where the data supports
it (enough photos in each group), e.g. *At 600 mm, 31 % of frames slower than 1/1000 s were
kept, against 68 % at 1/2000 s or faster (212 photos).* Findings are observations, never
verdicts, and show the counts behind them.

**Over time:** each session's scorecard is saved in Imai's own data folder (never next to the
photos), so a later version can compare sessions: is the keeper rate rising, has the slowest
safe shutter speed moved? Export to CSV or JSON for anyone who wants their own charts.

## 4b. Autopick, if you want it

Off until it is turned on in Settings, where you also say how many frames of a moment to pick (1)
and the lowest score (60). Ctrl+K then shows what it would do, and does it when you say so:

- the best frame of each moment by score, focus deciding between equals, is picked; the rest are
  rejected;
- a moment with no good frame keeps its best one undecided for you, and so does a photo that
  could not be judged;
- a moment in which you decided anything is not touched.

**Picking as you do.** Every pick and reject of yours is learned from, five seconds or so after you pause
(Settings can turn that off). What is learned from: sharpness, light, framing, size, the place in the
moment by focus, the eye, flight and other behaviour, and whether it is a single shot. With 200 decisions, 40 of
each kind, Imai fits its model and tests it on moments it was not taught. From that test come the
limits: it picks only where at least 80% were your keepers, and rejects only where at most 4%
were. If it finds no such limits it goes by the score, as above. Untouched moments, and at least one
frame of every moment, stay yours either way. Autopick's own choices teach it nothing.

Its photos are marked "Auto" until you decide them yourself. One Ctrl+Z takes it all back.

## 5b. Field Notes

Worked out behind the culling, and ready when it ends: it opens once, when the keepers have been
saved (Settings can turn that off), and with Ctrl+T at any time. Nothing is measured while a
photo loads or the user is moving through the photos. The scorecard says what was kept; Field Notes says why the
rest was lost and what to try next.

- **Focus or movement.** A soft animal is told from a smeared one by its edges: defocus softens
  opposite directions alike, movement does not.
- **Lessons** need at least 30 photos, and 12 on each side of any comparison. Each names its
  numbers, shows up to three of the user's own photos from different bursts, and one thing to
  try. Three at most.
- **On the face.** Sharpness is measured on the animal's head where it is found (56 of 57 test
  photos), otherwise on the animal.
- **On the eye.** The best frames of each moment and every pick are looked at once more at full size:
  is the eye itself sharp, soft, soft while the face is sharp, or not seen?
- **It cannot** judge pose or beauty, or see a miss smaller than the 1920-pixel image it measures in
  the frames that are not looked at again.

**File → Progress** puts the sessions together, month by month: sharp, out of focus, smeared, and
where focus is missed. It fills by itself; Field Notes need not be opened.

## 5c. Find a photo again

Ctrl+J, with or without a folder open. Add the folder where the keepers live (once); Imai reads it in
the background while nothing is being culled, 512 numbers for each photo, and later only what is
new. Type what the photo shows. A word that is in the photo's folder or file name counts too, so
photos sorted into species folders are found by species. It always shows the 60 nearest, the best
first: it cannot say that there is none.

## 6. How the workflow improves

1. **Real sessions are the test.** After each shoot the owner culls with Imai and, if
   something looks wrong (a missed burst, a finding that makes no sense, a slow folder), sends
   the scorecard export and the file names, not the photos. Problems become test cases built
   from synthetic files or the metadata alone, so they never come back.
2. **The scorecard grows by question.** Each new chart or finding starts from a question the
   owner asks of their shooting ("do I lose more keepers in the evening?"), is added when the
   data to answer it exists, and stays only if it proves useful over a few sessions.
3. **Findings are checked before they ship.** Each finding rule has tests on synthetic sessions
   with known answers, a minimum sample size, and is reviewed against the owner's own judgement
   on real sessions.
4. **Speed is measured, not guessed.** The benchmarks in CI and `imai-cli` timings on the
   owner's files catch slowdowns; targets: thumbnail under 15 ms, preview on screen under 150 ms,
   whole-folder read in the background while culling starts at once.
5. **Formats grow with real files.** Each new camera or codec the owner or a friend brings is
   run through `imai-cli inspect`; anything wrong becomes a fixture and a fix, and the camera
   joins the verified list.
