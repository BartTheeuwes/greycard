# Install greycard for one user. No elevation, nothing outside the
# user's own profile. install.cmd and uninstall.cmd are the two ways in;
# this is the work they both do.
#
# Everything lands in %LOCALAPPDATA%\Programs\greycard, which is where
# a per-user application goes on Windows and is already excluded from
# the places an administrator locks down. The binaries look for
# onnxruntime.dll beside themselves and nowhere else, and it finds
# webgpu_dawn.dll in the executables' directory, so the whole of
# bin\ moves as one directory rather than the executables going to one
# place and the libraries to another.
#
# Set GREYCARD_PREFIX to install somewhere else.

[CmdletBinding()]
param([switch]$Remove)

$ErrorActionPreference = 'Stop'

$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$given = if ($env:GREYCARD_PREFIX) {
    $env:GREYCARD_PREFIX
} else {
    Join-Path $env:LOCALAPPDATA 'Programs\greycard'
}
# A full path with no trailing backslash, a drive's root aside. From
# here every cmdlet gets it as -LiteralPath: a folder may have [ and ]
# in its name, which -Path reads as a wildcard.
$target = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($given).TrimEnd('\')
if ($target -match '^[A-Za-z]:$') { $target += '\' }
$startMenu = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs'
$shortcut = Join-Path $startMenu 'greycard.lnk'

# The user's Path lives in the registry as a REG_EXPAND_SZ holding
# things like %USERPROFILE%\bin. Reading it back through
# [Environment]::GetEnvironmentVariable expands those before handing
# them over, and writing the expanded string back is how a Path loses
# its variables for good. So the value is read and written through the
# registry with expansion off, and its own kind is kept.
function Get-UserPath {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
    if (-not $key) { return @{ Key = $null; Value = ''; Kind = 'ExpandString' } }
    $value = $key.GetValue(
        'Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
    $kind = try { $key.GetValueKind('Path') } catch { 'ExpandString' }
    @{ Key = $key; Value = [string]$value; Kind = $kind }
}

# A new shell reads the Path at startup; the ones already open are told
# by this broadcast, which is what the System control panel sends when
# someone edits it there. It is a courtesy, so it is allowed to fail.
function Send-SettingChange {
    try {
        if (-not ('G.Env' -as [type])) {
            Add-Type -Namespace G -Name Env -MemberDefinition @'
[DllImport("user32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
public static extern IntPtr SendMessageTimeout(IntPtr hWnd, uint Msg, IntPtr wParam,
    string lParam, uint fuFlags, uint uTimeout, out IntPtr lpdwResult);
'@
        }
        $out = [IntPtr]::Zero
        # HWND_BROADCAST, WM_SETTINGCHANGE, SMTO_ABORTIFHUNG, 3 seconds.
        [G.Env]::SendMessageTimeout(
            [IntPtr]0xffff, 0x1a, [IntPtr]::Zero, 'Environment', 2, 3000, [ref]$out) | Out-Null
    } catch { }
}

# Whether a Path entry is the install folder, as a full path or as
# GREYCARD_PREFIX spelled it, which is what earlier versions wrote.
function Test-OurEntry([string]$entry) {
    @($target.TrimEnd('\'), $given.TrimEnd('\')) -contains $entry.TrimEnd('\')
}

# Explorer caches associations; after register.cmd or unregister.cmd
# this tells it to look again (SHCNE_ASSOCCHANGED), from this process,
# since a batch file cannot make the call. A courtesy too: the entries
# are on disk either way and a sign-out picks them up.
function Send-AssocChanged {
    try {
        if (-not ('G.Shell' -as [type])) {
            Add-Type -Namespace G -Name Shell -MemberDefinition @'
[DllImport("shell32.dll")]
public static extern void SHChangeNotify(int wEventId, uint uFlags, IntPtr dwItem1, IntPtr dwItem2);
'@
        }
        [G.Shell]::SHChangeNotify(0x8000000, 0, [IntPtr]::Zero, [IntPtr]::Zero)
    } catch { }
}

# What the install put in $target, a relative path a line. The install
# writes it and the uninstall takes these and nothing else: the folder
# may hold the user's own files too.
$listName = 'greycard-files.txt'

# What a release's zip put there before there was a list: the names of
# every one from 0.1.0 through 0.15.0. Later ones write the list, so
# nothing is added here.
$beforeLists = @(
    'greycard-ui.exe', 'greycard.exe',
    'msvcp140.dll', 'msvcp140_1.dll', 'msvcp140_atomic_wait.dll', 'vcruntime140.dll',
    'application-x-greycard-edit.ico',
    'LICENSE', 'THIRD-PARTY-NOTICES', 'README.md', 'register.cmd', 'unregister.cmd'
)
# And what the x64 zips alone carried. Every one of those had Dawn, so
# without webgpu_dawn.dll beside it an onnxruntime.dll is the user's
# own, as someone on ARM64 may have put there.
$beforeListsX64 = @(
    'webgpu_dawn.dll', 'onnxruntime.dll', 'dxcompiler.dll', 'dxil.dll', 'vcruntime140_1.dll'
)

# Every file under $dir, as paths relative to it.
function Get-RelativeFiles([string]$dir, [string]$under = '') {
    foreach ($item in Get-ChildItem -LiteralPath $dir -Force) {
        if ($item.PSIsContainer) {
            Get-RelativeFiles $item.FullName "$under$($item.Name)\"
        } else {
            "$under$($item.Name)"
        }
    }
}

function Test-File([string]$path) { Test-Path -LiteralPath $path -PathType Leaf }

# The list in $dir, or nothing when there is none.
function Read-List([string]$dir) {
    $list = Join-Path $dir $listName
    if (Test-File $list) {
        Get-Content -LiteralPath $list -Encoding UTF8 | Where-Object { $_.Trim() }
    }
}

function Write-List([string]$dir, [string[]]$files) {
    $list = Join-Path $dir $listName
    # Never through a link: that would write over a file elsewhere.
    # This takes the link and leaves what it points at.
    $item = Get-Item -LiteralPath $list -Force -ErrorAction SilentlyContinue
    if ($item -and ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        [IO.File]::Delete($list)
    }
    Set-Content -LiteralPath $list -Value $files -Encoding UTF8 -Force
}

# The files an earlier install left in $dir: its list, or, where there
# is a greycard and no list, the names above that are there. Nothing
# when it holds no greycard.
function Get-InstalledFiles([string]$dir) {
    $listed = @(Read-List $dir)
    if ($listed.Count) { return $listed }
    if ((Test-File (Join-Path $dir 'greycard-ui.exe')) -or (Test-File (Join-Path $dir 'greycard.exe'))) {
        $names = $beforeLists
        if (Test-File (Join-Path $dir 'webgpu_dawn.dll')) { $names += $beforeListsX64 }
        $names | Where-Object { Test-File (Join-Path $dir $_) }
    }
}

# The full path of a listed file, or nothing when the line could lead
# out of $root: a drive or a rooted path, a '..', or a link or junction
# anywhere on the way, the file itself included. $root is a full path
# with no trailing backslash.
function Resolve-Listed([string]$root, [string]$relative) {
    $parts = $relative -split '[\\/]'
    foreach ($part in $parts) {
        # A name of dots and spaces alone is '.', '..', or one Windows
        # trims to it; an empty one is a leading or doubled backslash.
        # The rest is what no file's name can hold, a colon (a drive, or
        # a stream) and the control characters among it.
        if ($part -match '^[. ]*$' -or $part -match '[\x00-\x1f:*?"<>|]') { return }
    }
    $path = $root
    foreach ($part in $parts) {
        $path = Join-Path $path $part
        $item = Get-Item -LiteralPath $path -Force -ErrorAction SilentlyContinue
        # Gone already: nothing further down to follow.
        if (-not $item) { break }
        if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { return }
    }
    Join-Path $root ($parts -join '\')
}

function Test-EmptyFolder([string]$dir) {
    -not (Get-ChildItem -LiteralPath $dir -Force | Select-Object -First 1)
}

if ($Remove) {
    # A GREYCARD_PREFIX set wrong must not take another folder with it:
    # only one holding a binary the install puts there or its list (any
    # of the three, since a removal stopped by a file in use may have
    # taken the others), and never a drive's root or the user's profile.
    $exists = Test-Path -LiteralPath $target
    $ours = (Test-File (Join-Path $target 'greycard-ui.exe')) -or
        (Test-File (Join-Path $target 'greycard.exe')) -or
        (Test-File (Join-Path $target $listName))
    $root = [IO.Path]::GetPathRoot($target).TrimEnd('\')
    $never = ($target.TrimEnd('\') -eq $root) -or ($target -eq "$env:USERPROFILE".TrimEnd('\'))
    # An empty one has nothing to lose: emptied by hand, or left by an
    # earlier run when a terminal held it. It goes on, as a folder that
    # is gone does, since the shortcut, the Path entry, and the
    # associations may still be there.
    $empty = (Test-Path -LiteralPath $target -PathType Container) -and (Test-EmptyFolder $target)
    if ($never -or ($exists -and -not $ours -and -not $empty)) {
        Write-Host "  $target is not a greycard install; nothing removed" -ForegroundColor Yellow
        exit 1
    }

    # A greycard running from this folder is found before anything is
    # taken. A process whose path we may not read is left to the
    # removal below, which stops at its file.
    foreach ($process in @(Get-Process -Name 'greycard-ui', 'greycard' -ErrorAction SilentlyContinue)) {
        $exe = try { [string]$process.Path } catch { '' }
        if ($exe.StartsWith("$target\", [StringComparison]::OrdinalIgnoreCase)) {
            Write-Host "  $target is in use; close greycard and run this again" -ForegroundColor Yellow
            exit 1
        }
    }

    Write-Host "removing greycard from $target"

    # The installed copy first; the setup installs none, so over a
    # setup's install the one beside this script does the same work
    # (it names no path of its own).
    $unregister = @((Join-Path $target 'unregister.cmd'), (Join-Path $here 'unregister.cmd')) |
        Where-Object { Test-File $_ } | Select-Object -First 1
    if ($unregister) {
        & cmd.exe /c "`"$unregister`""
        Send-AssocChanged
    }

    if (Test-File $shortcut) {
        Remove-Item -LiteralPath $shortcut -Force
        Write-Host "  $shortcut"
    }

    $path = Get-UserPath
    if ($path.Key) {
        $kept = @($path.Value -split ';' | Where-Object { $_ -and -not (Test-OurEntry $_) })
        if ($kept.Count -ne @($path.Value -split ';' | Where-Object { $_ }).Count) {
            $path.Key.SetValue('Path', ($kept -join ';'), $path.Kind)
            Write-Host "  taken off your Path"
            Send-SettingChange
        }
        $path.Key.Close()
    }

    if ($exists) {
        $refused = 0
        try {
            $files = @(Get-InstalledFiles $target)
            # An install from before the list gets one now, so a removal
            # stopped partway can be run again.
            if ($files.Count -and -not @(Read-List $target).Count) {
                Write-List $target $files
            }

            # The executables first, since one in use is the likeliest
            # thing to stop this. The list stays to the end.
            $first = 'greycard-ui.exe', 'greycard.exe'
            $files = @($first | Where-Object { $files -contains $_ }) +
                @($files | Where-Object { $first -notcontains $_ -and $_ -ne $listName })
            $folders = @()
            foreach ($relative in $files) {
                $file = Resolve-Listed $target $relative
                if (-not $file) {
                    Write-Host "  $relative is a link or leads out of this folder; left alone" -ForegroundColor Yellow
                    $refused++
                    continue
                }
                if (Test-File $file) {
                    Remove-Item -LiteralPath $file -Force
                }
                $folder = [IO.Path]::GetDirectoryName($file)
                while ($folder.Length -gt $target.Length) {
                    $folders += $folder
                    $folder = [IO.Path]::GetDirectoryName($folder)
                }
            }
            # The folders those were in, the deepest first, each only
            # when that left it empty. Directory.Delete with $false
            # fails on a folder with anything in it, where Remove-Item
            # would offer to take that too.
            foreach ($folder in @($folders | Sort-Object -Unique | Sort-Object Length -Descending)) {
                if ((Test-Path -LiteralPath $folder -PathType Container) -and (Test-EmptyFolder $folder)) {
                    [IO.Directory]::Delete($folder, $false)
                }
            }
            if (-not $refused) {
                $list = Join-Path $target $listName
                if (Test-File $list) { Remove-Item -LiteralPath $list -Force }
            }
        } catch {
            Write-Host "  stopped: $($_.Exception.Message)" -ForegroundColor Yellow
            Write-Host "  some of greycard's files are still in $target; close whatever is using them and run this again" -ForegroundColor Yellow
            exit 1
        }
        if ($refused) {
            Write-Host "  $listName stays in $target, since it names what was left alone" -ForegroundColor Yellow
            exit 1
        }

        if (-not (Test-EmptyFolder $target)) {
            Write-Host "  greycard's files are gone from $target; other files are there, so the folder stays"
        } else {
            # A terminal open in the folder holds it, and only it.
            try {
                [IO.Directory]::Delete($target, $false)
                Write-Host "  $target"
            } catch {
                Write-Host "  greycard's files are gone from $target; the empty folder could not be removed, so it stays"
            }
        }
    }

    Write-Host "done. Your settings, presets and cached models are untouched;"
    Write-Host "they are under %APPDATA%\greycard and %LOCALAPPDATA%\greycard."
    exit 0
}

$source = Join-Path $here 'bin'
if (-not (Test-File (Join-Path $source 'greycard-ui.exe'))) {
    throw "install.ps1: run this from the unpacked greycard archive; there is no bin\greycard-ui.exe beside it."
}

Write-Host "installing into $target"

# Copying over a binary that is running fails partway and leaves the
# directory half old and half new, so the running one is found first
# and said so plainly.
foreach ($name in 'greycard-ui', 'greycard') {
    if (Get-Process -Name $name -ErrorAction SilentlyContinue) {
        throw "install.ps1: $name is running. Close it and run this again."
    }
}

$shipped = @(Get-RelativeFiles $source)
$documents = @('LICENSE', 'THIRD-PARTY-NOTICES', 'README.md', 'register.cmd', 'unregister.cmd' |
    Where-Object { Test-File (Join-Path $here $_) })
$shipped += $documents

[IO.Directory]::CreateDirectory($target) | Out-Null
# The list goes down before the files do, so a copy that stops partway
# leaves none unlisted; the uninstall passes over a name that is not
# there. An earlier install's files stay on it, so one this version no
# longer ships still goes at uninstall.
$listed = @(@(Get-InstalledFiles $target) + $shipped | Sort-Object -Unique)
Write-List $target $listed

foreach ($item in Get-ChildItem -LiteralPath $source -Force) {
    Copy-Item -LiteralPath $item.FullName -Destination $target -Recurse -Force
}
foreach ($name in $documents) {
    Copy-Item -LiteralPath (Join-Path $here $name) -Destination $target -Force
}
$shipped | ForEach-Object { Write-Host "  $_" }

# The Start menu entry. greycard-ui carries its own icon as a resource,
# so the shortcut needs no .ico pointed at it.
[IO.Directory]::CreateDirectory($startMenu) | Out-Null
$shell = New-Object -ComObject WScript.Shell
$link = $shell.CreateShortcut($shortcut)
$link.TargetPath = Join-Path $target 'greycard-ui.exe'
$link.WorkingDirectory = $target
$link.Description = 'A raw editor that gets the light right'
$link.Save()
Write-Host "  $shortcut"

# The command line, by name, in a shell opened after this.
$path = Get-UserPath
if ($path.Key) {
    $entries = @($path.Value -split ';' | Where-Object { $_ })
    if (-not ($entries | Where-Object { Test-OurEntry $_ })) {
        $path.Key.SetValue('Path', ((@($entries) + $target) -join ';'), $path.Kind)
        Write-Host "  put on your Path; open a new terminal to get greycard by name"
        Send-SettingChange
    }
    $path.Key.Close()
}

& cmd.exe /c "`"$(Join-Path $target 'register.cmd')`""
Send-AssocChanged

Write-Host ""
Write-Host "done. greycard is in the Start menu; greycard-ui is the editor and"
Write-Host "greycard the command line."
