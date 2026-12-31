//! F1 help texts: per-mode text, line parsing, filter and footer-key lookup.

use crate::app::Mode;

pub const HELP_MAIN: &str = "\
Type to filter this help, Up/Down select, Enter runs the key.

== Highlights ==
F9              menu with all features (when keys are eaten)
Ctrl+D          bookmarks (Insert adds this directory)
Ctrl+Z          popular directories (most visited and recent)
Ctrl+Space      DIR SIZE (like ncdu): biggest files and dirs
                of the current tree, with % and bar
Ctrl+N          connections: SFTP / FTP / FTPS servers,
                Docker / Podman containers, Kubernetes pods
Ctrl+Shift+F    disconnect all: panels and tabs on a server go
                back to their local directory
Ctrl+P          PROCESSES (like btop / task manager), of the
                SSH server on an SFTP panel

== Navigation ==
Tab             switch panel
Enter           open directory, archive or file (default app;
                .log .csv .tsv .db .sqlite .sqlite3: tc's viewer;
                office .docx etc.: office app, Right browses zip;
                .age / encrypted .zip .rar .7z ask key or password)
Backspace       parent directory
Left            parent directory
Right           open directory or archive (office files too)
Up/Down         move cursor
PgUp/PgDn       page up / down
Home/End        first / last entry
Alt+Left        history back
Alt+Right       history forward
Alt+Down        directory history of the panel (also the 🕓 button
                top right of the panel; ★ next to it: bookmarks)
Alt+D           edit the panel path in its title (also a click on
                it); Enter goes there (relative to the shown
                directory), Esc cancels
Ctrl+Shift+C    copy the panel path (also the 📋 button in its title)
Ctrl+K          sync browsing on / off: entering a directory or
                going up repeats it in the other panel (local
                only; off when it cannot follow)
~               home directory
Ctrl+\\          root directory
Ctrl+R          refresh (also the free space shown in the status line);
                local panels refresh by themselves when files are
                added, removed or renamed (checked each second;
                a file growing in place needs Ctrl+R)
Alt+F1          drives for left panel
Alt+F2          drives for right panel
Ctrl+B          branch view: every file below this directory
                as one flat list (local panels; Esc goes back)
Ctrl+U          swap panels
Ctrl+T          new tab (also the ✚ button left of ★)
Ctrl+W          close tab
Ctrl+Shift+W    close the other tabs of this panel
Ctrl+Up         cursor directory in a new tab
Ctrl+Shift+Up   cursor directory in a new tab of the other
                panel (also Ctrl+Shift+Down)
Ctrl+Shift+T    reopen the last closed tab (local, last 10)
Ctrl+Shift+O    move the tab to the other panel (not the last one)
Ctrl+=/Ctrl+-   font size (saved)
Ctrl+PgDn       next tab
Ctrl+Tab        next tab
Ctrl+PgUp       previous tab
Alt+=           other panel to this directory
Ctrl+Left       right panel: cursor directory / archive into the left
                panel (inside an archive: its parent directory)
Ctrl+Right      left panel: cursor directory / archive into the right
                panel (inside an archive: its parent directory)
Ctrl+F3 Ctrl+F4  sort by name / extension (again: reverse)
Ctrl+F5 Ctrl+F6  sort by date / size (again: reverse)
Esc             clear filter, leave found list
Ctrl+F10        clear filter (show all files)
Ctrl+G          found list: go to the file's directory

== Mouse ==
Wheel           scroll the panel under the pointer, 3 entries
Click           cursor to the entry, activates the panel
Shift+click     select range from the cursor
Ctrl+click      select / deselect the entry (Cmd+click on macOS)
Middle click    open the directory in a new tab
Right click     menu: view, edit, copy, move, rename, delete,
                clipboard, same extension, properties, terminal
Double click    open directory / archive, view file
Drag entry      to the other panel: copy dialog (Shift held at
                the drop: move); a selected entry drags the
                selection; out of the window: copy to Explorer /
                Finder (Windows, macOS; local panels)
Drop from OS    files dropped from a file manager: copy dialog
                into the panel under the pointer
Click title     sort by name / ext / size / date (again: reverse)
Click F-bar     run the key shown on the label
Click menu bar  open the F9 menu
R-click tab     close the tab (not the last one)
Click cmd line  type a command, like :
✖ / Click out   close a popup (Esc); a running copy,
                scan or connect only by ✖
Shift held      F-bar shows only bound Shift buttons for this screen
Alt or Ctrl     Alt (Option) or Ctrl (Cmd on Mac) button bar instead;
                Alt+Shift and Ctrl+Shift bars too (empty when no buttons
                are bound); modifier-bar buttons work by mouse click
Shift+F10       the right-click menu by keyboard

== Colors ==
Dim entries     git-ignored (.gitignore, info/exclude, global
                excludes) and .git dirs; local panels only
Green entries   archive Enter / Right opens as directory
                (zip, tar*, gz, bz2, xz, zst, lz4, br, rar, 7z,
                cab, deb, rpm, jar, apk, age; local only)

== Selection ==
Insert          select entry, cursor moves down
Space           same; on a local directory also sizes it
Ctrl+L          size the marked directories (else the cursor
                one), one after the other; local panels
Shift+Up/Down   mark / unmark the entry and move on
Shift+PgUp/PgDn same for a page of entries
Shift+Home/End  mark up to the first / last entry; again on a
                fully marked range: unmark it
Ctrl+A          select all, directories too
Ctrl+Shift+A    unselect all
Alt+.           select files with the cursor file's extension
Alt++           same (Alt+- unselects them)
Alt+-           unselect files with the cursor file's extension
Ctrl+Shift+R    restore the selection dropped by unselect all or
                by leaving the directory (same directory only)
+               select by mask
-               deselect by mask
*               invert selection
Shift+F2        same as Ctrl+Y
Ctrl+Y          compare with the other panel and select, per
                panel, its own: newer + single (default),
                newer, single (only here), different + single,
                different (size or date); Enter repeats the last

== Search ==
a..z, 0..9      type a name to start quick search (any letter
                or digit); more letters, digits and . _ - narrow it
Up / Down       quick search: previous / next match
                Esc stops searching; other keys stop it and act on the
                cursor file (F-keys, Enter opens)
/               filter popup: name part, min / max size (10k, 5M),
                newer / older than (30m, 12h, 7d), file types of
                this directory (checkboxes; none = all; types and
                sizes hide directories). Tab / Up / Down move,
                Space toggles a type, Enter applies, Esc cancels.
                The filter ends on leaving the directory; Esc clears it
Ctrl+S          filter popup, as / (also Ctrl+F12)
Ctrl+F12        filter popup, as /
Ctrl+F          find files (also Alt+F7)
Alt+F7          find files
Ctrl+E          synchronize directories (left / right panel)
:               command line (Up/Down: earlier commands);
                Ctrl+C copy, Ctrl+X cut, Ctrl+V paste,
                Ctrl+O / Terminal button: terminal here
Alt+F8          command line with the last command
Ctrl+O          open a terminal in this directory (local panels only)

== Files ==
Typed target names (new file, pack, mkdir, copy/move target,
link, conflict rename, CSV export) trim whitespace at both
ends of the file name; parent folders stay as typed.
F3              view (media: preview)
Shift+F3        create a new file (asks the name) and edit it;
                remote: creates empty file remotely (never
                truncates), edits local temp copy, saved back
F4              edit (media: default application)
Shift+F4        edit in external editor; editor not found: opens
                Settings to set or pick (F2) one
F5              copy (Windows without symlink rights: directory
                links become junctions, file links copies)
Shift+F5        copy the entry in this directory under a new name
F6              move
F2              rename; with several marked: multi-rename
Shift+F6        rename
Ctrl+M          multi-rename: masks, counter, find / replace
F7              make directory; the cursor lands on it
F8              delete: y / Enter trash, p permanent,
                n / Esc cancel (remote panels: only p); also Delete
Shift+F8        delete permanently (no trash): p / Enter
                copy / move / delete over 1 s: progress of
                bytes, files, dirs with rates per second, ETA;
                Esc cancels
Ctrl+Insert     copy paths to clipboard (Alt+Shift+C)
Ctrl+C          copy files
Ctrl+X          cut files
Ctrl+V          paste copied / cut files here
Ctrl+Shift+F5   symlink to the cursor entry in the other
                panel's directory; asks the target, then the link
                path; never replaces; local panels only
Hard link       (F9 File) same for a hard link; files only
Alt+F5          pack marked entries (else the cursor one) in
                the pack dialog (F1 there): file name with the
                chosen suffix appended, editable folder (default
                the other panel's), type dropdown (zip, 7z, xz,
                tar.xz, tar, tar.gz, tar.bz2, gz, bz2; gz / bz2 /
                xz one regular file only and hidden otherwise),
                level dropdown where supported; Encrypt with
                password checkbox (above age) narrows Type to zip
                / 7z (AES-256) and adds a masked Password row;
                Encrypt with age checkbox narrows Type to tar.gz
                / tar.xz (and none for one file -> .age, suffixes
                .tar.gz.age, .tar.xz.age, .age) and takes a public
                key file (F2 Browse, Ctrl+Up / Ctrl+Down or ⏷
                history); checkboxes exclude each other; last
                inner type remembered (both start unchecked,
                password never saved); never replaces a file;
                local panels only
Alt+F6          unpack marked archives (else the cursor one) into
                a directory, by default the other panel's; refuses
                when a top-level name exists there; links skipped;
                if any .age archive is marked, one identity key
                dialog first (key + Folder together); encrypted
                .zip / .rar / .7z ask for a password too
Alt+Shift+F6    unpack each marked archive into a new directory
                beside it, named without the ending (logs.tar.gz:
                logs/); no question except identity key when any
                marked archive is .age, or password when a marked
                .zip / .rar / .7z is encrypted; refuses as Alt+F6
Alt+Enter       properties of marked entries, else the cursor
                entry (F9 File): Unix mode, owner, group;
                elsewhere read-only; local panels only

== Tools ==
Project on GitHub
                (F9 Tools) open tc's repository in the browser
Settings        (F9 Tools) daily update check on / off, font
                size, external editor (F2 picks it);
                uses HTTPS_PROXY, else the Windows system proxy
Delete config files
                (F9 Tools) delete tc's saved files: bookmarks,
                popular dirs, connections, histories, searches, session

== Quit ==
F10             quit";
pub const HELP_NCDU: &str = "\
== About ==
Scan runs in up to 8 threads; a popup shows files and
scanned / discovered directories.
Windows from 700 px wide show a treemap right of the list: tiles
sized by bytes, colored by file type; click selects,
double-click opens a directory; hover shows path, size
and file count of any tile. Right-click deletes the tile
under the pointer (see Del).

== Move ==
Up/Down         move cursor
PgUp/PgDn       page up / down
Home/End        first / last entry
Enter           open directory
Right           open directory
Backspace       parent directory
Left            parent directory
Tab             show and sort by size / file count (count
                mode treemap: dirs only by file count, 2 levels)
F5              rescan the browsed directory, totals above update
/               scan filter popup, Enter rescans from the top:
                Include: file masks counted (*.log,*.mp4),
                Exclude: file and dir masks left out, dirs not
                entered (.git,node_modules); a name without * ?
                matches exactly; Skip gitignored: .gitignore,
                .git/info/exclude, global excludes, no .git
                (local only). Title shows 🔍 filtered while set
                Popup: Tab / Up / Down field, Space toggle,
                Esc cancel
Wheel           move cursor 3 entries

== Files ==
F3              view file
F4              edit file
Shift+F4        edit in external editor
i               info: path, size, files, directories, date
p               feed marked / shown entries to the panel
Insert / Space  mark entry, move down
F8 / Del / d    delete marked entries, else the selected one,
                tree updates without rescan:
                y / Enter trash, p permanent, n / Esc cancel
                After a treemap click (white frame) or on
                right-click, first asks: 1 the file / dir of
                the tile, 2 the directory containing it (never
                the scanned directory). Marks win over a click
:               command line in this directory
Esc / q / F10   close (while scanning: cancel)";
pub const HELP_SYNC: &str = "\
== About ==
Opening compares the files directly in the two panel
directories (subdirectories are not compared or synced)
and lists the ones that differ; equal files are not listed.
Equal: same size and date. Status: ➡ (blue) only on the
left, ⬅ (green) only on the right, ≠ (red) size or date
differ; the comment
shows left against right: size 4 B < 7 B, date ... > ...
A sync is one way: every listed file of the source is
copied, overwriting the target's file even when that one
is newer. Copies keep the date on local disks; remote
targets get the copy time, so use Ignore date against
SFTP / FTP.

== Options ==
Ignore date: same size = equal.
Mirror: files only on the target are deleted, so it
becomes a copy (local: to the trash, remote: permanently).
Up/Down/Tab     next / previous option
Space           toggle the option (click too)

== Keys ==
F5              Left -> Right: make the right side match
                the left; y starts, Esc goes back
F6              Right -> Left: the same the other way
F2 / Ctrl+R     reload: list both directories again
PgUp/PgDn       scroll the list
Home/End        first / last row
Esc / F10       close (while comparing: cancel)";
pub const HELP_SETTINGS: &str = "\
== Fields ==
Up/Down / Tab   previous / next field
Space           toggle checkbox
Click           focus a field; toggles a checkbox, cycles a choice

== Options ==
Check for updates daily: release builds ask GitHub for a
newer release on the first start of a day and show it.
Font size: Left/Right/Space change it; also Ctrl+=
and Ctrl+-.
External editor: program Shift+F4 runs with the file,
default code (VS Code; on Windows also code.cmd).
F2              pick the editor program in a file dialog
Ctrl+V          paste into the editor field

== Run ==
Every change is saved at once.
Esc / F10       close";
pub const HELP_PROPS: &str = "\
== Fields ==
Up/Down / Tab   previous / next field
Space           toggle checkbox
Click           focus a field; toggles a checkbox, cycles a choice
Left/Right      move in text
Ctrl+Left/Right word left / right (Alt too: Mac Option)
Ctrl+Bksp/Del   delete word left / right (Alt too)

== Options ==
One file: the fields show its values; only changed fields are
applied. Several entries or a directory: the fields start empty
(the first entry's values are shown below them); every filled
field is applied to all, inside directories too if Recursive.
An empty field is left alone.
Mode: octal, 1 to 4 digits (4755 = setuid); the line under the
fields previews it as rwxr-xr-x. Symlinks keep their mode
(chmod would change the target).
Owner / Group: name or number; the link itself, not its target.
Read-only (not Unix): the file attribute.
Recursive (directories): also everything inside; symlinked
directories are not entered.

== Run ==
Enter           apply; stops at the first error, what was done
                stays done; Esc cancels while it runs
Esc / F10       close";
pub const HELP_PACK: &str = "\
== Fields ==
Tab / Shift+Tab  next / previous visible field (Up / Down too);
                skips hidden Compression (tar, age none),
                Password (Encrypt with password off) and
                Public key (Encrypt with age off)
Left/Right      previous / next choice on Type or Compression;
                toggle Encrypt with password / Encrypt with
                age; move caret in text fields
Space           next choice on Type or Compression, toggle
                Encrypt with password / Encrypt with age,
                type a space in text fields
F2              on Public key row: open native file picker
Ctrl+Down       on Public key row: next older path from key history
Ctrl+Up         on Public key row: next newer path from key history
Click           a label focuses its field (Encrypt with password
                and Encrypt with age labels toggle, Type /
                Compression labels cycle); dropdown picks a
                choice; Browse (F2) opens the file picker; ⏷
                lists earlier public key paths; buttons run
                Pack / Cancel like Enter / Esc

== Options ==
Type: zip, xz, tar.xz, tar, tar.gz, tar.bz2, gz, bz2, 7z. xz, gz
and bz2 compress one regular file only (not a directory or
link) and are only listed then. Switching Type resets
Compression to that type's default.
Compression levels (default marked, level 6):
- zip: -0 (store, uncompressed), -1, -6 (default), -9 (max)
- 7z: -1 (fast), -5, -6 (default), -9 (max)
- gz: -0 (no compression), -1, -6 (default), -9 (max)
- bz2: -1, -6 (default), -9 (levels 1 to 9, no 0)
- xz: -0, -6 (default), -9, -9e (preset 9 with extreme settings)
- tar: uncompressed, no Compression row
Encrypt with password: checkbox directly above Encrypt with
age. Narrows Type to zip and 7z (zip or 7z already chosen
stays; other types switch to zip). Adds a masked Password row
below itself (only * drawn; paste works; never saved or put
in error reports); an empty password is refused on Pack.
Mutually exclusive with Encrypt with age: checking one
unchecks the other. Unchecking keeps zip / 7z Type. Writes
AES-256 zip or AES-256 7z (content and header); AES-256 zip
opens in 7-Zip / WinRAR, not in older Windows Explorer, macOS
Archive Utility or Info-ZIP unzip.
Encrypt with age: narrows Type to tar.gz and tar.xz (suffixes
.tar.gz.age and .tar.xz.age, Compression row shown with the same
gz / xz levels and defaults); for one regular file also none
(suffix .age, raw age file without tar or compression wrapper,
no Compression row). A Type not allowed with age switches to
tar.gz; unchecking age from none switches Type to zip. Inner
Type is kept across toggling age while allowed. Single none
auto name is the full file name (report.txt -> report.txt.age,
inner entry report.txt) and reverts to report when leaving none
if not manually edited. Checking age unchecks password; rows
are File name, Type, Folder, Compression, Encrypt with
password, Password (when on), Encrypt with age, Public key.
Public key file: existing plain text file with one or more public
keys (age1... classic X25519 or age1pq... post-quantum), one per
line; '#' comments and blank lines are skipped. Mixing classic
age1 and post-quantum age1pq recipients in one file is refused
by age; put one kind per .pub file. Picked with Browse (F2) or
F2 on the row, or typed/pasted; checked before packing starts.
pack_format in settings remembers the inner Type suffix (age
none remembers zip; 7z remembers .7z); both Encrypt checkboxes
start unchecked. Up to 10
recent public key paths are saved in settings (age_pub lines,
oldest first on disk, newest prefilled) on Pack only; key file
contents are never stored. Cancel / Esc saves nothing.
File name: name without archive ending; the chosen suffix is
shown right of the field and appended. A known archive ending
typed in File name is stripped once (in age none only a typed
.age is stripped, so backup.zip keeps backup.zip.age); '/' and
'\\' are refused, as are empty names and '.' or '..'. A name
that would reopen as a different format (like a.tar.gz.age for
age none, or a.tar.gz for single gz) is refused inline.
Leading/trailing whitespace is trimmed.
Folder: starts at the other panel's directory when that is a
local folder, else this panel's. A relative Folder is taken
relative to this panel's directory, an absolute one as is; it
must be an existing local directory.

== Run ==
Folder, an existing target and the public key file are checked in
a worker before packing (Esc there returns here with nothing
written or saved). The archive is never written over an existing
file: an existing target is refused with an inline error and
nothing is written. Format comes from Type and the age checkbox,
not the file name; age output is binary (armored files are read
on decrypt); sources are never deleted; symlinks stored as links,
devices and FIFOs skipped, non-UTF-8 names refused. Local panels
only. Packing runs in a worker through a .tc-tmp-* temp file (Esc
cancels it and removes the partial file).

F4 / Enter      pack into the new archive; errors show inline
Esc / F10       cancel";
pub const HELP_AGE_KEY: &str = "\
== Fields ==
Tab / Shift+Tab  move between Identity key and Folder (Folder
                shown only on Alt+F6); Up / Down move too
F2              on Identity key row: open native file picker
Ctrl+Down       on Identity key row: next older key path from
                history
Ctrl+Up         on Identity key row: next newer key path from
                history
Click           a label focuses its row; Browse (F2) opens the
                file picker; ⏷ lists earlier identity key paths;
                buttons run Open / Unpack / Cancel

== Key ==
Unencrypted native age identity file with AGE-SECRET-KEY-1...
(classic X25519) and/or AGE-SECRET-KEY-PQ-... (post-quantum) lines;
'#' comments and blank lines skipped, multiple keys per file
allowed (any key matching the archive works). Passphrase-
protected keys, 'age -p' passphrase archives, SSH keys and
plugins are not supported. Binary and ASCII-armored age files
are both read automatically.
Prefilled from the newest saved identity key path. On OK the key
is checked against the header of every .age archive in the batch
before anything is opened, unpacked or written: a missing key
file, bad key line or wrong key for any archive shows an inline
error here (and nothing happens). Up to 10 identity key paths are
saved to settings (age_key lines) on OK only; key contents are
never stored. Esc / F10 / Cancel save nothing.

== Run ==
Open (Enter, Right or double-click in a panel): opens the .age
archive in a read-only panel after the key check; view entries
with F3/F4 and copy out with F5 (Ctrl+R inside the panel does not
ask again; Backspace on .. leaves the archive to the real folder).
Unpack (Alt+F6): unpacks all marked archives (plain ones too) into
Folder (relative to this panel's directory, absolute as is; a
missing folder is created). Unpack (Alt+Shift+F6): unpacks each
into a new folder beside it named after the archive without its
age / tar ending (notes.txt.age -> notes.txt/notes.txt). Unpack
works on local panels only. Refuses
when a top-level name already exists there: never overwrites or
merges like tar xzf -; links are not extracted; source archives
and source files are never deleted.

F4 / Enter      open .age archive in a panel, or unpack into Folder
Esc / F10       close";
pub const HELP_PASSWORD: &str = "\
== Fields ==
Tab / Shift+Tab  move between Password and Folder (Folder
                shown only on Alt+F6); Up / Down move too
Left / Right     move caret; Home / End to start / end
Backspace       delete before caret; Delete after caret
Ctrl+U          clear focused field (Password or Folder)
Ctrl+V          paste without line breaks (Shift+Insert too;
                multi-character IME commits paste too)
Click           a label focuses its row; buttons run Open /
                Unpack / Cancel

== Password ==
Asked for .zip, .rar and .7z archives with encrypted entries
(or encrypted headers in 7z / rar; unencrypted ones open or
unpack without asking; zip reads classic ZipCrypto and
AES-256). Password is never saved to settings or history,
never sent in error reports, and never drawn as text (only *).
On OK the password is verified against every password-
protected archive in the batch before anything is opened or
written: a wrong password shows \"Wrong password\" inline and
writes nothing. Esc / F10 / Cancel abort without saving.

== Run ==
Open (Enter, Right, double-click, or Ctrl+Left / Ctrl+Right on
the archive in a panel opens this prompt; F4 / Enter / Open
here confirms it): checks the password, then opens the archive
in a read-only panel. F3/F4 view entries and F5 copies them out
reuse this password without asking again (Ctrl+R inside the
panel does not ask again; Backspace on .. leaves the archive
to the real folder).
Unpack (Alt+F6): unpacks all marked archives into Folder
(relative to this panel's directory, absolute as is; a missing
folder is created). Unpack (Alt+Shift+F6): unpacks each into a
new folder beside it named after the archive without its ending
(a.rar -> a/). When .age archives are also marked, the identity
key dialog comes first, then this one. Links are not extracted;
refuses when a top-level name already exists there; source
archives are never deleted or overwritten. Local panels only.

F4 / Enter      open .zip / .rar / .7z archive, or unpack
Esc / F10       close";
pub const HELP_FIND_FORM: &str = "\
== Tabs ==
F2 F3 F4 F5     show tab 1 to 4 (Name, Content, Folders,
                Size/Date; Alt+1 .. Alt+4 too)
Ctrl+PgUp/PgDn  previous / next tab
Click           a tab title, or a field of the tab
A tab title with a dot has a field filled or a box ticked.

== Fields ==
Tab             next field (the tab follows)
Shift+Tab       previous field
Up/Down         previous / next field of the shown tab
Space           toggle checkbox
Left/Right      move in text
Ctrl+Left/Right word left / right (Alt too: Mac Option)
Ctrl+Bksp/Del   delete word left / right (Alt too)
Alt+Up/Down     earlier / later searches (history)
Ctrl+Up/Down    older / newer value of the focused field
                (also its ⏷ button; last 100, newest first)

== Name tab ==
Name (masks): `*` any run, `?` one character, several
masks separated by comma or space; empty = any name,
e.g. `run_*`. Case-sensitive: names (and Exclude) match
exactly. Extensions: comma separated, with or without
dot, e.g. `sh`. Exclude: names or masks of files and
folders to leave out (folders are not entered), comma
separated, e.g. `.git,node_modules,.venv`; with a `/`
a folder path below the start directory. Skip
gitignored: `.gitignore` rules apply, `.git` is not
entered (local panels only).

== Content tab ==
Typing in Content turns on Search file contents.
Plain text, `*` matches any run within a line. Content is
a regex uses a regular expression, Whole words, Not
containing (files without the text), List every match
(one result per line). No capital letter = ignore case
unless Content case-sensitive is on.

== Folders tab ==
Skip hidden: dot names. Follow symlinks. Max depth:
1 = only this directory.

== Size/Date tab ==
Min / Max size: number with K, M, G or T (1024 steps),
e.g. 10k, 2 MB. Modified after / before: YYYY-MM-DD.
Not older than: 30m, 12h, 7d, 2w (bare number = days).

== Run ==
Enter / F10     start the search
Esc / F9        cancel (the form is kept for next time)";
pub const HELP_FOUND: &str = "\
== Move ==
Up/Down         move cursor
PgUp/PgDn       page up / down
Home/End        first / last result
/               filter the results by path: Enter keeps,
                Esc clears

== Results ==
F3              view file at the match
F4              edit file at the match
Enter           put the shown results in the panel (virtual list)
Ctrl+F3         sort by path (again: reverse)
Ctrl+F4         sort by file name
Ctrl+F5         sort by date
Ctrl+F6         sort by size
Ctrl+R          search again
Ctrl+G          go to the file's directory (local only)
Esc             stop a running search, then back to the
                find form (branch view: close)
q / F10         stop a running search, then close";
pub const HELP_DB: &str = "\
== SQLite browser ==
F3 on a .db, .sqlite or .sqlite3 file with a SQLite header opens
the database read-only. A locked file opens as a snapshot.

== Tables and views ==
Up/Down         move cursor
PgUp/PgDn       page up / down
Home/End        first / last
/               filter by name: Enter keeps, Esc clears
Enter           show the rows (double click too)
Ctrl+R          read the list again

== Rows ==
Up/Down         move cursor
Left/Right      previous / next column
PgUp/PgDn       page up / down
Home/End        first / last row
/               show rows where any column contains the text
                (Enter keeps, Esc clears)
F6              sort by the cursor column: up, down, off
                (click a column title too)
Enter           show the full value (text or hex)
Ctrl+C          copy the value
Ctrl+Shift+C    copy the row (tab-separated)
Ctrl+R          run the query again
Esc             back to the tables

== Both ==
F2              run SQL (read-only: writes fail)
F3              schema of the table (or the query text)
F5              export rows as CSV (filter and sort applied);
                asks before replacing a file; file name's
                leading/trailing whitespace trimmed
Esc             stop a running query or export
q / F10         close";
pub const HELP_RENAME: &str = "\
== Tabs ==
F2 F3 F4 F5 F6 show tab 1 to 5 (Name, Replace,
                Placeholder, Clean up, Editor; Alt+1 .. Alt+5 too)
Ctrl+PgUp/PgDn  previous / next tab
Click           a tab title, or a field or button of the tab
A tab title with a dot has options set away from the defaults.

== Fields ==
Tab             next field (the tab follows)
Shift+Tab       previous field
Up/Down         previous / next field of the shown tab
Space           toggle checkbox, cycle choice
Left/Right      move in text, cycle choice
Ctrl+Left/Right word left / right (Alt too: Mac Option)
Ctrl+Bksp/Del   delete word left / right (Alt too)
Alt+Up/Down     earlier / later settings (history)
PgUp/PgDn       scroll the preview (mouse wheel too)

== Name tab ==
Text stays as typed; [..] placeholders are replaced:
  [N] name, [E] extension, [N2-5] characters 2 to 5,
  [N2,3] 3 characters from 2, [N-3-] last 3 to end
  (negative counts from the end)
  [C] counter (start, step, digits below)
  [Y] [M] [D] year, month, day of the modified date
  [h] [n] [s] hour, minute, second
  [[] a literal [
The buttons [N] [E] [C] [Y] [M] [D] insert into the
focused field.

== Replace tab ==
Search and Replace: Plain finds the text as typed;
Case-sensitive applies to Plain only.
Regex: $1 or ${1} in Replace is the first group. Use
(?-i) for case-sensitive.

== Placeholder tab ==
Search and Replace use placeholders, applied once after
the Replace tab's find. %a matches any text, %n only
digits. Each %letter in Search is a group; in Replace,
%letter puts that group back (other %letters stay as
typed, %% is a %). %a before a literal stops at its
first occurrence: %a_ matches chk_ in chk_rs_asd. A
placeholder at the end of Search takes the rest.
Examples (Search -> Replace: name in -> name out):
  %a_%b_%c_%d -> %d-%c-%b-%a: one_two_three_four ->
  four-three-two-one
  IMG_%n -> Photo %n: IMG_12 -> Photo 12

== Clean up tab ==
Underscore to space     'two_words' -> 'two words'
Remove multiple spaces  'long    space' -> 'long space'
Space before capitals   'OneLongWord' -> 'One Long Word'
Remove dots             'A.B.C.' -> 'ABC', 'Mr.' -> 'Mr'
Trim spaces             '( a ) ' -> '(a)': the ends and
                        inside ( [ { ) ] }
Add to first number     'Picture 1' with 10 -> 'Picture 11',
                        'IMG_007' with 1 -> 'IMG_008'
Case: unchanged, lower, UPPER, First letter, Every Word,
Every Word with small words kept ('the end of a dream' ->
'The End of a Dream').

== Editor tab ==
F6              show the Editor tab (the new names, one per line)
The Editor starts from the other tabs' result; edit it
freely: Enter adds a line, Ctrl+Z undoes. Rename applies
the names in the Editor; the line count must match the
files. A setting in another tab starts the Editor over.
F7              restore the edited names a setting replaced

== Names from a list ==
Paste (several lines)  new names, one per line
(as many as files; edit a field to use the masks again)

== Undo ==
Ctrl+Z         undo the last multi-rename (this session)

== Run ==
Enter / F10 / OK  rename and close (the preview shows every new
                name; the form stays open on a problem)
Esc / F9        cancel";
pub const HELP_LISTS: &str = "\
== Bookmarks (Ctrl+B) ==
Up/Down         move
Enter / Click   go to the directory in the active panel
Insert / a      add the active panel's directory (✚; greyed
                while it is in the list)
F4 / e          edit page: all bookmarks (Edit… button)
Ctrl+Up/Down    move the bookmark (also Shift+Up/Down), saved at once
Delete/Bksp     remove the selected bookmark (➖)
/               filter: Enter keeps, Esc clears
Esc / q / F10   close (also a click beside the list)

== Edit bookmarks (F4 in the bookmarks) ==
Tab             next field: alias, path, next row (Shift+Tab back)
Up/Down         previous / next row
Ctrl+Up/Down    move the row (⏶ ⏷; also Shift+Up/Down)
Insert          add the active panel's directory (✚)
F8              delete the row (➖; also Ctrl+Delete)
Enter           save all (Save; empty alias shows the path)
Esc / F10       discard changes, back to the list (Cancel)

== Popular directories (Ctrl+Z) ==
Up/Down         move, best ranked (visits, recent first) on top
Enter           go to the directory in the active panel
Delete/Bksp     forget the directory
/               filter: Enter keeps, Esc clears
Esc / q / F10   close

== Connections (Ctrl+N) ==
Up/Down         move
Enter           connect
Insert / a      add a connection
Ctrl+N          add the running Docker / Podman containers
F4 / e          edit the connection
Delete/Bksp     remove the connection
/               filter: Enter keeps, Esc clears
Esc / q / F10   close

== Connection form (Insert / F4 in Connections) ==
Tab/Up/Down     next / previous field
Space/Left/Right  Type: SFTP, FTP, FTPS, Kubernetes
                (fields follow the type)
Host            a whole URL typed here (sftp://me@h:22/dir)
                fills the other fields
F2              Kubernetes: pick a running pod (also Enter
                while the field is empty)
Enter           save (the line under the fields shows the URL)
Esc             back to the list

== Running containers (F2 in the connection form) ==
Up/Down         move
Enter           fill the form (then Directory, Enter saves)
/               filter: Enter keeps, Esc clears
Ctrl+R          list again
Esc / q / F10   back to the form
Containers run `docker|podman|kubectl exec ... sh`: they
must be running and have sh, find and stat.

== Compare (Ctrl+Y) ==
Up/Down         move
Enter           select by the row, both panels
Esc / q / F10   close

== Drives (Alt+F1 / Alt+F2) ==
Up/Down         move
Enter           go to the mount point
Esc / q / F10   close

== Directory history (Alt+Down) ==
Up/Down         move, newest on top
Enter / Click   go there (a history step: back / forward stay)
Esc / q / F10   close";
pub const HELP_CONFLICT: &str = "\
== Target exists ==
o / Enter       overwrite this file
s               skip this file
n               overwrite only if the source is newer
r               rename: type a new name for the target
                (leading/trailing whitespace trimmed)
O               overwrite all further conflicts
S               skip all further conflicts
N               newer-only for all further conflicts
Esc / c         cancel the whole operation

== A file failed (copy, move, delete) ==
r / Enter       retry it
s               skip it: the rest goes on; a move keeps
                its source, a delete its directory
S               skip all further failed files
Esc / c         cancel the whole operation";
pub const HELP_TOP: &str = "\
== About ==
CPU% is the average over the interval, per core (can
exceed 100). Load = average number of busy processes
over the last 1 / 5 / 15 minutes; above the core count
means overloaded. The cursor keeps its row while the
list re-sorts. On an SFTP panel the list comes from the
server's /proc and ps. RUN is the time since the
process started, in minutes.
Charts above the list: CPU, memory (% of total; swap
as text), network (Rx / Tx, loopback excluded), disk
(read / write); one per core with F2 or a click on
the CPU chart. They cover the time
since the monitor opened; older points get averaged
as it grows. On a server they need Linux /proc and
/sys/block, else `-`.

== Move ==
Up/Down         move cursor
PgUp/PgDn       page up / down
Home/End        first / last process
Mouse wheel     scroll
Click header    sort by that column, again: reverse (GUI);
                drag a title's edge to resize the column

== Keys ==
Tab             next sort column (CPU, memory, runtime
                largest first, others ascending)
p / u / c / m   sort by PID / user / CPU / memory,
r / n / o       runtime / name / command (CPU, memory,
                runtime largest first, others ascending);
                the same key again: reverse
/ or f          filter popup, all fields optional:
                Find: id, command or name, * wildcard
                  (fire*, *--x*, 42*; no * = substring)
                Min MEM (MB), Min CPU (%), Min runtime (min)
                Tab / Up / Down move, Enter applies,
                Esc cancels; Esc with no popup clears
Ctrl+R / F5     sample now
F2              show / hide one chart per core (also a
                click on the CPU chart)
F3              show / hide memory summed per process name
                (filtered rows) in place of the Command
                column (also a click on the memory chart)
s               update interval in seconds (default 2):
                Enter sets, Esc keeps
i               info popup of the selected process
                i / Esc / F10 or a click outside closes
Ctrl+C          copy the command line (Command column) of
                the selected process, also in the info
                popup (Ctrl+Insert)
F8 / k          kill: t / Enter SIGTERM, k SIGKILL, n / Esc cancel
Esc / q / F10   close";
pub const HELP_VIEW: &str = "\
== Move ==
Up/Down         scroll
PgUp/PgDn       page up / down
Home/End        start / end of file
Left/Right      scroll sideways
Mouse wheel     scroll
g / Ctrl+G      go to line or N% (hex: offset 0x.. / decimal)

== Search ==
/ f F7 Ctrl+F   search dialog (Tab / Up / Down move, Space
                checks, Enter runs, F1 regex syntax)
n / Shift+F7    next match
N               previous match
Alt+C           case sensitive / smart case
                hex: jumps to the row where the matching line starts

== View ==
h / Alt+H       hex view (offset | bytes | ASCII)
Alt+Left        previous file of the panel (skips dirs and media)
Alt+Right       next file of the panel (skips dirs and media)
w / Alt+W       wrap long lines
l / Alt+L       line numbers
Click sep       CSV/TSV (status line): next separator of
                , ; tab | space (guessed from the first lines)
                colors: code, CSV columns (header underlined),
                logs: time, level, service
Mouse drag      select shown text (Shift+click extends); keys
                and scrolling drop it
Double click    select the word; triple click: the line
Right click     menu: copy, select all (shown text)
Ctrl+C          copy the selection (Ctrl+Insert); only what is on
                screen, long lines up to the window edge
F4              edit this file at the top line (local files)
                a file changed on disk is read again (checked
                each second, position kept)
Esc / q / F10   close
F3              close";
pub const HELP_EDIT: &str = "\
== File ==
F2 / Ctrl+S     save: trailing blanks trimmed, final line break
                added, line endings LF; Markdown first gets
                blank lines around headings, lists and ```
                blocks, and runs of blank lines shrink to one.
                If that changes the file, a preview shows the
                changed lines: f / Enter save formatted, a save
                as-is (unformatted), Esc cancel (nothing saved)
F5              Markdown: do that now (undo: Ctrl+Z)
Esc / F10       exit (asks if unsaved: y / Enter saves, via the
                format preview)
                changed on disk (checked each second, and on
                save): no edits: read again; else asks:
                y overwrite, r reload (drops edits), n keep

== Move ==
Up/Down         line up / down
PgUp/PgDn       page up / down
Left/Right      character left / right
Home/End        start / end of line (Mac also Cmd+Left/Right)
Ctrl+Left       word left (also Alt+Left: Mac Option+Left)
Ctrl+Right      word right (also Alt+Right)
Ctrl+Home/End   start / end of file
Ctrl+G          go to line
Mouse wheel     scroll the view, the cursor stays inside it
Mouse           click, drag, Shift+click select
Double click    select the word; triple click: the line
Right click     menu: copy, cut, paste, select all
Middle click    paste the mouse selection (Linux primary selection)

== Search ==
F3 / F7 Ctrl+F  search and replace dialog (Tab / Up / Down
                move, Space checks, Enter runs, F1 regex
                syntax, Alt+Up/Down earlier patterns)
Shift+F7        next match
Shift+F3        previous match
Ctrl+R          dialog with Replace on
Alt+R           Replace on and Confirm each: y / Enter
                replace, n / Space skip, a all, other key
                stops
Alt+C           case sensitive / smart case

== Edit ==
Enter           new line, keeps the indentation
Tab             insert a tab
Shift+Tab       unindent line / selection
Backspace       delete left
Delete          delete right
Ctrl+Backspace  delete word left (also Alt+Backspace)
Ctrl+Delete     delete word right (also Alt+Delete)
Ctrl+Z          undo
Ctrl+Y          redo
Shift+arrows    select
Ctrl+A          select all
Ctrl+C          copy (also system clipboard); no selection:
                the whole line
Ctrl+X          cut; no selection: the whole line
Ctrl+V          paste; a whole line goes above the cursor
                line
Ctrl+K / F8     delete selection or line
Ctrl+D          duplicate line
Ctrl+L          select line, again: one more
Alt+Up/Down     move line / selected lines up / down
                (Mac Option+Up/Down)
Alt+Shift+Up    copy line above (Alt+Shift+Down: below)
Ctrl+Enter      new line below (Ctrl+Shift+Enter: above)
Alt+W           wrap on / off
Alt+L           line numbers on / off
Click sep       CSV/TSV (status line): next separator of
                , ; tab | space (guessed from the first lines)
                colors: code, CSV columns (header underlined),
                logs: time, level, service";

pub const HELP_SEARCH: &str = "\
== Fields ==
Find            text to search for; empty repeats the last
                search; Alt+Up/Down earlier patterns
Replace with    text put in place of each match (Replace on)

== Options ==
Replace         replace the matches (Enter: all at once)
Confirm each    ask at each match: y / Enter replace,
                n / Space skip, a all, other key stops
Regex           Find is a regular expression (see below);
                off: the text is matched literally, and
                `$` in Replace with is not special
Case sensitive  on: exact case; off: smart case (an upper
                case letter in Find makes it exact)

== Regex syntax ==
.               any character except line break
^ $             start / end of line
\\d \\w \\s      digit, word character, whitespace
\\b             word boundary
[abc] [^a-z]    one of the set / none of the range
a|b             a or b
( ... )         group, numbered from 1
(?: ... )       group, not numbered
(?P<name> ...)  named group
a* a+ a?        0 or more, 1 or more, 0 or 1
a{2,5}          2 to 5 times
(?i)            ignore case in this part of the pattern
\\n \\t         newline, tab

== Replace with (Regex on) ==
$0              the whole match
$1 ${1}        text of group 1 (${1}x when letters follow)
$name           text of a named group
$$              a dollar sign

A match cannot span lines: `\\n` never matches.
Esc / F10 close";

/// Title and text of the F1 help for `mode`.
pub fn help(mode: &Mode) -> (&'static str, &'static str) {
    match mode {
        Mode::View { .. } => ("Help: viewer", HELP_VIEW),
        Mode::Edit { .. } => ("Help: editor", HELP_EDIT),
        Mode::Ncdu(_) => ("Help: dir size (ncdu)", HELP_NCDU),
        Mode::Top(_) => ("Help: processes (top)", HELP_TOP),
        Mode::Sync(_) => ("Help: synchronize directories", HELP_SYNC),
        Mode::FindForm(_) => ("Help: find files", HELP_FIND_FORM),
        Mode::Settings(_) => ("Help: settings", HELP_SETTINGS),
        Mode::Props(_) => ("Help: properties", HELP_PROPS),
        Mode::Pack(_) => ("Help: pack", HELP_PACK),
        Mode::AgeKey(_) => ("Help: decrypt age", HELP_AGE_KEY),
        Mode::Password(_) => ("Help: archive password", HELP_PASSWORD),
        Mode::Found(_) => ("Help: found files", HELP_FOUND),
        Mode::Db(_) => ("Help: SQLite browser", HELP_DB),
        Mode::MultiRename(_) => ("Help: multi-rename", HELP_RENAME),
        Mode::Bookmarks(_)
        | Mode::BookmarkEdit(_)
        | Mode::Popular(_)
        | Mode::Connections(_)
        | Mode::Drives(..)
        | Mode::DirHistory(..)
        | Mode::Compare(_)
        | Mode::EntryMenu(_) => ("Help: lists", HELP_LISTS),
        Mode::Xfer(_) => ("Help: file exists, file failed", HELP_CONFLICT),
        _ => ("Help", HELP_MAIN),
    }
}

/// One help line split for a table: `== Section ==`, `key  info`, continuation, free text.
#[derive(Debug, PartialEq)]
pub enum HelpLine<'a> {
    Section(&'a str),
    Entry(&'a str, &'a str),
    More(&'a str),
    Text(&'a str),
}

pub fn help_line(l: &str) -> HelpLine<'_> {
    if let Some(t) = l.strip_prefix("== ").and_then(|t| t.strip_suffix(" ==")) {
        return HelpLine::Section(t);
    }
    if l.starts_with(' ') {
        return HelpLine::More(l.trim());
    }
    match l.find("  ") {
        Some(k) if k < 17 => HelpLine::Entry(&l[..k], l[k..].trim()),
        _ => HelpLine::Text(l),
    }
}

/// Help lines whose section title or entry (key line with its continuation lines) contains
/// `f` (lowercase); the section title stays above its matching entries.
pub fn help_filter<'a>(text: &'a str, f: &str) -> Vec<&'a str> {
    let lines: Vec<&str> = text.lines().collect();
    if f.is_empty() {
        return lines;
    }
    let (mut out, mut section, mut shown) = (Vec::new(), "", "");
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i];
        let more = lines[i + 1..]
            .iter()
            .take_while(|c| c.starts_with(' '))
            .count();
        let entry = &lines[i..i + 1 + more];
        i += 1 + more;
        if l.starts_with("==") {
            section = l;
            continue;
        }
        let hit = |t: &str| t.to_lowercase().contains(f);
        if l.trim().is_empty() || !(hit(section) || entry.iter().any(|e| hit(e))) {
            continue;
        }
        if !section.is_empty() && shown != section {
            out.push(section);
            shown = section;
        }
        out.extend(entry);
    }
    out
}

/// Key a footer label's first token names: `AS-`/`CS-`/`S-`/`A-`/`C-` prefixes (longest first),
/// full key names (`Alt+Enter`, `Ctrl+S`) unchanged.
fn label_key(label: &str) -> String {
    let first = label.split(' ').next().unwrap_or_default();
    for (short, long) in [
        ("AS-", "Alt+Shift+"),
        ("CS-", "Ctrl+Shift+"),
        ("S-", "Shift+"),
        ("A-", "Alt+"),
        ("C-", "Ctrl+"),
    ] {
        if let Some(rest) = first.strip_prefix(short) {
            return format!("{long}{rest}");
        }
    }
    first.to_owned()
}

/// Help lines (with their continuation lines) of the key a footer label names, e.g. "S-F4 Ext" -> Shift+F4.
pub fn key_help(help: &str, label: &str) -> String {
    let key = label_key(label);
    let mut out = Vec::new();
    let mut taking = false;
    for l in help.lines() {
        let col = l.get(..16).unwrap_or(l);
        if col.trim().is_empty() && !l.trim().is_empty() {
            if taking {
                out.push(l.trim());
            }
            continue;
        }
        taking = col.split(' ').chain(col.split('/')).any(|t| t == key);
        if taking {
            out.push(l.trim());
        }
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::{
        HELP_AGE_KEY, HELP_EDIT, HELP_MAIN, HELP_PACK, HELP_PASSWORD, HELP_VIEW, HelpLine,
        help_filter, help_line, key_help,
    };

    #[test]
    fn help_lines_split_and_filter_by_entry() {
        assert_eq!(help_line("== Move =="), HelpLine::Section("Move"));
        for h in [HELP_PACK, HELP_AGE_KEY, HELP_PASSWORD] {
            let l = h
                .lines()
                .find(|l| l.starts_with("Tab / Shift+Tab"))
                .unwrap();
            assert!(
                matches!(help_line(l), HelpLine::Entry("Tab / Shift+Tab", _)),
                "{l}"
            );
        }
        assert_eq!(
            help_line("Ctrl+B          bookmarks"),
            HelpLine::Entry("Ctrl+B", "bookmarks")
        );
        assert_eq!(help_line("                more"), HelpLine::More("more"));
        assert_eq!(
            help_line("Free text, no key"),
            HelpLine::Text("Free text, no key")
        );
        let text = "== A ==\nx               one\n                two\ny               three\n\n== B ==\nz               four";
        assert_eq!(
            help_filter(text, "two"),
            ["== A ==", "x               one", "                two"]
        );
        assert_eq!(help_filter(text, "b"), ["== B ==", "z               four"]);
        assert!(help_filter(text, "nothing").is_empty());
    }

    #[test]
    fn key_help_maps_prefixes_longest_first_and_keeps_full_keys() {
        let help = "\
Shift+F6        plain shift decoy
Alt+Shift+F6    unpack each
Ctrl+Shift+F5   symlink
Shift+F4        external edit
Alt+F5          pack
Ctrl+F5         sort by date
Alt+Enter       properties
Ctrl+S          save
";
        assert_eq!(
            key_help(help, "AS-F6 Unpack here"),
            "Alt+Shift+F6    unpack each"
        );
        assert_eq!(key_help(help, "CS-F5 Symlink"), "Ctrl+Shift+F5   symlink");
        assert_eq!(
            key_help(help, "S-F4 Ext edit"),
            "Shift+F4        external edit"
        );
        assert_eq!(key_help(help, "A-F5 Pack"), "Alt+F5          pack");
        assert_eq!(
            key_help(help, "C-F5 Sort date"),
            "Ctrl+F5         sort by date"
        );
        assert_eq!(
            key_help(help, "Alt+Enter Props"),
            "Alt+Enter       properties"
        );
        assert_eq!(key_help(help, "Ctrl+S Save"), "Ctrl+S          save");
    }

    #[test]
    fn help_tokens_within_first_column() {
        for label in [
            "C-F3 Sort name",
            "C-F4 Sort ext",
            "C-F5 Sort date",
            "C-F6 Sort size",
        ] {
            assert!(!key_help(HELP_MAIN, label).is_empty(), "{label}");
        }
        assert_eq!(
            key_help(HELP_VIEW, "Alt+Left Prev file"),
            "Alt+Left        previous file of the panel (skips dirs and media)"
        );
        assert_eq!(
            key_help(HELP_VIEW, "Alt+Right Next file"),
            "Alt+Right       next file of the panel (skips dirs and media)"
        );
        for label in ["Ctrl+F", "Ctrl+S", "Ctrl+G", "Ctrl+R", "Ctrl+Enter"] {
            assert!(
                !key_help(HELP_EDIT, &format!("{label} Action")).is_empty(),
                "{label}"
            );
        }
    }
}
