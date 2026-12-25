Jarvis for Linux (x64)

Two commands, in a terminal in this folder:

  bash ./install.sh
  "$HOME/.local/bin/jarvis-settings"

The first command copies jarvis-settings, jarvis-settings-window, jarvis-host
and jarvis-pill-demo to ~/.local/bin and adds "Jarvis Settings" to the
applications menu. After that, launch Jarvis Settings from the applications
menu.

Jarvis Settings opens a native window with WebKitGTK. If WebKitGTK is missing,
it prints one line and opens the page in your browser instead. Use --open on
jarvis-settings to open the browser directly for debugging.

Settings are kept in ~/.config/Jarvis; models and engines are kept in
~/.local/share/Jarvis/models.

To remove the programs and the menu entry (settings and models stay):
  bash ./uninstall.sh

