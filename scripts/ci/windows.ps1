# On GitHub's machine, never on yours: runs the setup in dist\ as people do, opens Raylith on
# the hosts and on a project, updates it while it's open, and takes it off again. Pictures
# and logs go into the folder given.
#   scripts/ci/windows.ps1 seen
param([string]$seen)
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true') { throw "This is for GitHub's machines: it changes the account it runs in." }
Set-Location (Join-Path $PSScriptRoot '..\..')
New-Item -ItemType Directory -Force $seen | Out-Null
$seen = (Resolve-Path $seen).Path
$version = (Get-Content VERSION -Raw).Trim()
$setup = (Resolve-Path "dist\Raylith-Editor-$version-windows-x64-setup.exe").Path
$app = Join-Path $env:LOCALAPPDATA 'Programs\Raylith Editor'
$exe = Join-Path $app 'raylith.exe'
$settings = Join-Path $env:APPDATA 'Raylith'

Write-Host '== install it'
$done = Start-Process $setup -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', "/LOG=$seen\setup.log" -Wait -PassThru
if ($done.ExitCode -ne 0) { throw "the setup stopped ($($done.ExitCode))" }
foreach ($f in 'raylith.exe', 'raylithd.exe', 'install.ps1', 'LICENSE', 'THIRD_PARTY_NOTICES.txt', 'remote\raylithd-linux-amd64.gz') {
    if (-not (Test-Path (Join-Path $app $f))) { throw "the setup left out $f" }
}
if (-not (Test-Path "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Raylith Editor.lnk")) { throw 'no place in the Start menu' }
$about = (Get-Item $exe).VersionInfo
$about | Format-List FileDescription, ProductName, FileVersionRaw
if ("$($about.FileVersionRaw)" -ne "$version.0") { throw "raylith.exe doesn't say which version it is" }
if ($about.FileDescription -ne 'Raylith Editor') {
    # what its version information holds, from its name on
    $text = [Text.Encoding]::Unicode.GetString([IO.File]::ReadAllBytes($exe))
    $at = $text.IndexOf('VS_VERSION_INFO')
    Write-Host "no name; VS_VERSION_INFO at ${at}:"
    if ($at -ge 0) { Write-Host ($text.Substring($at, 500) -replace '[^ -~]', '.') }
    $unnamed = $true
}

Write-Host '== a project'
$project = Join-Path $env:USERPROFILE 'here'
New-Item -ItemType Directory -Force "$project\src" | Out-Null
Set-Content "$project\README.md" '# Shop'
Set-Content "$project\src\main.rs" 'fn main() {}'
git -C $project init -q
git -C $project add .
git -C $project -c user.name=ann -c user.email=ann@example.com commit -q -m 'Start'
Add-Content "$project\README.md" 'More to come.'

function Save-Picture($name) {
    Add-Type -AssemblyName System.Windows.Forms, System.Drawing
    $screen = [Windows.Forms.Screen]::PrimaryScreen.Bounds
    $picture = New-Object Drawing.Bitmap $screen.Width, $screen.Height
    [Drawing.Graphics]::FromImage($picture).CopyFromScreen($screen.Location, [Drawing.Point]::Empty, $screen.Size)
    $picture.Save("$seen\$name.png")
}

# Waits for $check, with Raylith (any, or this one) open all the while.
function Wait-Raylith($name, $check) {
    $good = $false
    for ($i = 0; $i -lt 30 -and -not $good; $i++) {
        Start-Sleep 2
        $good = [bool](& $check)
    }
    Start-Sleep 6
    Save-Picture $name
    if (-not (Get-Process raylith -ErrorAction SilentlyContinue)) { throw "${name}: Raylith stopped by itself" }
    if (-not $good) { Get-Process | Where-Object Name -like 'raylith*' | Format-Table Id, Name, MainWindowTitle; throw "${name}: it didn't get that far" }
    Write-Host "${name}: fine"
}
function Close-Raylith($process) {
    $process.CloseMainWindow() | Out-Null
    if (-not $process.WaitForExit(20000)) { throw "it didn't close" }
}

Write-Host '== open it'
$raylith = Start-Process $exe -PassThru
Wait-Raylith 'hosts' { (Get-Process -Id $raylith.Id -ErrorAction SilentlyContinue).MainWindowTitle }
Close-Raylith $raylith

function Set-Reopen { [IO.File]::WriteAllText("$settings\reopen.json", (ConvertTo-Json -Compress -InputObject @(@{ mode = 'local'; host = ''; root = $project }))) }
New-Item -ItemType Directory -Force $settings | Out-Null
Set-Reopen
$raylith = Start-Process $exe -PassThru
Wait-Raylith 'here' { Get-Process raylithd -ErrorAction SilentlyContinue }

Write-Host '== update it while it is open'
Set-Reopen
$update = Start-Process $setup -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', "/waitfor=$($raylith.Id)", "`"/relaunch=$exe`"", "/LOG=$seen\update.log" -PassThru
Start-Sleep 3
if ($update.HasExited) { throw "the update didn't wait for Raylith to close" }
Close-Raylith $raylith
$update.WaitForExit(120000) | Out-Null
if ($update.ExitCode -ne 0) { throw "the update stopped ($($update.ExitCode))" }
Wait-Raylith 'updated' { Get-Process raylithd -ErrorAction SilentlyContinue }
Get-Process raylith | ForEach-Object { Close-Raylith $_ }

Write-Host '== and take it off'
Start-Sleep 3
Start-Process "$app\unins000.exe" -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART' -Wait
for ($i = 0; $i -lt 15 -and (Test-Path $exe); $i++) { Start-Sleep 1 }
if (Test-Path $exe) { throw 'the uninstaller left Raylith behind' }
if ($unnamed) { throw "raylith.exe doesn't say its name" }
