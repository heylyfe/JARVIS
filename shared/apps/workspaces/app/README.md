# Workspaces window

Saves how your windows are arranged and brings them back with one click, including apps that are closed, folders, files and web pages. Built on `workspaces-core`; what it does and where files are kept is in [DESIGN.md](../../../docs/workspaces/DESIGN.md#window).

```sh
workspaces.exe                  # the window
workspaces.exe --open "Coding"  # open a setup by name
workspaces.exe --park           # set the window in front aside
workspaces.exe --parked         # show the parked windows
workspaces.exe --view 1234      # keep this window in view, used by "Keep in view"
```

- `src/lib.rs`: files, notes and wording, tested on Linux.
- `src/opener.rs`: starts programs, files and web pages on Windows.
- `src/windows.rs`: the window.
- `src/chats.rs`, `src/connect.rs`: chats with coding agents, and the line in the agents' settings, tested on Linux.
- `src/parked.rs`: which windows are parked, tested on Linux.
- `src/view.rs`: live pictures and picture in picture.
- `src/programs.rs`: finds and opens the window of a chat.
- `src/hook.rs` (`workspaces-hook.exe`): what an agent runs at each event.
- `src/cards.rs`, `src/corner.rs` (`workspaces-cards.exe`): the "needs you" cards. Ends when no chat needs you.

No administrator rights, Windows hooks, injection or lasting background process. Included in `scripts/build-pack.ps1` as the `workspaces` component.

## Checks

```sh
cargo test
cargo clippy --target x86_64-pc-windows-gnu
```

## Not tested yet

The window was tried in Wine: saving, editing, opening closed apps, failures, minimising the rest, `--open`, and chats with made-up agent reports (settle, undo, cards, switching agents on and off), parking and bringing back windows, and a setup hotkey through Helper. No real agent has used it. Wine has no live pictures, so those and picture in picture never ran. It has never run on Windows. Store apps, several screens, scaling, Narrator, games and Brave are open: see [OWNER-TEST.md](../../../docs/workspaces/OWNER-TEST.md), steps 21 to 43.
