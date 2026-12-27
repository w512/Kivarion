# Builds the installer for Windows and tries it out on a clean runner.
$ErrorActionPreference = 'Stop'
Set-Location "$PSScriptRoot/.."
$version = [regex]::Match((Get-Content -Raw crates/kivarion-desktop/Cargo.toml), '(?m)^version = "(\d+\.\d+\.\d+)"').Groups[1].Value
if (!$version) { throw 'No version in Cargo.toml' }
New-Item -ItemType Directory -Force target/dist | Out-Null
python scripts/licenses.py target/Licenses.json windows
if ($LASTEXITCODE) { throw 'License list failed' }

$kits = "${env:ProgramFiles(x86)}\Windows Kits\10\bin"
$rc = Get-ChildItem "$kits\*\x64\rc.exe" | Sort-Object FullName -Descending | Select-Object -First 1
if (!$rc) { throw 'Windows SDK not found' }
$numbers = $version.Replace('.', ',') + ',0'
@"
1 ICON "crates/kivarion-desktop/assets/icon.ico"
1 VERSIONINFO
FILEVERSION $numbers
PRODUCTVERSION $numbers
FILEOS 0x40004
FILETYPE 1
{
  BLOCK "StringFileInfo"
  {
    BLOCK "040904b0"
    {
      VALUE "CompanyName", "Nick Blokhin"
      VALUE "FileDescription", "Kivarion"
      VALUE "FileVersion", "$version"
      VALUE "LegalCopyright", "Copyright (C) 2026 Nick Blokhin"
      VALUE "ProductName", "Kivarion"
      VALUE "ProductVersion", "$version"
    }
  }
  BLOCK "VarFileInfo" { VALUE "Translation", 0x409, 1200 }
}
"@ | Set-Content target/kivarion.rc -Encoding ascii
& $rc.FullName /nologo /fo target/kivarion.res target/kivarion.rc
if ($LASTEXITCODE) { throw 'Resource compilation failed' }
# The C runtime goes into the app: a clean Windows does not have it.
$env:RUSTFLAGS = '-C target-feature=+crt-static'
cargo +stable rustc --release --locked -p kivarion-desktop --bin kivarion-desktop -- -C "link-arg=$PWD\target\kivarion.res"
if ($LASTEXITCODE) { throw 'Build failed' }
$app = "$PWD\target\release\kivarion-desktop.exe"
$text = [Text.Encoding]::Latin1.GetString([IO.File]::ReadAllBytes($app))
if ($text -match '(?i)(vcruntime|msvcp)\d+[\w]*\.dll') { throw "The app needs $($Matches[0])" }

$compiler = "${env:ProgramFiles(x86)}\NSIS\makensis.exe"
if (!(Test-Path $compiler)) {
    choco install nsis -y --no-progress
    if ($LASTEXITCODE) { throw 'NSIS installation failed' }
}
& $compiler /V2 /WX "/DVERSION=$version" "/DROOT=$PWD" scripts/kivarion.nsi
if ($LASTEXITCODE) { throw 'Installer compilation failed' }

# From here on it changes the user's own copy.
if (!$env:CI) { Write-Host 'Not tried out: this is not a CI runner'; exit }
$setup = "target\dist\Kivarion-$version-x64-setup.exe"
$folder = "$env:LOCALAPPDATA\Kivarion"
$settings = "$env:LOCALAPPDATA\us.blokhin.kivarion"
$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Kivarion'
function Start-Setup($file) { (Start-Process $file -ArgumentList '/S' -Wait -PassThru).ExitCode }
function Assert($condition, $message) { if (!$condition) { throw $message } }
Assert (!(Test-Path $folder)) 'A clean runner is needed'

# Over the last version made with Tauri, which had a folder for its settings.
$old = "$env:RUNNER_TEMP\old-setup.exe"
Invoke-WebRequest https://github.com/w512/Kivarion/releases/download/v1.8.1/Kivarion_1.8.1_x64-setup.exe -OutFile $old
Assert ((Get-FileHash $old).Hash -eq 'F04A2B8DF4A06025E33917495077F88B4AEF35C8A4C674E8502A042639C7CCAC') 'Kivarion 1.8.1 is another file'
Assert (!(Start-Setup $old)) 'Kivarion 1.8.1 was not installed'
Assert (Test-Path "$folder\Kivarion.exe") 'Kivarion 1.8.1 is in another folder'
New-Item -ItemType Directory -Force $settings | Out-Null
Set-Content "$settings\mark" 'kept'

Assert (!(Start-Setup $setup)) 'Installation failed'
Assert ((Get-FileHash "$folder\Kivarion.exe").Hash -eq (Get-FileHash $app).Hash) 'The old app is still there'
Assert ((Get-ItemProperty $key).DisplayVersion -eq $version) 'Windows shows another version'
$answer = "$env:RUNNER_TEMP\version.txt"
$process = Start-Process "$folder\Kivarion.exe" -ArgumentList '--version' -Wait -PassThru -RedirectStandardOutput $answer
$answer = (Get-Content -Raw $answer).Trim()
Write-Host $answer
Assert (!$process.ExitCode -and $answer -match "^Kivarion $([regex]::Escape($version)), [1-9]\d+ components$") 'The app does not find its files'

# A running app is neither ended nor replaced.
$process = Start-Process "$folder\Kivarion.exe" -PassThru
Start-Sleep 10
Assert (!$process.HasExited) "The app ended with $($process.ExitCode)"
Assert ((Start-Setup $setup) -eq 2) 'The installer ignores a running app'
Assert (!$process.HasExited) 'The installer ended the app'
Stop-Process $process
$process.WaitForExit()

Assert (!(Start-Setup "$folder\uninstall.exe")) 'Uninstall failed'
# The uninstaller goes on in a copy of itself.
for ($i = 0; $i -lt 50 -and (Test-Path $folder); $i++) { Start-Sleep -Milliseconds 200 }
Assert (!(Test-Path $folder) -and !(Test-Path $key)) 'Something is left after uninstalling'
Assert (Test-Path "$settings\mark") 'Uninstalling removed the settings'
Write-Host "$setup is ready"
