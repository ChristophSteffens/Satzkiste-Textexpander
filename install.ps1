# Baut den Textexpander und installiert ihn nach %LOCALAPPDATA%\Programs\Textexpander.
# Eine laufende Version wird beendet und danach im Hintergrund neu gestartet.

$ErrorActionPreference = 'Stop'
$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"

Push-Location $PSScriptRoot
try {
    cargo build --release
    if ($LASTEXITCODE -ne 0) { throw "Build fehlgeschlagen." }
} finally {
    Pop-Location
}

$target = Join-Path $env:LOCALAPPDATA 'Programs\Textexpander'
$exe = Join-Path $target 'textexpander.exe'
New-Item -ItemType Directory -Force $target | Out-Null

$running = @(Get-Process textexpander -ErrorAction SilentlyContinue)
if ($running) {
    $running | Stop-Process -Force
    $running | Wait-Process -Timeout 5 -ErrorAction SilentlyContinue
}

Copy-Item (Join-Path $PSScriptRoot 'target\release\textexpander.exe') $exe -Force

# Ein vorhandener Autostart-Eintrag soll auf die installierte Version zeigen.
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
if (Get-ItemProperty $run -Name Textexpander -ErrorAction SilentlyContinue) {
    Set-ItemProperty $run -Name Textexpander -Value "`"$exe`" --autostart"
}

Start-Process $exe -ArgumentList '--autostart'
Write-Host "Installiert: $exe (läuft im Infobereich der Taskleiste)"
