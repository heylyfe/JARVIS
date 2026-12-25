# Turns your own Windows 11 USB stick into a LyfeOS one (docs/setup/USB.md).
#
# First make the stick with Microsoft's Media Creation Tool. This script then
# takes the Windows image on it, removes the extras, turns the tracking off,
# puts LyfeOS inside and writes the image back. It never formats a drive, and
# it leaves the boot files, Defender, Update, Recovery, the Store and Xbox alone.
param(
    # Letter of the stick, such as E. Not needed when only one fits.
    [string]$Stick,
    # Core is Home, Professional is Pro. Default: the same as this PC, so its licence fits.
    [string]$Edition = (Get-ItemProperty "HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion").EditionID,
    [string]$Pack = "$PSScriptRoot\pack",
    # Needs 25 GB for a while. Everything in it is removed at the end.
    [string]$Work = "$env:SystemDrive\LyfeOS-work",
    # For a stick that is only for other PCs.
    [switch]$NoDrivers,
    [switch]$Yes
)
$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"   # its bar makes copying much slower

# The same lists as Settings has. apps/settings/app/tests/os_image.rs compares them.
$extras = @(
    "Microsoft.Copilot",
    "MicrosoftWindows.Client.WebExperience",
    "Microsoft.BingNews",
    "Microsoft.MicrosoftOfficeHub",
    "MSTeams",
    "Clipchamp.Clipchamp",
    "Microsoft.Todos",
    "Microsoft.MicrosoftSolitaireCollection",
    "Microsoft.WindowsFeedbackHub",
    "Microsoft.PowerAutomateDesktop",
    "Microsoft.Windows.DevHome"
)
$policies = @(
    @("Pc", "Policies\Microsoft\Windows\DataCollection", "AllowTelemetry", 0),
    @("Pc", "Policies\Microsoft\Windows\DataCollection", "LimitDiagnosticLogCollection", 1),
    @("Pc", "Policies\Microsoft\Windows\DataCollection", "LimitDumpCollection", 1),
    @("Pc", "Policies\Microsoft\Windows\DataCollection", "DoNotShowFeedbackNotifications", 1),
    @("Person", "Policies\Microsoft\Windows\Explorer", "DisableSearchBoxSuggestions", 1),
    @("Pc", "Policies\Microsoft\Windows\Windows Search", "EnableDynamicContentInWSB", 0),
    @("Pc", "Policies\Microsoft\Windows\System", "EnableActivityFeed", 0),
    @("Pc", "Policies\Microsoft\Windows\DeliveryOptimization", "DODownloadMode", 0),
    @("Pc", "Policies\Microsoft\Windows\WindowsAI", "DisableAIDataAnalysis", 1),
    @("Pc", "Policies\Microsoft\Windows\WindowsAI", "DisableClickToDo", 1),
    @("Pc", "Microsoft\Windows\CurrentVersion\Policies\Paint", "DisableCocreator", 1),
    @("Pc", "Microsoft\Windows\CurrentVersion\Policies\Paint", "DisableImageCreator", 1),
    @("Pc", "Microsoft\Windows\CurrentVersion\Policies\Paint", "DisableGenerativeFill", 1),
    @("Pc", "Microsoft\Windows\CurrentVersion\Policies\Explorer", "AllowOnlineTips", 0),
    @("Pc", "Policies\Microsoft\Windows NT\Terminal Services", "fAllowToGetHelp", 0)
)
$services = @("DiagTrack")

function Step($text) { Write-Host ("{0:HH:mm}  {1}" -f (Get-Date), $text) }
function Invoke-Reg {
    $said = & reg.exe @args 2>&1
    if ($LASTEXITCODE -ne 0) { throw "reg $args failed: $said" }
}
function Set-Value($key, $name, $value, $kind = "DWord") {
    [Microsoft.Win32.Registry]::SetValue("HKEY_LOCAL_MACHINE\$key", $name, $value, $kind)
}
function Find-Image($root) {
    foreach ($name in "install.esd", "install.wim") {
        if (Test-Path "$root\sources\$name") { return "$root\sources\$name" }
    }
}

$admin = [Security.Principal.WindowsBuiltInRole]::Administrator
if (-not ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole($admin)) {
    throw "Changing a Windows image needs administrator rights. Double-click 'Make LyfeOS stick.cmd' instead."
}
if (-not (Test-Path "$Pack\setup.exe")) { throw "No LyfeOS pack in $Pack." }

# 1. The stick. Only drives that already hold a 64-bit Windows installer count.
$sticks = @([IO.DriveInfo]::GetDrives() | Where-Object {
        $_.IsReady -and $_.DriveType -in "Removable", "Fixed" -and $_.Name -ne "$env:SystemDrive\" -and
        (Test-Path "$($_.Name)efi\boot\bootx64.efi") -and (Find-Image $_.Name.TrimEnd("\"))
    })
if ($Stick) { $sticks = @($sticks | Where-Object { $_.Name[0] -eq $Stick[0] }) }
if (-not $sticks) {
    throw "No Windows USB stick found. Make one first: open https://www.microsoft.com/software-download/windows11, " +
    "get the Media Creation Tool and choose 'USB flash drive'. A stick LyfeOS already changed has to be made again too."
}
if ($sticks.Count -gt 1) { throw "More than one Windows stick: $($sticks.Name -join ', '). Unplug the others, or add -Stick and its letter." }
$drive = $sticks[0]
$root = $drive.Name.TrimEnd("\")
$source = Find-Image $root

# 2. The edition.
$images = @(Get-WindowsImage -ImagePath $source | ForEach-Object { Get-WindowsImage -ImagePath $source -Index $_.ImageIndex })
$image = $images | Where-Object { $_.EditionId -eq $Edition } | Select-Object -First 1
if (-not $image) { throw "This stick has no '$Edition'. Add -Edition and one of: $($images.EditionId -join ', ')." }

New-Item -ItemType Directory -Force $Work | Out-Null
$Work = Join-Path (Resolve-Path $Work).Path "image"   # a folder of our own, so clearing it is safe
$mount = "$Work\mount"
if (([IO.DriveInfo]$Work.Substring(0, 1)).AvailableFreeSpace -lt 25GB) { throw "$Work needs 25 GB free. Pick another drive with -Work." }

# A new Windows may not know this PC's network card, and without internet its
# setup stops at the sign-in. Only drivers of real cards (not of a VPN), and
# only those Windows did not bring itself. On another PC they do nothing.
$drivers = @()
if (-not $NoDrivers -and $env:PROCESSOR_ARCHITECTURE -eq "AMD64") {
    $drivers = @(Get-CimInstance Win32_PnPSignedDriver -Filter "DeviceClass = 'NET'" |
        Where-Object { $_.DeviceID -match "^(PCI|USB)\\" -and $_.InfName -match "^oem\d+\.inf$" } |
        Sort-Object InfName -Unique)
}

Write-Host "`n  Stick    $root $($drive.VolumeLabel)"
Write-Host "  Windows  $($image.ImageName) $($image.Version)"
if ($drivers) { Write-Host "  Network  $($drivers.DeviceName -join ', ') of this PC" }
Write-Host "  The Windows on this stick becomes LyfeOS. Other files on it stay.`n"
if (-not $Yes -and (Read-Host "Go ahead? [y/N]") -notmatch "^[yo]") { Write-Host "Nothing was changed."; return }

function Clear-Work {
    foreach ($hive in "LYFE_PC", "LYFE_SYSTEM", "LYFE_PERSON") {
        if (Test-Path "Registry::HKEY_LOCAL_MACHINE\$hive") { Invoke-Reg unload "HKLM\$hive" }
    }
    if (Get-WindowsImage -Mounted | Where-Object { $_.Path -eq $mount }) {
        Dismount-WindowsImage -Path $mount -Discard | Out-Null
    }
    if (Test-Path $Work) { Remove-Item -Recurse -Force $Work }
}

Clear-Work   # what an interrupted run left
try {
    New-Item -ItemType Directory -Force $mount | Out-Null
    Step "Taking Windows from the stick (the long steps take several minutes each)"
    Export-WindowsImage -SourceImagePath $source -SourceIndex $image.ImageIndex -DestinationImagePath "$Work\full.wim" -CheckIntegrity | Out-Null
    Step "Opening it"
    Mount-WindowsImage -ImagePath "$Work\full.wim" -Index 1 -Path $mount | Out-Null

    # 3. Extras. Removed from the image, Windows does not install them for new
    # users or bring them back with an update. The Store still has them.
    $there = @(Get-AppxProvisionedPackage -Path $mount | Where-Object { $_.DisplayName -in $extras })
    foreach ($app in $there) {
        Step "Removing $($app.DisplayName)"
        Remove-AppxProvisionedPackage -Path $mount -PackageName $app.PackageName | Out-Null
    }

    # 4. Tracking, and LyfeOS Setup at the first sign-in of each person. RunOnce
    # of the person, not FirstLogonCommands: that one would run as administrator.
    Step "Turning tracking off"
    Invoke-Reg load HKLM\LYFE_PC "$mount\Windows\System32\config\SOFTWARE"
    Invoke-Reg load HKLM\LYFE_SYSTEM "$mount\Windows\System32\config\SYSTEM"
    Invoke-Reg load HKLM\LYFE_PERSON "$mount\Users\Default\NTUSER.DAT"
    foreach ($policy in $policies) {
        $hive = if ($policy[0] -eq "Pc") { "LYFE_PC" } else { "LYFE_PERSON\Software" }
        Set-Value "$hive\$($policy[1])" $policy[2] $policy[3]
    }
    foreach ($service in $services) {
        $key = "LYFE_SYSTEM\ControlSet001\Services\$service"
        if (Test-Path "Registry::HKEY_LOCAL_MACHINE\$key") { Set-Value $key "Start" 4 }
    }
    # "!" keeps the entry until Setup ends, so a power cut does not lose it.
    $once = "LYFE_PERSON\Software\Microsoft\Windows\CurrentVersion\RunOnce"
    Set-Value $once "!LyfeOS" '"C:\Program Files\LyfeOS\setup.exe" install --fresh' "String"
    [gc]::Collect()   # lets go of the hives, or they cannot be unloaded
    foreach ($hive in "LYFE_PC", "LYFE_SYSTEM", "LYFE_PERSON") { Invoke-Reg unload "HKLM\$hive" }

    Step "Putting LyfeOS in"
    $inside = "$mount\Program Files\LyfeOS"
    if (Test-Path $inside) { Remove-Item -Recurse -Force $inside }   # a stick made before
    Copy-Item $Pack $inside -Recurse
    # Downloaded files are marked, and Windows would ask about each at the first sign-in.
    Get-ChildItem $inside -Recurse -File | Unblock-File

    foreach ($driver in $drivers) {
        Step "Adding the driver of $($driver.DeviceName)"
        $folder = "$Work\drivers\$($driver.InfName)"
        New-Item -ItemType Directory -Force $folder | Out-Null
        # Windows' own copy, signature included. Windows refuses unsigned ones here.
        & pnputil.exe /export-driver $driver.InfName $folder | Out-Null
        try { Add-WindowsDriver -Path $mount -Driver $folder -Recurse | Out-Null }
        catch { Write-Warning "It did not go in, so the new Windows may need it by hand: $($_.Exception.Message)" }
    }

    Step "Closing it"
    Dismount-WindowsImage -Path $mount -Save | Out-Null
    Step "Packing it small (the longest step)"
    # A second export leaves out what was removed.
    Export-WindowsImage -SourceImagePath "$Work\full.wim" -SourceIndex 1 -DestinationImagePath "$Work\slim.wim" -CompressionType max -CheckIntegrity | Out-Null
    Remove-Item "$Work\full.wim"
    New-Item -ItemType Directory "$Work\parts" | Out-Null
    # The stick is FAT32, which holds files up to 4 GB. Windows Setup reads both
    # names. Windows refuses to split an image that already fits in one part.
    if ((Get-Item "$Work\slim.wim").Length -gt 3800MB) {
        Split-WindowsImage -ImagePath "$Work\slim.wim" -SplitImagePath "$Work\parts\install.swm" -FileSize 3800 -CheckIntegrity | Out-Null
    } else {
        Move-Item "$Work\slim.wim" "$Work\parts\install.wim"
    }
    $parts = Get-ChildItem "$Work\parts"

    # 5. Only now is the stick touched.
    $old = (Get-Item $source).Length
    $new = ($parts | Measure-Object Length -Sum).Sum
    if ($drive.AvailableFreeSpace + $old -lt $new) { throw "The stick is too small. Nothing on it was changed." }
    Step "Writing the stick. Do not unplug it"
    Remove-Item $source
    foreach ($part in $parts) {
        Copy-Item $part.FullName "$root\sources\"
        if ((Get-FileHash $part.FullName).Hash -ne (Get-FileHash "$root\sources\$($part.Name)").Hash) {
            throw "The stick did not keep $($part.Name) as written. Try another stick."
        }
    }
    Step ("Done. Windows was {0:N1} GB, and is {1:N1} GB with LyfeOS inside." -f ($old / 1GB), ($new / 1GB))
    Write-Host "`nNext: eject the stick, plug it into the PC to install, and start that PC from it."
    Write-Host "You choose the drive there. Installing erases what is on that drive, so back up first."
} finally {
    Clear-Work
}
