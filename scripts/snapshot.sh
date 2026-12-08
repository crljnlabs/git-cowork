#!/bin/bash
# Screenshot of the app in a hidden KWin (nothing opens on your desktop).
#
#   scripts/snapshot.sh OUT.png [--scale 2] [--size 1440x900] [--wait 6] -- [app args…]
#
# Example: scripts/snapshot.sh /tmp/dark.png --scale 2 -- git-cowork --dark
set -euo pipefail
out="$(realpath -m "$1")"; shift
scale=1 size=1440x900 wait=6
while [ $# -gt 0 ]; do
  case "$1" in
    --scale) scale="$2"; shift 2 ;;
    --size) size="$2"; shift 2 ;;
    --wait) wait="$2"; shift 2 ;;
    --) shift; break ;;
    *) break ;;
  esac
done
root="$(cd "$(dirname "$0")/.." && pwd)"
app="${APP:-$root/target/release/git-cowork}"
export GIT_COWORK_NO_RECENT=1
# Never sync task refs with a remote from a snapshot.
export GIT_COWORK_NO_SYNC=1
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
# Settings and state of its own: a snapshot never reads or writes the user's.
export XDG_CONFIG_HOME="${SNAPSHOT_CONFIG:-$tmp/config}" XDG_STATE_HOME="$tmp/state"
mkdir -p "$XDG_CONFIG_HOME" "$XDG_STATE_HOME"
args=""
for a in "$@"; do
  if [[ "$a" != /* && "$a" != --* && -e "$root/$a" ]]; then args+=" $(printf %q "$root/$a")"; else args+=" $(printf %q "$a")"; fi
done
cat > "$tmp/inner.sh" <<INNER
#!/bin/bash
"$app"$args > "$tmp/app.log" 2>&1 &
p=\$!
sleep $wait
spectacle -b -n -f -o "$out" > "$tmp/spectacle.log" 2>&1
sleep 1
kill \$p
INNER
chmod +x "$tmp/inner.sh"
# --no-lockscreen: without it the hidden session showed a lock screen while the
# login session was locked (inferred: it went away with this flag).
timeout 90 dbus-run-session kwin_wayland --virtual --no-lockscreen --socket "gc-snapshot-$$" \
  --width "${size%x*}" --height "${size#*x}" --scale "$scale" \
  --exit-with-session "$tmp/inner.sh" > "$tmp/kwin.log" 2>&1 || true
if [ ! -s "$out" ]; then
  echo "no screenshot; app log:" >&2; cat "$tmp/app.log" >&2; exit 1
fi
echo "$out"
