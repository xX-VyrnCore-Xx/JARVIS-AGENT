#!/bin/sh
# Local development Core: a private PostgreSQL (Unix socket only, no TCP) plus `jarvis-core`.
#   scripts/dev_core.sh start | stop | status
# State lives under ~/.jarvis/dev (database, keyring 0600). Not a production deployment.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
dev="$HOME/.jarvis/dev"; run="$HOME/.jarvis/run"
pgdata="$dev/pgdata"; pgsock="$dev/pg"; keys="$dev/keys"; sock="$run/core.sock"
export LC_ALL=C LANG=C
export PATH="/opt/homebrew/bin:/opt/homebrew/opt/postgresql@17/bin:$HOME/.cargo/bin:$PATH"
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
  nohup "$bin" --socket "$sock" --pg-socket-dir "$pgsock" --pg-user jarvis --key-file "$keys" >"$dev/core.log" 2>&1 &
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
