#!/usr/bin/env bash
# The kifune demo session for asciinema. It types each line at a human pace,
# then runs it for real in this shell. Nothing in the output is staged:
# every command talks to boat.dev.
#
# record.sh runs it inside `asciinema rec` on a clean boat sandbox. It
# expects kifune on PATH and a finished `kifune init`.

set -u

PROMPT=$'\e[1;32mdev@sandbox\e[0m:\e[1;34m~\e[0m$ '
TIMEFORMAT='(took %1Rs)'
cd "$HOME" || exit 1

# Prints the prompt, then types LINE one character at a time.
type_line() {
  local line="$1" i
  printf '%s' "$PROMPT"
  for ((i = 0; i < ${#line}; i++)); do
    printf '%s' "${line:i:1}"
    sleep 0.035
  done
  sleep 0.5
  printf '\n'
}

# Types LINE, then runs it in this shell.
run() {
  type_line "$1"
  eval "$1"
}

clear
run 'kifune --version'
type_line '# 1. start a throwaway sandbox for one heavy job'
run 'time kifune up --repo octocat/Hello-World | tee up.json | jq .'
run 'id=$(jq -r .sandboxId up.json)'
type_line '# 2. run a command on the new sandbox'
run "kifune exec \$id -- 'ls ~/work/Hello-World'"
type_line '# 3. delete the sandbox, then check that none is left'
run 'kifune down $id'
run 'kifune list'
printf '%s' "$PROMPT"
sleep 3
printf '\n'
