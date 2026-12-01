# shellcheck shell=bash
# Shared helpers for scripts/cleanroom.sh and scripts/cleanroom/build-linux.sh.
#
# Every call to boat goes through the HTTP API with the clean-room test key.
# The boat CLI has no flag for the exec env field, and the key must reach the
# sandbox only through that field. The key never appears in a command line:
# curl reads the Authorization header from a mode-600 file in a private
# temp dir, and the JSON bodies go through files too.

CR_API_BASE="${KIFUNE_CLEANROOM_API_BASE:-https://boat.dev/api/v1}"
CR_ENVIRONMENT="${KIFUNE_CLEANROOM_ENVIRONMENT:-kifune}"
CR_TMP=""
CR_KEY=""

# Prints a timestamped progress line on stderr.
cr_log() {
  printf '[%s] %s\n' "$(date -u +%H:%M:%S)" "$*" >&2
}

# The default key file: %LOCALAPPDATA%\kifune-cleanroom\boat-key on Windows,
# $XDG_STATE_HOME/kifune-cleanroom/boat-key elsewhere.
cr_default_key_file() {
  if [ -n "${LOCALAPPDATA:-}" ]; then
    printf '%s/kifune-cleanroom/boat-key' "$LOCALAPPDATA"
  else
    printf '%s/kifune-cleanroom/boat-key' "${XDG_STATE_HOME:-$HOME/.local/state}"
  fi
}

# Checks the host tools, reads the key and writes the header file.
cr_init() {
  local tool
  for tool in curl jq base64 sha256sum; do
    command -v "$tool" >/dev/null 2>&1 || { echo "cleanroom: $tool is not on PATH" >&2; return 2; }
  done
  local key_file="${KIFUNE_CLEANROOM_KEY_FILE:-$(cr_default_key_file)}"
  if [ ! -r "$key_file" ]; then
    echo "cleanroom: no key file at $key_file. Set KIFUNE_CLEANROOM_KEY_FILE" >&2
    return 2
  fi
  CR_KEY="$(tr -d ' \r\n' < "$key_file")"
  if [ -z "$CR_KEY" ]; then
    echo "cleanroom: the key file $key_file is empty" >&2
    return 2
  fi
  CR_TMP="$(mktemp -d "${TMPDIR:-/tmp}/kifune-cleanroom.XXXXXX")"
  chmod 700 "$CR_TMP"
  (umask 077; printf 'Authorization: Bearer %s\n' "$CR_KEY" > "$CR_TMP/auth.h")
}

# The ledger lists each sandbox id that a clean-room script created and has
# not deleted yet. It lives outside the temp dir, so a crash leaves it for
# `scripts/cleanroom.sh --sweep`. Cleanup deletes ids from the ledger only,
# never by label, because the user's own kifune sandboxes carry the same
# labels in the same environment.
cr_ledger_file() {
  printf '%s' "${KIFUNE_CLEANROOM_LEDGER:-$(dirname "$(cr_default_key_file)")/ledger}"
}

cr_ledger_add() {
  local f
  f="$(cr_ledger_file)"
  mkdir -p "$(dirname "$f")"
  printf '%s\n' "$1" >> "$f"
}

cr_ledger_remove() {
  local f
  f="$(cr_ledger_file)"
  [ -f "$f" ] || return 0
  grep -v -x -F -e "$1" "$f" > "$f.new" || true
  mv "$f.new" "$f"
}

# Replaces the test key and any boat key shape with a marker. Every remote
# output passes through it before it reaches a terminal or a log.
cr_redact() {
  if [ -n "$CR_KEY" ]; then
    CR_REDACT_KEY="$CR_KEY" awk '{ k = ENVIRON["CR_REDACT_KEY"]; while ((i = index($0, k)) > 0) $0 = substr($0, 1, i - 1) "<redacted>" substr($0, i + length(k)); print }' |
      sed -E 's/boat_[A-Za-z0-9_-]{20,}/<redacted>/g'
  else
    sed -E 's/boat_[A-Za-z0-9_-]{20,}/<redacted>/g'
  fi
}

# Writes the exec env JSON that carries the key, under umask 077, and prints
# its path. jq reads the key from the key file, so it is never an argument.
cr_key_env_file() {
  local key_file="${KIFUNE_CLEANROOM_KEY_FILE:-$(cr_default_key_file)}"
  (umask 077; jq -n --rawfile k "$key_file" '{KIFUNE_BOAT_API_KEY: ($k | gsub("\\s"; ""))}' > "$CR_TMP/key-env.json")
  printf '%s' "$CR_TMP/key-env.json"
}

# Removes the temp dir. The caller runs it from its EXIT trap.
cr_cleanup_tmp() {
  if [ -n "$CR_TMP" ] && [ -d "$CR_TMP" ]; then
    rm -rf "$CR_TMP"
  fi
}

# cr_api METHOD PATH [BODY_FILE] [EXTRA_HEADER...]
# Prints the reply body. Returns 0 on 2xx, 1 otherwise. The HTTP status goes
# to $CR_TMP/status.
cr_api() {
  local method="$1" path="$2" body="${3:-}"
  shift 3 2>/dev/null || shift $#
  local args=(-sS -o "$CR_TMP/reply" -w '%{http_code}' -X "$method"
    -H "@$CR_TMP/auth.h" -H 'Accept: application/json'
    -H 'User-Agent: kifune-cleanroom' --max-time 660)
  if [ -n "$body" ]; then
    args+=(-H 'Content-Type: application/json' --data-binary "@$body")
  fi
  local h
  for h in "$@"; do args+=(-H "$h"); done
  local code
  code="$(curl "${args[@]}" "$CR_API_BASE$path")" || code="000"
  printf '%s' "$code" > "$CR_TMP/status"
  cat "$CR_TMP/reply" 2>/dev/null || true
  case "$code" in 2??) return 0 ;; *) return 1 ;; esac
}

# cr_create TYPE TTL_SECONDS LABEL_KEY  -> prints the sandbox id.
cr_create() {
  local type="$1" ttl="$2" label="$3"
  jq -n --arg t "$type" --argjson ttl "$ttl" --arg l "$label" --arg e "$CR_ENVIRONMENT" \
    '{type: $t, ttlSeconds: $ttl, labels: {($l): "1"}, environment: $e}' > "$CR_TMP/create.json"
  local idem reply
  idem="kifune-cleanroom-$(date +%s)-$$-$RANDOM"
  reply="$(cr_api POST /sandboxes "$CR_TMP/create.json" "Idempotency-Key: $idem")" || {
    echo "cleanroom: create failed, HTTP $(cat "$CR_TMP/status"): $reply" >&2
    return 1
  }
  printf '%s' "$reply" | jq -er '.sandbox.id // .id'
}

# cr_wait_ready ID [TIMEOUT_S]
cr_wait_ready() {
  local id="$1" limit="${2:-300}" start state reply
  start=$SECONDS
  while [ $((SECONDS - start)) -lt "$limit" ]; do
    reply="$(cr_api GET "/sandboxes/$id" "")" || true
    state="$(printf '%s' "$reply" | jq -r '.sandbox.state // .state // empty' 2>/dev/null || true)"
    case "$state" in
      idle|running|ready) return 0 ;;
      error|failed|deleted|stopped) echo "cleanroom: sandbox $id is $state" >&2; return 1 ;;
    esac
    sleep 2
  done
  echo "cleanroom: sandbox $id not ready after ${limit}s (state ${state:-unknown})" >&2
  return 1
}

# cr_delete ID. A 404 counts as gone.
cr_delete() {
  local id="$1"
  if cr_api DELETE "/sandboxes/$id" "" "X-Ascii-Confirm-Delete: $id" >/dev/null; then
    return 0
  fi
  [ "$(cat "$CR_TMP/status")" = "404" ]
}

# cr_list_label KEY -> prints the id of each sandbox with label KEY=1, one
# per line.
cr_list_label() {
  local label="$1" reply
  reply="$(cr_api GET "/sandboxes?label=$label%3D1&limit=100" "")" || {
    echo "cleanroom: list failed, HTTP $(cat "$CR_TMP/status")" >&2
    return 1
  }
  printf '%s' "$reply" | jq -r '.sandboxes[]?.id'
}

# cr_list_unowned KEY -> prints the id of each sandbox with label KEY=1 and no
# kifune-install label, one per line. An older kifune made such a sandbox,
# and kifune list on every install shows it.
cr_list_unowned() {
  local label="$1" reply
  reply="$(cr_api GET "/sandboxes?label=$label%3D1&limit=100" "")" || {
    echo "cleanroom: list failed, HTTP $(cat "$CR_TMP/status")" >&2
    return 1
  }
  printf '%s' "$reply" | jq -r '.sandboxes[]? | select((.labels // {}) | has("kifune-install") | not) | .id'
}

# cr_exec ID TIMEOUT_S COMMAND [ENV_JSON_FILE]
# Runs COMMAND in a POSIX shell on the sandbox. Prints its stdout, copies its
# stderr to our stderr, and returns its exit code (124 on a timeout, 125 on
# an API failure). ENV_JSON_FILE holds a JSON object for the exec env field.
cr_exec() {
  local id="$1" timeout="$2" cmd="$3" env_file="${4:-}"
  if [ -n "$env_file" ]; then
    jq -n --arg c "$cmd" --argjson t "$timeout" --slurpfile e "$env_file" \
      '{command: $c, detached: false, timeoutSeconds: $t, env: $e[0]}' > "$CR_TMP/exec.json"
  else
    jq -n --arg c "$cmd" --argjson t "$timeout" \
      '{command: $c, detached: false, timeoutSeconds: $t}' > "$CR_TMP/exec.json"
  fi
  if ! cr_api POST "/sandboxes/$id/commands" "$CR_TMP/exec.json" > "$CR_TMP/exec-reply.json"; then
    echo "cleanroom: exec API call failed, HTTP $(cat "$CR_TMP/status"): $(head -c 400 "$CR_TMP/exec-reply.json" | cr_redact)" >&2
    rm -f "$CR_TMP/exec.json"
    return 125
  fi
  rm -f "$CR_TMP/exec.json"
  jq -j '.stdout // ""' "$CR_TMP/exec-reply.json" | cr_redact
  jq -j '.stderr // ""' "$CR_TMP/exec-reply.json" | cr_redact >&2
  if [ "$(jq -r '.stdoutTruncated // false' "$CR_TMP/exec-reply.json")" = "true" ]; then
    echo "cleanroom: warning: boat truncated the stdout of this exec" >&2
  fi
  if [ "$(jq -r '.timedOut // false' "$CR_TMP/exec-reply.json")" = "true" ]; then
    return 124
  fi
  return "$(jq -r '.exitCode // 125' "$CR_TMP/exec-reply.json")"
}

# cr_put_text ID REMOTE_PATH LOCAL_FILE. REMOTE_PATH is relative to the
# sandbox home. The file content must be UTF-8 text.
cr_put_text() {
  local id="$1" remote="$2" local_file="$3"
  jq -n --arg p "$remote" --rawfile c "$local_file" \
    '{path: $p, content: $c, encoding: "utf8"}' > "$CR_TMP/put.json"
  local ok=0
  cr_api PUT "/sandboxes/$id/files" "$CR_TMP/put.json" >/dev/null || ok=1
  rm -f "$CR_TMP/put.json"
  if [ "$ok" -ne 0 ]; then
    echo "cleanroom: file upload of $remote failed, HTTP $(cat "$CR_TMP/status")" >&2
  fi
  return "$ok"
}

# cr_put_binary ID REMOTE_PATH LOCAL_FILE
# Sends LOCAL_FILE as base64 text in chunks of CR_CHUNK bytes, joins and
# decodes it on the sandbox, and checks the SHA-256.
CR_CHUNK=$((3 * 1024 * 1024))
cr_put_binary() {
  local id="$1" remote="$2" local_file="$3"
  local want b64 n i part
  want="$(sha256sum "$local_file" | cut -d' ' -f1)"
  b64="$CR_TMP/upload.b64"
  base64 -w0 "$local_file" > "$b64"
  split -b "$CR_CHUNK" -d -a 3 "$b64" "$CR_TMP/upload.part."
  n=0
  cr_exec "$id" 30 'rm -rf ~/.cleanroom-upload && mkdir -p ~/.cleanroom-upload' >/dev/null || return 1
  for part in "$CR_TMP"/upload.part.*; do
    i="$(printf '%03d' "$n")"
    cr_put_text "$id" ".cleanroom-upload/part.$i" "$part" || return 1
    n=$((n + 1))
  done
  rm -f "$b64" "$CR_TMP"/upload.part.*
  local q_remote
  q_remote="$(cr_quote "$remote")"
  local got
  got="$(cr_exec "$id" 60 "set -e; cd ~; d=\$(dirname $q_remote); mkdir -p \"\$d\"; cat ~/.cleanroom-upload/part.* | base64 -d > $q_remote; rm -rf ~/.cleanroom-upload; sha256sum $q_remote | cut -d' ' -f1")" || return 1
  if [ "$got" != "$want" ]; then
    echo "cleanroom: upload of $remote has SHA-256 $got, want $want" >&2
    return 1
  fi
}

# cr_pull_binary ID REMOTE_PATH LOCAL_FILE
# Reads REMOTE_PATH as base64 in chunks through exec stdout, decodes it on
# the host, and checks the SHA-256.
cr_pull_binary() {
  local id="$1" remote="$2" local_file="$3"
  local q_remote want total off chunk
  q_remote="$(cr_quote "$remote")"
  want="$(cr_exec "$id" 60 "cd ~ && sha256sum $q_remote | cut -d' ' -f1")" || return 1
  cr_exec "$id" 60 "cd ~ && base64 -w0 $q_remote > ~/.cleanroom-pull.b64" >/dev/null || return 1
  total="$(cr_exec "$id" 30 'stat -c %s ~/.cleanroom-pull.b64')" || return 1
  chunk=$((2 * 1024 * 1024))
  : > "$CR_TMP/pull.b64"
  off=0
  while [ "$off" -lt "$total" ]; do
    cr_exec "$id" 60 "tail -c +$((off + 1)) ~/.cleanroom-pull.b64 | head -c $chunk" >> "$CR_TMP/pull.b64" || return 1
    off=$((off + chunk))
  done
  cr_exec "$id" 30 'rm -f ~/.cleanroom-pull.b64' >/dev/null || true
  base64 -d "$CR_TMP/pull.b64" > "$local_file"
  rm -f "$CR_TMP/pull.b64"
  local got
  got="$(sha256sum "$local_file" | cut -d' ' -f1)"
  if [ "$got" != "$want" ]; then
    echo "cleanroom: pulled $remote has SHA-256 $got, want $want" >&2
    return 1
  fi
}

# Quotes one word for a POSIX shell: wraps it in single quotes and escapes
# each single quote inside.
cr_quote() {
  local s="$1"
  printf "'%s'" "${s//\'/\'\\\'\'}"
}
