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
shot() {
  TIKK_SIZE="$1" TIKK_CAPTURE_LIST="$2" TIKK_COLOR_SCHEME="$3" \
    TIKK_CAPTURE="screenshots/$4-$2-$3.png" \
    timeout 60 target/debug/tikk || { echo "FAILED: $4-$2-$3" >&2; status=1; }
}
lists="handleliste work"
for scheme in light dark; do
  for list in $lists; do
    shot 360x720 "$list" "$scheme" phone-360x720
    shot 1280x800 "$list" "$scheme" desktop-1280x800
  done
done
exit $status
