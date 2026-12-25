Jarvis for Linux (x64)

Two commands, in a terminal in this folder:

  bash ./install.sh
  "$HOME/.local/bin/jarvis-settings" --open

The first command copies jarvis-settings, jarvis-host and jarvis-pill-demo to
~/.local/bin and adds "Jarvis Settings" to the applications menu. After that,
launch Jarvis Settings from the applications menu.

The settings screen opens in your browser. Settings are kept in
~/.config/Jarvis; models and engines are kept in ~/.local/share/Jarvis/models.

To remove the programs and the menu entry (settings and models stay):
  bash ./uninstall.sh
