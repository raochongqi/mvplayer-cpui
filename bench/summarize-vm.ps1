<#
.SYNOPSIS
把麒麟 VM 上 bench-vm.sh 产出的 runs.tsv 与各轮 JSON 报告汇总为 summary.csv 和 raw.json。

.DESCRIPTION
输入目录需包含 runs.tsv（列：case,run,exit_code,wall_s,cpu_avg_pct,cpu_peak_pct,rss_peak_kb,samples）
以及 <case>-r<run>.json。报表字段与 bench.ps1 口径一致：CPU% 按逻辑核数归一，
RSS 为该进程（mvplayer-cpui，含 libmpv 线程）的 VmHWM 采样峰值。窗口校验按请求逻辑像素 × 实际缩放，
允许 WM 把高度压到桌面工作区内（例如 1920x1080 请求得到 1920x996）。

.PARAMETER InDir
从 VM 拷回的 bench-out 目录。

.PARAMETER OutDir
输出目录（写 summary.csv 与 raw.json）。

.PARAMETER Seconds
每轮计划时长，用于校验 run_s 没有提前结束。

.EXAMPLE
pwsh -File bench\summarize-vm.ps1 -InDir .dsh-tmp\kylin-bench -OutDir bench\results-kylin -Seconds 12
#>
param(
    [Parameter(Mandatory = $true)][string]$InDir,
    [Parameter(Mandatory = $true)][string]$OutDir,
    [int]$Seconds = 12
)

$ErrorActionPreference = 'Stop'
$inFull = (Resolve-Path $InDir).Path
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$outFull = (Resolve-Path $OutDir).Path

$expectedWindow = @{
    'four-1080'        = @(1920, 1080)
    'single-1080'      = @(1920, 1080)
    'four-720-window'  = @(960, 540)
    'four-vertical'    = @(1920, 1080)
    'four-4k'          = @(1920, 1080)
}

function Get-Stats {
    <#
    .SYNOPSIS 计算一组数值的 mean/min/max/median/n。
    .PARAMETER Values 数值数组。
    #>
    param([double[]]$Values)
    if ($Values.Count -eq 0) { return @{ mean = 0.0; min = 0.0; max = 0.0; median = 0.0; n = 0 } }
    $sorted = @($Values | Sort-Object)
    $mid = [int][math]::Floor($sorted.Count / 2)
    $median = if ($sorted.Count % 2 -eq 1) { $sorted[$mid] } else { ($sorted[$mid - 1] + $sorted[$mid]) / 2 }
    $mean = ($Values | Measure-Object -Average).Average
    return @{
        mean   = [math]::Round($mean, 3)
        min    = [math]::Round($sorted[0], 3)
        max    = [math]::Round($sorted[-1], 3)
        median = [math]::Round($median, 3)
        n      = $sorted.Count
    }
}

$rows = Get-Content (Join-Path $inFull 'runs.tsv') | Where-Object { $_.Trim() -ne '' }
$runs = New-Object System.Collections.Generic.List[object]
$rejects = New-Object System.Collections.Generic.List[string]
foreach ($line in $rows) {
    $p = $line -split ([char]9)
    if ($p.Count -lt 8) { $rejects.Add("bad tsv line: $line"); continue }
    $name = $p[0]; $runNo = [int]$p[1]; $exit = [int]$p[2]
    $wall = [double]$p[3]; $cpuAvg = [double]$p[4]; $cpuPeak = [double]$p[5]; $rssKb = [double]$p[6]
    $jsonPath = Join-Path $inFull ("{0}-r{1}.json" -f $name, $runNo)
    if (-not (Test-Path $jsonPath)) { $rejects.Add(("{0}-r{1}: missing report" -f $name, $runNo)); continue }
    $report = Get-Content -Raw $jsonPath | ConvertFrom-Json
    $reasons = New-Object System.Collections.Generic.List[string]
    if ($exit -ne 0) { $reasons.Add("exit=$exit") }
    if ($report.error) { $reasons.Add("report error: $($report.error)") }
    if ([double]$report.run_s -lt ($Seconds - 2)) { $reasons.Add("run_s=$($report.run_s) < $($Seconds - 2)") }
    if ($report.panes.Count -lt 1) { $reasons.Add('no panes') }
    foreach ($pane in $report.panes) {
        if ([int]$pane.produced -lt 1) { $reasons.Add("pane $($pane.slot) produced=0"); break }
        if ($pane.error) { $reasons.Add("pane $($pane.slot) error: $($pane.error)"); break }
    }
    if ($expectedWindow.ContainsKey($name)) {
        $ew = $expectedWindow[$name]
        $w = [double]$report.window_px[0]; $h = [double]$report.window_px[1]
        if ([math]::Abs($w - $ew[0]) -gt 2) { $reasons.Add("window width $w != $($ew[0])") }
        if ($h -gt ($ew[1] + 2) -or $h -lt ($ew[1] * 0.75)) { $reasons.Add("window height $h outside 75%-100% of $($ew[1])") }
    }
    $fps = @($report.panes | ForEach-Object { [double]$_.shown_fps })
    $first = @($report.panes | ForEach-Object { [double]$_.first_frame_ms })
    $p95 = @($report.panes | ForEach-Object { [double]$_.interval_ms.p95 })
    $imax = @($report.panes | ForEach-Object { [double]$_.interval_ms.max })
    $run = [ordered]@{
        case          = $name
        run           = $runNo
        valid         = ($reasons.Count -eq 0)
        invalid_reason = ($reasons -join '; ')
        exit_code     = $exit
        wall_s        = $wall
        run_s         = [double]$report.run_s
        window_px     = @($report.window_px)
        window_logical = @($report.window_logical) + @($report.scale_factor)
        pane_shown_fps_min  = [math]::Round(($fps | Measure-Object -Minimum).Minimum, 3)
        pane_shown_fps_mean = [math]::Round(($fps | Measure-Object -Average).Average, 3)
        pane_shown_fps_max  = [math]::Round(($fps | Measure-Object -Maximum).Maximum, 3)
        pane_dropped_total  = [double](@($report.panes) | ForEach-Object { [double]$_.dropped } | Measure-Object -Sum).Sum
        pane_dropped_max    = [double](@($report.panes | ForEach-Object { [double]$_.dropped }) | Measure-Object -Maximum).Maximum
        pane_not_shown_max  = [double](@($report.panes | ForEach-Object { [double]$_.not_shown }) | Measure-Object -Maximum).Maximum
        pane_produced_min   = [double](@($report.panes | ForEach-Object { [double]$_.produced }) | Measure-Object -Minimum).Minimum
        pane_consumed_min   = [double](@($report.panes | ForEach-Object { [double]$_.consumed }) | Measure-Object -Minimum).Minimum
        pane_first_frame_max = [math]::Round(($first | Measure-Object -Maximum).Maximum, 2)
        pane_interval_p95_max = [math]::Round(($p95 | Measure-Object -Maximum).Maximum, 3)
        pane_interval_p95_mean = [math]::Round(($p95 | Measure-Object -Average).Average, 3)
        pane_interval_max   = [math]::Round(($imax | Measure-Object -Maximum).Maximum, 3)
        ui_frames_per_s     = [double]$report.ui_frames_per_s
        bitmap_builds       = [double]$report.bitmap_build_count
        bitmap_build_us_mean = [double]$report.bitmap_build_us_mean
        layout_ms           = [double]$report.cpui_layout_ms.mean
        paint_ms            = [double]$report.cpui_paint_ms.mean
        paint_p95_ms        = [double]$report.cpui_paint_ms.p95
        total_ms            = [double]$report.cpui_total_ms.mean
        cpu_avg_pct         = $cpuAvg
        cpu_peak_pct        = [math]::Round($cpuPeak, 2)
        player_peak_ws_mb   = [math]::Round($rssKb / 1024, 2)
        cpu_sampling        = @{ samples = [int]$p[7]; source = 'procfs' }
        report              = $report
    }
    if (-not $run.valid) { $rejects.Add(("{0}-r{1}: {2}" -f $name, $runNo, $run.invalid_reason)) }
    $runs.Add($run)
}

$cases = New-Object System.Collections.Generic.List[string]
foreach ($run in $runs) { if (-not $cases.Contains($run.case)) { $cases.Add($run.case) } }

$aggregate = New-Object System.Collections.Generic.List[object]
$summaryRows = New-Object System.Collections.Generic.List[object]
foreach ($name in $cases) {
    $ok = @($runs | Where-Object { $_.case -eq $name -and $_.valid })
    $all = @($runs | Where-Object { $_.case -eq $name })
    $worstMin = if ($ok.Count -gt 0) { [math]::Round(($ok | ForEach-Object { $_.pane_shown_fps_min } | Measure-Object -Minimum).Minimum, 3) } else { 0 }
    $droppedMax = if ($ok.Count -gt 0) { [double](@($ok | ForEach-Object { $_.pane_dropped_total }) | Measure-Object -Maximum).Maximum } else { 0 }
    $verdict = if ($ok.Count -ge 3 -and $worstMin -ge 29 -and $droppedMax -eq 0) { 'stable30' } else { 'not_stable' }
    $stats = [ordered]@{
        pane_shown_fps_min        = Get-Stats @($ok | ForEach-Object { $_.pane_shown_fps_min })
        pane_shown_fps_mean       = Get-Stats @($ok | ForEach-Object { $_.pane_shown_fps_mean })
        pane_shown_fps_max        = Get-Stats @($ok | ForEach-Object { $_.pane_shown_fps_max })
        pane_dropped_total        = Get-Stats @($ok | ForEach-Object { $_.pane_dropped_total })
        pane_dropped_max          = Get-Stats @($ok | ForEach-Object { $_.pane_dropped_max })
        pane_not_shown_max        = Get-Stats @($ok | ForEach-Object { $_.pane_not_shown_max })
        pane_produced_min         = Get-Stats @($ok | ForEach-Object { $_.pane_produced_min })
        pane_consumed_min         = Get-Stats @($ok | ForEach-Object { $_.pane_consumed_min })
        pane_first_frame_max      = Get-Stats @($ok | ForEach-Object { $_.pane_first_frame_max })
        pane_interval_p95_max     = Get-Stats @($ok | ForEach-Object { $_.pane_interval_p95_max })
        pane_interval_p95_mean    = Get-Stats @($ok | ForEach-Object { $_.pane_interval_p95_mean })
        pane_interval_max         = Get-Stats @($ok | ForEach-Object { $_.pane_interval_max })
        ui_frames_per_s           = Get-Stats @($ok | ForEach-Object { $_.ui_frames_per_s })
        bitmap_builds             = Get-Stats @($ok | ForEach-Object { $_.bitmap_builds })
        bitmap_build_us_mean      = Get-Stats @($ok | ForEach-Object { $_.bitmap_build_us_mean })
        layout_ms                 = Get-Stats @($ok | ForEach-Object { $_.layout_ms })
        paint_ms                  = Get-Stats @($ok | ForEach-Object { $_.paint_ms })
        paint_p95_ms              = Get-Stats @($ok | ForEach-Object { $_.paint_p95_ms })
        total_ms                  = Get-Stats @($ok | ForEach-Object { $_.total_ms })
        run_s                     = Get-Stats @($ok | ForEach-Object { $_.run_s })
        cpu_avg_pct               = Get-Stats @($ok | ForEach-Object { $_.cpu_avg_pct })
        cpu_peak_pct              = Get-Stats @($ok | ForEach-Object { $_.cpu_peak_pct })
        player_peak_ws_mb         = Get-Stats @($ok | ForEach-Object { $_.player_peak_ws_mb })
    }
    $aggregate.Add([ordered]@{
        case    = $name
        runs    = $all.Count
        ok      = $ok.Count
        verdict = $verdict
        stats   = $stats
    })
    $summaryRows.Add([pscustomobject][ordered]@{
        case                            = $name
        runs                            = $all.Count
        ok                              = $ok.Count
        verdict                         = $verdict
        pane_shown_fps_min_mean         = $stats.pane_shown_fps_min.mean
        worst_pane_fps_min_over_runs    = $worstMin
        pane_shown_fps_mean             = $stats.pane_shown_fps_mean.mean
        dropped_total_mean              = $stats.pane_dropped_total.mean
        dropped_total_max               = $stats.pane_dropped_total.max
        not_shown_max                   = $stats.pane_not_shown_max.max
        produced_min                    = $stats.pane_produced_min.min
        first_frame_max_ms_mean         = $stats.pane_first_frame_max.mean
        interval_p95_max_ms_mean        = $stats.pane_interval_p95_max.mean
        interval_max_ms_max             = $stats.pane_interval_max.max
        ui_fps_mean                     = $stats.ui_frames_per_s.mean
        layout_ms_mean                  = $stats.layout_ms.mean
        paint_ms_mean                   = $stats.paint_ms.mean
        paint_p95_ms_mean               = $stats.paint_p95_ms.mean
        total_ms_mean                   = $stats.total_ms.mean
        bitmap_builds_mean              = $stats.bitmap_builds.mean
        bitmap_build_us_mean            = $stats.bitmap_build_us_mean.mean
        cpu_avg_pct_mean                = $stats.cpu_avg_pct.mean
        cpu_peak_pct_max                = $stats.cpu_peak_pct.max
        player_peak_ws_mb_mean          = $stats.player_peak_ws_mb.mean
        player_peak_ws_mb_max           = $stats.player_peak_ws_mb.max
    })
}

$hostInfo = [ordered]@{}
try {
    $hostInfo = Get-Content -Raw (Join-Path $inFull 'meta.json') -ErrorAction Stop | ConvertFrom-Json
} catch {
    $hostInfo = [ordered]@{ note = 'meta.json 未提供，宿主机信息见 README' }
}
$raw = [ordered]@{
    meta = [ordered]@{
        timestamp         = (Get-Date).ToString('yyyy-MM-ddTHH:mm:ss')
        platform          = 'Kylin V10 SP1 (QEMU/WHVX VM, 4 vCPU, 8 GB RAM, virtio-vga, 1920x1080)'
        vm                = $hostInfo
        runs_per_case     = 3
        seconds_per_run   = $Seconds
        cpui              = '0.4.3'
        libmpv            = 'self-built 0.34.1 (libmpv.so.1.109.0) with SW render API; placed next to exe, loaded via MVPLAYER_LIBMPV'
        note              = 'Complete mvplayer-cpui application UI; AO=null; history=false and combination_wait_secs=0; CPU% is process CPU / logical cores, RSS is VmHWM peak sampled every 100 ms.'
    }
    rejects = $rejects.ToArray()
    runs = $runs.ToArray()
    aggregate = $aggregate.ToArray()
}
$raw | ConvertTo-Json -Depth 12 | Set-Content -Encoding utf8 (Join-Path $outFull 'raw.json')
$summaryRows | Export-Csv -NoTypeInformation -Encoding utf8 (Join-Path $outFull 'summary.csv')
$summaryRows | Format-Table case, runs, ok, verdict, worst_pane_fps_min_over_runs, dropped_total_max, paint_ms_mean, total_ms_mean, cpu_avg_pct_mean, cpu_peak_pct_max, player_peak_ws_mb_max -AutoSize | Out-String | Write-Output
if ($rejects.Count -gt 0) { Write-Output ("rejected: " + ($rejects -join ' | ')) }
