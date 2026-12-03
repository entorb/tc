#!/bin/sh
# CPU load of tc per screen, idle and while the mouse moves (Linux; needs what ui_shot.sh needs).
# usage: scripts/cpu_measure.sh [DIR]
#   DIR = tree for panels, processes and Dir Size (default: the repo); viewer and editor open a
#   generated 150k-line markdown file.
# Percent of one core: "all" the whole process, "app" without the llvmpipe threads (Xvfb renders
# in software, without vsync: compare runs, not absolute numbers).
# TC_CPU_BIN: measure this binary (e.g. a saved copy from before a change) instead of building.
# TC_CPU_SECS: seconds per sample (10). TC_CPU_SCAN: seconds the Dir Size scan gets (30).
set -e
scripts="$(cd "$(dirname "$0")" && pwd)"
root="$(dirname "$scripts")"
dir="$(cd "${1:-$root}" && pwd)"
bin="${TC_CPU_BIN:-}"
if [ -z "$bin" ]; then
  bin=$(cargo build --manifest-path "$root/Cargo.toml" --profile fast -p tc-gui --message-format=json 2>/dev/null |
    grep -o '"executable":"[^"]*/tc"' | cut -d'"' -f4)
fi
[ -x "$bin" ] || {
  echo "no tc binary: cargo build --profile fast -p tc-gui" >&2
  exit 1
}
bin="$(cd "$(dirname "$bin")" && pwd)/$(basename "$bin")"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir "$tmp/md"
awk 'BEGIN { for (i = 0; i < 50000; i++) printf "## h %d\n```\ncode %d\n", i, i; print "```" }' >"$tmp/md/big.md"

export TC_CPU_RUN_BIN="$bin" TC_CPU_KEYS="$scripts/ui_key.py"
export TC_CPU_SECS="${TC_CPU_SECS:-10}" TC_CPU_SCAN="${TC_CPU_SCAN:-30}"

# shellcheck disable=SC2016 # the inner script expands its variables inside Xvfb
inner='
  LIBGL_ALWAYS_SOFTWARE=1 "$TC_CPU_RUN_BIN" >/dev/null 2>&1 &
  pid=$!
  mouse=""
  trap "kill $pid $mouse 2>/dev/null" EXIT
  w=""
  for _ in $(seq 50); do
    w=$(xdotool search --pid $pid 2>/dev/null | tail -1) && [ -n "$w" ] && break
    sleep 0.2
  done
  [ -n "$w" ] || { echo "tc window did not appear" >&2; exit 1; }
  sleep 1
  xdotool windowfocus "$w"
  xdotool windowsize "$w" 1280 800
  sleep 1
  hz=$(getconf CLK_TCK)
  # CPU ticks of the process, then of its llvmpipe threads
  ticks() {
    all=$(sed "s/.*) //" /proc/$pid/stat | awk "{ print \$12 + \$13 }")
    gl=$(for t in /proc/$pid/task/*; do
      grep -q "^llvmpipe" $t/comm 2>/dev/null && sed "s/.*) //" $t/stat
    done | awk "{ s += \$12 + \$13 } END { print s + 0 }")
    echo "$all $gl"
  }
  sample() {
    a=$(ticks)
    sleep $TC_CPU_SECS
    echo "$a $(ticks)" | awk -v d=$((hz * TC_CPU_SECS)) \
      "{ all = \$3 - \$1; app = all - \$4 + \$2; if (app < 0) app = 0
         printf \"all %4.0f%% app %3.0f%%\", all * 100 / d, app * 100 / d }"
  }
  run() {
    idle=$(sample)
    (i=0; while :; do i=$((i + 1)); xdotool mousemove $((100 + i * 7 % 1000)) $((200 + i * 3 % 400)); sleep 0.008; done) &
    mouse=$!
    sleep 1
    moved=$(sample)
    kill $mouse
    wait $mouse 2>/dev/null || true
    printf "%-16s idle: %s   mouse: %s\n" "$1" "$idle" "$moved"
  }
  # keys go through XTEST, see ui_shot.sh
  key() { python3 "$TC_CPU_KEYS" "$@"; sleep 1; }
'
# shellcheck disable=SC2016
tools='
  run panels
  key ctrl+p; sleep 2; run processes
  key F2; run processes-cores
  key F10; key ctrl+space; sleep $TC_CPU_SCAN; run dir-size
'
# shellcheck disable=SC2016
text='
  key Down; key F3; run viewer
  key F10; key F4; sleep 1; run editor-top
  key ctrl+End; run editor-end
'
(cd "$dir" && xvfb-run -a -s "-screen 0 1280x800x24" sh -c "$inner$tools")
(cd "$tmp/md" && xvfb-run -a -s "-screen 0 1280x800x24" sh -c "$inner$text")
