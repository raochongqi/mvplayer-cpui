#!/bin/bash
# 在麒麟 VM 上按用例重复运行 mvplayer-cpui：每轮写出 JSON 报告与 stdout/stderr，并每 100 ms 采样进程 CPU 与峰值 RSS。
# 用法：ssh <vm> 'bash -s' < bench/bench-vm.sh  （环境变量 EXE/VIDEO_DIR/OUT_DIR/RUNS/SECS 可覆盖默认值）。
set -u
EXE="${EXE:-/home/kylin/mvplayer-cpui-test/mvplayer-cpui}"
VIDEO_DIR="${VIDEO_DIR:-/home/kylin/mvplayer-cpui-test/videos}"
OUT_DIR="${OUT_DIR:-/home/kylin/mvplayer-cpui-test/bench-out}"
RUNS="${RUNS:-3}"
SECS="${SECS:-12}"
export DISPLAY="${DISPLAY:-:0}"
export XAUTHORITY="${XAUTHORITY:-$HOME/.Xauthority}"
export MVPLAYER_AO="${MVPLAYER_AO:-null}"
export XDG_CONFIG_HOME="$OUT_DIR/appdata"
mkdir -p "$OUT_DIR/appdata/mvPlayer"
printf '{"history":false,"combination_wait_secs":0}\n' > "$OUT_DIR/appdata/mvPlayer/settings.json"
NC=$(nproc); HZ=$(getconf CLK_TCK)
: > "$OUT_DIR/runs.tsv"
V="$VIDEO_DIR"
F1080="$V/1080p-sample-10s.mp4;$V/1080p-sample-20s.mp4;$V/1080p-sample-30s.mp4;$V/1080p-sample-10s.mp4"
F4K="$V/sample-10s-2160p.mp4;$V/sample-10s-2160p.mp4;$V/sample-10s-2160p.mp4;$V/sample-10s-2160p.mp4"
F720="$V/sample-10s-720p.mp4;$V/sample-10s-720p.mp4;$V/sample-10s-720p.mp4;$V/sample-10s-720p.mp4"
FVERT="$V/sample-vertical-15s.mp4;$V/sample-vertical-15s.mp4;$V/sample-vertical-15s.mp4;$V/sample-vertical-15s.mp4"

# 运行单个用例的指定轮次并追加一行采样结果到 runs.tsv。
# 参数：$1 用例名，$2 分号分隔的视频路径，$3 MVPLAYER_WINDOW 逻辑尺寸。
run_case() {
  local name="$1" files="$2" win="$3"
  local r=1
  while [ "$r" -le "$RUNS" ]; do
    local prefix="$OUT_DIR/$name-r$r"
    rm -f "$prefix.json"
    MVPLAYER_OPEN="$files" MVPLAYER_WINDOW="$win" MVPLAYER_RUN_SECONDS="$SECS" MVPLAYER_STATS="$prefix.json" "$EXE" > "$prefix.stdout.txt" 2> "$prefix.stderr.txt" &
    local pid=$!
    local start; start=$(date +%s.%N)
    local prev_t="" prev_ticks="" first_t="" first_ticks="" last_t="" last_ticks=""
    local cpu_peak=0.0 rss_peak=0 samples=0
    while kill -0 "$pid" 2>/dev/null; do
      if [ -r "/proc/$pid/stat" ]; then
        local st t
        st=$(awk '{print $14, $15}' "/proc/$pid/stat" 2>/dev/null)
        t=$(date +%s.%N)
        if [ -n "$st" ]; then
          local ticks=$(( ${st%% *} + ${st##* } ))
          if [ -z "$first_ticks" ]; then first_ticks=$ticks; first_t=$t; fi
          if [ -n "$prev_ticks" ]; then
            cpu_peak=$(awk -v d="$((ticks - prev_ticks))" -v dt="$(awk -v a="$t" -v b="$prev_t" 'BEGIN{printf "%.6f", a-b}')" -v hz="$HZ" -v nc="$NC" -v peak="$cpu_peak" 'BEGIN{v=(d/hz)/dt/nc*100; if(v>100)v=100; if(v>peak)peak=v; print peak}')
          fi
          prev_ticks=$ticks; prev_t=$t; last_ticks=$ticks; last_t=$t
          local h; h=$(awk '/^VmHWM:/{print $2}' "/proc/$pid/status" 2>/dev/null)
          if [ -n "$h" ] && [ "$h" -gt "$rss_peak" ]; then rss_peak=$h; fi
          samples=$((samples+1))
        fi
      fi
      sleep 0.1
    done
    wait "$pid"; local rc=$?
    local end; end=$(date +%s.%N)
    local wall cpu_avg
    wall=$(awk -v a="$end" -v b="$start" 'BEGIN{printf "%.3f", a-b}')
    cpu_avg=$(awk -v d="$((last_ticks - first_ticks))" -v dt="$(awk -v a="$last_t" -v b="$first_t" 'BEGIN{printf "%.6f", a-b}')" -v hz="$HZ" -v nc="$NC" 'BEGIN{printf "%.2f", (dt>0)?((d/hz)/dt/nc*100):0}')
    printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$name" "$r" "$rc" "$wall" "$cpu_avg" "$cpu_peak" "$rss_peak" "$samples" >> "$OUT_DIR/runs.tsv"
    echo "[$name r$r] exit=$rc wall=${wall}s cpu_avg=${cpu_avg}% cpu_peak=${cpu_peak}% rss_peak=${rss_peak}kB samples=$samples"
    r=$((r + 1))
  done
}

run_case four-1080 "$F1080" 1920x1080
run_case single-1080 "$V/1080p-sample-30s.mp4" 1920x1080
run_case four-720-window "$F720" 960x540
run_case four-vertical "$FVERT" 1920x1080
run_case four-4k "$F4K" 1920x1080
echo "bench done -> $OUT_DIR"
