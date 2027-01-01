<!-- SPDX-FileCopyrightText: 2026 Varun Marimuthu -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
# Changelog

All notable changes. Versions follow `major.minor.patch`.

## Unreleased — 2.0.0-alpha.6 wildlife identification (engine)

The identification engine and its test tool; the app shows its suggestions in Part 7.

- **Birds and mammals, for now.** Imai names the species of birds and mammals. Every other
  animal (insects, spiders, reptiles, frogs) is **Others**, in one folder of its own; type what it
  is and it gets `Others/Tree frog`. The lists for the rest stay in the package for a later version.
- **One look, two questions.** Each photo's subject is found (the animal under the camera's
  focus point; for small insects the detector misses, two crops around the focus point), and
  one look at it decides the group and then the top 3 species. When the group is unclear,
  both are tried and the better kept.
- **Places help, never forbid.** With a place (the photo's GPS, or a town you type), species
  recorded in that country count for more; with the online option (off unless you choose it),
  species recorded within 100 km. A species is never ruled out, and an unusual first guess is
  always left for you to check.
- **Honest results.** Each photo is *identified* (sure enough to sort without asking),
  *check*, or *no animal*, and a moment's answer is shared by all its frames; standalone JPEGs, pre-capture frames included, are identified like RAWs.
- **The same answers as Imai 1.6.** On the same photo the new engine agrees with the old one
  well within 1% in probability (0.001% on the photos tested so far).
- **Model packs, checked.** The groups you choose are read from Imai's model folder, every file
  checked against its checksum; a missing or damaged group is named, with the command to
  download it again.
- **`imai-cli accuracy <folder>`** scores the installed packs on folders named by species (or
  group/species, `others`, `no animal`): first guess, top 3, sorted without asking and
  how often that was right, check, missed, no animal and speed, per group and overall, with
  and without the place list. `imai-cli identify` and `imai-cli models` are new too.
- **A complete offline package.** One folder with the program and every model: no installer, no
  download, no network. Drag a folder of sorted photos onto `Check my photos` for the report.
- **Finds more animals.** The detector is now MegaDetector v5a, the one Vaanam uses: it found the
  animal in 57 of 73 test photos where the one before found 36.
- **Birds from AviList**, the checklist eBird, IOC and BirdLife now share, with an open licence.
  eBird names and codes still work. Birds that lately moved genus (Shikra, Besra, the bitterns) are
  no longer called unusual where they are common.
- **Picks of a moment decide together.** A very sure sharpest frame settles its moment; otherwise
  up to three frames are weighed as one, and frames that surely disagree are left to you.
- **An optional second opinion, from the AI you choose.** Gemini, Claude, ChatGPT's models, Mistral,
  Grok, OpenRouter and others with your own key. Only photos Imai is unsure of are asked about, with a
  small crop, the region and the month. An answer counts when it agrees with one of Imai's guesses
  or is very sure, and is usual for the place. If the AI fails, the offline answers stand.
- **Picks are never brushed off.** When the detector finds nothing and there is no focus point, the
  whole frame is looked at, and the photo is left for you to check instead of called empty.
- **Proper English names** for mammals: the name most lists agree
  on, not the first one found; the others are understood too.
- **Fixes from a whole-code audit.** Cleaning up leftover temporary files no longer looks
  inside a folder mounted within the output folder (it could have removed a file from the
  card if the card was mounted there). When an import has to number a copy because the name
  is taken, the backup copy gets the same number.

## Unreleased — 2.0.0-alpha.5 photographer's aids

Imai 2 now does everything Imai 1.x did for culling (see `docs/PARITY.md`).

- **Bursts, looked at your way.** At the start you choose, with pictures, what Imai changes to when you come to a burst:
  the faces *before, now and next* beside the photo; a *row of faces* with a bar of sharpness for each; two at a time,
  where *the better one stays* (← → and ↑ for both); or *all faces, then a shortlist* shown large. Single photos keep the
  filmstrip. W changes the view at any time.
- **A start in four steps**: the keys, a key for an AI, the basic settings, and the view for bursts. Each comes only until
  it is answered (the keys until you turn them off); all of it is in Settings too.
- **A suggested keeper in each burst, if you like.** Switch it on in the window where you choose how to look at bursts. A
  small picture beside Info shows the frame with the clearest eye in the sharpest face, and stays until the burst is over.
  Enter keeps it and rejects the rest, in one step you can undo; nothing is decided by itself. Without a frame whose face
  and eye are both sharp, Imai says so instead of guessing. Among the good ones it learns which you like.
- **Back up a card, a folder or a whole drive.** Copies everything to a folder you choose, with its own names, folders and
  dates, each copy checked. It starts only if everything fits. Run again, it copies only what is new. After a card it says
  where the photos are and asks whether to cull them, once every file is safe.
- **Cull from the card itself**, if you choose to, without a copy. The card is only read.
- **Fixed:** keys pressed while a box lay over the photo could decide the photo behind it. Stop now stops within a large
  file. Imported files keep their own dates.
- **Faces are found while the card is still copying**, so more is ready when you start to cull.
- **RAW or JPEG.** Cull RAW and keep RAW, cull RAW and keep RAW with the camera's JPEG, or cull JPEG and keep JPEG.
  A folder that holds only the other kind offers to change over.
- **Told of a newer Imai.** Imai looks for one at every start and offers the installer for download in your browser. Turn it
  off in the basic settings, or look yourself: Preferences → Check for updates.
- **Name your picks (Ctrl+N).** After culling, one button names the picks on your computer,
  nothing sent anywhere. The picks of a moment get one name. Sure names can be confirmed all at
  once; for the others choose from up to three guesses (1, 2, 3; Enter takes the first), search
  another name or type your own. Up and Down go from moment to moment. Type a town, or leave it
  empty to use the photos' GPS, and species seen there are preferred. Names are remembered, and
  you can stop at any time. Needs the full package with the species models inside.
- **A folder with a folder for each day opens with all its photos.** Opening the folder an import had filled showed
  nothing, and called Imai's own two lists "skipped files". Photos in the folders inside are now found by themselves.
- **Sharpness is judged on the animal's face, at full size.** It was measured on a smaller picture and took in the ground
  behind the animal, so a blurred bird on crisp gravel was called sharp. The face is now told from what is behind it by
  its colour. Imai says *the face is sharp*, *soft*, or *not sure*; without a face it says nothing.
- **A best frame only when one clearly is.** The star needs a sharp face and a clear lead over the next frame. Frames
  that look alike get none.
- **The Close-up follows the face**, wherever the camera focused. Drag it to look around; click a spot to see that spot at
  100 %, click again to go back; double-click lets it find the face again. Where you put it is kept for the whole burst.
- **Very thin yellow circles** around the face and the eye in the Close-up. The button beside Info, or O, turns them off.
  They are left out where Imai is not sure it is a face.
- **The mouse wheel zooms** the photo where the pointer is, up to 400 %. Drag to move it.
- **Back to where you were.** After you click another photo in the filmstrip, the button at the top (Ctrl+Backspace)
  returns to the photo you were culling.
- **A burst as a grid of faces (T), if you like it.** Every frame of the burst side by side, each cut
  to the animal's face. Click those to keep, press Enter, and the rest are rejected as one step
  that Ctrl+Z takes back. Turn on *Open each burst as a grid of faces* in Settings or Options to
  have each burst open that way.
- **Zoom to the face (D).** The face fills the window and stays that way from photo to photo.
- **You see what you decided.** A short green or red note names the photo just kept or rejected.
- **How much is left.** The status bar shows the photos left and about how long they take at your
  pace; breaks do not count.
- **The star learns which frame you keep.** From the bursts in which you kept some frames and
  rejected others, Imai learns what decides it for you, such as whether the eye shows. It is tested
  on bursts it was not taught, and used only once it does better than "the sharpest face". A softer
  face never gets the star for it. The Info panel says when a sharp face is less sharp than
  those you usually keep.
- **Fixed: nothing could be pasted.** Copy, paste and the links to AI apps did nothing in the
  Windows app. An API key can be pasted now.
- **Sorting stands on its own.** *Sort a folder…* on the start page and in the File menu sorts any folder
  by species, culled or not: a shoot, or the folder its keepers are in. *Sort the keepers…*
  (Ctrl+Shift+N) does it for the open folder, and Field Notes have a *Continue to sorting* button.
- **It can be left and taken up at any step**, also when Imai was closed or the drive was away: *Resume
  sorting* in the status bar shows what is done and what comes next.
- **First, where were they taken?** Say it as you would to a friend: *Wild Ass Sanctuary, Little Rann of
  Kutch*, *Masai Mara*, *Kabini backwaters*, *my farm in Pollachi*. Imai knows more than 2,000 birding
  and safari places by the names people use, 39,000 national parks, sanctuaries and reserves in 192
  countries (9,800 in India), every state and country, and 150,000 towns, all without the internet.
  Misspelt and misheard names are understood too (*Ambosali* is Amboseli). It says which place it
  understood, and offers others with a click. Before, only towns were known, and with any other place the
  names were not checked against what lives there.
- **Birds do not stop at borders.** Species recorded in the country count first, then those of the
  countries around it (migrants and strays), then the rest of the world. None is ruled out; one that is not
  known from the country is always left for you to check.
- **Then the ones left to name**, by yourself or with an AI, each going to its folder by itself.
- **Then species by species.** All photos of a species beside each other. When they are right, Enter
  accepts them. Click a wrong one and say what it is: that file alone moves to the right folder,
  whatever burst it is from, and Imai learns from it. *I do not know* leaves it to be named later;
  it never goes back to the wrong species by itself.
- **Show Imai the face.** When the Close-up misses a face, drag it there and press *This is the face*: the whole
  burst is measured again there, so sharpness and the star are right, and Imai learns where faces are. What it learned
  is used only once it finds more faces than before on photos it had not learned from. A double click takes it back;
  Settings → Learning says how far it is and can forget it.
- **Names go by where you are, not only by the country.** Imai knows what has been recorded in the field in your part of
  the country, and how often, for birds, mammals, reptiles, amphibians and butterflies, without the internet. Tried on
  636 field photos from India and Africa that it had never seen: the first guess was right for 85 % of the mammals
  (77 % before) and 86 % of the birds (82 % before). A Blackbuck is no longer taken for Eld's Deer, which lives in
  Manipur. What is rare where you are is left for you to check.
- **Better names for some mammals.** The wild Gaur is no longer called "Domestic Gaur"; the Nilgiri Tahr and the
  mongooses have their present scientific names; Rhesus Macaque, Chinkara, Caracal and Binturong go by those names.
- **The season counts.** With the place and the date known, a bird that is hardly ever recorded there in that month,
  such as a winter visitor in June, is less likely to be suggested, and is left for you to check. Works without the
  internet, from GBIF's records.
- **The Close-up is on the face when a photo comes up.** Imai looks for the faces of the next photos first, from the
  moment a folder is open, instead of after the whole folder was measured, and has their Close-ups ready before you get
  there: more of them on a slower computer.
- **Where you put the Close-up, and how close, goes with you**: it follows the animal through the burst and on to the
  next bursts, until a face is found there by itself. The mouse wheel zooms in it. The focus point is always shown, with
  an arrow at the edge when it is elsewhere in the photo. Double-click goes back to finding the face.
- **Picks after sorting are taken in.** Keep more photos of a sorted shoot, and a bar over the photo leads to Field Notes,
  which looks at the new ones, and to sorting, which puts them with their species or in a folder of their own. They are
  marked *New* and come first.
- **What comes next is said at the top**, over the photo, after culling and while sorting is not done.
- **A window for the key of an AI** opens before the shortcuts until there is a key, with the steps to get one from
  Google, OpenAI or Claude.
- When looking over a species, the right button enlarges a photo and brings all of them back.
- **A sorted shoot has three folders: Birds, Mammals and Others**, with the species inside them. What still needs a name
  waits in *To name* inside the one it seems to belong in, no longer in a fourth folder, and folders left empty go. The
  last page of the sorting says how many photos and species are in each.
- **Nothing goes missing after a crash or a power cut.** If Imai was stopped in the middle of saving or sorting, it now
  compares the keepers folder with its own record the next time: a keeper whose copy is not there is copied again (before,
  it could be missing without a word), and one that was just being moved is found instead of copied twice.
- **Very large folders are quicker.** With 10,000 photos a decision takes about half the time it did.
- A full drive, or a keepers drive that was pulled out, is told in plain words and what to do about it.
- **Naming goes on where it stopped.** If Imai was closed in the middle of naming, or you picked more photos since,
  *Sort the keepers* carries on with the rest by itself instead of asking you to name them.
- **Fixes from a second audit.** A double click in the species review shows the photo large and no longer
  marks it as wrong. A photo you pick after sorting goes to its species folder too when you go on with *Sort the
  keepers*. Sorting a folder you did not cull no longer teaches Imai that you keep everything. If you
  stop the save that sorting began, a later save only saves. With saving set to *When I save*, the copy of a photo
  you no longer pick is taken out. Species typed in Tamil, Kannada and other Indian scripts are spelt right in their
  folder's name. The small `._` files a Mac leaves on a card are ignored.
- **Calmer while you cull.** The models that look at photos are not loaded anew for every decision.
- **Only RAW files in the keepers folder**, and pre-capture frames, which exist only as JPEG: these are
  photos by default now. Both are settings. JPEGs an earlier version copied beside the RAWs are taken out
  with the next save, as long as the originals are still there.
- **About** has the link to Imai on GitHub.
- **Settings are in front** when they are opened from the Names window, which is there again when
  they are closed.
- **Nothing is passed over.** At the last photo Imai tells how many have no decision and brings them up one by one.
- **The filmstrip shows every photo when culling by groups**, with a heading over each burst and yours lit up; bursts begin
  at their first photo. The photo you are viewing is bigger than the others.
- **RAW files only.** A JPEG is never shown as a photo to cull, with a RAW of its name or without one, and only the RAW file
  of a pick is copied: the camera's JPEG used to go with it, so the keepers folder held a JPEG beside every NEF. JPEGs Imai
  copied there before are taken out when the folder is opened again, as long as the original is still in the folder you cull
  and nobody has changed the copy. Pre-capture bursts, which the camera saves as JPEG only, can be shown from Settings.
- **Another photo of the same name and size never costs an earlier one its copy.** If a camera's numbering started again
  and both went to one keepers folder, opening the second could remove the first one's copy. Both are kept now.
- **A splash while Imai starts**, with its maker's name, which is in About too.
- **No false alarm above the histogram.** For Nikon's High Efficiency files, whose RAW data Imai cannot open, it said
  *Embedded JPEG (RAW could not be read)* in orange, as if a JPEG were being culled. It says now that the photo is the RAW
  file, seen through the preview inside it.
- **A card is always copied first, then culled.** Put a card in and Imai offers to import it; a card opened as a folder
  brings up the import too. Everything on it is copied: the photos, videos into a *Videos* folder, and anything else into
  *Others*. When every copy is checked, Imai shows the folder the photos are in, and *Start culling* opens it. A folder on
  the computer is culled directly, as before. *Open card* is gone from the menu.
- **The folder is read first, then the photos are shown**, in their order, with a bar that says how far it is.
- **Videos and other files in a folder are not mentioned any more.** Only a photo that cannot be read is.
- **Folders can be made and renamed** where you choose where keepers and imports go (Ctrl+Shift+N, F2, right click), with
  Back, Documents, Downloads and OneDrive, and a button to open the place in File Explorer. The folder you select is the
  one that is taken. Nothing can be changed on a card or in the folder you cull.
- **Settings fill the window**, with *Save settings*, which asks whether to go back to the photos, and *Undo changes*.
- **Show all panels** also unfolds them, brings back the filmstrip and toolbar, and gives everything its usual size. It is in
  the Options menu too.
- **The boxes that ask something** are one size, in one place, one after the other; skipped files are told with an OK.
- **The Close-up shows why a face is soft.** A sharp face is shown close, as before, wherever the camera focused.
  When the face or eye is soft and the camera focused elsewhere, the view widens to both: a circle around the
  eye or face, a square where the camera focused, and a line in amber such as "Focus off the head · eye soft".
  Without a face it shows the whole animal. A click still shows 100 %, now at the eye when it was found.
- **A faster Close-up.** It makes only the part it shows rather than the whole 45-megapixel preview, so it
  appears about four times sooner, and the window no longer stops for a moment to hand 180 MB to the graphics card.
  (One test build ended when zooming into a Nikon Z 8 photo; fixed.)
- **All keys at a glance.** Imai shows every key in one window when it starts, sorted by what the keys are
  for. Turn that off in the window or in Settings; open it at any time with ?, F1 or from Settings. No key
  decides about a photo while the window lies over it.
- **Fixes from an audit of the culling.** Holding P, X, U or K down no longer races through photos you
  have not seen: one press, one decision. A double click decides one photo. K never rejects frames that a
  filter hides. With suggested rejects put last, bursts stay whole when you cull group by group. A damaged
  photo can no longer stop the others from being measured. If saving breaks off, Imai says so
  instead of showing "Saving…" for ever.
- **An import no longer says "Verified" when it could not read the whole card.** A folder on the card that could
  not be read was left out with a line in the log only. The import now names it and says it is not complete. Such
  folders are named under the skipped files when you open a folder to cull, too.
- **A better culling log.** It now says how each photo was decided (key, mouse, or K), how long you looked at
  it, and whether it was the starred one. File names only, on your computer only, as before.
- **Cull with the mouse (M).** Left click on the photo keeps it, right click rejects it, and the next
  photo comes as always. Only on the photo: everywhere else the mouse works as usual. The wheel button
  zooms. Off until you turn it on, with M, the mouse button in the toolbar, under Options or in Settings.
- **Imai learns how you cull.** Every pick and reject you make teaches it what you keep, in every
  shoot, on your computer only. After 200 decisions (40 of each kind at least) Autopick, if you turned it on, can pick as
  you do. It tests itself first on decisions it has not seen, tells you how often it agreed with you, and leaves
  the photos it is unsure of to you. It can be told to forget.
- **The panels keep their share of the window** at every size, and everything in them is always shown:
  text and pictures are made to fit, and nothing is cut off or scrolls. The toolbar and the status bar fit too.
- **Fixed:** measuring could wait for ever when only the last photo still needed its closer look, so the
  Field Notes never became ready.
- **Windows only for now.** There is no Linux package any more. Your photos, settings and marks are not
  affected.
- **A second AI in reserve.** If the AI you chose is down, refuses the key or is out of quota, another one of
  your choice can be asked instead. Off until you choose one. A garbled answer is asked for once more, and an AI
  that fails six times in a row is left alone.
- **Cull group by group.** Photos taken in one burst are a group. The filmstrip opens one group at a time
  and shows the others as stacks with how many photos they hold, so you see what comes next. The best
  frame has a star. When every frame of a group is decided, the next group opens by itself, at its best
  frame; groups you passed over come round again at the end. K keeps the best frame and rejects the rest of the group; Page Down
  and Page Up go to the next and previous group.
- **You choose how to cull.** Imai asks once, with the first folder: group by group, or all photos as
  before. Change it with G, under Options, or in Settings.
- **Ask an AI about one photo.** In the Names window, one button asks the AI you chose about the photo
  shown and puts up to three suggestions first, for you to choose from. Nothing is asked by itself
  unless you turn that on.
- **Or use any AI app, without a key.** "Copy for an AI app" copies a small cut of the animal, then a
  ready question, to paste into Claude, Gemini or ChatGPT. Paste the answer back and Imai finds the
  species in it.
- **When culling is done, Imai does the rest.** Once every photo is decided (or with Ctrl+S if you leave
  some), the keepers are saved, Field Notes open with "Done" and how many were saved, and one
  question follows: start sorting into species folders, or stop here. Can be turned off in Settings.
- **Asked only once where keepers go.** Every shoot then gets a folder of its own in there, named by its
  date and folder, such as "2026-12-26 Kabini".
- **Search my photos (Ctrl+J).** Add the folders where you keep your photos, then type what you are
  looking for: "kingfisher in flight", "two elephants". Imai looks through the folders once, on
  this computer, while you are not culling; the names of your species folders help. A click opens
  the photo in its folder. Your photos are only read and nothing is sent.
- **Is the eye sharp?** The best frames of each moment and your picks are looked at again at full
  size, on the eye itself. Info says whether it is sharp, soft, soft while the face is sharp, or
  not seen (closed or turned away). A soft eye lowers the score, decides the best frame in focus,
  and is brought up in the last pass.
- **What the animal does.** In flight, with young or fighting is shown in Info, and Filters and Search can show only
  those photos. It is a guess, meant for finding photos, and never changes a score.
- **Progress over the months** (File → Progress): sharp, out of focus and smeared photos month by
  month, and where focus is missed: by lens, shutter speed, size of the animal and autofocus mode.
- **An installer** for Windows, with every model inside: nothing to
  download, no administrator needed. "Cull with Imai 2" can be added to the right-click menu of
  folders and cards. Imai 1.x stays beside it. See `docs/INSTALL.md`.
- **Fixed: Imai 2 could close at once on Windows.** Where Windows drew the window with Direct3D 12,
  its compiler refused the focus-peaking drawing and the program ended. A driver that refuses it
  now costs only the overlays. A crash is written to the error log.
- The graphics card can be turned off for finding animals, in Settings.
- **A log that helps improve Imai.** File → Open log folder shows it. `culling.….jsonl` holds, for
  each photo you decided, what Imai thought (score, focus, face, best of its burst, name) next to
  what you did, and how long things took. File names only, never folders or GPS; nothing is sent.
- **The animal's face, always in view.** The Close-up panel on the right finds the animal's head
  and shows the whole of it for every photo; a click shows it at 100 % and back. Until the head
  is found it shows the focus point. Sharpness is now judged on the face, not the whole body, so
  a sharp wing no longer hides a soft eye.
- **Everything runs behind your culling.** Scores and Field Notes are worked out in the
  background, and wait whenever a photo is loading or you are moving through the photos. The
  status bar says quietly when Field Notes are ready. They open once, when you have decided
  every photo or saved your picks (you can turn that off). In a burst Imai follows the animal from frame to frame
  instead of searching every frame anew, which is about ten times quicker for those frames.
- **RAW first.** A folder with RAW files shows its RAW files; JPEGs without a RAW are left out,
  except pre-capture frames, and the status bar says how many. Settings can show them all.
- **Show photos by score**, or the weakest first, in Filters (Ctrl+F).
- **Weights that follow your taste, if you like.** Off at first. After 40 bursts Imai can shift
  the weights of the score a little towards what your own picks had in common.
- **Two Imai windows no longer disturb each other.** A folder open in one is not opened in the
  other, and only the first window keeps the settings.
- **A quality score out of 100.** Imai scores every photo in the background while you cull:
  sharpness on the animal's face counts 60, light 20, framing 10 and size in the frame 10, and a photo
  that is out of focus never scores well however good the light. ISO is shown but never counted.
  The score is on the filmstrip and, part by part, in Info. Field Notes gives your keepers a score
  as a whole and shows what share of the photos you kept, which does not count in it: every
  moment counts once, however long the burst.
- **The best frame of a burst in focus.** Compared on the animal itself, the closest ones again
  at full size, and marked "Best focus" in amber; Info names the best of a burst of several
  moments.
- **Autopick, only if you want it.** Off until you turn it on in Settings. Then File → Autopick
  (Ctrl+K) shows how many photos it would pick, reject and leave to you, and does it when you
  say so. It never touches a photo you decided or a moment you began, never rejects a whole
  moment, marks its choices "Auto", and one Ctrl+Z takes all of it back.
- **Field Notes for your next shoot (Ctrl+T).** Once you have culled, Imai looks
  at what you kept and what you rejected and shows where photos were lost: out of focus,
  smeared by movement, blown highlights, or sharp but not chosen. It gives at most three
  lessons, each with its numbers, your own photos and one thing to try, with charts of sharp
  photos by shutter speed, ISO, focal length and autofocus mode, a map of where you focused on
  the animal, how much brighter you could have exposed, and progress from session to session.
  A high ISO is never held against you: grain can be reduced later.
  All on your computer; your photos are only read.
- **Imai learns from you.** Each name you confirm or correct helps with the next photos, at once
  in this folder and later in others: photos that look like it get your name first. It never
  sorts a photo by a look-alike without asking. Everything stays on your computer; Settings
  shows what was learned and can forget it.
- **A second opinion, if you want one** (Settings, off at first). Imai can ask an AI of your
  choice about the picks it is not sure of: Claude, Gemini, ChatGPT and others with your own
  key, or an open model on your own computer. Settings says exactly what is sent. Your key is
  kept in your system's password store, never in Imai's files.
- **Sort into species folders.** In the Names window, one button puts the copies of your named
  picks into `Picks/Birds/Indian Pitta` and so on; those still to check go to `Picks/To name`.
  Imai moves its own copies, so it takes a moment even for large RAWs and the card need not be
  in. A photo you have already edited stays where it is with its edits, and Undo sorting puts
  everything back. The originals are never touched. A session with sorted photos cannot be opened by an older Imai 2 alpha.
- **Quit asks first** when keepers are still being copied or imported, or when your picks have
  not been copied to an output folder yet, whether you use the menu, Ctrl+Q or the window's own
  close button. Your marks are always kept.
- Settings and About open side by side instead of one covering the other, and the Options menu
  and toolbar show the right keys for the focus point (A) and the Histogram (Shift+H) and Close-up (/) panels.
- **Moments.** A burst (frames from one camera, each within 0.7 s of the last; adjustable in
  Settings) splits into moments where you paused or where the focus point jumped across the
  frame. Info says which moment you are in and why it began ("a 0.40 s pause"). Pre-capture
  frames and the frames after the full press are one burst and one moment, JPEG and RAW
  together. Two bodies are kept apart.
- **Sharper scores.** Sharpness is measured at the focus point and across the frame on the
  screen preview, with a measure chosen by test (Tenengrad), and scored against each camera's
  own frames so scores compare within a shoot. Measurements are kept, so a folder opened again
  is not measured again.
- **Suggested frame (amber).** In each moment the sharpest frame is suggested, unless it is
  soft; nothing is decided for you. **J** jumps to it; **K** keeps the current frame and
  rejects the rest of the moment (picks you made stay picked; one Ctrl+Z undoes it).
- **Compare (C)** pins the suggested frame first (Shift+C pins the current one) beside up to
  three more of the moment, zoomed and panned together; Shift+P / Shift+X decide the pinned
  frame. It closes when the moment ends. **Survey (V)** shows the whole moment, Z zooming each
  frame to its own focus point; **B** shows the whole burst, moment by moment.
- **Focus peaking (E)** and the **clipping view (H)**, drawn on the GPU over the photo, in
  every view. Peaking's colour and sensitivity are in Settings.
- **First pass** (Settings, on by default): suggested and soft frames are marked. Optionally,
  soft frames wait at the end of the filmstrip as suggested rejects; nothing is copied until
  you confirm them (Ctrl+Shift+A).
- **Last pass (Ctrl+L):** a review of picks that are soft, softer than another pick of their
  moment, or blown, and of photos still undecided; click one to go there, or put flagged picks
  at the end of the filmstrip (dashed red).
- **Filters (Ctrl+F)** by ISO, lens and capture time, with the decision filter; Ctrl+Shift+F
  clears them.
- **R** renders the frame from its raw data, to see what the sensor recorded. **Ctrl+E** shows
  the output folder; **Ctrl+Shift+O** changes it. **N** goes to the next undecided photo.
  Reopening a folder starts at its first undecided photo.
- **Keys as in Imai 1:** A focus point, F fit, L keep the zoom between photos, S filmstrip,
  Ctrl+1/2/3 for 100/200/50 %, / the Close-up panel, Shift+H the Histogram panel. B, C and V
  change meaning from alpha.4 (keep best moves to J then K).
- Blown highlights join the scorecard. The settings window scrolls on small screens.

## Unreleased — 2.0.0-alpha.4 culling

- **Culling from the keyboard:** P picks, X rejects, U clears, moving on after each decision;
  1–5 give stars (0 clears) and 6–9 give a red, yellow, green or blue label (the same key again
  clears it). Ctrl+Z undoes and Ctrl+Shift+Z or Ctrl+Y redoes, for single marks and for
  "mark all shown". The toolbar shows the photo's stars and label, both clickable.
- **Filters with counts** in the toolbar: All, Unmarked, Picks, Rejects, and a menu for
  "3 stars or more" and each label. The filmstrip and arrow keys follow the filter.
- **Your picks are copied as you cull.** The first decision asks where keepers go; each pick is
  then copied into `Picks/` in that folder at once, read back from the drive and checked, with
  its JPEG and an XMP sidecar holding the stars and label (Lightroom, Bridge and darktable read
  it). Change your mind and Imai moves its copy; clear a mark and its copy goes. An XMP already
  on the card is copied and merged, keeping every tag another program wrote. Prefer to copy at
  the end? Settings → Saving → "When I save". Rejects can be copied too, into `Rejects/`.
- **Never silent:** the status bar names every file copied, updated or removed; click it for the
  whole list. Anything that fails stays in a red banner until you dismiss it.
- **Pick up where you left off:** the marks and the list of copies live in the output folder
  (`imai-session.json`), so reopening the folder or card resumes there, and photos marked while
  the drive was unplugged are copied when it is back. Decisions from 2.0.0-alpha.3 carry over.
- **Import from a card** (Ctrl+I): copy a card to your photo folder and, if you like, a backup
  folder, renamed `2026-12-01_0001_DSC_0001.NEF` (or your own pattern from {date}, {seq} and
  {name}), a folder for each day, RAW and JPEG kept together. Photos imported before are skipped.
  Progress, speed and a verify result are shown, and the card is never changed. Opening a card
  to cull it directly is now File → Open card.
- **Safer copies:** Imai only ever replaces or removes files it wrote itself and that nobody has
  changed since; a file of the same name that isn't Imai's gets the next free number
  (`DSC_0001-2.NEF`) instead of being touched. Every pick is saved, including pre-capture JPEGs
  hidden by the Standalone JPEGs setting. Leftover temporary files from a crash are cleaned up.
- **Panels sit beside the photo, never over it:** Histogram, Info (camera, lens and exposure)
  and Close-up are stacked in a panel on the right, in that order. Each folds to its header or
  closes (the toolbar buttons bring it back), and the choice is kept. Panels no longer float.
- **Faster on cards:** each card file is read once for its preview, details and histogram, and
  the Close-up waits a moment on a photo before decoding its full preview.
- **Sidecars for your editor:** Settings → Image editors asks which programs you edit in
  (Lightroom Classic, Camera Raw, Capture One, darktable, digiKam, Photo Mechanic, ON1 or other;
  tick as many as you use). Most read `DSC_0001.xmp`; digiKam gets `DSC_0001.NEF.xmp` and its own
  colour-label field; Capture One also gets its colour tag. Changing the choice updates the
  sidecars Imai already wrote.
- **The histogram is from the RAW data.** The camera's JPEG is used only when the RAW can't be
  read, and the line above the graph says which one you are looking at.
- **Sharpness:** every photo gets a score out of 100, measured at the camera's focus point (or the
  middle of the frame), shown in the filmstrip and in Info. Frames shot within a second of each
  other form a burst: a line joins them in the filmstrip, the sharpest is marked "Sharpest",
  and Info says "frame 4 of 24 · sharpest: DSC_8100". Scoring runs in the background, the
  photos around you first.
- **Resize everything:** drag the right panel's left edge or the filmstrip's top edge (a thin
  line shows on hover; there are no buttons). Thumbnails grow with the filmstrip, the histogram
  and close-up fit the panel, the photo takes the rest, and the shares are kept.
- **The filmstrip keeps the shown photo in its middle,** right under the photo.
- **Keep best (B):** in a burst, picks the sharpest frame and rejects the rest in one step
  (one Ctrl+Z undoes it), then moves past the burst. Frames you already picked stay picked.
- **Compare (V):** up to four frames of a burst side by side, each with its sharpness score,
  zoomed together (Z or double-click goes to 100 % at the focus point; drag pans them all).
  Click a frame to pick, reject, rate or label it. Esc or V goes back.
- **Session scorecard:** when a save finishes, and any time from File → Session scorecard. It
  totals the session (photos, bursts, kept, rejected, keeper rate, skipped files, time span)
  and shows kept against rejected by lens, body, focal length, shutter speed, aperture, ISO,
  exposure compensation, AF-area mode, burst, pre-capture, time of day and sharpness, with
  plain findings such as "Shutter speed, 1/250 s: 6 of 30 kept (20 %), fewer than the
  session's 50 %", only when there are enough photos to mean something. Save it as CSV and
  JSON into the output folder.
- **Fixes from an independent review:** a second card with the same file names no longer takes
  over the first card's marks or copies; Imai never removes anything outside `Picks/` and
  `Rejects/`; an output folder that is a drive's mount point is refused; a sidecar Imai wrote
  and you deleted is written again; an import stopped part-way keeps its numbering, and a backup
  that failed is retried next time; opening an output folder no longer pauses the window.

## Unreleased — 2.0.0-alpha.3 viewer

- **Open a folder or a card** (File → Open folder, Import card, or `imai <folder>`), with
  subfolders if you like, in Imai's own folder chooser that lists your cards and drives.
- **Every RAW, and every JPEG without a RAW**, so pre-capture bursts saved as JPEG are always
  there, in time order with the RAWs, marked JPEG and Pre-capture. A RAW's same-name JPEG stays
  hidden and is saved with it. Settings → Standalone JPEGs: All, Pre-capture only or Off.
- **Skipped files** (videos, broken or unsupported files) are listed in a pop-up when the folder
  is read, with the reason for each.
- **Fast:** photos are decoded ahead of you (the next three and the previous one), so moving on
  shows the next photo at once; caches size themselves to your computer's memory.
- **Loupe:** fit, 100 % and 200 % at the focus point or under the cursor (Z, Ctrl+plus and
  minus, Ctrl+0, double-click), drag to pan, hold Space to peek at 100 % at the focus point,
  F to show or hide the focus box.
- **Filmstrip** at the bottom with the current photo centred and pick (green) and reject (red)
  borders; smooth with thousands of photos.
- **Panels:** Info (camera, lens, exposure, date, GPS, focus mode), Histogram (RAW where the raw
  data can be decoded, otherwise the camera JPEG's, and labelled so) and Close-up (100 % at the
  focus point). Move them, fold them, or dock them to the right edge; Imai remembers where.
- **Pick, reject, clear and undo** (P, X, U, Ctrl+Z), moving on after each decision; decisions
  are kept between sessions.
- **Save keepers** (Ctrl+S): each RAW (and its JPEG) or pre-capture JPEG is copied and verified;
  a summary says how many were saved and how many files are only on the card. When the input is
  a card, a banner reminds you that it is not backed up; if the card is pulled out, Imai says
  so and lets you resume saving when it is back.
- **Keyboard first:** every action has a key; press ? for the shortcuts sheet. **Settings**
  window for theme, motion, cache size, read-ahead, standalone JPEGs and panel defaults, all
  saved.

- Viewer fixes from the independent audit: photos with very large previews (Nikon Z 8 and
  Z 9) no longer stop Imai at 100 % or in the Close-up; a photo you go back to quickly no longer
  stays on "Loading…"; Ctrl + wheel zooms the photo; Reset panel positions works at once;
  folders with some undated photos sort reliably; opening another folder never freezes the
  window or interrupts a save in progress.

- Keeper copies are now checked against the card before they are named; Imai tells you what
  is still only on the card. Each copy is read back from the drive and compared with the
  original, an `imai-checksums.csv` list is kept in the output folder, saving again skips
  keepers already there, and a save interrupted by a removed card can be resumed.
- Saving never copies another card's photos in place of your keepers: if a keeper is missing or
  different when you save or resume, it is listed as not copied.

## Unreleased — 2.0.0-alpha.2 RAW engine

- Imai now keeps an error log (`errors.YYYY-MM-DD.jsonl` in its log folder): every warning and
  error with what Imai was doing, on which file, camera and format, and why it failed. It stays
  on your computer; send it with a problem report to help fix it.
- Every photo now has a histogram: from the raw sensor data where it can be decoded, otherwise
  from the camera's JPEG (for example Nikon HE and HE*, whose licensed codec has no open
  decoder), labelled so you always know which you are looking at. The RAW histogram is also
  several times faster.
- The AF-area mode (for example Single, 3D-tracking or Auto) is now read for Nikon, Canon and
  Sony, ready for the session scorecard.
- Nikon Z 8 files now show their compression (Lossless, High Efficiency or High
  Efficiency*) correctly; newer Z bodies store it in a different place from older cameras.
- Imai 2 reads every common RAW format without decoding it: NEF (including HE and HE*), NRW,
  CR2, CR3, CRW, ARW/SR2/SRF, RAF, DNG (including GoPro GPR), ORF, RW2, RWL, PEF, SRW, IIQ,
  MOS, MEF, 3FR/FFF, ERF, KDC/DCR, MRW and X3F, plus camera JPEGs. Other RAW files that the
  built-in RAW decoder knows are recognised too. Videos, sidecars and broken files are skipped,
  never decoded.
- It finds the largest embedded preview and a small thumbnail in a few microseconds, and
  shows a 320-pixel thumbnail of a 45-megapixel Nikon file in under a millisecond.
- It reads the camera, lens, exposure, capture time to a fraction of a second, GPS and burst
  details, and where the camera focused (Nikon, Canon, Sony), placed correctly on rotated
  photos. Nikon pre-release capture frames are flagged, in JPEGs too.
- Files with no usable preview inside get one developed from the raw data, and if the largest
  preview inside a file is damaged, the next largest is shown instead.
- Photos on a memory card are copied into memory before they are read, so pulling the card
  out by mistake cannot crash Imai. Nothing is ever written to the card.
- A focus box is shown only where Imai is sure where it goes: not in automatic AF-area modes
  (Nikon Auto-area, Canon Auto, Face + Tracking and Whole Area AF, Sony Wide), where the
  recorded point can sit beside a moving bird; not for Canon compacts; and for Sony without a
  box size unless the camera marked it valid.
- Built and tested on Windows and Linux; the code is ready for macOS, which comes later.
- `imai-cli inspect <file>` prints everything Imai reads from a file as JSON.

## Unreleased — 2.0.0-alpha.1 Foundation

Imai 2, a rewrite in Rust for Windows and Linux, begins. Imai 1.x stays the version to use.

- A new Imai window with its own look: Inter type, graphite dark and light themes that follow
  your system, one muted-blue accent, and the Imai 2 logo and icons. Animations stay off when
  your system asks for reduced motion.
- A menu bar across the top: **File** (Open folder, Import card, Quit), **Options** (Shortcuts
  panel, toolbar, status bar, full screen), **Preferences** (theme and motion, plus a Preferences
  window with Ctrl+,) and **About** (version, licence and credits). Shortcuts are shown spelled
  out, such as Ctrl+O, or Cmd+O on a Mac. Escape closes the Preferences and About windows.
- **About → Licences and credits** opens its own window with Imai's licence, the credits and
  the full licence text of every open-source library Imai is built with. The same text ships
  as THIRD-PARTY-NOTICES.txt beside every download.
- An empty start screen ("Open a folder or card", Ctrl+O) and a Shortcuts panel (F1). Opening
  folders comes in the next update.
- The safety core: every file Imai will write goes through one guarded writer that refuses to
  touch the folder or card you cull, never overwrites, and writes through a temporary file.
  Tests check the input is byte-identical after every operation.
- Logs are kept in `%LOCALAPPDATA%\Imai\logs` (Windows) or `~/.local/state/imai/logs` (Linux).
- The 1.x Python app moved, unchanged, into `legacy/` and still builds.

## Unreleased (1.x) — 1.6.0 Places and lists

- Where a photo was taken: its GPS, or a typed place ("Valparai", "Kandy LK", "10.32, 76.95"),
  matched offline against about 150,000 towns (GeoNames).
- Soft place lists: species recorded in the country (offline, from GBIF) or, if you allow it,
  within 100 km (GBIF, online, cached). A listed bird becomes likelier and an unlisted one 20 times less
  likely, never impossible. A best guess that is unusual for the place always goes to *Check these*.
- The accuracy test takes `--place` or uses each photo's GPS. It reports results with and without the
  place list.
- Model pack v2 adds the gazetteer, the country lists and the GBIF name links.

## 1.5.0 — Engine

Bird identification engine, not yet in the app's window.

- New `imai/birdid` package. MegaDetector finds the bird, preferring the one under the camera's
  focus point. The crop is compared by BioCLIP 2 against every bird species in the eBird list.
  Results are sorted into *identified*, *check these* or *no bird*. Uses ONNX Runtime with the GPU
  where available, and falls back to the CPU.
- One frame per burst, the sharpest, is identified, and the answer is shared with the rest.
- Model pack download, with SHA-256 checks and safe file names, into Imai's own model folder.
- `tools/build_model_pack.py` (run in CI) builds the pack. It checks the ONNX encoder against the
  original model before publishing.
- `tools/accuracy_test.py` scores the engine on photos sorted into species folders.

## 1.4.0 — Groundwork (2026-12-14)

No change to how Imai looks or works. This release prepares the code for bird identification
and for outside review.

- The main window code is split into seven files by concern; every function moved unchanged.
- Lint (ruff) and type checks (mypy) set up in `pyproject.toml`, and the code now passes both.
- New automated tests for sessions, copies, undo, ratings, the write guard, card import and bursts.
- Every pull request now runs lint, type checks, tests with coverage and the GUI test on
  Windows, macOS and Linux, with screenshots.
- New documents: ARCHITECTURE.md, SECURITY.md (every place Imai writes), docs/AUDIT-CHECKLIST.md,
  CONTRIBUTING.md and this changelog. Licence header on every source file.

## 1.3.0

- Licensed under GPL v3 or later; repository made public; README rewritten.
- macOS build (.dmg) added alongside Windows and Linux.

## 1.2.x

- Close-up panel, hold-Space peek, focus peaking, RAW histogram (LibRaw), survey view.
- Card import with backup, date folders, renaming and optional checksum check.
- Automatic first pass and last pass, with options in Settings; auto-culled frames move to the
  end of the filmstrip; green / red / amber borders.
- Slimmer toolbar and compact side panel.

## 1.1.x

- Burst grouping, sharpness score, Nikon focus point, clipping overlay.
- Compare view with the sharpest frame pinned; star ratings and colour labels as XMP; filters;
  card cache.

## 1.0.x

- First release: embedded-preview viewer, P / X to copy into Picks / Rejects with auto-advance,
  zoom, metadata panel, filmstrip, Windows installer.
