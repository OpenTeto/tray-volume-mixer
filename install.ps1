$ErrorActionPreference = "Stop"

$ProjectDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$ReleaseExe = Join-Path $ProjectDir "target\release\tray-volume-mixer.exe"

if (-not (Test-Path $ReleaseExe)) {
    throw "Release exe bulunamadi: $ReleaseExe. Once 'cargo build --release' calistirin."
}

$InstallDir = Join-Path $env:LOCALAPPDATA "TrayVolumeMixer"
$InstalledExe = Join-Path $InstallDir "TrayVolumeMixer.exe"
$IconPath = Join-Path $InstallDir "app.ico"

# Stop running instance if present before updating exe
Get-Process -Name "TrayVolumeMixer" -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 200

New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
Copy-Item -Path $ReleaseExe -Destination $InstalledExe -Force

# Generate matching 32x32 32-bit BGRA .ico file for Start Menu shortcut
$size = 32
$pixels = New-Object byte[] ($size * $size * 4)

for ($y = 0; $y -lt $size; $y++) {
    for ($x = 0; $x -lt $size; $x++) {
        $dx = if ($x -lt 7) { 7 - $x } elseif ($x -gt ($size - 8)) { $x - ($size - 8) } else { 0 }
        $dy = if ($y -lt 7) { 7 - $y } elseif ($y -gt ($size - 8)) { $y - ($size - 8) } else { 0 }
        $inside = ($dx * $dx + $dy * $dy) -le 49

        # BMP/ICO rows are stored bottom-to-top, BGRA order
        $row = ($size - 1) - $y
        $idx = ($row * $size + $x) * 4

        if (-not $inside) { continue }

        $r = [byte]28
        $g = [byte]28
        $b = [byte]32
        $a = [byte]255

        if ($x -eq 0 -or $x -eq ($size - 1) -or $y -eq 0 -or $y -eq ($size - 1)) {
            $r = 60; $g = 60; $b = 66
        }

        $bars = @(
            @(7, 10, 14),
            @(14, 17, 7),
            @(21, 24, 18)
        )
        foreach ($bar in $bars) {
            if ($x -ge $bar[0] -and $x -le $bar[1] -and $y -ge 6 -and $y -le 25) {
                if ($y -ge $bar[2]) {
                    $r = 232; $g = 232; $b = 236
                } else {
                    $r = 62; $g = 62; $b = 68
                }
            }
        }

        $pixels[$idx]     = $b
        $pixels[$idx + 1] = $g
        $pixels[$idx + 2] = $r
        $pixels[$idx + 3] = $a
    }
}

$andMaskSize = ($size * $size) / 8
$dibHeaderSize = 40
$imageBytes = $dibHeaderSize + $pixels.Length + $andMaskSize

$ms = New-Object System.IO.MemoryStream
$bw = New-Object System.IO.BinaryWriter($ms)
# ICONDIR
$bw.Write([uint16]0)             # reserved
$bw.Write([uint16]1)             # type = ICO
$bw.Write([uint16]1)             # count = 1
# ICONDIRENTRY
$bw.Write([byte]$size)           # width
$bw.Write([byte]$size)           # height
$bw.Write([byte]0)               # color count
$bw.Write([byte]0)               # reserved
$bw.Write([uint16]1)             # planes
$bw.Write([uint16]32)            # bpp
$bw.Write([uint32]$imageBytes)   # bytes in res
$bw.Write([uint32]22)            # image offset (6 + 16)
# BITMAPINFOHEADER
$bw.Write([uint32]40)            # biSize
$bw.Write([int32]$size)          # biWidth
$bw.Write([int32]($size * 2))    # biHeight (XOR + AND)
$bw.Write([uint16]1)             # biPlanes
$bw.Write([uint16]32)            # biBitCount
$bw.Write([uint32]0)             # biCompression (BI_RGB)
$bw.Write([uint32]$pixels.Length)# biSizeImage
$bw.Write([int32]0)              # biXPelsPerMeter
$bw.Write([int32]0)              # biYPelsPerMeter
$bw.Write([uint32]0)             # biClrUsed
$bw.Write([uint32]0)             # biClrImportant
# Pixel data + empty AND mask (alpha channel handles transparency)
$bw.Write($pixels)
$bw.Write((New-Object byte[] $andMaskSize))
$bw.Flush()
[System.IO.File]::WriteAllBytes($IconPath, $ms.ToArray())
$bw.Dispose()
$ms.Dispose()

# Create Start Menu shortcut
$StartMenuDir = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs"
$ShortcutPath = Join-Path $StartMenuDir "Tray Volume Mixer.lnk"

$WshShell = New-Object -ComObject WScript.Shell
$Shortcut = $WshShell.CreateShortcut($ShortcutPath)
$Shortcut.TargetPath = $InstalledExe
$Shortcut.WorkingDirectory = $InstallDir
$Shortcut.IconLocation = "$IconPath,0"
$Shortcut.Description = "Uygulama bazli global kisayollu ses karistiricisi"
$Shortcut.Save()

Write-Host "Kuruldu: $InstalledExe"
Write-Host "Start Menu kisayolu: $ShortcutPath"
