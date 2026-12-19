<#
Measure a PDF or image. Each sample is a fresh process and a separate profile,
with updates and IPC disabled. Times are milliseconds from process creation.
  powershell -File tools\bench.ps1 -File file.jpg -Runs 10 -Exe target\work\release\skyleaf.exe
The viewer opens real windows. Run in a separate desktop for unattended comparisons.
Use -FullPhoto for photos larger than the viewport that fit a single native texture.
That mode times the decoded bitmap and its first complete GPU frame separately.
#>
param(
    [Parameter(Mandatory)][Alias('File')][string]$Pdf,
    [ValidateRange(1, 1000)][int]$Runs = 10,
    [string]$Exe = "$PSScriptRoot\..\target\release\skyleaf.exe",
    [switch]$Clean,
    [switch]$FullPhoto
)
$ErrorActionPreference = 'Stop'
$Exe = (Resolve-Path -LiteralPath $Exe).Path
$Pdf = (Resolve-Path -LiteralPath $Pdf).Path
if (!(Test-Path -LiteralPath $Pdf -PathType Leaf)) { throw 'Select a PDF or photo.' }
if ($FullPhoto -and [IO.Path]::GetExtension($Pdf) -eq '.pdf') { throw 'Omit -FullPhoto for PDFs.' }

function Get-SkyleafMedian([double[]]$Samples) {
    $sorted = @($Samples | Sort-Object)
    $middle = $sorted.Count -shr 1
    if ($sorted.Count % 2) { return $sorted[$middle] }
    return ($sorted[$middle - 1] + $sorted[$middle]) / 2
}

function Measure-SkyleafLaunch([switch]$Memory) {
    $root = Join-Path ([IO.Path]::GetTempPath()) ('skyleaf-bench-' + [guid]::NewGuid())
    $dir = Join-Path $root 'Skyleaf'
    $log = Join-Path $root 'timing.txt'
    $trace = Join-Path $root 'frames.txt'
    $native = $FullPhoto -and !$Memory
    $p = $null
    try {
        [void][IO.Directory]::CreateDirectory($dir)
        [IO.File]::WriteAllLines((Join-Path $dir 'settings.txt'), [string[]]@('updates=0', 'recent=0', "clean_start=$([int]$Clean.IsPresent)"))
        $start = [Diagnostics.ProcessStartInfo]::new($Exe, ('"' + $Pdf + '"'))
        $start.UseShellExecute = $false
        # Recent PowerShell can hide the GPUI window before a single frame
        # completes. Suppress a console and let the renderer run normally.
        $start.CreateNoWindow = $true
        $envs = $start.EnvironmentVariables
        foreach ($name in @($envs.Keys)) {
            if ($name -like 'SKYLEAF_*') { $envs.Remove($name) }
        }
        $envs['SKYLEAF_NEW_WINDOW'] = '1'
        $envs['APPDATA'] = $root
        $envs['LOCALAPPDATA'] = $root
        $envs['SKYLEAF_BENCH'] = $log
        if ($native -or $Memory) { $envs['SKYLEAF_BENCH_STAY'] = '1' }
        if ($native) { $envs['SKYLEAF_ZOOM_TRACE'] = $trace }

        $timer = [Diagnostics.Stopwatch]::StartNew()
        $p = [Diagnostics.Process]::Start($start)
        if ($Memory -or $native) {
            while (!$p.HasExited -and $timer.ElapsedMilliseconds -lt 15000) {
                if ([IO.File]::Exists($log) -and (Get-Item -LiteralPath $log).Length -gt 0) { break }
                Start-Sleep -Milliseconds 40
            }
        } elseif (!$p.WaitForExit(15000)) { throw 'Timed out before exit.' }
        $wall = $timer.Elapsed.TotalMilliseconds
        if ($p.HasExited -and $p.ExitCode -ne 0) { throw "Exit code $($p.ExitCode)." }
        if (![IO.File]::Exists($log)) { throw 'No timed frame was recorded.' }
        $row = @{}
        if (!$native) { $row['wall clock to exit'] = $wall }
        foreach ($part in [IO.File]::ReadAllLines($log)[0] -split ' \| ') {
            $k, $value = $part -split '=', 2
            $row[$k] = [double]::Parse($value, [Globalization.CultureInfo]::InvariantCulture)
        }
        if (!$row.ContainsKey('next frame') -or !($row.ContainsKey('first page drawn') -or $row.ContainsKey('first photo drawn'))) {
            throw 'The document did not reach a complete frame.'
        }
        if ($native) {
            # Use Skyleaf's own process-relative timestamps, independent of polling latency.
            $deadline = $timer.ElapsedMilliseconds + 5000
            while (!$p.HasExited -and $timer.ElapsedMilliseconds -lt $deadline) {
                if ([IO.File]::Exists($trace)) {
                    foreach ($line in [IO.File]::ReadAllLines($trace)) {
                        if ($line -match '^([0-9]+[.][0-9]+) (whole photo (came|shown))$' -and !$row.ContainsKey($Matches[2])) {
                            $row[$Matches[2]] = [double]::Parse($Matches[1], [Globalization.CultureInfo]::InvariantCulture)
                        }
                    }
                    if ($row.ContainsKey('whole photo shown')) { break }
                }
                Start-Sleep -Milliseconds 25
            }
            if (!$row.ContainsKey('whole photo shown')) {
                throw 'No native photo frame. Use -FullPhoto for a large photo within the 224 MiB texture budget.'
            }
        }
        if (!$Memory) { return $row }
        Start-Sleep -Milliseconds 2000
        $p.Refresh()
        if ($p.HasExited) { throw 'Exited before the memory sample.' }
        "Memory 2 s after the frame, working set {0:N1} MiB, private {1:N1} MiB" -f ($p.WorkingSet64 / 1MB), ($p.PrivateMemorySize64 / 1MB)
    } finally {
        if ($null -ne $p) {
            if (!$p.HasExited) {
                [void]$p.CloseMainWindow()
                if (!$p.WaitForExit(2000) -and !$p.HasExited) { $p.Kill(); $p.WaitForExit() }
            }
            $p.Dispose()
        }
        # Only expected files from this invocation. Leave crash logs available.
        foreach ($file in 'settings.txt', 'positions.txt', 'settings.lock', 'positions.lock') {
            [IO.File]::Delete((Join-Path $dir $file))
        }
        [IO.File]::Delete($log)
        [IO.File]::Delete($trace)
        foreach ($path in $dir, $root) {
            if ([IO.Directory]::Exists($path) -and ![IO.Directory]::GetFileSystemEntries($path).Length) {
                [IO.Directory]::Delete($path)
            }
        }
        if ([IO.Directory]::Exists($root)) { Write-Warning "Extra diagnostic files retained in $root" }
    }
}

$rows = @(for ($i = 1; $i -le $Runs; $i++) {
    try { Measure-SkyleafLaunch } catch { Write-Warning "Run $i failed. $($_.Exception.Message)" }
})
if (!$rows.Count) { throw "All $Runs runs failed." }
"Skyleaf, $($rows.Count) of $Runs runs completed, $($Runs - $rows.Count) failed. Median ms from process creation"
$keys = 'main', 'pdfium loaded', 'document parsed', 'gpui ready', 'gpui running', 'window created',
        'window has document', 'first tile', 'first page drawn', 'first photo drawn', 'next frame', 'whole photo came', 'whole photo shown', 'wall clock to exit'
foreach ($k in $keys) {
    $vals = @($rows | Where-Object { $_.ContainsKey($k) } | ForEach-Object { $_[$k] })
    if (!$vals.Count) { continue }
    $range = $vals | Measure-Object -Minimum -Maximum
    "  {0,-20} {1,7:N1}   (min {2:N1}, max {3:N1}, n={4})" -f $k, (Get-SkyleafMedian $vals), $range.Minimum, $range.Maximum, $vals.Count
}
Measure-SkyleafLaunch -Memory
