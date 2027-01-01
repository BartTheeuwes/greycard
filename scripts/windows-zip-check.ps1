# Install the zip's way, uninstall, and check that greycard's files go
# and nobody else's do. The same for the zip that windows-setup-check.ps1
# is for the setup.
#
#     powershell -File scripts/windows-zip-check.ps1 -Stage <directory>
#
# Stage is the directory scripts/package.sh staged, the one the zip is
# rolled from (target/dist/greycard-<version>-<arch>-windows). It runs
# install.ps1 itself, not the .cmd files, which wait for a key, and
# installs into folders of its own beside Stage.
#
# For a runner, which is thrown away after: the shortcut, the Path, and
# the associations are the running user's. It does not start where the
# shortcut or one of the association keys is there already, and takes
# its own back out if a case fails.

[CmdletBinding()]
param([Parameter(Mandatory)][string]$Stage)

$ErrorActionPreference = 'Stop'

function Fail([string]$what) { throw "windows-zip-check.ps1: $what" }

$Stage = (Resolve-Path -LiteralPath $Stage).ProviderPath.TrimEnd('\')
$script = Join-Path $Stage 'install.ps1'
$work = Join-Path ([IO.Path]::GetDirectoryName($Stage)) 'windows-zip-check'
$link = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\greycard.lnk'
$listName = 'greycard-files.txt'
$documents = 'LICENSE', 'THIRD-PARTY-NOTICES', 'README.md', 'register.cmd', 'unregister.cmd'

# What 0.15.0's x64 zip put in the folder, and no list with it.
$release0150 = @(
    'greycard-ui.exe', 'greycard.exe',
    'onnxruntime.dll', 'webgpu_dawn.dll', 'dxcompiler.dll', 'dxil.dll',
    'msvcp140.dll', 'msvcp140_1.dll', 'msvcp140_atomic_wait.dll',
    'vcruntime140.dll', 'vcruntime140_1.dll',
    'application-x-greycard-edit.ico'
) + $documents

function Test-There([string]$path) { Test-Path -LiteralPath $path }

# Every file and folder under $dir, as sorted relative paths.
function Get-Tree([string]$dir) {
    @(Get-ChildItem -LiteralPath $dir -Recurse -Force |
        ForEach-Object { $_.FullName.Substring($dir.Length + 1) } | Sort-Object)
}

function Assert-Same([string]$what, [string[]]$want, [string[]]$got) {
    $w = @($want | Sort-Object) -join ' | '
    $g = @($got | Sort-Object) -join ' | '
    if ($w -ne $g) { Fail "$what is [$g], not [$w]" }
}

function Get-RawPath {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment')
    try {
        $raw = [string]$key.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
    } finally { $key.Close() }
    @($raw -split ';' | Where-Object { $_ }) -join ';'
}

function Test-Class([string]$key) { Test-Path -LiteralPath "HKCU:\Software\Classes\$key" }

function Test-Offer {
    $k = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Software\Classes\.cr3\OpenWithProgids')
    if (-not $k) { return $false }
    try { $k.GetValueNames() -contains 'greycard.photo' } finally { $k.Close() }
}

# install.ps1 in a process of its own, as the .cmd files run it, on the
# folder $prefix: what it printed, and its exit code.
function Invoke-Script([string]$prefix, [switch]$Remove) {
    $arguments = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $script)
    if ($Remove) { $arguments += '-Remove' }
    $prior = $env:GREYCARD_PREFIX
    $env:GREYCARD_PREFIX = $prefix
    # Under Stop, 5.1 turns a program's first line on stderr into an
    # error of ours.
    $ErrorActionPreference = 'Continue'
    try {
        $said = @(& powershell.exe $arguments 2>&1 | ForEach-Object { "$_" }) -join "`n"
        $code = $LASTEXITCODE
    } finally { $env:GREYCARD_PREFIX = $prior }
    Write-Host $said
    @{ Said = $said; Code = $code }
}

# The same, with the exit code it must end with. What it printed is
# returned.
function Run([string]$prefix, [int]$want, [switch]$Remove) {
    $ran = Invoke-Script $prefix -Remove:$Remove
    if ($ran.Code -ne $want) {
        Fail "install.ps1 $(if ($Remove) { '-Remove ' })on $prefix exited with $($ran.Code), not $want"
    }
    $ran.Said
}

# The keys a run writes and deletes whole.
$keys = '.gcd', 'greycard.gcd', 'greycard.photo', 'Applications\greycard-ui.exe'

function Assert-Unregistered {
    if (Test-There $link) { Fail "$link is still there" }
    if ((Get-RawPath) -ne $before) { Fail "the Path is not as it was: $(Get-RawPath)" }
    foreach ($k in $keys) {
        if (Test-Class $k) { Fail "$k is still registered" }
    }
    if (Test-Offer) { Fail '.cr3 still offers greycard.photo' }
}

function Add-UserFiles([string]$dir) {
    Set-Content -LiteralPath (Join-Path $dir 'mine.txt') -Value 'mine'
    [IO.Directory]::CreateDirectory((Join-Path $dir 'my folder')) | Out-Null
    Set-Content -LiteralPath (Join-Path $dir 'my folder\mine too.txt') -Value 'mine'
}
$users = 'mine.txt', 'my folder', 'my folder\mine too.txt'

# An error in the script's grammar first, with its line.
$tokens = $null
$errors = $null
[Management.Automation.Language.Parser]::ParseFile($script, [ref]$tokens, [ref]$errors) | Out-Null
if ($errors) { Fail "install.ps1 does not parse: $($errors | Out-String)" }

if (Test-There $work) { Fail "$work is there already; remove it first" }
# The keys may be another program's (.gcd) or Explorer's own (Open with
# makes the Applications one), and a run would take them.
if (Test-There $link) { Fail "$link is there already" }
foreach ($k in $keys) {
    if (Test-Class $k) { Fail "HKCU\Software\Classes\$k is there already, and this would take it" }
}
[IO.Directory]::CreateDirectory($work) | Out-Null
$before = Get-RawPath

$bin = Join-Path $Stage 'bin'
$shipped = @(Get-ChildItem -LiteralPath $bin -Recurse -Force -File |
    ForEach-Object { $_.FullName.Substring($bin.Length + 1) }) +
    @($documents | Where-Object { Test-There (Join-Path $Stage $_) })

$app = $null
$finished = $false
try {

Write-Host '== installed, listed, and gone whole, in a folder with brackets'
$app = Join-Path $work 'apps [raw]\greycard'
Run $app 0 | Out-Null
Assert-Same 'the list' $shipped @(Get-Content -LiteralPath (Join-Path $app $listName) -Encoding UTF8)
foreach ($f in $shipped) { if (-not (Test-There (Join-Path $app $f))) { Fail "$app\$f is missing" } }
if (-not (Test-There $link)) { Fail "no $link" }
if (@((Get-RawPath) -split ';') -notcontains $app) { Fail "$app is not on the Path" }
if (-not (Test-Class 'greycard.gcd')) { Fail 'greycard.gcd is not registered' }
if (-not (Test-Offer)) { Fail '.cr3 does not offer greycard.photo' }
Run $app 0 -Remove | Out-Null
if (Test-There $app) { Fail "$app is still there: $(Get-Tree $app)" }
Assert-Unregistered

Write-Host "== installed twice, and the user's own files stay"
$app = Join-Path $work 'users'
Run $app 0 | Out-Null
Run $app 0 | Out-Null
Add-UserFiles $app
Run $app 0 -Remove | Out-Null
Assert-Same $app $users (Get-Tree $app)
Assert-Unregistered

Write-Host '== a list that leads elsewhere'
$app = Join-Path $work 'hostile'
$outside = Join-Path $work 'outside'
$canaries = (Join-Path $work 'canary.txt'), (Join-Path $outside 'canary.txt')
[IO.Directory]::CreateDirectory($outside) | Out-Null
foreach ($c in $canaries) { Set-Content -LiteralPath $c -Value 'canary' }
Run $app 0 | Out-Null
Add-UserFiles $app
$junction = Join-Path $app 'junction'
New-Item -ItemType Junction -Path $junction -Target $outside | Out-Null
$lines = @(
    '..\canary.txt', 'junction\..\..\canary.txt', '.. \canary.txt', $canaries[0], '\canary.txt',
    'a:b', "a$([char]7)b", 'junction\canary.txt', 'junction', '*'
)
Add-Content -LiteralPath (Join-Path $app $listName) -Value $lines -Encoding UTF8
$said = Run $app 1 -Remove
$refused = [regex]::Matches($said, '; left alone').Count
if ($refused -ne $lines.Count) { Fail "$refused of the $($lines.Count) lines were refused" }
foreach ($c in $canaries) { if (-not (Test-There $c)) { Fail "the uninstall took $c" } }
if (-not (Test-There $junction)) { Fail 'the uninstall took the junction' }
[IO.Directory]::Delete($junction, $false)
Assert-Same $app ($users + $listName) (Get-Tree $app)
Assert-Unregistered

Write-Host '== an executable in use, then let go'
$app = Join-Path $work 'held'
Run $app 0 | Out-Null
Add-UserFiles $app
$held = [IO.File]::Open((Join-Path $app 'greycard.exe'), 'Open', 'Read', 'Read')
try { Run $app 1 -Remove | Out-Null } finally { $held.Close() }
if (-not (Test-There (Join-Path $app $listName))) { Fail 'the list went before the files did' }
Run $app 0 -Remove | Out-Null
Assert-Same $app $users (Get-Tree $app)
Assert-Unregistered

Write-Host '== an install stopped partway leaves nothing unlisted'
$app = Join-Path $work 'stopped'
[IO.Directory]::CreateDirectory($app) | Out-Null
$license = Join-Path $app 'LICENSE'
Set-Content -LiteralPath $license -Value 'an older one'
$held = [IO.File]::Open($license, 'Open', 'Read', 'None')
try { Run $app 1 | Out-Null } finally { $held.Close() }
Assert-Same 'the list' $shipped @(Get-Content -LiteralPath (Join-Path $app $listName) -Encoding UTF8)
Run $app 0 -Remove | Out-Null
if (Test-There $app) { Fail "$app is still there: $(Get-Tree $app)" }

Write-Host "== 0.15.0's x64 folder, which has no list"
$app = Join-Path $work 'before'
[IO.Directory]::CreateDirectory($app) | Out-Null
foreach ($f in $release0150) { Set-Content -LiteralPath (Join-Path $app $f) -Value '' }
Copy-Item -LiteralPath (Join-Path $Stage 'unregister.cmd') -Destination $app -Force
Add-UserFiles $app
Run $app 0 -Remove | Out-Null
Assert-Same $app $users (Get-Tree $app)

Write-Host "== an ARM64 folder with no list: the ONNX Runtime there is the user's"
$app = Join-Path $work 'before-arm64'
[IO.Directory]::CreateDirectory($app) | Out-Null
$x64 = 'onnxruntime.dll', 'webgpu_dawn.dll', 'dxcompiler.dll', 'dxil.dll', 'vcruntime140_1.dll'
foreach ($f in @($release0150 | Where-Object { $x64 -notcontains $_ }) + 'onnxruntime.dll') {
    Set-Content -LiteralPath (Join-Path $app $f) -Value ''
}
Copy-Item -LiteralPath (Join-Path $Stage 'unregister.cmd') -Destination $app -Force
Run $app 0 -Remove | Out-Null
Assert-Same $app 'onnxruntime.dll' (Get-Tree $app)

Write-Host '== a terminal open in the folder, then a second run'
$app = Join-Path $work 'open'
Run $app 0 | Out-Null
# The script's own process starts there, which holds the folder as a
# terminal would.
Push-Location -LiteralPath $app
try { Run $app 0 -Remove | Out-Null } finally { Pop-Location }
if (-not (Test-There $app)) { Fail "$app went while a process was in it; the case tests nothing" }
Assert-Same $app @() (Get-Tree $app)
Run $app 0 -Remove | Out-Null
if (Test-There $app) { Fail "$app is still there" }
Assert-Unregistered

Write-Host '== a folder emptied by hand still has the rest taken out'
$app = Join-Path $work 'emptied'
Run $app 0 | Out-Null
Get-ChildItem -LiteralPath $app -Force | Remove-Item -Recurse -Force
Run $app 0 -Remove | Out-Null
if (Test-There $app) { Fail "$app is still there" }
Assert-Unregistered

Write-Host '== a folder that is not greycard'
$app = Join-Path $work 'not-ours'
[IO.Directory]::CreateDirectory($app) | Out-Null
Add-UserFiles $app
Run $app 1 -Remove | Out-Null
Assert-Same $app $users (Get-Tree $app)

$finished = $true
} finally {
    # A case that failed may have left the shortcut, the Path entry, and
    # the associations on its folder. The scratch folder
    # itself stays, to be looked at. Nothing here may hide the failure.
    if (-not $finished -and $app) {
        Write-Host "a case failed; taking greycard back out of $app"
        try { Invoke-Script $app -Remove | Out-Null } catch { Write-Host "  $($_.Exception.Message)" }
    }
}

# Ours, and no link is left in it.
Remove-Item -LiteralPath $work -Recurse -Force
Write-Host 'the zip installs and uninstalls, and only its own files go'
