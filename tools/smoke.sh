#!/usr/bin/env bash
# Smoke test of an app's built bundles on this system (macOS, Windows or
# Linux): the CLAP and VST3 load, create and activate (plugincheck.py), and
# the standalone app starts, opens its window and runs its audio for a while
# without an audio device (nih-plug's dummy backend), then quits cleanly.
#
# Usage: tools/smoke.sh <App> [bundled dir, default target/bundled] [seconds, default 20]
# Linux needs an X server (run it under xvfb-run).
set -euo pipefail

app=${1:?usage: smoke.sh <App> [bundled dir] [seconds]}
dir=${2:-target/bundled}
secs=${3:-20}
here=$(cd "$(dirname "$0")" && pwd)
# Windows the app opens stay in the background (vendor/baseview).
export DREIST_BACKGROUND_GUI=1

case "$(uname -s)" in
Darwin)
    clap="$dir/$app.clap/Contents/MacOS/$app"
    vst3="$dir/$app.vst3/Contents/MacOS/$app"
    exe="$dir/$app.app/Contents/MacOS/$app"
    ;;
MINGW* | MSYS* | CYGWIN*)
    clap="$dir/$app-CLAP/$app.clap"
    vst3="$dir/$app.vst3/Contents/x86_64-win/$app.vst3"
    exe="$dir/$app-App/$app.exe"
    ;;
*)
    clap="$dir/$app-CLAP/$app.clap"
    vst3="$dir/$app.vst3/Contents/x86_64-linux/$app.so"
    exe="$dir/$app-App/$app"
    ;;
esac
python=$(command -v python3 || command -v python)

echo "== plugins"
"$python" "$here/plugincheck.py" "$clap" "$vst3"

echo "== standalone ($secs s, dummy audio)"
log=$(mktemp)
status=0
"$exe" --backend dummy --debug --debug-json --duration "$secs" 2>"$log" >/dev/null || status=$?
grep -E '"kind": ?"(start|summary)"' "$log" || true
if [ "$status" -ne 0 ]; then
    echo "the app exited with status $status" >&2
    tail -n 50 "$log" >&2
    exit 1
fi
if ! grep -qE '"kind": ?"summary"' "$log"; then
    echo "the app quit without its summary line" >&2
    tail -n 50 "$log" >&2
    exit 1
fi
if grep -q "panicked" "$log"; then
    echo "the app panicked" >&2
    grep -B2 -A10 "panicked" "$log" >&2
    exit 1
fi
echo "ok"
