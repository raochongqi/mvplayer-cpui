<#
.SYNOPSIS
  Runs the mvPlayer CPUI full-application benchmark matrix and records per-pane frame metrics, CPU usage and memory peaks.
.DESCRIPTION
  Each case launches the real mvplayer-cpui.exe window with MVPLAYER_OPEN, MVPLAYER_WINDOW, MVPLAYER_RUN_SECONDS and MVPLAYER_STATS.
  Settings and history are isolated to an APPDATA folder under -OutDir with history=false and combination_wait_secs=0 so earlier
  playback history can never resume and shorten a run. A run is valid only when the process exits cleanly, the report has no
  error, the physical window pixels match the requested logical window at the current display scale, the run lasted long enough
  and every pane produced frames. Invalid runs are retried up to three times and excluded from the aggregate when they keep failing.
  CPU% is the player process CPU time divided by wall time and the logical processor count (libmpv decodes in-process, there are no child processes).
  Memory is sampled every 100 ms: working set peak. No HUD or extra flag differs between cases; the UI is the complete application UI.
  Logs, per-run JSON reports, raw.json and summary.csv go to -OutDir.
.PARAMETER Exe
  Path to the release build of mvplayer-cpui.exe.
.PARAMETER VideoDir
  Directory that holds the sample video files.
.PARAMETER OutDir
  Directory for logs, appdata, per-run reports, raw.json and summary.csv.
.PARAMETER Runs
  Repetitions per case.
.PARAMETER Seconds
  Measured playback duration per run (MVPLAYER_RUN_SECONDS).
.PARAMETER Only
  Optional case names to run; empty means every case.
#>
param(
  [string]$Exe = (Join-Path $PSScriptRoot '..\target\release\mvplayer-cpui.exe'),
  [string]$VideoDir = (Join-Path $PSScriptRoot '..\..\temp_project\projects\test_video'),
  [string]$OutDir = (Join-Path $PSScriptRoot 'results'),
  [int]$Runs = 3,
  [int]$Seconds = 12,
  [string[]]$Only = @()
)
$ErrorActionPreference = 'Stop'
$Exe = (Resolve-Path -LiteralPath $Exe).Path
$VideoDir = (Resolve-Path -LiteralPath $VideoDir).Path
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$OutDir = (Resolve-Path -LiteralPath $OutDir).Path
$Cwd = Split-Path -Parent $PSScriptRoot
$HomeDirFallback = $env:USERPROFILE
$logical = [Environment]::ProcessorCount
$appData = Join-Path $OutDir 'appdata'
$mvData = Join-Path $appData 'mvPlayer'
New-Item -ItemType Directory -Force -Path $mvData | Out-Null
Set-Content -LiteralPath (Join-Path $mvData 'settings.json') -Value '{"history":false,"combination_wait_secs":0}' -Encoding UTF8

function Get-Stats {
  <#
  .SYNOPSIS
    Summarizes a list of numbers as mean/min/max/median rounded to three decimals.
  .PARAMETER v
    Values to summarize.
  #>
  param([double[]]$v)
  if ($null -eq $v -or $v.Count -eq 0) { return $null }
  $sorted = @($v | Sort-Object)
  $n = $sorted.Count
  if ($n % 2 -eq 1) { $median = $sorted[[int](($n - 1) / 2)] } else { $median = ($sorted[$n / 2 - 1] + $sorted[$n / 2]) / 2.0 }
  [pscustomobject]@{
    mean = [math]::Round(($v | Measure-Object -Average).Average, 3)
    min = [math]::Round(($v | Measure-Object -Minimum).Minimum, 3)
    max = [math]::Round(($v | Measure-Object -Maximum).Maximum, 3)
    median = [math]::Round($median, 3)
    n = $n
  }
}

function Measure-PlayerRun {
  <#
  .SYNOPSIS
    Starts mvplayer-cpui once with the case environment, polls it every 100 ms and returns CPU/memory metrics plus the JSON report.
  .PARAMETER Name
    Case name used in log file names and the returned object.
  .PARAMETER Files
    Video files opened through MVPLAYER_OPEN.
  .PARAMETER LogicalWindow
    Logical window size string such as 1280x720 passed through MVPLAYER_WINDOW.
  .PARAMETER OutPrefix
    Absolute path prefix for stdout/stderr/report files.
  .PARAMETER TimeoutSec
    Wall-clock limit after which the process is killed.
  #>
  param([string]$Name, [string[]]$Files, [string]$LogicalWindow, [string]$OutPrefix, [int]$TimeoutSec = 120)
  $stdout = "$OutPrefix.stdout.txt"
  $stderr = "$OutPrefix.stderr.txt"
  $reportPath = "$OutPrefix.json"
  $envMap = @{
    'APPDATA' = $appData
    'USERPROFILE' = $HomeDirFallback
    'MVPLAYER_OPEN' = (($Files | ForEach-Object { Join-Path $VideoDir $_ }) -join ';')
    'MVPLAYER_WINDOW' = $LogicalWindow
    'MVPLAYER_RUN_SECONDS' = "$Seconds"
    'MVPLAYER_STATS' = $reportPath
  }
  $sw = [Diagnostics.Stopwatch]::StartNew()
  $p = Start-Process -FilePath $Exe -WorkingDirectory $Cwd -PassThru -RedirectStandardOutput $stdout -RedirectStandardError $stderr -Environment $envMap
  $peakWs = 0.0
  $peakPrivate = 0.0
  $prevCpu = $null
  $prevT = $null
  $cpuPcts = [System.Collections.Generic.List[double]]::new()
  $sampleCount = 0
  $timedOut = $false
  while ($true) {
    if ($p.HasExited) { break }
    if ($sw.Elapsed.TotalSeconds -gt $TimeoutSec) { $timedOut = $true; break }
    $tNow = [DateTime]::UtcNow
    try { $p.Refresh() } catch {}
    if ($p.HasExited) { break }
    $cpuNow = $p.TotalProcessorTime.TotalSeconds
    $ws = [double]$p.WorkingSet64
    try { $pp = [double]$p.PrivateMemorySize64; if ($pp -gt $peakPrivate) { $peakPrivate = $pp } } catch {}
    if ($ws -gt $peakWs) { $peakWs = $ws }
    if ($null -ne $prevCpu -and $null -ne $prevT) {
      $dt = ($tNow - $prevT).TotalSeconds
      if ($dt -gt 0.001) {
        $pct = ($cpuNow - $prevCpu) / $dt / $logical * 100.0
        if ($pct -lt 0) { $pct = 0 }
        if ($pct -gt 100.0) { $pct = 100.0 }
        $cpuPcts.Add($pct)
      }
    }
    $prevCpu = $cpuNow
    $prevT = $tNow
    $sampleCount++
    Start-Sleep -Milliseconds 100
  }
  if ($timedOut) { try { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue } catch {} }
  try { $p.WaitForExit(5000) | Out-Null } catch {}
  try { $p.Refresh() } catch {}
  $sw.Stop()
  $wall = $sw.Elapsed.TotalSeconds
  $exitCode = $null
  try { $exitCode = $p.ExitCode } catch {}
  $cpuFinal = 0.0
  try { $cpuFinal = $p.TotalProcessorTime.TotalSeconds } catch {}
  $report = $null
  if (Test-Path -LiteralPath $reportPath) { try { $report = Get-Content -Raw -LiteralPath $reportPath | ConvertFrom-Json } catch {} }
  $cpuAvg = if ($wall -gt 0) { $cpuFinal / $wall / $logical * 100.0 } else { 0 }
  $cpuPeak = 0.0
  if ($cpuPcts.Count -gt 0) { $cpuPeak = ($cpuPcts | Measure-Object -Maximum).Maximum }
  [pscustomobject]@{
    case = $Name
    exit_code = $exitCode
    timed_out = $timedOut
    wall_s = [math]::Round($wall, 3)
    cpu_avg_pct = [math]::Round($cpuAvg, 2)
    cpu_peak_pct = [math]::Round($cpuPeak, 2)
    cpu_player_s = [math]::Round($cpuFinal, 3)
    player_peak_ws_mb = [math]::Round($peakWs / 1MB, 1)
    player_peak_private_mb = [math]::Round($peakPrivate / 1MB, 1)
    samples = $sampleCount
    report = $report
  }
}

function Get-RunValidity {
  <#
  .SYNOPSIS
    Checks that a run finished cleanly with a report whose physical window pixels match the expected size.
  .PARAMETER Run
    Object returned by Measure-PlayerRun.
  .PARAMETER ExpectedPx
    Requested content size in physical pixels as WxH.
  .PARAMETER PaneCount
    Number of opened panes expected in the report.
  .PARAMETER Seconds
    Requested measured duration.
  #>
  param($Run, [string]$ExpectedPx, [int]$PaneCount, [int]$Seconds)
  if ($null -eq $Run.report) { return 'no_report' }
  if ($Run.exit_code -ne 0) { return "exit_code=$($Run.exit_code)" }
  if ($Run.report.error) { return "report_error=$($Run.report.error)" }
  $w = [int]$Run.report.window_px[0]
  $h = [int]$Run.report.window_px[1]
  $t = $ExpectedPx.Split('x')
  if ([math]::Abs($w - [int]$t[0]) -gt 1 -or [math]::Abs($h - [int]$t[1]) -gt 1) { return "window_px=$($w)x$($h)!=$ExpectedPx" }
  if ($Run.report.run_s -lt ($Seconds - 2.0)) { return "run_s=$($Run.report.run_s)" }
  $panes = @($Run.report.panes)
  if ($panes.Count -ne $PaneCount) { return "pane_count=$($panes.Count)!=$PaneCount" }
  foreach ($pane in $panes) {
    if ($pane.error) { return "pane_error=$($pane.error)" }
    if ($pane.produced -lt 1) { return "pane_produced_0_slot$($pane.slot)" }
  }
  return ''
}

function Get-PaneMetric {
  <#
  .SYNOPSIS
    Aggregates one per-pane report property across all panes with min, mean or max.
  .PARAMETER Report
    mvplayer JSON report.
  .PARAMETER Path
    Property path relative to each pane object, for example interval_ms.p95.
  .PARAMETER Op
    Aggregation: min, mean or max.
  #>
  param($Report, [string]$Path, [string]$Op = 'max')
  $vals = @()
  foreach ($pane in @($Report.panes)) {
    $v = $pane
    foreach ($seg in $Path.Split('.')) { if ($null -ne $v) { $v = $v.$seg } }
    if ($null -ne $v) { $vals += [double]$v }
  }
  if ($vals.Count -eq 0) { return $null }
  switch ($Op) {
    'min' { return ($vals | Measure-Object -Minimum).Minimum }
    'mean' { return ($vals | Measure-Object -Average).Average }
    default { return ($vals | Measure-Object -Maximum).Maximum }
  }
}

$files1080 = @('1080p-sample-10s.mp4', '1080p-sample-20s.mp4', '1080p-sample-30s.mp4', '1080p-sample-10s.mp4')
$files4k = @('sample-10s-2160p.mp4', 'sample-10s-2160p.mp4', 'sample-10s-2160p.mp4', 'sample-10s-2160p.mp4')
$files720 = @('sample-10s-720p.mp4', 'sample-10s-720p.mp4', 'sample-10s-720p.mp4', 'sample-10s-720p.mp4')
$filesVert = @('sample-vertical-15s.mp4', 'sample-vertical-15s.mp4', 'sample-vertical-15s.mp4', 'sample-vertical-15s.mp4')
$cases = @(
  @{ name = 'four-1080'; files = $files1080; logical = '1280x720'; px = '1920x1080' },
  @{ name = 'single-1080'; files = @('1080p-sample-30s.mp4'); logical = '1280x720'; px = '1920x1080' },
  @{ name = 'four-720-window'; files = $files720; logical = '640x360'; px = '960x540' },
  @{ name = 'four-vertical'; files = $filesVert; logical = '1280x720'; px = '1920x1080' },
  @{ name = 'four-4k'; files = $files4k; logical = '1280x720'; px = '1920x1080' }
)

$playerRuns = @()
foreach ($c in $cases) {
  if ($Only.Count -gt 0 -and ($Only -notcontains $c.name)) { continue }
  for ($i = 1; $i -le $Runs; $i++) {
    $attempt = 0
    while ($true) {
      $attempt++
      $suffix = if ($attempt -eq 1) { "r$i" } else { "r$i-a$attempt" }
      $prefix = Join-Path $OutDir ("{0}-{1}" -f $c.name, $suffix)
      $m = Measure-PlayerRun -Name $c.name -Files $c.files -LogicalWindow $c.logical -OutPrefix $prefix -TimeoutSec ($Seconds + 45)
      $invalid = Get-RunValidity -Run $m -ExpectedPx $c.px -PaneCount $c.files.Count -Seconds $Seconds
      if (-not $invalid -or $attempt -ge 3) { break }
      Write-Output ("[retry] {0} r{1} attempt {2} invalid: {3}" -f $c.name, $i, $attempt, $invalid)
      Start-Sleep -Milliseconds 500
    }
    $m | Add-Member -NotePropertyName 'run' -NotePropertyValue $i
    $m | Add-Member -NotePropertyName 'attempt' -NotePropertyValue $attempt
    $m | Add-Member -NotePropertyName 'valid' -NotePropertyValue ([string]::IsNullOrEmpty($invalid))
    $m | Add-Member -NotePropertyName 'invalid_reason' -NotePropertyValue $invalid
    $playerRuns += $m
    $rep = $m.report
    if ($null -ne $rep) {
      $worstFps = [math]::Round((Get-PaneMetric $rep 'shown_fps' 'min'), 2)
      $firstMax = [math]::Round((Get-PaneMetric $rep 'first_frame_ms' 'max'), 1)
      Write-Output ("[case] {0} r{1} valid={2} {3} exit={4} window={5}x{6} ui={7}/s paint={8}ms total={9}ms worst_fps={10} dropped={11} not_shown={12} first_max={13}ms cpu_avg={14}% cpu_peak={15}% ws={16}MB" -f $c.name, $i, $m.valid, $invalid, $m.exit_code, $rep.window_px[0], $rep.window_px[1], $rep.ui_frames_per_s, $rep.cpui_paint_ms.mean, $rep.cpui_total_ms.mean, $worstFps, $rep.pane_dropped_total, (Get-PaneMetric $rep 'not_shown' 'max'), $firstMax, $m.cpu_avg_pct, $m.cpu_peak_pct, $m.player_peak_ws_mb)
    } else {
      Write-Output ("[case] {0} r{1} valid={2} {3} exit={4} wall={5}s (no report)" -f $c.name, $i, $m.valid, $invalid, $m.exit_code, $m.wall_s)
    }
  }
}

$metricGetters = [ordered]@{
  pane_shown_fps_min = { param($r) Get-PaneMetric $r.report 'shown_fps' 'min' }
  pane_shown_fps_mean = { param($r) Get-PaneMetric $r.report 'shown_fps' 'mean' }
  pane_shown_fps_max = { param($r) Get-PaneMetric $r.report 'shown_fps' 'max' }
  pane_dropped_total = { param($r) [double]$r.report.pane_dropped_total }
  pane_dropped_max = { param($r) Get-PaneMetric $r.report 'dropped' 'max' }
  pane_not_shown_max = { param($r) Get-PaneMetric $r.report 'not_shown' 'max' }
  pane_produced_min = { param($r) Get-PaneMetric $r.report 'produced' 'min' }
  pane_consumed_min = { param($r) Get-PaneMetric $r.report 'consumed' 'min' }
  pane_first_frame_max = { param($r) Get-PaneMetric $r.report 'first_frame_ms' 'max' }
  pane_interval_p95_max = { param($r) Get-PaneMetric $r.report 'interval_ms.p95' 'max' }
  pane_interval_p95_mean = { param($r) Get-PaneMetric $r.report 'interval_ms.p95' 'mean' }
  pane_interval_max = { param($r) Get-PaneMetric $r.report 'interval_ms.max' 'max' }
  ui_frames_per_s = { param($r) $r.report.ui_frames_per_s }
  bitmap_builds = { param($r) $r.report.bitmap_build_count }
  bitmap_build_us_mean = { param($r) $r.report.bitmap_build_us_mean }
  layout_ms = { param($r) $r.report.cpui_layout_ms.mean }
  paint_ms = { param($r) $r.report.cpui_paint_ms.mean }
  paint_p95_ms = { param($r) $r.report.cpui_paint_ms.p95 }
  total_ms = { param($r) $r.report.cpui_total_ms.mean }
  run_s = { param($r) $r.report.run_s }
  cpu_avg_pct = { param($r) $r.cpu_avg_pct }
  cpu_peak_pct = { param($r) $r.cpu_peak_pct }
  player_peak_ws_mb = { param($r) $r.player_peak_ws_mb }
  player_peak_private_mb = { param($r) $r.player_peak_private_mb }
}
$agg = @()
foreach ($g in ($playerRuns | Group-Object case)) {
  $ok = @($g.Group | Where-Object { $_.valid })
  $stats = [ordered]@{}
  if ($ok.Count -gt 0) {
    foreach ($k in $metricGetters.Keys) {
      $vals = @()
      foreach ($r in $ok) { $v = & $metricGetters[$k] $r; if ($null -ne $v) { $vals += [double]$v } }
      if ($vals.Count -gt 0) { $stats[$k] = Get-Stats $vals }
    }
  }
  $agg += [pscustomobject]@{ case = $g.Name; runs = $g.Count; ok = $ok.Count; stats = [pscustomobject]$stats }
}
foreach ($k in @('pane_shown_fps_min', 'pane_dropped_total', 'pane_not_shown_max', 'pane_interval_p95_max', 'pane_interval_max', 'ui_frames_per_s', 'paint_ms', 'total_ms', 'pane_first_frame_max', 'cpu_avg_pct', 'cpu_peak_pct', 'player_peak_ws_mb')) {
  Write-Output "-- $k"
  foreach ($a in $agg) {
    $s = $a.stats.$k
    if ($s) { Write-Output ("   {0,-20} mean={1} min={2} max={3} median={4}" -f $a.case, $s.mean, $s.min, $s.max, $s.median) }
  }
}

$rows = foreach ($a in $agg) {
  $s = $a.stats
  $verdict = if ($a.ok -eq $Runs -and $null -ne $s.pane_dropped_total -and $s.pane_dropped_total.max -eq 0 -and $s.pane_shown_fps_min.min -ge 29.0) { 'stable30' } else { 'not_stable' }
  [pscustomobject]@{
    case = $a.case; runs = $a.runs; ok = $a.ok
    verdict = $verdict
    pane_shown_fps_min_mean = $s.pane_shown_fps_min.mean
    worst_pane_fps_min_over_runs = $s.pane_shown_fps_min.min
    pane_shown_fps_mean = $s.pane_shown_fps_mean.mean
    dropped_total_mean = $s.pane_dropped_total.mean
    dropped_total_max = $s.pane_dropped_total.max
    not_shown_max = $s.pane_not_shown_max.max
    produced_min = $s.pane_produced_min.min
    first_frame_max_ms_mean = $s.pane_first_frame_max.mean
    interval_p95_max_ms_mean = $s.pane_interval_p95_max.mean
    interval_max_ms_max = $s.pane_interval_max.max
    ui_fps_mean = $s.ui_frames_per_s.mean
    layout_ms_mean = $s.layout_ms.mean
    paint_ms_mean = $s.paint_ms.mean
    paint_p95_ms_mean = $s.paint_p95_ms.mean
    total_ms_mean = $s.total_ms.mean
    bitmap_builds_mean = $s.bitmap_builds.mean
    bitmap_build_us_mean = $s.bitmap_build_us_mean.mean
    cpu_avg_pct_mean = $s.cpu_avg_pct.mean
    cpu_peak_pct_max = $s.cpu_peak_pct.max
    player_peak_ws_mb_mean = $s.player_peak_ws_mb.mean
    player_peak_ws_mb_max = $s.player_peak_ws_mb.max
  }
}
$rows | Export-Csv -Path (Join-Path $OutDir 'summary.csv') -Encoding UTF8

$cpuInfo = Get-CimInstance Win32_Processor | Select-Object -First 1
$osInfo = Get-CimInstance Win32_OperatingSystem
$csInfo = Get-CimInstance Win32_ComputerSystem
$gpus = @(Get-CimInstance Win32_VideoController | ForEach-Object { $_.Name })
$display = @()
try {
  foreach ($vc in @(Get-CimInstance Win32_VideoController)) {
    if ($vc.CurrentHorizontalResolution) { $display += "$($vc.CurrentHorizontalResolution)x$($vc.CurrentVerticalResolution)@$($vc.CurrentRefreshRate)Hz" }
  }
} catch {}
$appliedDpi = $null
try { $appliedDpi = (Get-ItemProperty -Path 'HKCU:\Control Panel\Desktop\WindowMetrics' -Name AppliedDPI -ErrorAction Stop).AppliedDPI } catch {}
$meta = [pscustomobject]@{
  timestamp = (Get-Date).ToString('s')
  host = $env:COMPUTERNAME
  cpu = $cpuInfo.Name
  cores = $cpuInfo.NumberOfCores
  logical_processors = $logical
  ram_gb = [math]::Round($csInfo.TotalPhysicalMemory / 1GB, 1)
  os = "$($osInfo.Caption) $($osInfo.Version)"
  gpus = $gpus
  display = $display
  applied_dpi = $appliedDpi
  exe = $Exe
  video_dir = $VideoDir
  runs_per_case = $Runs
  seconds_per_run = $Seconds
  cpui = '0.4.3'
  note = 'Complete mvplayer-cpui application UI; APPDATA isolated with history=false and combination_wait_secs=0.'
}
[pscustomobject]@{ meta = $meta; runs = $playerRuns; aggregate = $agg } | ConvertTo-Json -Depth 12 | Set-Content -LiteralPath (Join-Path $OutDir 'raw.json') -Encoding UTF8
Write-Output "bench done -> $(Join-Path $OutDir 'summary.csv')"
