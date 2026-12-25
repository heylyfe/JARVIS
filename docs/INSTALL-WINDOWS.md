# Install Jarvis on Windows

## Install from the release zip

1. Download `Jarvis-v0.1.0-windows-x64.zip` from the GitHub Releases page.
2. Extract it to any folder (a folder with a space in its path is fine).
3. Open PowerShell in that folder and run:

```powershell
powershell -ExecutionPolicy Bypass -File .\install.ps1
& "$env:LOCALAPPDATA\Jarvis\jarvis-settings.exe" --open
```

`install.ps1` copies `jarvis-settings.exe`, `jarvis-host.exe` and
`jarvis-pill-demo.exe` to `%LOCALAPPDATA%\Jarvis` and adds **Jarvis Settings**
to the Start menu. The settings screen opens in the default browser. After the
first time, use the Start menu shortcut; it passes `--open` and opens no
terminal window. `jarvis-settings.exe` is a GUI-subsystem program, and engines
are started headless with `CREATE_NO_WINDOW`.

No extra DLL or resource file is needed. The release programs use the static
C runtime, and the settings page files are built into `jarvis-settings.exe`.

If you run `install.ps1` from a source checkout instead of the release zip, it
builds the three programs with Cargo (Rust 1.85 or newer, stable MSVC
toolchain). `install.ps1` is safe to run again.

## Where things live

- Programs: `%LOCALAPPDATA%\Jarvis\jarvis-settings.exe`, `jarvis-host.exe`,
  `jarvis-pill-demo.exe`, `uninstall.ps1`, `README.txt`.
- Start menu shortcut: `%APPDATA%\Microsoft\Windows\Start Menu\Programs\Jarvis Settings.lnk`.
- Settings: `%APPDATA%\Jarvis\settings.json`.
- API key and engine logs: next to the settings file.
- Models and downloaded engines: `%LOCALAPPDATA%\Jarvis\models`.

On first start with no `%APPDATA%\Jarvis\settings.json`, the settings screen
creates the defaults and opens the setup dialog (LFM 3 1.7B or Gemma 4 12B,
engine/model download, Start Jarvis). Skip keeps the defaults and the dialog
does not open again.

## Remove

```powershell
powershell -ExecutionPolicy Bypass -File "$env:LOCALAPPDATA\Jarvis\uninstall.ps1"
```

It removes the three programs, the start menu shortcut and `uninstall.ps1`. It
keeps your settings in `%APPDATA%\Jarvis` and models in
`%LOCALAPPDATA%\Jarvis\models`.

## What is checked and what still needs a real PC

The GitHub Actions `windows` job builds and runs the tests on `windows-latest`
for `jarvis-settings`, `jarvis-host`, `lyfe-voice`, `desktop-agent` and the
shared crates. It also checks that `jarvis-settings.exe` has the GUI subsystem,
that first-run paths work under `%APPDATA%` with a space in the folder name,
and that the copied release binary serves its embedded page and script from
another working directory. The release workflow builds the zip and checks the
GUI subsystem again.

Not yet tested on real Windows hardware: a real microphone and speaker, a real
GPU with Strata, and a real model download in the settings dialog. Those need
a run on Nate's PC.
