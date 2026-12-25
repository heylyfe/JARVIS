Jarvis for Windows (64-bit)

Two commands, in PowerShell in this folder:

  powershell -ExecutionPolicy Bypass -File .\install.ps1
  & "$env:LOCALAPPDATA\Jarvis\jarvis-settings.exe" --open

The first command copies jarvis-settings.exe, jarvis-host.exe and
jarvis-pill-demo.exe to %LOCALAPPDATA%\Jarvis and adds "Jarvis Settings"
to the Start menu. After that, open Jarvis Settings from the Start menu.

The settings screen opens in your browser. Settings are kept in
%APPDATA%\Jarvis; models and engines are kept in %LOCALAPPDATA%\Jarvis\models.

To remove the programs and the shortcut (settings and models stay):
  powershell -ExecutionPolicy Bypass -File "$env:LOCALAPPDATA\Jarvis\uninstall.ps1"

No extra DLLs are needed: the programs use the static C runtime, and the
settings page files are built into jarvis-settings.exe.
