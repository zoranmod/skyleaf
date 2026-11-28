<#
Measures Skyleaf's start-up: runs it N times on a PDF; each run quits by itself once the first
page is drawn sharp, and appends its timings (ms since the process was created) to a log.
Then measures memory with the document open.

    powershell -File tools\bench.ps1 -Pdf path\to\file.pdf [-Runs 10] [-Exe target\release\skyleaf.exe]
#>
param([Parameter(Mandatory)][string]$Pdf, [int]$Runs = 10, [string]$Exe = "$PSScriptRoot\..\target\release\skyleaf.exe")

$Exe = (Resolve-Path $Exe).Path
$Pdf = (Resolve-Path $Pdf).Path
$log = Join-Path $env:TEMP "skyleaf-bench-$PID.txt"
Remove-Item $log -ErrorAction SilentlyContinue
$env:SKYLEAF_BENCH = $log

$walls = @()
for ($i = 0; $i -lt $Runs; $i++) {
    $sw = [Diagnostics.Stopwatch]::StartNew()
    $p = Start-Process $Exe -ArgumentList "`"$Pdf`"" -PassThru
    if (-not $p.WaitForExit(15000)) { Stop-Process $p -Force; Write-Warning "run $i did not finish" }
    $walls += $sw.Elapsed.TotalMilliseconds
    Start-Sleep -Milliseconds 300
}

function Median($xs) { $s = $xs | Sort-Object; if ($s.Count -eq 0) { return 0 }; $s[[int][math]::Floor(($s.Count - 1) / 2)] }

$rows = Get-Content $log | ForEach-Object {
    $h = @{}
    foreach ($part in $_ -split ' \| ') { $k, $v = $part -split '='; $h[$k] = [double]$v }
    $h
}
$keys = @('main', 'pdfium loaded', 'document parsed', 'gpui ready', 'gpui running', 'window created', 'window has document', 'first tile', 'first page drawn', 'next frame')
"Skyleaf start-up, $($rows.Count) runs, median ms since the process was created:"
foreach ($k in $keys) {
    $vals = @($rows | Where-Object { $_.ContainsKey($k) } | ForEach-Object { $_[$k] })
    if ($vals.Count) { "  {0,-20} {1,7:N1}   (min {2:N1}, max {3:N1})" -f $k, (Median $vals), ($vals | Measure-Object -Minimum).Minimum, ($vals | Measure-Object -Maximum).Maximum }
}
"  wall clock to exit    {0,7:N1}" -f (Median $walls)

# memory with the document open (the window stays; read after 2 s, then close it)
$env:SKYLEAF_BENCH = ""
$p = Start-Process $Exe -ArgumentList "`"$Pdf`"" -PassThru
Start-Sleep -Milliseconds 2500
$p.Refresh()
"Memory with the document open: working set {0:N1} MB, private {1:N1} MB" -f ($p.WorkingSet64 / 1MB), ($p.PrivateMemorySize64 / 1MB)
Stop-Process $p -Force
Remove-Item $log -ErrorAction SilentlyContinue
