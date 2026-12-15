#!/bin/sh
# Local development Core: a private PostgreSQL (Unix socket only, no TCP) plus `jarvis-core`.
#   scripts/dev_core.sh start | stop | status
# State lives under ~/.jarvis/dev (database, keyring 0600). Not a production deployment.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
dev="$HOME/.jarvis/dev"; run="$HOME/.jarvis/run"
pgdata="$dev/pgdata"; pgsock="$dev/pg"; keys="$dev/keys"; sock="$run/core.sock"
export LC_ALL=C LANG=C
brew_prefix="$(brew --prefix 2>/dev/null || echo /opt/homebrew)"
export PATH="$brew_prefix/bin:$brew_prefix/opt/postgresql@17/bin:$HOME/.cargo/bin:$PATH"
case "${1:-status}" in
start)
  mkdir -p "$pgsock" "$run"; chmod 700 "$dev" "$run" 2>/dev/null || true
  [ -d "$pgdata" ] || initdb -D "$pgdata" -U jarvis --auth-local=trust --locale=C -E UTF8 >/dev/null
  pg_ctl -D "$pgdata" status >/dev/null 2>&1 || \
    pg_ctl -D "$pgdata" -o "-c listen_addresses= -c unix_socket_directories=$pgsock" -w -l "$dev/pg.log" start >/dev/null
  (cd "$root/core" && cargo build -q -p jarvis-core)
  bin="$root/core/target/debug/jarvis-core"
  [ -f "$keys" ] || "$bin" init-keys "$keys" >/dev/null
  rm -f "$sock"
  mkdir -p "$HOME/.jarvis/workspace"; chmod 700 "$HOME/.jarvis/workspace"
  extra="--workspace-root $HOME/.jarvis/workspace"
  # Optional NVIDIA NIM binding for development. JARVIS_DEV_NIM=1 is the owner's explicit
  # acknowledgement of the provider's retention notice; the key stays in a 0600 file.
  if [ "${JARVIS_DEV_NIM:-0}" = 1 ] && [ -f "$HOME/.jarvis/secrets/nim.key" ]; then
    extra="$extra --nim-key-file $HOME/.jarvis/secrets/nim.key --nim-model ${JARVIS_NIM_MODEL:-nvidia/nemotron-3.5-lightning-30b-a3b} --nim-accept-notice"
  fi
  # shellcheck disable=SC2086
  nohup "$bin" --socket "$sock" --pg-socket-dir "$pgsock" --pg-user jarvis --key-file "$keys" --owner-principal local-owner $extra >"$dev/core.log" 2>&1 &
  echo $! > "$dev/core.pid"
  for _ in $(seq 1 100); do [ -S "$sock" ] && break; sleep 0.1; done
  [ -S "$sock" ] && echo "core up: $sock (pid $(cat "$dev/core.pid"))" || { echo "core failed; see $dev/core.log"; exit 1; } ;;
stop)
  [ -f "$dev/core.pid" ] && kill "$(cat "$dev/core.pid")" 2>/dev/null || true
  rm -f "$dev/core.pid"
  pg_ctl -D "$pgdata" -m fast stop >/dev/null 2>&1 || true
  echo stopped ;;
status)
  [ -S "$sock" ] && echo "core socket present: $sock" || echo "core not running" ;;
esac
