# SPDX-License-Identifier: AGPL-3.0-only
# Proves what the installer does to PATH. It rewrites the user PATH and installs and removes the
# program, so never run it on a computer in use.
#   check_path.ps1 -Setup out\...-setup.exe -Previous old\...-setup.exe
param([Parameter(Mandatory)][string]$Setup, [Parameter(Mandatory)][string]$Previous)
$ErrorActionPreference = 'Stop'
if (-not $env:CI) { throw 'only for a throwaway CI machine' }
$Setup = (Resolve-Path $Setup).Path
$Previous = (Resolve-Path $Previous).Path
$out = Join-Path (Get-Location).Path 'path-check'
New-Item -ItemType Directory -Force $out | Out-Null
$app = Join-Path $env:LOCALAPPDATA 'Programs\OpenConstructionDesign'
$quiet = '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART'
$script:bad = @()

function Check($what, $ok, $detail = '') {
    $line = '{0}  {1} {2}' -f $(if ($ok) { 'ok  ' } else { 'FAIL' }), $what, $detail
    Write-Host $line
    Add-Content (Join-Path $out 'results.txt') $line -Encoding utf8
    if (-not $ok) { $script:bad += $what }
}
$envKey = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
function Get-UserPath {
    if ($envKey.GetValueNames() -notcontains 'Path') { return @{ kind = 'none'; value = $null } }
    return @{ kind = "$($envKey.GetValueKind('Path'))"; value = [string]$envKey.GetValue('Path', $null, 'DoNotExpandEnvironmentNames') }
}
function Set-UserPath($value, $kind = 'ExpandString') {
    if ($kind -eq 'none') { $envKey.DeleteValue('Path', $false) } else { $envKey.SetValue('Path', $value, [Microsoft.Win32.RegistryValueKind]$kind) }
}
function Same($a, $b) { $a.kind -ceq $b.kind -and $a.value -ceq $b.value }
function Short($p) { "$($p.kind), $("$($p.value)".Length) chars, ends '$("$($p.value)" -replace '^.*(?=.{80}$)', '')'" }
# how many elements of the user PATH are the program folder, however they are written
function Ours($dir = $app) {
    @("$((Get-UserPath).value)" -split ';' | Where-Object { [Environment]::ExpandEnvironmentVariables($_).Trim('"').TrimEnd('\') -eq $dir }).Count
}
function Install($log, [string[]]$more = @(), $file = $Setup, $mode = '/CURRENTUSER') {
    $p = Start-Process $file -PassThru -ArgumentList ($quiet + $mode + $more + "/LOG=$out\$log.log")
    $null = $p.Handle
    if (-not $p.WaitForExit(300000)) { $p.Kill(); throw "$log did not end" }
    if ($p.ExitCode -ne 0) { throw "$log exit $($p.ExitCode)" }
}
function Uninstall($dir = $app) {
    if (-not (Test-Path "$dir\unins000.exe")) { return }
    $p = Start-Process "$dir\unins000.exe" -Wait -PassThru -ArgumentList $quiet
    for ($i = 0; $i -lt 60 -and (Test-Path "$dir\unins000.exe"); $i++) { Start-Sleep 1 }
    if ($p.ExitCode -ne 0) { throw "uninstall exit $($p.ExitCode)" }
}
# the folder of the first `ddc` a newly opened program would find
function Where-Ddc {
    $env:Path = [Environment]::GetEnvironmentVariable('Path', 'Machine') + ';' + [Environment]::GetEnvironmentVariable('Path', 'User')
    "$(where.exe ddc 2>$null | Select-Object -First 1)"
}

# walks the wizard with Enter to its last page, takes its picture and removes the installation
function Save-Finish($name, $lang, $mode = '/CURRENTUSER', $dir = $app) {
    $log = "$out\$name.log"
    Start-Process $Setup -ArgumentList $mode, "/LANG=$lang", "/LOG=$log"
    for ($i = 0; $i -lt 8; $i++) {
        Start-Sleep 3
        $w = Get-Process | Where-Object { $_.MainWindowHandle -ne 0 -and ($_.Name -like '*setup*' -or $_.Name -like '*.tmp') } | Select-Object -First 1
        if (-not $w) { break }
        [Win]::SetForegroundWindow($w.MainWindowHandle) | Out-Null
        if ((Get-Content $log -Raw) -match 'Installation process succeeded') { break }
        [System.Windows.Forms.SendKeys]::SendWait('{ENTER}')
    }
    Start-Sleep 3
    Check "$name reached" ((Get-Content $log -Raw) -match 'Installation process succeeded')
    $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
    $bmp.Save((Join-Path $out "$name.png")); $g.Dispose(); $bmp.Dispose()
    Get-Process | Where-Object { $_.Name -like '*setup*' -or $_.Name -like '*.tmp' } | Stop-Process -Force
    Start-Sleep 2
    Uninstall $dir
}

$original = Get-UserPath
$processPath = $env:Path
$base = 'C:\tools\one;%USERPROFILE%\two words;C:\tools\three'
try {
    # --- a new installation, a second one, the removal
    Set-UserPath $base
    $before = Get-UserPath
    Install 'new'
    $after = Get-UserPath
    Check 'new install adds the folder once, at the end' ($after.kind -ceq 'ExpandString' -and $after.value -ceq "$base;$app") (Short $after)
    Check 'a new process finds ddc' ((Where-Ddc) -eq "$app\ddc.exe") (Where-Ddc)
    Install 'again'
    Check 'a second install adds nothing' (Same (Get-UserPath) $after) (Short (Get-UserPath))
    Uninstall
    Check 'removal gives the old value back' (Same (Get-UserPath) $before) (Short (Get-UserPath))

    # --- kind and bytes of odd values
    $long = (1..400 | ForEach-Object { "%USERPROFILE%\folder number $_" }) -join ';'
    foreach ($c in @(@('long with a closing semicolon', "$long;", 'ExpandString'), @('plain REG_SZ', 'C:\tools\one', 'String'), @('empty', '', 'ExpandString'), @('no value', $null, 'none'))) {
        Set-UserPath $c[1] $c[2]
        $before = Get-UserPath
        Install "kind"
        $kind = if ($c[2] -eq 'none') { 'ExpandString' } else { $c[2] }
        Check "$($c[0]): added, kind $kind" ((Ours) -eq 1 -and (Get-UserPath).kind -ceq $kind) (Short (Get-UserPath))
        Check "$($c[0]): nothing before it changed" ("$((Get-UserPath).value)".StartsWith("$($before.value)", [StringComparison]::Ordinal))
        Uninstall
        Check "$($c[0]): removal gives it back" (Same (Get-UserPath) $before) (Short (Get-UserPath))
    }

    # --- a value that would pass what Windows allows is left alone
    Set-UserPath ('C:\x;' + 'y' * 32740)
    $before = Get-UserPath
    Install 'too-long'
    Check 'too long: left as it was' (Same (Get-UserPath) $before) (Short (Get-UserPath))
    Check 'too long: the log says so' ((Get-Content "$out\too-long.log" -Raw) -match 'PATH left as it was')
    Uninstall
    Check 'too long: removal leaves it' (Same (Get-UserPath) $before)

    # --- the person has added the folder already, written otherwise: not twice, and not removed
    foreach ($own in "`"$($app.ToUpper())\`"", '%LOCALAPPDATA%\Programs\OpenConstructionDesign') {
        Set-UserPath "$own;C:\tools\one"
        $before = Get-UserPath
        Install 'own-entry'
        Check "own entry $own is not doubled" (Same (Get-UserPath) $before) (Short (Get-UserPath))
        Uninstall
        Check "own entry $own stays after removal" (Same (Get-UserPath) $before) (Short (Get-UserPath))
    }

    # --- an update from the published version adds it once; an unticked box stays unticked
    Set-UserPath $base
    Install 'previous' @() $Previous
    $start = Get-UserPath
    Install 'update'
    Check 'update from the published version adds the folder' ((Ours) -eq 1) (Short (Get-UserPath))
    Install 'update-untick' @('/MERGETASKS=!addpath')
    Check 'unticking on an update removes it' (Same (Get-UserPath) $start) (Short (Get-UserPath))
    Install 'update-after-untick'
    Check 'a silent update leaves an unticked box alone' (Same (Get-UserPath) $start) (Short (Get-UserPath))
    Uninstall
    Install 'fresh-unticked' @('/MERGETASKS=!addpath')
    Install 'silent-after-fresh-unticked'
    Check 'unticked at the first install, never added' (Same (Get-UserPath) $start) (Short (Get-UserPath))
    Uninstall

    # --- another folder on a later install: the old entry goes
    Set-UserPath $base
    $before = Get-UserPath
    $other = Join-Path $env:LOCALAPPDATA 'Programs\OCD other'
    Install 'folder-a'
    Install 'folder-b' @("/DIR=`"$other`"")
    Check 'the old folder leaves PATH, the new one is there' ((Ours) -eq 0 -and (Ours $other) -eq 1) (Short (Get-UserPath))
    Uninstall $other
    Uninstall
    Check 'folders: removal gives the old value back' (Same (Get-UserPath) $before) (Short (Get-UserPath))

    # --- letters outside the Windows code page: two folders that differ only there stay two
    $mine = Join-Path $env:LOCALAPPDATA 'Programs\日本語 Проект'
    $theirs = Join-Path $env:LOCALAPPDATA 'Programs\中文版 Чертеж'
    Set-UserPath "$theirs;C:\tools\one"
    $before = Get-UserPath
    Install 'letters' @("/DIR=`"$mine`"")
    Check 'other letters: a folder of another name does not count as ours' ((Ours $mine) -eq 1 -and (Get-UserPath).value -ceq "$theirs;C:\tools\one;$mine") (Short (Get-UserPath))
    Uninstall $mine
    Check 'other letters: removal gives the old value back' (Same (Get-UserPath) $before) (Short (Get-UserPath))
    Set-UserPath $mine.ToUpper()
    $before = Get-UserPath
    Install 'letters-own' @("/DIR=`"$mine`"")
    Check 'other letters: the own entry in capitals is not doubled' (Same (Get-UserPath) $before) (Short (Get-UserPath))
    Uninstall $mine

    # --- another ddc earlier on PATH: said, not reordered
    $foreign = Join-Path $env:TEMP 'foreign ddc'
    New-Item -ItemType Directory -Force $foreign | Out-Null
    Copy-Item C:\Windows\System32\whoami.exe "$foreign\ddc.exe" -Force
    Set-UserPath $foreign
    Install 'other-ddc'
    Check 'other ddc: order kept' ((Get-UserPath).value -ceq "$foreign;$app") (Short (Get-UserPath))
    Check 'other ddc: said' ((Get-Content "$out\other-ddc.log" -Raw) -match [regex]::Escape("another ddc comes first: $foreign"))
    Uninstall

    # --- for all users: neither PATH changes
    Set-UserPath $base
    $before = Get-UserPath
    $machine = [Environment]::GetEnvironmentVariable('Path', 'Machine')
    Install 'all-users' @() $Setup '/ALLUSERS'
    Check 'all users: user PATH as it was' (Same (Get-UserPath) $before) (Short (Get-UserPath))
    Check 'all users: machine PATH as it was' ([Environment]::GetEnvironmentVariable('Path', 'Machine') -ceq $machine)
    Uninstall (Join-Path $env:ProgramFiles 'OpenConstructionDesign')

    # --- the last page, one picture per language
    Add-Type -AssemblyName System.Drawing, System.Windows.Forms
    Add-Type 'using System; using System.Runtime.InteropServices; public static class Win { [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h); [DllImport("user32.dll")] public static extern bool SetProcessDPIAware(); }'
    [Win]::SetProcessDPIAware() | Out-Null
    Set-UserPath $base
    foreach ($lang in 'en', 'de', 'fr', 'ja', 'ar') { Save-Finish "finish-$lang" $lang }
    foreach ($lang in 'en', 'de', 'ja', 'ar') {
        Set-UserPath $foreign
        Save-Finish "finish-other-ddc-$lang" $lang
        Set-UserPath ('C:\x;' + 'y' * 32740)
        Save-Finish "finish-too-long-$lang" $lang
        Set-UserPath $base
        Save-Finish "finish-all-users-$lang" $lang '/ALLUSERS' (Join-Path $env:ProgramFiles 'OpenConstructionDesign')
    }
}
finally {
    Set-UserPath $original.value $original.kind
    $env:Path = $processPath
}
if ($script:bad) { Write-Host "FAILED: $($script:bad -join '; ')"; exit 1 }
Write-Host 'ALL OK'
