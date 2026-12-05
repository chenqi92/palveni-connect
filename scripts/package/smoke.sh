#!/usr/bin/env bash
# Runs a package's install, start, status and stop scripts the way DSM or
# fnOS would (their environment variables, a wizard's answers), in a scratch
# directory on this machine. Needs a package built for this machine's CPU.
#   scripts/package/smoke.sh <PalveniNode-….spk | palveninode_….fpk>
set -euo pipefail

package="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
work="$(mktemp -d)"
pid=""
cleanup() {
  if [ -n "$pid" ]; then kill "$pid" 2>/dev/null || true; fi
  rm -rf "$work"
}
trap cleanup EXIT
step() { echo "== $*"; }
free_port() { python3 -I -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1])'; }
wait_for() {
  for _ in $(seq 1 40); do
    if eval "$1"; then return 0; fi
    sleep 0.25
  done
  echo "timed out: $1" >&2
  return 1
}
mkdir -p "$work/pkg" "$work/target" "$work/var"

case "$package" in
  *.spk)
    tar -xf "$package" -C "$work/pkg"
    tar -xJf "$work/pkg/package.tgz" -C "$work/target"
    export SYNOPKG_PKGDEST="$work/target" SYNOPKG_PKGVAR="$work/var" \
      SYNOPKG_TEMP_LOGFILE="$work/message" SYNOPKG_PKG_STATUS=INSTALL
    export wizard_name="冒烟测试" wizard_control_url="http://127.0.0.1:9" wizard_server_key="" \
      wizard_enroll_key="" wizard_lock_keys="" wizard_password="smoke test password"
    step "postinst (wizard answers)"
    sh "$work/pkg/scripts/postinst"
    grep -q 'name = "冒烟测试"' "$work/var/node.toml"
    grep -q 'listen = \["lan:7272"\]' "$work/var/node.toml"
    grep -q '"passwordHash": "\$argon2' "$work/var/data/web-auth.json"
    ! grep -q 'smoke test password' "$work/var/data/web-auth.json"
    # Another port than 7272, not to collide with anything on this machine.
    port="$(free_port)"
    sed -i "s/lan:7272/127.0.0.1:$port/" "$work/var/node.toml"
    step "start"
    sh "$work/pkg/scripts/start-stop-status" start
    pid="$(cat "$work/var/palveni-node.pid")"
    sh "$work/pkg/scripts/start-stop-status" status
    wait_for "curl -fsS -o /dev/null http://127.0.0.1:$port/"
    session="$(curl -fsS "http://127.0.0.1:$port/v1/session")"
    echo "$session" | grep -q '"setupRequired":false'
    test "$(curl -s -o /dev/null -w '%{http_code}' "http://127.0.0.1:$port/v1/status")" = 401
    step "control socket"
    curl -fsS --unix-socket "$work/var/data/run/node.sock" http://localhost/v1/status | grep -q '"running":false'
    step "stop"
    sh "$work/pkg/scripts/start-stop-status" stop
    pid=""
    if sh "$work/pkg/scripts/start-stop-status" status; then echo "still running" >&2; exit 1; fi
    step "uninstall, keeping the data"
    SYNOPKG_PKG_STATUS=UNINSTALL wizard_delete_data=false sh "$work/pkg/scripts/postuninst"
    test -f "$work/var/node.toml"
    SYNOPKG_PKG_STATUS=UNINSTALL wizard_delete_data=true sh "$work/pkg/scripts/postuninst"
    test ! -e "$work/var/node.toml"
    ;;
  *.fpk)
    tar -xzf "$package" -C "$work/pkg"
    tar -xzf "$work/pkg/app.tgz" -C "$work/target"
    export TRIM_APPDEST="$work/target" TRIM_PKGVAR="$work/var" TRIM_TEMP_LOGFILE="$work/message" \
      TRIM_APP_STATUS=INSTALL
    export wizard_name="冒烟测试" wizard_control_url="http://127.0.0.1:9" wizard_server_key="" \
      wizard_enroll_key="" wizard_lock_keys=""
    step "install_callback (wizard answers)"
    bash "$work/pkg/cmd/install_callback"
    grep -q 'enabled = false' "$work/var/node.toml"
    step "start"
    bash "$work/pkg/cmd/main" start
    pid="$(cat "$work/var/palveni-node.pid")"
    bash "$work/pkg/cmd/main" status
    socket="$work/target/app.sock"
    test -S "$socket"
    step "gateway: administrators only"
    admin="$(curl -s -o /dev/null -w '%{http_code}' --unix-socket "$socket" \
      -H 'X-Trim-Isadmin: true' http://nas.local/app/palveninode/v1/status)"
    test "$admin" = 200
    other="$(curl -s -o /dev/null -w '%{http_code}' --unix-socket "$socket" \
      -H 'X-Trim-Isadmin: false' http://nas.local/app/palveninode/v1/status)"
    test "$other" = 403
    page="$(curl -s -o /dev/null -w '%{http_code}' --unix-socket "$socket" \
      -H 'X-Trim-Isadmin: true' http://nas.local/app/palveninode/)"
    test "$page" = 200
    step "stop"
    bash "$work/pkg/cmd/main" stop
    pid=""
    if bash "$work/pkg/cmd/main" status; then echo "still running" >&2; exit 1; fi
    test ! -e "$socket"
    step "uninstall, deleting the data"
    wizard_delete_data=true bash "$work/pkg/cmd/uninstall_callback"
    test ! -e "$work/var/node.toml"
    ;;
  *) echo "give an .spk or an .fpk" >&2; exit 1 ;;
esac
echo "smoke test passed: $(basename "$package")"
