#!/usr/bin/env bash
# The kifune clean-room harness. It proves that a stranger can install and
# use kifune on a clean machine with no Rust.
#
# Usage:
#   scripts/cleanroom.sh [--runs N] [--binary <file> | --installer-version vX.Y.Z]
#                        [--repo owner/name] [--github-user <login>] [--t3-version X.Y.Z]
#   scripts/cleanroom.sh --sweep
#
# With no --binary and no --installer-version, the run installs the latest
# release with the public shell installer. --sweep deletes every sandbox in
# the ledger that an earlier run left behind.
#
# Each run starts a fresh boat sandbox (the stranger's machine), installs T3
# and kifune on it, runs `kifune init --non-interactive`, `doctor`, `up`,
# `exec`, `down` and `list`, and deletes every sandbox it made. See
# docs/cleanroom.md.

set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "$here/.." && pwd)"
# shellcheck source=scripts/cleanroom/lib.sh
. "$here/cleanroom/lib.sh"

RUNS=1
BINARY=""
INSTALLER_VERSION=""
TEST_REPO="octocat/Hello-World"
GITHUB_USER="octocat"
T3_VERSION="0.1.13"
BOX_TYPE="${KIFUNE_CLEANROOM_BOX_TYPE:-default}"
SWEEP=0
RELEASES="https://github.com/Kiriketsuki/kifune/releases"
LOG_DIR="${KIFUNE_CLEANROOM_LOG_DIR:-$repo_root/target/cleanroom/logs}"

usage() { sed -n '2,17p' "$0" | sed 's/^# \{0,1\}//'; }

while [ $# -gt 0 ]; do
  case "$1" in
    --runs) RUNS="$2"; shift 2 ;;
    --binary) BINARY="$2"; shift 2 ;;
    --installer-version) INSTALLER_VERSION="$2"; shift 2 ;;
    --repo) TEST_REPO="$2"; shift 2 ;;
    --github-user) GITHUB_USER="$2"; shift 2 ;;
    --t3-version) T3_VERSION="$2"; shift 2 ;;
    --sweep) SWEEP=1; shift ;;
    -h|--help) usage; exit 0 ;;
    *) echo "cleanroom: unknown argument $1" >&2; usage >&2; exit 2 ;;
  esac
done

name_re='^[A-Za-z0-9_.-]+$'
case "$RUNS" in ''|*[!0-9]*) echo "cleanroom: --runs needs a number" >&2; exit 2 ;; esac
[ "$RUNS" -ge 1 ] || { echo "cleanroom: --runs needs 1 or more" >&2; exit 2; }
if [ -n "$BINARY" ] && [ -n "$INSTALLER_VERSION" ]; then
  echo "cleanroom: use --binary or --installer-version, not both" >&2; exit 2
fi
if [ -n "$BINARY" ] && [ ! -f "$BINARY" ]; then
  echo "cleanroom: no file at $BINARY" >&2; exit 2
fi
if [ -n "$INSTALLER_VERSION" ] && ! [[ "$INSTALLER_VERSION" =~ ^v[0-9]+\.[0-9]+\.[0-9]+([.-][A-Za-z0-9.]+)?$ ]]; then
  echo "cleanroom: --installer-version must look like v1.2.3" >&2; exit 2
fi
REPO_OWNER="${TEST_REPO%%/*}"
REPO_NAME="${TEST_REPO#*/}"
for v in "$REPO_OWNER" "$REPO_NAME" "$GITHUB_USER"; do
  [[ "$v" =~ $name_re ]] || { echo "cleanroom: $v must match [A-Za-z0-9_.-]+" >&2; exit 2; }
done
[[ "$T3_VERSION" =~ ^[0-9A-Za-z.-]+$ ]] || { echo "cleanroom: bad --t3-version" >&2; exit 2; }

if [ -n "$BINARY" ]; then
  MODE="binary"
  # A local binary goes to ~/.local/bin, so both cargo dirs leave PATH.
  EXCLUDED_DIRS='/usr/local/cargo/bin $HOME/.cargo/bin'
else
  MODE="installer"
  if [ -n "$INSTALLER_VERSION" ]; then
    INSTALLER_URL="$RELEASES/download/$INSTALLER_VERSION/kifune-installer.sh"
  else
    INSTALLER_URL="$RELEASES/latest/download/kifune-installer.sh"
  fi
  # The dist installer writes to $CARGO_HOME/bin, which is ~/.cargo/bin with
  # CARGO_HOME unset. That dir stays on PATH. The clean check proves it
  # holds no Rust tools before the install, and only kifune after it.
  EXCLUDED_DIRS='/usr/local/cargo/bin'
fi

# Every remote step starts with this preamble. It hides the Rust toolchain
# that the boat image ships, so the run proves that kifune needs no Rust. It
# drops the cargo dirs from PATH and swaps /usr/local/bin for a mirror with
# no Rust tools, because the image links cargo there too. The `no-rust` step
# builds the mirror. The remote shell expands $HOME and $PATH, not this
# script.
if [ "$MODE" = "binary" ]; then
  PATH_DROP='-e /usr/local/cargo/bin -e "$HOME/.cargo/bin"'
  PATH_PREFIX='$HOME/.local/bin'
else
  PATH_DROP='-e /usr/local/cargo/bin'
  PATH_PREFIX='$HOME/.local/bin:$HOME/.cargo/bin'
fi
EXCLUDED_DIRS="$EXCLUDED_DIRS, and the Rust tools in /usr/local/bin (see the no-rust step)"
preamble() {
  printf '%s' 'unset CARGO_HOME RUSTUP_HOME; PATH=$(printf "%s" "$PATH" | tr ":" "\n" | grep -v -x '"$PATH_DROP"' | sed "s#^/usr/local/bin\$#$HOME/.cleanroom/usr-local-bin#" | paste -sd: -); PATH="'"$PATH_PREFIX"':$PATH"; export PATH; cd "$HOME" || exit 97; '
}

cr_init
mkdir -p "$LOG_DIR"

BOX=""
NESTED=""
RUN_LOG=""
RUN_START_ISO=""
FAIL_STEP=""
TIMINGS=""

# remote STEP TIMEOUT COMMAND [ENV_FILE]
# Runs COMMAND on the clean-room sandbox behind the PATH preamble. The
# redacted output goes to $CR_TMP/out and $CR_TMP/err and to the run log.
remote() {
  local step="$1" timeout="$2" cmd="$3" env_file="${4:-}"
  local t=$SECONDS rc=0
  cr_exec "$BOX" "$timeout" "$(preamble)$cmd" "$env_file" > "$CR_TMP/out" 2> "$CR_TMP/err" || rc=$?
  local dt=$((SECONDS - t))
  TIMINGS="$TIMINGS $step=${dt}s"
  {
    printf '== %s: exit %s, %ss\n-- stdout\n' "$step" "$rc" "$dt"
    cat "$CR_TMP/out"
    printf '\n-- stderr\n'
    cat "$CR_TMP/err"
    printf '\n'
  } >> "$RUN_LOG"
  cr_log "  $step: exit $rc, ${dt}s"
  return "$rc"
}

# Marks the run failed at STEP and shows the end of the last output.
fail() {
  FAIL_STEP="$1"
  cr_log "  FAIL at $1${2:+: $2}"
  { tail -n 15 "$CR_TMP/out"; tail -n 15 "$CR_TMP/err"; } 2>/dev/null | sed 's/^/    | /' >&2 || true
  return 1
}

# Finds the nested sandboxes of this run that a failed `down` left behind:
# the `up` reply, the kifune state file on the clean-room sandbox, and the
# boat list filtered by repo label and creation time. Each delete uses the
# test key, which may delete only the sandboxes it created.
collect_nested() {
  local ids="$NESTED" more
  if [ -n "$BOX" ]; then
    more="$(cr_exec "$BOX" 30 "cat ~/.local/share/kifune/state.json 2>/dev/null" 2>/dev/null |
      jq -r '.. | objects | .sandbox_id? // empty' 2>/dev/null || true)"
    ids="$ids $more"
  fi
  more="$(cr_api GET "/sandboxes?label=kifune%3D1&limit=100" "" 2>/dev/null |
    jq -r --arg r "$REPO_OWNER.$REPO_NAME" --arg t "$RUN_START_ISO" \
      '.sandboxes[]? | select(.labels["kifune.repo"] == $r and (.createdAt // "") >= $t) | .id' 2>/dev/null || true)"
  ids="$ids $more"
  printf '%s\n' $ids | grep -E '^bx_[A-Za-z0-9]+$' | sort -u || true
}

cleanup_run() {
  local id
  for id in $(collect_nested); do
    if cr_delete "$id"; then
      cr_ledger_remove "$id"
      cr_log "  cleanup: deleted nested sandbox $id"
    else
      cr_log "  cleanup: could not delete nested sandbox $id (HTTP $(cat "$CR_TMP/status"))"
    fi
  done
  NESTED=""
  if [ -n "$BOX" ]; then
    if cr_delete "$BOX"; then
      cr_ledger_remove "$BOX"
      cr_log "  cleanup: deleted clean-room sandbox $BOX"
    else
      cr_log "  cleanup: could not delete clean-room sandbox $BOX. Run: scripts/cleanroom.sh --sweep"
    fi
    BOX=""
  fi
}

on_exit() {
  local rc=$?
  trap - EXIT INT TERM
  cleanup_run || true
  cr_cleanup_tmp
  exit "$rc"
}
trap on_exit EXIT
trap 'exit 130' INT TERM

sweep() {
  local f id left=0
  f="$(cr_ledger_file)"
  [ -s "$f" ] || { echo "cleanroom: the ledger is empty"; return 0; }
  for id in $(sort -u "$f"); do
    if cr_delete "$id"; then
      cr_ledger_remove "$id"
      echo "cleanroom: deleted $id"
    else
      echo "cleanroom: could not delete $id (HTTP $(cat "$CR_TMP/status"))" >&2
      left=1
    fi
  done
  return "$left"
}

# One clean-room run. It sets FAIL_STEP on a failure and TTFS (the time to
# first success) on a pass. It runs in this shell, not in a subshell, so
# that cleanup_run sees BOX and NESTED.
run_once() {
  local n="$1"
  FAIL_STEP=""
  TIMINGS=""
  RUN_LOG="$LOG_DIR/run-$(date -u +%Y%m%dT%H%M%SZ)-$n.log"
  RUN_START_ISO="$(date -u +%Y-%m-%dT%H:%M:%S)"
  : > "$RUN_LOG"
  printf 'mode %s\nexcluded from PATH: %s\nrepo %s\n' "$MODE" "$EXCLUDED_DIRS" "$TEST_REPO" >> "$RUN_LOG"
  if [ "$MODE" = "binary" ]; then
    printf 'binary %s sha256 %s\n' "$BINARY" "$(sha256sum "$BINARY" | cut -d' ' -f1)" >> "$RUN_LOG"
  else
    printf 'installer %s\n' "$INSTALLER_URL" >> "$RUN_LOG"
  fi

  # `kifune list` inside the clean room shows the sandboxes of its own install
  # and every kifune=1 sandbox with no install label. A live sandbox of an
  # older kifune therefore makes the list step fail. A sandbox of another
  # install has a different kifune-install label, and the list hides it.
  local others
  others="$(cr_list_unowned kifune 2>/dev/null | tr '\n' ' ' || true)"
  if [ -n "${others// /}" ]; then
    cr_log "  warning: kifune=1 sandboxes with no install label are live in the environment: $others. The list step will fail"
  fi

  local t=$SECONDS
  BOX="$(cr_create "$BOX_TYPE" 3600 kifune-cleanroom)" || { fail create; return 1; }
  cr_ledger_add "$BOX"
  cr_log "  sandbox $BOX ($BOX_TYPE)"
  cr_wait_ready "$BOX" || { fail wait-ready; return 1; }
  TIMINGS="$TIMINGS create=$((SECONDS - t))s"

  # a. The machine is clean: no Rust, no kifune on PATH. The mirror of
  # /usr/local/bin links every entry except the Rust tools.
  remote no-rust 30 '
m="$HOME/.cleanroom/usr-local-bin"
rm -rf "$m"; mkdir -p "$m"
for f in /usr/local/bin/*; do
  [ -e "$f" ] || continue
  n=$(basename "$f"); r=$(readlink -f "$f")
  case "$n" in
    cargo*|rust*|clippy*) echo "hidden: $f -> $r"; continue ;;
  esac
  case "$r" in
    /usr/local/cargo/*|/usr/local/rustup/*) echo "hidden: $f -> $r"; continue ;;
  esac
  ln -s "$f" "$m/$n"
done' || { fail no-rust; return 1; }
  remote clean-check 30 '
for t in cargo rustc rustup kifune; do
  if command -v "$t" >/dev/null 2>&1; then echo "found $t at $(command -v "$t")"; exit 1; fi
done
if [ -d "$HOME/.cargo/bin" ] && [ -n "$(ls -A "$HOME/.cargo/bin")" ]; then echo "~/.cargo/bin is not empty:"; ls -A "$HOME/.cargo/bin"; exit 1; fi
echo "PATH=$PATH"
echo "hidden: $(ls /usr/local/cargo/bin 2>/dev/null | tr "\n" " ")"
echo "boat cli: $(command -v boat || echo absent)"
[ -n "${BOAT_API_KEY:-}" ] && echo "BOAT_API_KEY is set" || echo "BOAT_API_KEY is unset"
echo "mcp clients: claude=$(command -v claude || echo absent) codex=$(command -v codex || echo absent)"
. /etc/os-release && echo "os: $PRETTY_NAME"' || { fail clean-check; return 1; }

  # b. T3 stands in for the T3 desktop app of the user.
  remote t3-install 300 "curl -fsSL https://t3.codes/install.sh | T3CODE_VERSION=$T3_VERSION sh && ~/.local/bin/t3 --version" ||
    { fail t3-install; return 1; }
  printf '{"linkedEnvironmentsEnabled": true}\n' > "$CR_TMP/settings.json"
  cr_put_text "$BOX" .t3/userdata/settings.json "$CR_TMP/settings.json" || { fail t3-settings; return 1; }
  remote t3-serve 30 'nohup ~/.local/bin/t3 serve --host 127.0.0.1 --port 3773 > ~/t3-serve.log 2>&1 &
echo started' || { fail t3-serve; return 1; }
  remote t3-wait 150 '
i=0
while [ "$i" -lt 120 ]; do
  code=$(curl -s -o /dev/null -w "%{http_code}" http://127.0.0.1:3773/ || true)
  case "$code" in 000|503) ;; *) echo "http=$code after ${i}s"; exit 0 ;; esac
  sleep 1; i=$((i + 1))
done
echo "no answer after ${i}s"; tail -n 20 ~/t3-serve.log; exit 1' || { fail t3-wait; return 1; }

  # c. Install kifune. The time to first success starts here.
  local clock=$SECONDS
  if [ "$MODE" = "binary" ]; then
    local up_t=$SECONDS
    cr_put_binary "$BOX" .local/bin/kifune "$BINARY" 2> "$CR_TMP/err" || { fail kifune-install "upload"; return 1; }
    TIMINGS="$TIMINGS upload=$((SECONDS - up_t))s"
    remote kifune-install 30 'chmod +x ~/.local/bin/kifune && command -v kifune && kifune --version' ||
      { fail kifune-install; return 1; }
  else
    remote kifune-install 300 "curl --proto '=https' --tlsv1.2 -LsSf $(cr_quote "$INSTALLER_URL") | sh && command -v kifune && kifune --version && ls -A ~/.cargo/bin" ||
      { fail kifune-install; return 1; }
    remote cargo-bin-check 30 'for f in $(ls -A ~/.cargo/bin); do case "$f" in kifune|kifune-update) ;; *) echo "unexpected $f"; exit 1 ;; esac; done; ! command -v cargo' ||
      { fail cargo-bin-check; return 1; }
  fi

  # d. init. The key reaches the sandbox only through the exec env.
  local key_env
  key_env="$(cr_key_env_file)"
  # Without a key in the env, init would take the boat CLI path and mint.
  jq -e '(.KIFUNE_BOAT_API_KEY | length) > 20' "$key_env" >/dev/null ||
    { rm -f "$key_env"; fail init "the key env file holds no key"; return 1; }
  local init_rc=0
  remote init 300 "kifune init --non-interactive --accept-risks --github-user $GITHUB_USER --allow-owner $REPO_OWNER --no-gh-signin" "$key_env" || init_rc=$?
  rm -f "$key_env"
  [ "$init_rc" -eq 0 ] || { fail init "exit $init_rc"; return 1; }
  grep -q 'stored the key from KIFUNE_BOAT_API_KEY\|holds the key from KIFUNE_BOAT_API_KEY' "$CR_TMP/out" ||
    { fail init "no line says that init stored the env key"; return 1; }
  if grep -q 'minted\|boat login' "$CR_TMP/out"; then fail init "init used the boat CLI"; return 1; fi
  sed -n 's/.*Key store: \([^.]*\)\..*/key store: \1/p' "$CR_TMP/out" >> "$RUN_LOG"

  # e. The rest runs with no key in the env: it must come from the store.
  remote doctor 120 'kifune doctor' || { fail doctor; return 1; }
  remote up 600 "kifune up --repo $TEST_REPO" || { fail up; return 1; }
  # A test hook: fail after `up` and before NESTED is set, so the cleanup
  # must find the nested sandbox through the state file and the boat list.
  if [ "${KIFUNE_CLEANROOM_FAIL_AFTER:-}" = "up" ]; then
    fail up "forced by KIFUNE_CLEANROOM_FAIL_AFTER"
    return 1
  fi
  NESTED="$(grep -E '^\{' "$CR_TMP/out" | tail -n 1 | jq -r '.sandboxId // empty' 2>/dev/null || true)"
  [[ "$NESTED" =~ ^bx_[A-Za-z0-9]+$ ]] || { fail up "no sandboxId in the JSON reply"; return 1; }
  cr_ledger_add "$NESTED"
  local ttfs=$((SECONDS - clock))
  printf 'nested %s\ntime to first success %ss\n' "$NESTED" "$ttfs" >> "$RUN_LOG"
  remote exec 120 "kifune exec $NESTED -- 'ls ~/work/$REPO_NAME'" || { fail exec; return 1; }
  grep -q 'README' "$CR_TMP/out" || { fail exec "no README in ~/work/$REPO_NAME"; return 1; }
  remote down 300 "kifune down $NESTED" || { fail down; return 1; }
  remote list 60 'kifune list --json' || { fail list; return 1; }
  if grep -q "$NESTED" "$CR_TMP/out"; then fail list "list still shows $NESTED"; return 1; fi
  local rows
  rows="$(jq 'length' "$CR_TMP/out" 2>/dev/null || echo "?")"
  if [ "$rows" != "0" ]; then
    printf 'list shows %s other rows (sandboxes with no install label)\n' "$rows" >> "$RUN_LOG"
    fail list "list is not empty: $rows rows"
    return 1
  fi
  # boat deletes asynchronously. A get that answers 404, or a deleting
  # state, counts as gone.
  if cr_api GET "/sandboxes/$NESTED" "" > "$CR_TMP/get.json"; then
    jq -r '.sandbox.state // .state' "$CR_TMP/get.json" | grep -q -E 'delet' ||
      { fail down "boat still lists $NESTED"; return 1; }
  fi
  cr_ledger_remove "$NESTED"
  NESTED=""
  printf 'timings%s\n' "$TIMINGS" >> "$RUN_LOG"
  TTFS="$ttfs"
}

if [ "$SWEEP" -eq 1 ]; then
  sweep
  exit $?
fi

passed=0
times=()
for n in $(seq 1 "$RUNS"); do
  cr_log "cleanroom: run $n of $RUNS ($MODE)"
  TTFS=""
  if run_once "$n"; then
    passed=$((passed + 1))
    times+=("$TTFS")
    echo "cleanroom: PASS ${TTFS}s"
  else
    echo "cleanroom: FAIL ${FAIL_STEP:-unknown}"
  fi
  cleanup_run
  cr_log "  log: $RUN_LOG"
done

median="n/a"
if [ "${#times[@]}" -gt 0 ]; then
  sorted=($(printf '%s\n' "${times[@]}" | sort -n))
  median="${sorted[$(( (${#sorted[@]} - 1) / 2 ))]}s"
fi
echo "cleanroom: $passed/$RUNS passed, median time-to-first-success $median"
[ "$passed" -eq "$RUNS" ]
