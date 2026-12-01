#!/usr/bin/env bash
# Records the kifune terminal demo on a clean boat sandbox.
#
# Usage: assets/demo/record.sh [--only cast|vhs] [--version vX.Y.Z]
#
# The run creates one boat sandbox, installs T3 and kifune from the public
# installer, runs `kifune init --non-interactive`, and installs asciinema,
# svg-term-cli, vhs and ttyd. Then it records two real takes of the same
# demo, one after the other: asciinema (demo.cast, then demo.svg) and vhs
# (demo-vhs.gif). It copies the outputs to assets/demo/ and deletes every
# sandbox it made, also on a failure or on Ctrl+C. See assets/demo/README.md.

set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "$here/../.." && pwd)"
# shellcheck source=scripts/cleanroom/lib.sh
. "$repo_root/scripts/cleanroom/lib.sh"

ONLY=""
VERSION="v0.1.0"
T3_VERSION="0.1.13"
VHS_VERSION="0.12.1"
TTYD_VERSION="1.7.7"
SVG_TERM_VERSION="2.1.1"
LOG_DIR="$repo_root/target/demo/logs"

while [ $# -gt 0 ]; do
  case "$1" in
    --only) ONLY="$2"; shift 2 ;;
    --version) VERSION="$2"; shift 2 ;;
    -h|--help) sed -n '2,12p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "record: unknown argument $1" >&2; exit 2 ;;
  esac
done
case "$ONLY" in ''|cast|vhs) ;; *) echo "record: --only takes cast or vhs" >&2; exit 2 ;; esac
[[ "$VERSION" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "record: bad --version" >&2; exit 2; }

cr_init
mkdir -p "$LOG_DIR"
LOG="$LOG_DIR/record-$(date -u +%Y%m%dT%H%M%SZ).log"
START_ISO="$(date -u +%Y-%m-%dT%H:%M:%S)"
BOX=""

# Every remote step starts with this PATH. The dist installer writes kifune
# to ~/.cargo/bin, and vhs and ttyd go to ~/.local/bin.
PRE='export PATH="$HOME/.local/bin:$HOME/.cargo/bin:$PATH"; cd "$HOME" || exit 97; '

# remote STEP TIMEOUT COMMAND [ENV_FILE]. Logs the redacted output, the exit
# code and the time of the step.
remote() {
  local step="$1" timeout="$2" cmd="$3" env_file="${4:-}"
  local t=$SECONDS rc=0
  cr_exec "$BOX" "$timeout" "$PRE$cmd" "$env_file" > "$CR_TMP/out" 2> "$CR_TMP/err" || rc=$?
  {
    printf '== %s: exit %s, %ss\n-- stdout\n' "$step" "$rc" "$((SECONDS - t))"
    cat "$CR_TMP/out"
    printf '\n-- stderr\n'
    cat "$CR_TMP/err"
    printf '\n'
  } >> "$LOG"
  cr_log "$step: exit $rc, $((SECONDS - t))s"
  if [ "$rc" -ne 0 ]; then
    tail -n 20 "$CR_TMP/out" "$CR_TMP/err" >&2 || true
  fi
  return "$rc"
}

# Prints the ids of the nested sandboxes of this run: the kifune state file
# on the box, and the boat list filtered by the demo repo and the start time.
nested_ids() {
  local ids=""
  if [ -n "$BOX" ]; then
    ids="$(cr_exec "$BOX" 30 "cat ~/.local/share/kifune/state.json ~/up.json 2>/dev/null" 2>/dev/null |
      grep -o 'bx_[A-Za-z0-9]*' || true)"
  fi
  ids="$ids $(cr_api GET "/sandboxes?label=kifune%3D1&limit=100" "" 2>/dev/null |
    jq -r --arg t "$START_ISO" \
      '.sandboxes[]? | select(.labels["kifune.repo"] == "octocat.Hello-World" and (.createdAt // "") >= $t) | .id' 2>/dev/null || true)"
  printf '%s\n' $ids | grep -E '^bx_[A-Za-z0-9]+$' | grep -v -x -F -e "${BOX:-none}" | sort -u || true
}

cleanup() {
  local id
  for id in $(nested_ids); do
    if cr_delete "$id"; then cr_log "cleanup: deleted nested sandbox $id"
    else cr_log "cleanup: could not delete nested sandbox $id (HTTP $(cat "$CR_TMP/status"))"; fi
  done
  if [ -n "$BOX" ]; then
    if cr_delete "$BOX"; then
      cr_ledger_remove "$BOX"
      cr_log "cleanup: deleted recording sandbox $BOX"
    else
      cr_log "cleanup: could not delete $BOX. Run: scripts/cleanroom.sh --sweep"
    fi
    BOX=""
  fi
}

on_exit() {
  local rc=$?
  trap - EXIT INT TERM
  cleanup || true
  cr_cleanup_tmp
  cr_log "log: $LOG"
  exit "$rc"
}
trap on_exit EXIT
trap 'exit 130' INT TERM

# pull_text REMOTE LOCAL. Copies a file from the box and checks its SHA-256.
pull_text() {
  cr_pull_binary "$BOX" "$1" "$2"
}

BOX="$(cr_create default 3600 kifune-demo)"
cr_ledger_add "$BOX"
cr_log "recording sandbox $BOX"
cr_wait_ready "$BOX"

# T3 stands in for the T3 desktop app, as in scripts/cleanroom.sh.
remote t3-install 300 "curl -fsSL https://t3.codes/install.sh | T3CODE_VERSION=$T3_VERSION sh && ~/.local/bin/t3 --version"
printf '{"linkedEnvironmentsEnabled": true}\n' > "$CR_TMP/settings.json"
cr_put_text "$BOX" .t3/userdata/settings.json "$CR_TMP/settings.json"
remote t3-serve 30 'nohup ~/.local/bin/t3 serve --host 127.0.0.1 --port 3773 > ~/t3-serve.log 2>&1 &
echo started'
remote t3-wait 150 '
i=0
while [ "$i" -lt 120 ]; do
  code=$(curl -s -o /dev/null -w "%{http_code}" http://127.0.0.1:3773/ || true)
  case "$code" in 000|503) ;; *) echo "http=$code after ${i}s"; exit 0 ;; esac
  sleep 1; i=$((i + 1))
done
exit 1'

remote kifune-install 300 "curl --proto '=https' --tlsv1.2 -LsSf https://github.com/Kiriketsuki/kifune/releases/download/$VERSION/kifune-installer.sh | sh && kifune --version"

# Only init gets the key, through the exec env field.
key_env="$(cr_key_env_file)"
init_rc=0
remote init 300 'kifune init --non-interactive --accept-risks --github-user octocat --allow-owner octocat --no-gh-signin' "$key_env" || init_rc=$?
rm -f "$key_env"
[ "$init_rc" -eq 0 ] || exit 1

remote tools 600 "set -e
sudo -n apt-get update -qq >/dev/null
sudo -n DEBIAN_FRONTEND=noninteractive apt-get install -y -qq asciinema fonts-jetbrains-mono >/dev/null
mkdir -p ~/.local/bin ~/demo
curl -fsSL -o ~/.local/bin/ttyd https://github.com/tsl0922/ttyd/releases/download/$TTYD_VERSION/ttyd.x86_64
chmod +x ~/.local/bin/ttyd
curl -fsSL https://github.com/charmbracelet/vhs/releases/download/v$VHS_VERSION/vhs_${VHS_VERSION}_Linux_x86_64.tar.gz | tar -xz -C ~/.local/bin --strip-components=1 --wildcards '*/vhs'
npm install -g --silent svg-term-cli@$SVG_TERM_VERSION >/dev/null 2>&1
echo \"asciinema \$(asciinema --version)\"
echo \"vhs \$(vhs --version)\"
echo \"ttyd \$(ttyd --version)\"
echo \"svg-term-cli \$(npm ls -g svg-term-cli --depth=0 | grep -o 'svg-term-cli@[0-9.]*')\"
echo \"ffmpeg \$(ffmpeg -version | head -n 1)\"
echo \"chrome \$(google-chrome --version)\"
fc-list | grep -c JetBrainsMono"

cr_put_text "$BOX" demo/session.sh "$here/session.sh"
cr_put_text "$BOX" demo/demo.tape "$here/demo.tape"
remote kifune-doctor 120 'kifune doctor && kifune list'

if [ "$ONLY" != "vhs" ]; then
  # A pty of 100x28 for asciinema: the exec API gives no terminal.
  remote take-cast 600 'rm -f ~/up.json; script -qfec "stty cols 100 rows 28; TERM=xterm-256color asciinema rec --overwrite -q --idle-time-limit 2 --cols 100 --rows 28 -c \"bash $HOME/demo/session.sh\" $HOME/demo/demo.cast" /dev/null'
  remote take-cast-check 60 'kifune list --json; head -n 1 ~/demo/demo.cast'
  for id in $(nested_ids); do cr_delete "$id" && cr_log "take-cast: checked that $id is gone" || true; done
  # svg-term places each text run on a grid of 0.6 em per column. Consolas
  # is 0.55 em wide, so Windows viewers see gaps between words. The sed
  # keeps only fonts that are 0.6 em wide: Menlo and Monaco on macOS,
  # DejaVu Sans Mono on Linux, Lucida Console and Courier New on Windows.
  remote render-svg 300 "cd ~/demo && svg-term --in demo.cast --out demo.svg --window --width 100 --height 28 --padding 12 && sed -i \"s|font-family=\\\"Monaco,Consolas,Menlo,'Bitstream Vera Sans Mono','Powerline Symbols',monospace\\\"|font-family=\\\"Menlo,Monaco,'DejaVu Sans Mono','Lucida Console','Courier New',monospace\\\"|\" demo.svg && grep -c 'Lucida Console' demo.svg && ls -l demo.svg"
  pull_text demo/demo.cast "$here/demo.cast"
  pull_text demo/demo.svg "$here/demo.svg"
fi

if [ "$ONLY" != "cast" ]; then
  # vhs runs detached. One exec call that waits for the whole render can
  # outlast the HTTP connection, so short calls poll for the exit code.
  remote take-vhs 30 'rm -f ~/up.json ~/demo/vhs.rc; cd ~/demo || exit 1; nohup sh -c "vhs demo.tape > vhs.log 2>&1; echo \$? > vhs.rc" > /dev/null 2>&1 &
echo started'
  t=$SECONDS
  until cr_exec "$BOX" 30 'test -f ~/demo/vhs.rc' >/dev/null 2>&1; do
    [ $((SECONDS - t)) -lt 900 ] || { cr_log "take-vhs: no exit code after 900s"; exit 1; }
    sleep 10
  done
  cr_log "take-vhs: render finished after about $((SECONDS - t))s"
  remote take-vhs-result 60 'tail -n 5 ~/demo/vhs.log; ls -l ~/demo/demo-vhs.gif; exit "$(cat ~/demo/vhs.rc)"'
  remote take-vhs-check 60 'kifune list --json'
  for id in $(nested_ids); do cr_delete "$id" && cr_log "take-vhs: checked that $id is gone" || true; done
  cr_pull_binary "$BOX" demo/demo-vhs.gif "$here/demo-vhs.gif"
fi

cr_log "done. outputs in $here"
