# Notepad

A quick, performant text editor that replaces Windows Notepad, with a built-in
Obsidian-style notes vault. Rust, local-only, user-level: no network, no
telemetry, no cloud, no admin, no registry writes. Session, autosave, vault
index cache and recent history live in `%APPDATA%\LyfeOS\Notepad`; shared
Settings values live in `%LOCALAPPDATA%\LyfeOS\Settings\config.json`; notes
live in the vault folder you pick (default `%USERPROFILE%\Documents\LyfeOS
Notes`). All are user-level and reversible; the shared file also contains
other LyfeOS apps' settings, so back it up rather than deleting it.

**Architecture:** the UI framework evaluation (PR #24) has not selected a
framework, so **all logic lives in this headless core crate with a tested
API**. Front-ends sit behind the `frontend::Frontend` trait: a scripting
`HeadlessFrontend`, the CLI, and a thin Win32 shell (`src/windows.rs`,
hand-written FFI; only the board uses the shared `windows-sys` look) that is **compile-checked only** — it
has not run on physical Windows hardware here. Design and defaults are in
[docs/notepad/DESIGN.md](../../docs/notepad/DESIGN.md); the owner acceptance
steps are in [docs/notepad/OWNER-TEST.md](../../docs/notepad/OWNER-TEST.md).
Every dependency with version, declared license and reason is in
[DEPENDENCIES.md](DEPENDENCIES.md), including the undeclared in-repo license
fields that still need owner clarification.

## Editor core (headless, tested)

- **Large files without freezing.** Piece-table buffer over a chunked lazy
  reader: a 115.8 MB file opens in ~5 ms having read ~128 KiB (0.1%);
  the rest is decoded on demand in 64 KiB chunks through the `FsBackend`
  trait with a bounded LRU cache. Background `scan_step` advances the scan
  on idle. Measured on Linux x86_64 release with a real disk — **not
  measured on Windows**: cold open 5.2 ms, keystroke avg 168 ns / p95 250 ns
  (targets: <150 ms cold start, <16 ms keystroke), full scan 497 ms, atomic
  save of 115.8 MB 1.4 s, find-next over 115M chars 121 ms. Run
  `cargo run --release --bin notepad-bench -- --real` to reproduce.
- **Encodings, never silent.** UTF-8 (±BOM), UTF-16 LE/BE (±BOM, heuristic
  when BOM-less), Windows-1252 fallback, all with a visible status indicator
  (`UTF-16 LE (BOM)`, `Windows-1252`, ...). CRLF/LF/CR are preserved
  byte-for-byte in unedited regions; Enter inserts the tab's dominant ending;
  mixed files show `mixed`. Saving re-encodes with the tab's encoding and
  **fails explicitly** (listing unmappable characters) rather than replacing
  them. Detection never changes behind your back; `set_encoding` is an
  explicit action.
- **Atomic saves + crash recovery.** Save = temp file in the same directory +
  `sync_all` + atomic replace (`MoveFileExW` replace/write-through on
  Windows). Autosave stores the undo **script** for file tabs (cheap even for
  huge files) and full text for unnamed tabs and files saved since they were
  opened. Closing the window asks nothing: `restore_session` brings every tab
  back at the next start, unsaved ones dirty, also after a crash. Only one
  window is open at a time; a second start hands its files to it. A script is only replayed onto a file that
  is byte-identical to the recorded identity — otherwise the file opens clean
  with a warning, never overwritten.
- **Editing.** Undo/redo **tree** (branching preserved, multi-cursor edits and
  replace-all undo as one step), tabs, find/replace (literal + regex, whole
  word, case sensitivity), go to line, word wrap, zoom (0.5–3.0), multi-cursor
  basics (add cursor at next match, multi-caret typing/deleting).
- **Syntax highlighting** through the existing `crates/syntax-highlight` with
  colors from `crates/design-tokens` (dark/light/high-contrast). Chosen by
  file extension; **plain text is the default and fastest path** (one span, no
  lexing).
- **Open from Explorer "Open with" / command line**: `notepad file.txt`.
  The app never registers itself as a default app and never writes the
  registry.

## Settings, recent files and command palette

- **Ctrl+, opens four settings tabs:** Font, Wrap, Theme and Syntax colours.
  Defaults are Consolas 14, wrap off at 100 columns, System interface theme
  and Match theme syntax colours. Font sizes are 8–72 and wrap columns are
  20–500. The whole candidate is validated before any write; valid values
  apply to existing and new tabs and persist through the shared Settings
  crate. `appearance.theme` is shared with other LyfeOS apps.
- **Type in the window.** Ctrl+N new tab, Ctrl+Shift+O open file, Ctrl+S save,
  Ctrl+Shift+S save as, Ctrl+W close tab, Ctrl+F find, Ctrl+H replace, F3 find
  next, Ctrl+Z/Ctrl+Y undo and redo. Unsaved tabs come back after closing. Files over
  2 million characters are read-only in the window.
- **Ctrl+R opens recent files.** The 20 most recently opened absolute paths
  are deduplicated in MRU order and written atomically to
  `%APPDATA%\LyfeOS\Notepad\recent.json`. Filtering preserves the original
  MRU index; a corrupt history reports a warning without blocking file opens.
- **Ctrl+Shift+P opens the command palette.** Twenty executable editor and
  vault commands cover new/open/save/close/find/replace/undo/redo, wrap, zoom, recent files, settings,
  vault open/rebuild/daily note/graph, quick switch and full-text search.
  **Ctrl+O** opens vault quick switch directly. Type to fuzzy-filter, use
  Up/Down and Enter, or Escape to close. Full-text search is also available as
  a palette mode.
- The thin Win32 shell applies the selected font, wrap on/off, UI theme and
  syntax text/background colours. Its basic Edit control wraps at
  the window edge and is still **single-colour**: the Syntax colours tab shows
  keyword/string/comment token previews, but exact column wrapping and
  per-span editor rendering wait for the framework pick.

## Notes vault (Obsidian-style, local, plain files)

A vault is a plain folder of `.md` files. The index is a **rebuildable cache**
in `%APPDATA%\LyfeOS\Notepad\vault-cache\<hash>\index.json` — delete it and it
rebuilds from the files; it is never the source of truth.

- `[[wikilinks]]` (aliases, `#heading`, `![[embeds]]`) with **rename-safe
  updating**: rename shows a preview of every link change, apply re-verifies
  the vault still matches the preview (any external change aborts, nothing
  written), and the whole rename **undoes**.
- Backlinks panel data (with line context), tags (`#tag` + front-matter),
  front-matter properties (documented YAML subset), daily note
  (`Daily/YYYY-MM-DD.md` from `Templates/Daily.md` with `{{date}}` etc.),
  quick switcher (Ctrl+O fuzzy by title), full-text search (incremental
  inverted index, AND semantics, ranked, snippets), outgoing/backlink graph
  data model, templates folder, attachments folder (explicit copy-in, never
  overwrites).
- **Tasks page:** Ctrl+Shift+T lists every unticked checkbox in the vault with
  its note and line, `[/]` included. Type to filter; Enter or a double-click opens the note at
  that line. Checkboxes inside code blocks are left out, and an open note counts
  as it is on screen, saved or not. Tick the box in the note itself.
- **Flashcards:** tag a note `#flashcards` and write lines like
  `neko :: cat`. Run **Practise flashcards** in Ctrl+Shift+P (or
  `notepad cards`). Space shows the answer and presses **I knew it**; Tab
  reaches **Not yet**. A known card comes back after 1, 3, 7, 16, 35 and then
  90 days; one you missed comes back in the same round. A round is at most 20
  cards. Notes are only read, as last saved. Progress is in
  `%APPDATA%\LyfeOS\Notepad\cards.json`, by question, so changing the question
  starts that card again. Idea from obsidian-spaced-repetition (MIT); no code
  from it is used.
- **Board:** Ctrl+Shift+B shows the note in front, such as a project's
  `TODO.md`, as cards in Todo, Doing and Done. Drag a card, or press Ctrl+Left
  and Ctrl+Right. The note stays plain Markdown: headings such as `## Doing`
  are the columns, and without them the box is (`[ ]`, `[/]`, `[x]`). Moving a
  card changes only its own lines and saves the note. When another program
  changes the file, the board follows it and never writes over it. Ctrl+Z
  takes back the last move.
- **Graph window:** Ctrl+G opens the default vault if needed and shows a
  deterministic circular graph using the existing graph model. Click a node
  to open that note; Escape closes the graph. Layout and hit-testing are
  tested headlessly.
- **Paste an image:** with a vault note active, Ctrl+V reads a clipboard PNG
  or uncompressed 24/32-bit DIB, saves a uniquely named file in the vault's
  `Attachments/` folder, and inserts a relative Markdown link at the caret.
  Existing attachments are never overwritten; files outside the vault are
  rejected.
- **Screenshot export:** Screenshot's Ctrl+Alt+N hotkey reuses the same
  create-new attachment writer to save a full-size PNG in `Attachments/` and
  copies a vault-absolute Markdown embed. It creates no note, launches no
  process, and never overwrites an existing attachment.
- **Clipboard Inbox:** the existing Clipboard `send-to-notepad <history-id>`
  command owns text and image export to `Documents\LyfeOS Notes\Inbox`.
  Notepad marks those results in quick switching and `refresh_inbox` indexes
  external additions, edits and deletions. It remains the only vault export
  CLI command; Screenshot's hotkey is a separate attachment-only path.
- Markdown live preview model: headings, lists, tasks, fenced code with syntax
  colors (dark/light), tables, inline bold/italic/code/links/tags.
- **Safe by design**: never deletes or overwrites user files outside explicit
  actions; external edits (e.g. from Obsidian) are detected by the watcher and
  produce a **conflict copy** (`name (conflict <utc>).md`) instead of
  clobbering — your unsaved text and the external edit both survive.
- **Hook points only**: `hooks::NoteAssistant` (JARVIS can later search and
  append to notes) and `hooks::VaultIndexConsumer` (the Search crate can later
  index the vault). No hard dependency; Explorer/Search/Storage code is
  untouched.

## CLI

```sh
notepad [FILE]...                 # open files (Win32 shell on Windows)
notepad --status FILE...          # encoding indicator, line endings, size
notepad --check                   # headless self-check
notepad --demo                    # scripted headless editing demo
notepad vault [--root DIR] rebuild | search <q> | quick <q> | backlinks <note>
notepad vault [--root DIR] graph | tags | daily [--date YYYY-MM-DD]
notepad vault [--root DIR] rename <from> <to> [--apply]
notepad vault [--root DIR] render <note>
cargo run --release --bin notepad-bench -- --real [MB]
```

## Build and verify

```sh
cd apps/notepad
cargo fmt -- --check
cargo test --locked --all-targets
cargo clippy --locked --all-targets -- -D warnings
cargo check --locked --all-targets --target x86_64-pc-windows-msvc
cargo clippy --locked --all-targets --target x86_64-pc-windows-msvc -- -D warnings
```

Verified on Linux x86_64 (Rust 1.100.1): fmt clean, clippy `-D warnings` clean
on both targets, **175 tests passing** (including 4 settings, 4 recent-file and
3 palette tests). The `x86_64-pc-windows-msvc` checks are **cross-compile
checks from Linux** — **nothing ran on Windows** and no Windows performance was
measured. See OWNER-TEST.md for the Windows validation steps.
