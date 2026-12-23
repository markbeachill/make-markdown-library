# Installs the app silently, checks a scheduled-style run, and uninstalls it.
param([Parameter(Mandatory)][string]$Setup)
$ErrorActionPreference = "Stop"
$setupPath = (Resolve-Path $Setup).Path
$work = Join-Path ([IO.Path]::GetTempPath()) ("mdlib-try-" + [guid]::NewGuid().ToString("N"))
$app = Join-Path $work "app"
$env:MDLIB_HOME = Join-Path $work "home"
New-Item -ItemType Directory -Force "$work\Papers\Ünïcode folder" | Out-Null
Set-Content -Encoding utf8 "$work\Papers\Ünïcode folder\note.txt" "The committee agreed the budget for the harbour repairs."

function Check($ok, $what) { if (-not $ok) { throw "Failed: $what" } else { Write-Host "OK: $what" } }

$p = Start-Process $setupPath -ArgumentList "/S", "/D=$app" -Wait -PassThru
Check ($p.ExitCode -eq 0) "the installer finishes"
Get-ChildItem $app | ForEach-Object { Write-Host "  $($_.Name)  $($_.Length)" }
foreach ($f in "markdown-library.exe", "mdlib.exe", "pdfium.dll", "licences.txt") { Check (Test-Path "$app\$f") "$f is installed" }

$toml = "id='try'`nname='Try'`noutput='$work\Markdown'`n[[sources]]`npath='$work\Papers'`n"
[IO.File]::WriteAllText("$work\job.toml", $toml)
& "$app\mdlib.exe" import "$work\job.toml"
$p = Start-Process "$app\markdown-library.exe" -ArgumentList "--run-job", "try" -Wait -PassThru
Check ($p.ExitCode -eq 0) "a scheduled run finishes"
Check (Test-Path "$work\Markdown\Papers\Ünïcode folder\note.txt.md") "the markdown is written"

$p = Start-Process "$app\markdown-library.exe" -PassThru
Start-Sleep 8
$p.Refresh()
Check (-not $p.HasExited) "the window stays open"
Check ($p.MainWindowTitle -eq "Markdown Library") "the window is shown"
$p.Kill(); $p.WaitForExit()

$p = Start-Process "$app\uninstall.exe" -ArgumentList "/S", "_?=$app" -Wait -PassThru
Check (-not (Test-Path "$app\markdown-library.exe")) "the uninstaller removes the app"
Check (Test-Path "$work\Markdown\Papers") "the markdown stays"
