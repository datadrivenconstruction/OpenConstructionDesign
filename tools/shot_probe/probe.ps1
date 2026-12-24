# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
# Hunts for a crash of `ddc-app --screenshot` on a Windows machine without a graphics card (WARP).
# Full page heap turns a heap corruption into an access violation at the write itself; every crash
# leaves a full dump, and cdb prints its stack. Run by shots.yml with `-f probe=true`.
param([string]$Bin = 'target\release', [string]$Out = 'shots', [int]$Budget = 3000)
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force $Out, "$Out\dumps", "$Out\logs" | Out-Null
$Out = (Resolve-Path $Out).Path
$Bin = (Resolve-Path $Bin).Path
$ddc = Join-Path $Bin 'ddc.exe'
$app = Join-Path $Bin 'ddc-app.exe'
$summary = Join-Path $Out 'probe.txt'
function Say($t) { Write-Host $t; Add-Content $summary $t }

@'
part("a", extrude(profile.rect(6,0.4), vec3(0,0,0), vec3(0,0,8)), "stone")
part("b", extrude(profile.rect(0.4,4), vec3(-3,2,0), vec3(-3,2,8)), "stone")
part("c", extrude(profile.rect(0.4,4), vec3(3,2,0), vec3(3,2,8)), "stone")
part("d", revolve_axis({{0,0},{0.6,0},{0.6,6},{0,6}}, vec3(0,3,0), vec3(0,3,1)), "stone")
part("e", extrude(profile.rect(8,6), vec3(0,2,-0.3), vec3(0,2,0)), "stone")
'@ | Set-Content -Encoding ascii "$Out\m.lua"
& $ddc new "$Out\base.ddc"
if ($LASTEXITCODE) { throw "ddc new: $LASTEXITCODE" }
& $ddc run "$Out\base.ddc" "$Out\m.lua" --out "$Out\kit.ddc" --force
if ($LASTEXITCODE) { throw "ddc run: $LASTEXITCODE" }

# `-f name=smooth`: one model, one view, without and with --supersample: the edge smoothing pair
if ($env:PROBE_NAME -like 'smooth*') {
    foreach ($ss in 1, 3) {
        & $app --file "$Out\kit.ddc" --screenshot "$Out\logs\edges-ss$ss.png" --view 3d --size 800x600 --style shaded --camera '6,-11,5:0,0,4' --supersample $ss --no-recovery 2>&1 |
            ForEach-Object { "$_" } | Set-Content "$Out\logs\edges-ss$ss.log"
        Say ("=== supersample {0}: exit {1}" -f $ss, $LASTEXITCODE)
    }
    Remove-Item -Force "$Out\base.ddc"
    return
}

# `-f probe=true -f name=timing`: no crash hunt, only where the time of a large model goes
if ($env:PROBE_NAME -like 'timing*') {
    @'
-- one line per body: the script engine counts executed lines
for ring = 0, 204 do
  for k = 0, 199 do
    local a, r, z = math.pi * k / 100, 30 - ring * 0.1, ring * 0.25 local x, y = r * math.cos(a), r * math.sin(a) part("s" .. (ring * 200 + k + 1), extrude(profile.rect(0.6, 0.3), vec3(x, y, z), vec3(x, y, z + 0.22)), "stone")
  end
end
'@ | Set-Content -Encoding ascii "$Out\big.lua"
    $t = [Diagnostics.Stopwatch]::StartNew()
    & $ddc run "$Out\base.ddc" "$Out\big.lua" --out "$Out\big.ddc" --force --allow-many --quiet
    if ($LASTEXITCODE) { throw "ddc run big: $LASTEXITCODE" }
    Say ("41000 bodies written in {0:n0} s" -f $t.Elapsed.TotalSeconds)
    $cam = '60,-90,50:0,0,20'
    '[{"camera":"60,-90,50:0,0,20"},{"camera":"-90,-20,35:0,0,20"},{"camera":"10,80,70:0,0,20"}]' | Set-Content -Encoding ascii "$Out\list.json"
    @"
size 1600x1200
open big.ddc
run view.3d
wait 3
shot logs\ui1.png canvas
eye -90,-20,35
shot logs\ui2.png canvas
eye 10,80,70
shot logs\ui3.png canvas
"@ | Set-Content -Encoding ascii "$Out\ui.txt"
    $still = @('--file', "$Out\big.ddc", '--screenshot', "$Out\logs\still.png", '--view', '3d', '--size', '1600x1200', '--style', 'realistic', '--camera', $cam, '--sky', 'noon')
    $cases = [ordered]@{
        'one'      = $still
        'one-ss2'  = $still + @('--supersample', '2')
        'list3'    = $still + @('--shots', "$Out\list.json")
        'ui3'      = @('--ui-shot', "$Out\ui.txt")
    }
    foreach ($c in $cases.Keys) {
        $t.Restart()
        & $app @($cases[$c]) --no-recovery --timing --timing-json "$Out\timing-$c.json" 2>&1 | ForEach-Object { "$_" } | Set-Content "$Out\logs\$c.log"   # a pipe makes PowerShell wait for a windowed program
        Say ("=== {0}: exit {1}, {2:n1} s" -f $c, $LASTEXITCODE, $t.Elapsed.TotalSeconds)
        Select-String "$Out\logs\$c.log" -Pattern '^(timing|shot |phase|error)' | ForEach-Object { Say $_.Line }
    }
    Remove-Item -Force "$Out\base.ddc", "$Out\big.ddc"
    return
}

$wer = 'HKLM:\SOFTWARE\Microsoft\Windows\Windows Error Reporting\LocalDumps\ddc-app.exe'
New-Item -Force $wer | Out-Null
New-ItemProperty $wer DumpFolder -Value "$Out\dumps" -PropertyType ExpandString -Force | Out-Null
New-ItemProperty $wer DumpType -Value 2 -PropertyType DWord -Force | Out-Null
New-ItemProperty $wer DumpCount -Value 6 -PropertyType DWord -Force | Out-Null
$ifeo = 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\ddc-app.exe'
function PageHeap($on) {
    if ($on) {
        New-Item -Force $ifeo | Out-Null
        New-ItemProperty $ifeo GlobalFlag -Value 0x02000000 -PropertyType DWord -Force | Out-Null
        New-ItemProperty $ifeo PageHeapFlags -Value 3 -PropertyType DWord -Force | Out-Null
    } else { Remove-Item -Recurse -Force $ifeo -ErrorAction SilentlyContinue }
}

$clock = [Diagnostics.Stopwatch]::StartNew()
function Run($size, $ss, $copies, $heap, $style) {
    if ($clock.Elapsed.TotalSeconds -gt $Budget) { Say "skipped (time): $size ss=$ss x$copies heap=$heap $style"; return }
    PageHeap $heap
    $t = [Diagnostics.Stopwatch]::StartNew()
    $procs = foreach ($i in 1..$copies) {
        $tag = "$size-ss$ss-x$copies-h$([int]$heap)-$style-$i"
        $a = "--file `"$Out\kit.ddc`" --screenshot `"$Out\logs\$tag.png`" --view 3d --size $size --style $style " +
             "--camera 6,-11,5:0,0,4 --sky noon --sun 45,172,15.5 --supersample $ss --no-recovery"
        $p = Start-Process $app -ArgumentList $a -PassThru -NoNewWindow -RedirectStandardOutput "$Out\logs\$tag.out" -RedirectStandardError "$Out\logs\$tag.err"
        $null = $p.Handle
        [pscustomobject]@{ p = $p; tag = $tag; peak = [long]0 }
    }
    while (($procs | Where-Object { -not $_.p.HasExited }) -and $t.Elapsed.TotalSeconds -lt 600) {
        foreach ($r in $procs) { if (-not $r.p.HasExited) { $r.p.Refresh(); $r.peak = [math]::Max([long]$r.peak, [long]$r.p.PeakWorkingSet64) } }
        Start-Sleep -Milliseconds 500
    }
    foreach ($r in $procs) {
        if (-not $r.p.HasExited) { $r.p.Kill(); $code = 'timeout' } else { $r.p.WaitForExit(); $code = '0x{0:X8}' -f $r.p.ExitCode }
        $png = Test-Path "$Out\logs\$($r.tag).png"
        Say ("{0}: exit {1} png={2} {3:n0}s peak {4:n0} MiB" -f $r.tag, $code, $png, $t.Elapsed.TotalSeconds, ($r.peak / 1MB))
        if ($code -ne '0x00000000') { Get-Content "$Out\logs\$($r.tag).err" -Tail 8 | ForEach-Object { Say "    $_" } }
    }
}

foreach ($heap in $false, $true) {
    Run '800x600' 1 1 $heap 'realistic'
    Run '1600x1200' 2 1 $heap 'realistic'
    Run '1600x1200' 1 1 $heap 'realistic'
    Run '2730x1998' 2 1 $heap 'realistic'
    Run '1600x1200' 2 4 $heap 'realistic'
}
Run '2730x1998' 1 1 $true 'shaded'
Run '800x600' 2 6 $false 'realistic'
PageHeap $false

$cdb = 'C:\Program Files (x86)\Windows Kits\10\Debuggers\x64\cdb.exe'
$dumps = Get-ChildItem "$Out\dumps" -Filter *.dmp
Say "dumps: $($dumps.Count)"
if ($dumps -and (Test-Path $cdb)) {
    $env:_NT_SYMBOL_PATH = "$Bin;srv*C:\sym*https://msdl.microsoft.com/download/symbols"
    $n = 0
    foreach ($d in $dumps | Select-Object -First 3) {
        $n++
        & $cdb -z $d.FullName -c '.lines -e; !analyze -v; .ecxr; kP 60; ~*kn 30; q' *> "$Out\stack$n.txt"
        Say "--- $($d.Name)"
        Select-String "$Out\stack$n.txt" -Pattern 'ExceptionCode|FAILURE_BUCKET_ID|VERIFIER|STACK_TEXT' -Context 0, 30 |
            Select-Object -First 2 | ForEach-Object { Say "$_" }
    }
} elseif ($dumps) { Say "no cdb on this machine: dumps kept" }
# dumps are large: only the stacks are uploaded
Remove-Item -Recurse -Force "$Out\dumps", "$Out\base.ddc"
