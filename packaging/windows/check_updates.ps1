# SPDX-License-Identifier: AGPL-3.0-only
# Proves what the installer does with the update check choice. It writes the user's settings files and
# installs and removes the program, so never run it on a computer in use.
#   check_updates.ps1 -Setup out\...-setup.exe
param([Parameter(Mandatory)][string]$Setup)
$ErrorActionPreference = 'Stop'
if (-not $env:CI) { throw 'only for a throwaway CI machine' }
$Setup = (Resolve-Path $Setup).Path
$out = Join-Path (Get-Location).Path 'updates-check'
New-Item -ItemType Directory -Force $out | Out-Null
$app = Join-Path $env:LOCALAPPDATA 'Programs\OpenConstructionDesign'
$all = Join-Path $env:ProgramFiles 'OpenConstructionDesign'
$data = Join-Path $env:APPDATA 'ddc-editor'
$quiet = '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART'
$script:bad = @()

Add-Type -AssemblyName System.Drawing, System.Windows.Forms
Add-Type 'using System; using System.Runtime.InteropServices; public static class Win { [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h); [DllImport("user32.dll")] public static extern bool SetProcessDPIAware(); }'
[Win]::SetProcessDPIAware() | Out-Null

function Check($what, $ok, $detail = '') {
    $line = '{0}  {1} {2}' -f $(if ($ok) { 'ok  ' } else { 'FAIL' }), $what, $detail
    Write-Host $line
    Add-Content (Join-Path $out 'results.txt') $line -Encoding utf8
    if (-not $ok) { $script:bad += $what }
}
function Text($file) { if (Test-Path $file) { ([string](Get-Content $file -Raw)).Trim() } else { '<none>' } }
function Own { "$(Text "$data\update.txt") | $(Text "$data\update_ask.txt")" }
function Set-Own($freq) {
    Remove-Item $data -Recurse -Force -ErrorAction SilentlyContinue
    if ($freq) {
        New-Item -ItemType Directory -Force $data | Out-Null
        Set-Content "$data\update.txt" "freq=$freq", 'skip=9.0.0' -Encoding ascii
        Set-Content "$data\update_ask.txt" '1' -Encoding ascii
    }
}
function Silent($log, [string[]]$more = @(), $mode = '/CURRENTUSER') {
    $p = Start-Process $Setup -PassThru -ArgumentList ($quiet + $mode + $more + "/LOG=$out\$log.log")
    $null = $p.Handle
    if (-not $p.WaitForExit(300000)) { $p.Kill(); throw "$log did not end" }
    if ($p.ExitCode -ne 0) { throw "$log exit $($p.ExitCode)" }
}
function Uninstall($dir = $app) {
    if (-not (Test-Path "$dir\unins000.exe")) { return }
    Start-Process "$dir\unins000.exe" -Wait -ArgumentList $quiet
    for ($i = 0; $i -lt 60 -and (Test-Path "$dir\unins000.exe"); $i++) { Start-Sleep 1 }
}
function Shot($name) {
    $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
    $bmp.Save((Join-Path $out "$name.png")); $g.Dispose(); $bmp.Dispose()
}
# walks the wizard with Enter; takes the picture of the page with the boxes
function Walk($name, $lang = 'en', [string[]]$more = @(), $mode = '/CURRENTUSER') {
    $log = "$out\$name.log"
    Start-Process $Setup -ArgumentList (@($mode, "/LANG=$lang", "/LOG=$log") + $more)
    $seen = $false
    for ($i = 0; $i -lt 10; $i++) {
        Start-Sleep 3
        $w = Get-Process | Where-Object { $_.MainWindowHandle -ne 0 -and ($_.Name -like '*setup*' -or $_.Name -like '*.tmp') } | Select-Object -First 1
        if (-not $w) { break }
        [Win]::SetForegroundWindow($w.MainWindowHandle) | Out-Null
        $text = [string](Get-Content $log -Raw)
        if ($text -match 'Installation process succeeded') { break }
        if (-not $seen -and $text -match 'update check box') { Shot $name; $seen = $true }
        [System.Windows.Forms.SendKeys]::SendWait('{ENTER}')
    }
    Start-Sleep 3
    $text = [string](Get-Content $log -Raw)
    Check "$name installed" ($text -match 'Installation process succeeded')
    Get-Process | Where-Object { $_.Name -like '*setup*' -or $_.Name -like '*.tmp' } | Stop-Process -Force
    Start-Sleep 2
    if ($text -match 'update check box: not ticked') { 'not ticked' } elseif ($text -match 'update check box: ticked') { 'ticked' } else { 'no box' }
}
$file = "$app\update-default.txt"

# --- a new installation by hand: ticked
Set-Own $null
$box = Walk 'new'
Check 'new: the box is ticked' ($box -eq 'ticked') $box
Check 'new: starting value on' ((Text $file) -eq 'freq=startup') (Text $file)
Check 'new: nothing written into the settings of the person' (-not (Test-Path $data)) (Own)
Uninstall
Check 'removal takes the starting value along' (-not (Test-Path $file))

# --- unattended: without the switch nothing is written, with it the value is
Silent 'silent'
Check 'silent without the switch writes nothing' ((Text $file) -eq '<none>' -and -not (Test-Path $data)) (Text $file)
Silent 'silent-off' @('/UPDATECHECK=0')
Check 'silent /UPDATECHECK=0' ((Text $file) -eq 'freq=never' -and -not (Test-Path $data)) (Text $file)
Silent 'silent-keeps'
Check 'a later silent update leaves it off' ((Text $file) -eq 'freq=never') (Text $file)
$box = Walk 'update-off-default'
Check 'update over an off default: not ticked, stays off' ($box -eq 'not ticked' -and (Text $file) -eq 'freq=never') "$box $(Text $file)"
Silent 'silent-on' @('/UPDATECHECK=1')
Check 'silent /UPDATECHECK=1' ((Text $file) -eq 'freq=startup') (Text $file)

# --- the person has switched it off in the program: an update shows that and leaves it
Set-Own 'never'
$before = Own
$box = Walk 'update-own-off'
Check 'own off: not ticked' ($box -eq 'not ticked') $box
Check 'own off: settings untouched, starting value off' ((Own) -ceq $before -and (Text $file) -eq 'freq=never') "$(Own) / $(Text $file)"
Silent 'silent-over-own'
Check 'own off: a silent update changes nothing' ((Own) -ceq $before) (Own)
# the box changed by hand is the person's choice (here through the switch, no mouse on a runner)
$box = Walk 'changed-on' 'en' @('/UPDATECHECK=1')
Check 'ticked against an own off: the setting follows' ((Text "$data\update.txt") -match '^freq=startup\s+skip=9\.0\.0$') (Own)
Set-Own 'weekly'
$box = Walk 'own-weekly'
Check 'own weekly: ticked and kept' ($box -eq 'ticked' -and (Text "$data\update.txt") -match '^freq=weekly\s') "$box $(Own)"
Uninstall

# --- for all users: the value of the installation, nobody's own files
Set-Own 'weekly'
$before = Own
Silent 'all-users' @('/UPDATECHECK=0') '/ALLUSERS'
Check 'all users: starting value beside the program' ((Text "$all\update-default.txt") -eq 'freq=never') (Text "$all\update-default.txt")
$box = Walk 'all-users-update' 'en' @() '/ALLUSERS'
Check 'all users: update shows the installed value' ($box -eq 'not ticked') $box
Check 'all users: own settings untouched' ((Own) -ceq $before) (Own)
Uninstall $all

# --- the page in the languages the owner reads, and two more
foreach ($lang in 'en', 'de', 'ru', 'ar', 'ja', 'fr') {
    Set-Own $null
    $box = Walk "page-$lang" $lang
    Check "page-$lang has the box" ($box -eq 'ticked') $box
    Uninstall
}
Set-Own $null
if ($script:bad) { Write-Host "FAILED: $($script:bad -join '; ')"; exit 1 }
Write-Host 'ALL OK'
