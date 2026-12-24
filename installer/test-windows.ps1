# Build the installer from the programs in $Programs, install with
# install.ps1 as on a computer that has nothing yet, use and uninstall it.
# Changes the PATH of the current user, so it is meant for throwaway machines
# and refuses to run elsewhere.
param(
    [Parameter(Mandatory)] [string] $Programs,
    [Parameter(Mandatory)] [string] $Version,
    # Name of the installer to leave in the current folder, without .exe.
    [Parameter(Mandatory)] [string] $Name
)
$ErrorActionPreference = 'Stop'
if ($env:CI -ne 'true') { throw 'This changes your PATH; it only runs in CI.' }

function Get-UserPath {
    (Get-Item HKCU:\Environment).GetValue('Path', '', 'DoNotExpandEnvironmentNames')
}
function Assert([bool] $Condition, [string] $What) {
    if (-not $Condition) { throw "FAILED: $What (PATH: $(Get-UserPath))" }
    "ok: $What"
}

$full = (Resolve-Path $Programs).Path
foreach ($program in 'pellicula.exe', 'pellicula-gui.exe') {
    $text = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes("$full\$program"))
    Assert ($text -notmatch 'VCRUNTIME140') "$program needs no Visual C++ redistributable"
}

$iscc = "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe"
& $iscc /Qp "/DVersion=$Version" "/DPrograms=$full" "/O$PWD" "/F$Name" "$PSScriptRoot\pellicula.iss"
if ($LASTEXITCODE) { throw "ISCC failed: $LASTEXITCODE" }

# A release to install from.
$env:PELLICULA_FROM = Join-Path $env:RUNNER_TEMP 'release'
New-Item -ItemType Directory $env:PELLICULA_FROM | Out-Null
$setup = "$env:PELLICULA_FROM\test-windows-setup.exe"
Copy-Item "$PWD\$Name.exe" $setup
"$((Get-FileHash $setup).Hash.ToLower())  test-windows-setup.exe" | Set-Content "$env:PELLICULA_FROM\SHA256SUMS"

$before = '%USERPROFILE%\my tools;C:\other'
Set-ItemProperty HKCU:\Environment Path $before -Type ExpandString
$folder = "$env:LOCALAPPDATA\Programs\Pellicula"
$bare = "$env:SystemRoot\System32;$env:SystemRoot;$env:SystemRoot\System32\WindowsPowerShell\v1.0"

# As people run it, in PowerShell 7 and then in Windows PowerShell, with
# none of the tools of this build machine on the PATH.
$command = "Get-Content -Raw '$PSScriptRoot\install.ps1' | Invoke-Expression"
$shells = (Get-Process -Id $PID).Path, "$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe"
foreach ($shell in $shells) {
    $env:PATH = $bare
    $said = & $env:ComSpec /d /c "set PSModulePath=& `"$shell`" -NoProfile -ExecutionPolicy Bypass -Command `"$command`"" | Out-String
    $said
    Assert ($LASTEXITCODE -eq 0 -and $said -match 'everything works') "$(Split-Path -Leaf $shell) installs all of it"
    Assert ((Get-UserPath) -ceq "$before;$folder") 'the folder is on the PATH once and the rest is kept'
}
Assert ((Get-Item HKCU:\Environment).GetValueKind('Path') -eq 'ExpandString') 'variables in PATH still expand'

# What a new terminal gets: the system's folders, then the PATH of the user.
$env:PATH = "$bare;" + [Environment]::GetEnvironmentVariable('Path', 'User')
Push-Location "$env:SystemDrive\"
$said = & $env:ComSpec /d /c 'pellicula doctor' | Out-String
Assert ($said -match 'everything works') 'a new terminal runs pellicula by name'
$stored = 'https://raw.githubusercontent.com/nhxzjt/pellicula/e9b7f12b02cd1ffe9e3f50ebeaf7a990c07d6b55/crates/pellicula/tests/frozen/f2-16.mp4'
$fetched = Join-Path $env:RUNNER_TEMP 'fetched.mp4'
& $env:ComSpec /d /c "pellicula fetch $stored `"$fetched`" --sandbox require 2>&1" | Out-Host
$whole = "$PSScriptRoot\..\crates\pellicula\tests\frozen\f2-16.mp4"
Assert ((Test-Path $fetched) -and (Get-FileHash $fetched).Hash -eq (Get-FileHash $whole).Hash) 'a confined yt-dlp downloads a video'
Pop-Location
Assert (Test-Path "$folder\pellicula-gui.exe") 'the app is beside it'
Assert (Test-Path "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Pellicula.lnk") 'the Start menu has it'

Add-Content $setup 'x'
$refused = $false
try { Get-Content -Raw "$PSScriptRoot\install.ps1" | Invoke-Expression } catch { $refused = "$_" -match 'checksum' }
Assert $refused 'a damaged download is refused'

$run = Start-Process "$folder\unins000.exe" '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' -Wait -PassThru
Assert ($run.ExitCode -eq 0) 'the uninstaller succeeds'
Assert ((Get-UserPath) -ceq $before) 'uninstalling restores PATH'
Assert (-not (Get-ChildItem $folder -ErrorAction SilentlyContinue)) 'uninstalling leaves no file'
exit 0
