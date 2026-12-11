#!/bin/bash
# Human review of lossy shift regions (VVF-DMST-001 P1): plays the 4K clip at
# each --shift-error level in turn through `vvf play --overlay`, with a label
# naming the level, and logs every run.
#
#   tools/review_shift.sh [--clip 4k30|4k] [--levels "0 2 4 8 16 32"]
#                         [--view "full zoom"] [--crop W:H:X:Y] [--wait]
#                         [--no-cards] [--dry-run]
#
#   --clip    4k30: the 30 s clip, 720 frames (default); 4k: 128 frames.
#   --levels  shift errors to play, in order; 0 is the lossless file.
#   --view    full: the whole picture, fitted to 1280x720 (play averages 3x3
#             blocks, which hides fine damage); zoom: a native 1:1 crop
#             (--full-resolution, then crop), where damage is visible.
#             Each level plays every view given, in order. Default both.
#   --crop    the zoom crop, W:H:X:Y in 4K pixels (default 1280:720:640:160,
#             the presenter's head and the slide's left edge).
#   --wait    wait for Enter before each run.
#   --no-cards  no title card between runs.
#   --dry-run print the runs without playing.
#
# Files: lossless target/nx/<clip>-np.vvf, lossy target/dmst/<clip>-e<N>.vvf
# (docs/evidence/dmst-p1/measure*.sh). Logs: docs/evidence/dmst-p1/review/<time>/
#   run-NN-e<N>-<view>.log  header, `vvf play` output, then every HUD sample
#                           (twice a second: frame, rates, buffer, CPU,
#                           memory, temperature), timestamped
#   summary.tsv             one row per run
#
# Close the player window (or press q / Esc) to end a run early; Ctrl-C stops.
set -u
ROOT=/home/sal/vvf
SELF=$(readlink -f "$0")

# Player mode: `vvf play --player SELF` runs this as ffplay. Put the zoom crop
# and the level's label in front of play's overlay filter, scale the overlay
# text to the cropped picture, sample the overlay into the run's log, then
# become ffplay.
if [ "${REVIEW_PLAYER:-}" = 1 ]; then
  args=("$@")
  label="drawtext=font=monospace:textfile='${REVIEW_LABEL_FILE}':expansion=none:fontsize=26:fontcolor=yellow:box=1:boxcolor=black@0.65:boxborderw=10:x=w-tw-14:y=h-th-14"
  pre="${REVIEW_CROP:+crop=${REVIEW_CROP},}"
  overlay_file=""
  found=0
  for i in "${!args[@]}"; do
    if [ "${args[$i]}" = "-vf" ]; then
      vf=${args[$((i + 1))]}
      overlay_file=$(sed -n "s/.*textfile='\([^']*\)'.*/\1/p" <<<"$vf")
      # play sizes the overlay text for the frame it sends (height/36): after
      # a crop, size it for the cropped picture instead.
      [ -n "${REVIEW_CROP:-}" ] && vf=$(sed -E "s/fontsize=[0-9]+/fontsize=${REVIEW_FONT}/" <<<"$vf")
      args[$((i + 1))]="${pre}${label},${vf}"
      found=1
    fi
  done
  if [ $found = 0 ]; then
    # No overlay: add the filter before the input.
    n=${#args[@]}
    args=("${args[@]:0:$((n - 2))}" -vf "${pre}${label}" "${args[@]:$((n - 2))}")
  fi
  if [ -n "$overlay_file" ] && [ -n "${REVIEW_HUD_LOG:-}" ]; then
    me=$$
    ( echo "== HUD samples (every 0.5 s)"
      while kill -0 $me 2>/dev/null; do
        if [ -s "$overlay_file" ]; then
          echo "[$(date +%T.%3N)] $(tr '\n' '|' < "$overlay_file" | sed 's/|$//; s/|/ | /g')"
        fi
        sleep 0.5
      done ) >> "$REVIEW_HUD_LOG" 2>/dev/null &
  fi
  exec "${REVIEW_FFPLAY}" "${args[@]}"
fi

clip=4k30; levels="0 2 4 8 16 32"; views="full zoom"; crop=1280:720:640:160
wait_enter=0; cards=1; dry=0
while [ $# -gt 0 ]; do
  case $1 in
    --clip) clip=$2; shift 2 ;;
    --levels) levels=$2; shift 2 ;;
    --view) views=$2; shift 2 ;;
    --crop) crop=$2; shift 2 ;;
    --wait) wait_enter=1; shift ;;
    --no-cards) cards=0; shift ;;
    --dry-run) dry=1; shift ;;
    -h|--help) sed -n '2,32p' "$SELF"; exit 0 ;;
    *) echo "unknown option $1 (see --help)" >&2; exit 2 ;;
  esac
done
case $clip in 4k30|4k) ;; *) echo "--clip must be 4k30 or 4k" >&2; exit 2 ;; esac
for v in $views; do case $v in full|zoom) ;; *) echo "--view takes full and/or zoom" >&2; exit 2 ;; esac; done

VVF=$ROOT/target/dmst/vvf
[ -x "$VVF" ] || VVF=$ROOT/target/release/vvf
FFPLAY=$(command -v ffplay) || { echo "ffplay not found" >&2; exit 1; }
file_for() { [ "$1" = 0 ] && echo "$ROOT/target/nx/$clip-np.vvf" || echo "$ROOT/target/dmst/$clip-e$1.vvf"; }
lossless=$(stat -c %s "$(file_for 0)" 2>/dev/null) || { echo "missing $(file_for 0)" >&2; exit 1; }
for n in $levels; do [ -f "$(file_for "$n")" ] || { echo "missing $(file_for "$n"): encode it with --shift-error $n" >&2; exit 1; }; done
psnr_for() { # pooled PSNR from the measurement logs
  [ "$1" = 0 ] && { echo inf; return; }
  grep -h "verify $clip-e$1.vvf" $ROOT/docs/evidence/dmst-p1/measure*.txt 2>/dev/null | sed -n 's/.*psnr=\([0-9.]*\).*/\1/p' | head -1 | xargs printf '%.1f' 2>/dev/null || echo "?"
}
pkg() { for z in /sys/class/thermal/thermal_zone*; do [ "$(cat $z/type)" = x86_pkg_temp ] && echo $(( $(cat $z/temp) / 1000 )); done; }

run_id=$(date +%Y%m%d-%H%M%S)
LOGS=$ROOT/docs/evidence/dmst-p1/review/$run_id
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
if [ $dry = 0 ]; then
  mkdir -p "$LOGS"
  printf 'run\tN\tview\tbytes\tvs_lossless\tpsnr_db\tframes\twait_s\trebuffers\twall_s\tuser_s\tmax_rss_mib\tstart_C\tend_C\tload1\texit\n' > "$LOGS/summary.tsv"
fi
echo "review $run_id: clip $clip, levels [$levels], views [$views]"
[ $dry = 0 ] && echo "logs: $LOGS"

k=0
for n in $levels; do
  f=$(file_for "$n"); bytes=$(stat -c %s "$f"); psnr=$(psnr_for "$n")
  pct=$(awk -v b="$bytes" -v l="$lossless" 'BEGIN { printf "%+.1f%%", 100 * (b - l) / l }')
  mb=$(awk -v b="$bytes" 'BEGIN { printf "%.1f MB", b / 1e6 }')
  for view in $views; do
    k=$((k + 1)); tag=$(printf 'run-%02d-e%s-%s' $k "$n" "$view")
    if [ "$n" = 0 ]; then what="N = 0  lossless (exact)"; else what="N = $n  every sample within $n/255"; fi
    printf '%s\n%s  |  %s  |  %s dB\nview: %s\n' "$what" "$mb" "$pct" "$psnr" \
      "$([ $view = zoom ] && echo "zoom 1:1, crop $crop" || echo "full picture, fitted")" > "$TMP/$tag.label"
    extra=(); cropenv=""
    if [ $view = zoom ]; then extra=(--full-resolution); cropenv=$crop; fi
    cmd=("$VVF" play "$f" --overlay --buffer-bytes 1073741824 --player "$SELF" "${extra[@]}")
    if [ $dry = 1 ]; then
      echo "[$tag] $(tr '\n' ' ' < "$TMP/$tag.label")"
      echo "    ${cmd[*]}${cropenv:+   (crop $cropenv)}"
      continue
    fi
    if [ $wait_enter = 1 ]; then read -r -p "Enter to play $tag ($what, $view)... " _ </dev/tty; fi
    if [ $cards = 1 ]; then
      printf 'Next: %s\n%s  (%s, %s dB)\nview: %s\n' "$what" "$mb" "$pct" "$psnr" "$view" > "$TMP/card.txt"
      "$FFPLAY" -hide_banner -loglevel error -autoexit -window_title "review: next" \
        -f lavfi "color=c=black:s=1280x720:d=2.5,drawtext=font=monospace:textfile='$TMP/card.txt':fontsize=40:fontcolor=white:line_spacing=14:x=(w-tw)/2:y=(h-th)/2" 2>/dev/null
    fi
    log=$LOGS/$tag.log
    t0=$(pkg); l0=$(cut -d' ' -f1 /proc/loadavg)
    { echo "== $tag  $(date '+%F %T')"
      echo "file=$f bytes=$bytes vs_lossless=$pct psnr_db=$psnr view=$view${cropenv:+ crop=$cropenv}"
      echo "start_C=$t0 load=$(cut -d' ' -f1-3 /proc/loadavg) mem_available_mib=$(( $(awk '/MemAvailable/ {print $2}' /proc/meminfo) / 1024 ))"
      echo "command: ${cmd[*]}"
      echo "== vvf play output"; } > "$log"
    REVIEW_PLAYER=1 REVIEW_FFPLAY=$FFPLAY REVIEW_LABEL_FILE=$TMP/$tag.label REVIEW_CROP=$cropenv \
      REVIEW_FONT=$(( $(cut -d: -f2 <<<"$crop") / 36 )) REVIEW_HUD_LOG=$TMP/$tag.hud \
      /usr/bin/time -o "$TMP/$tag.time" -f "%e %U %M %x" "${cmd[@]}" 2>> "$log"
    status=$?
    # play redraws its progress line in place (CR, erase-line): one line each.
    sed -i 's/\x1b\[K//g; s/\r/\n/g' "$log"
    [ -f "$TMP/$tag.hud" ] && cat "$TMP/$tag.hud" >> "$log"
    read -r wall user rss code < "$TMP/$tag.time" 2>/dev/null || { wall=?; user=?; rss=0; code=$status; }
    t1=$(pkg)
    played=$(sed -n 's/^played \([0-9]*\) frames: waited \([0-9.]*\) s before starting, rebuffered \([0-9]*\) times.*/\1 \2 \3/p' "$log" | tail -1)
    read -r frames waited rebuf <<<"${played:-? ? ?}"
    echo "== end $(date +%T) wall_s=$wall user_s=$user max_rss_mib=$(( rss / 1024 )) end_C=$t1 exit=$code" >> "$log"
    printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$tag" "$n" "$view" "$bytes" "$pct" "$psnr" \
      "$frames" "$waited" "$rebuf" "$wall" "$user" $(( rss / 1024 )) "$t0" "$t1" "$l0" "$code" >> "$LOGS/summary.tsv"
    echo "[$tag] frames=$frames waited=${waited}s rebuffers=$rebuf wall=${wall}s exit=$code"
  done
done
if [ $dry = 0 ]; then echo "summary: $LOGS/summary.tsv"; column -t -s$'\t' "$LOGS/summary.tsv"; fi
