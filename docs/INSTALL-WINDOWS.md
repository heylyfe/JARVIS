# Install Jarvis on Windows

## Install from the release zip

1. Download `Jarvis-v0.1.0-windows-x64.zip` from the GitHub Releases page.
2. Extract it to any folder (a folder with a space in its path is fine).
3. Open PowerShell in that folder and run:

```powershell
powershell -ExecutionPolicy Bypass -File .\install.ps1
& "$env:LOCALAPPDATA\Jarvis\jarvis-settings.exe"
```

`install.ps1` copies `jarvis-settings.exe`, `jarvis-settings-window.exe`,
`jarvis-host.exe` and `jarvis-pill-demo.exe` to `%LOCALAPPDATA%\Jarvis` and
adds **Jarvis Settings** to the Start menu. The settings screen opens in its
own native window with the LyfeOS look, with a tray icon for Open settings,
Start engine, Stop engine, Unload model and Quit. Closing the window hides it
to the tray; Quit stops a running engine and exits. Add `--open` to
`jarvis-settings.exe` to open the page in the default browser for debugging.
After the first time, use the Start menu shortcut; it opens no terminal
window. Both settings programs are GUI-subsystem programs, and engines are
started headless with `CREATE_NO_WINDOW`.

No extra DLL or resource file is needed. The release programs use the static
C runtime, and the settings page files are built into `jarvis-settings.exe`.
The native window uses the WebView2 Runtime that comes with Windows 10 and 11.

If you run `install.ps1` from a source checkout instead of the release zip, it
builds the programs with Cargo (Rust 1.85 or newer, stable MSVC toolchain).
`install.ps1` is safe to run again.

## Where things live

- Programs: `%LOCALAPPDATA%\Jarvis\jarvis-settings.exe`,
  `jarvis-settings-window.exe`, `jarvis-host.exe`, `jarvis-pill-demo.exe`,
  `uninstall.ps1`, `README.txt`.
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

It removes the four programs, the Start menu shortcut and `uninstall.ps1`. It
keeps your settings in `%APPDATA%\Jarvis` and models in
`%LOCALAPPDATA%\Jarvis\models`. Remove the Jarvis Start-up entry with the
Start-up switch in Settings before uninstalling, or with `reg delete` later.

## What is checked and what still needs a real PC

The GitHub Actions `windows` job builds and runs the tests on `windows-latest`
for `jarvis-settings`, `jarvis-host`, `lyfe-voice`, `desktop-agent` and the
shared crates. It also checks that both settings programs have the GUI
subsystem, builds the native window and tray helper, runs the Start-up registry
entry and read-only settings checks, and verifies the installer in a folder
with spaces. The Linux job installs WebKitGTK development files, builds and
tests the native window helper, and tests the browser fallback line. The
release workflow builds both zips and checks both GUI subsystems again.

Not yet tested by a person on a Windows desktop: the actual WebView2 window,
tray menu clicks, hiding to the tray, and the Start-up entry after sign-in.
Those need a look on Nate's PC.

Not yet tested on real Windows hardware: a real microphone and speaker, a real
GPU with Strata, and a real model download in the settings dialog. Those need
a run on Nate's PC.
