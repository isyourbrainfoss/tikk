#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Renders the real GTK UI with the demo lists at phone and desktop sizes.
# Run under a display larger than 1280x800, for example:
#   xvfb-run -a -s "-screen 0 1920x1200x24" build-aux/screenshots.sh
# This desk has no xvfb-run. Under Sway the app floats itself when SWAYSOCK
# is set, because a tiled window ignores TIKK_SIZE. CI uses Xvfb.
set -u
cd "$(dirname "$0")/.."
if [ ! -x target/debug/tikk ]; then
  cargo build --locked
fi
data=$(mktemp -d)
trap 'rm -rf "$data"' EXIT
export TIKK_DATA_DIR="$data" TIKK_SEED_DEMO=1 GTK_A11Y=none GDK_BACKEND=x11 GSK_RENDERER=cairo
mkdir -p screenshots
status=0
# $1 size  $2 list  $3 scheme  $4 file stem  $5 view (optional)
# Views: syncing, synced, error, menu, settings, lists, lists-synced.
shot() {
  view=${5:-}
  suffix=""
  if [ -n "$view" ]; then
    suffix="-$view"
  fi
  TIKK_SIZE="$1" TIKK_CAPTURE_LIST="$2" TIKK_COLOR_SCHEME="$3" \
    TIKK_CAPTURE_VIEW="$view" \
    TIKK_CAPTURE="screenshots/$4-$2-$3$suffix.png" \
    timeout 60 target/debug/tikk || { echo "FAILED: $4-$2-$3$suffix" >&2; status=1; }
}
lists="handleliste work"
for scheme in light dark; do
  for list in $lists; do
    shot 360x720 "$list" "$scheme" phone-360x720
    shot 1280x800 "$list" "$scheme" desktop-1280x800
  done
done
# The states the header and the menu were built for. Light is enough;
# the loops above already cover dark for the plain list.
for view in syncing synced menu settings error lists-synced; do
  shot 360x720 handleliste light phone-360x720 "$view"
done
for view in syncing synced menu settings; do
  shot 1280x800 handleliste light desktop-1280x800 "$view"
done
exit $status
