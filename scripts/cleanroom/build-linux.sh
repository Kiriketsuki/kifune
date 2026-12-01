#!/usr/bin/env bash
# Builds a Linux x86_64 release binary of a git commit on a boat sandbox, and
# copies it back to this machine. The clean-room pre-flight uses it while the
# repo is private and no release installer exists.
#
# Usage: scripts/cleanroom/build-linux.sh [--ref <commit>] [--out <file>]
#
# The build reads `git archive <ref>`, not the working tree, so other edits
# in progress never reach the binary. <out>.meta records the commit and the
# SHA-256.

set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
# shellcheck source=scripts/cleanroom/lib.sh
. "$here/lib.sh"

ref="HEAD"
out="$repo/target/cleanroom/kifune-linux-x86_64"
build_type="${KIFUNE_CLEANROOM_BUILD_TYPE:-large}"
build_limit=2400

while [ $# -gt 0 ]; do
  case "$1" in
    --ref) ref="$2"; shift 2 ;;
    --out) out="$2"; shift 2 ;;
    -h|--help) sed -n '2,10p' "$0"; exit 0 ;;
    *) echo "build-linux: unknown argument $1" >&2; exit 2 ;;
  esac
done

cr_init
builder=""

cleanup() {
  local rc=$?
  if [ -n "$builder" ]; then
    if cr_delete "$builder"; then
      cr_ledger_remove "$builder"
      cr_log "build-linux: deleted builder $builder"
    else
      echo "build-linux: could not delete builder $builder. Run: scripts/cleanroom.sh --sweep" >&2
    fi
  fi
  cr_cleanup_tmp
  exit "$rc"
}
trap cleanup EXIT
trap 'exit 130' INT TERM

sha="$(git -C "$repo" rev-parse --verify "$ref^{commit}")"
cr_log "build-linux: archive $sha"
git -C "$repo" archive --format=tar.gz -o "$CR_TMP/src.tgz" "$sha"

t0=$SECONDS
builder="$(cr_create "$build_type" 3600 kifune-cleanroom)"
cr_ledger_add "$builder"
cr_log "build-linux: builder $builder ($build_type)"
cr_wait_ready "$builder"

cr_put_binary "$builder" cleanroom-build/src.tgz "$CR_TMP/src.tgz"
rm -f "$CR_TMP/src.tgz"

# The build runs detached, because one exec stops after 600 s. The exit
# code goes to build.rc after cargo ends.
cr_exec "$builder" 60 'set -e; cd ~/cleanroom-build; mkdir -p src; tar -xzf src.tgz -C src;
nohup sh -c "cd src && /usr/local/cargo/bin/cargo build --release --locked > ../build.log 2>&1; echo \$? > ../build.rc" > /dev/null 2>&1 &
echo started' >/dev/null

cr_log "build-linux: cargo build --release started"
start=$SECONDS
rc=""
while [ $((SECONDS - start)) -lt "$build_limit" ]; do
  sleep 20
  rc="$(cr_exec "$builder" 30 'cat ~/cleanroom-build/build.rc 2>/dev/null || true' 2>/dev/null || true)"
  rc="$(printf '%s' "$rc" | tr -d '[:space:]')"
  [ -n "$rc" ] && break
done
if [ -z "$rc" ]; then
  echo "build-linux: the build did not end in ${build_limit}s" >&2
  exit 1
fi
if [ "$rc" != "0" ]; then
  echo "build-linux: cargo exited $rc. Last log lines:" >&2
  cr_exec "$builder" 30 'tail -n 40 ~/cleanroom-build/build.log' >&2 || true
  exit 1
fi
cr_log "build-linux: build done in $((SECONDS - start))s"

mkdir -p "$(dirname "$out")"
cr_pull_binary "$builder" cleanroom-build/src/target/release/kifune "$out"
chmod +x "$out"
bin_sha="$(sha256sum "$out" | cut -d' ' -f1)"
printf 'commit %s\nsha256 %s\nbuilt %s\n' "$sha" "$bin_sha" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" > "$out.meta"
cr_log "build-linux: wrote $out ($(wc -c < "$out") bytes, total $((SECONDS - t0))s)"
echo "$out"
