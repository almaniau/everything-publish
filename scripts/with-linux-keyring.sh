#!/usr/bin/env bash
# Run a command inside a private D-Bus session with a throwaway gnome-keyring,
# so Secret Service tests work on headless Linux (CI, containers).
#
# The keyring is a PLAINTEXT test keyring in a temporary XDG_DATA_HOME. It never
# touches the user's real keyring and is deleted on exit. Test use only.
#
# Usage: scripts/with-linux-keyring.sh cargo test -p fanout-core --test keychain
set -euo pipefail
if [[ "${1:-}" != "--inner" ]]; then
  exec dbus-run-session -- "$0" --inner "$@"
fi
shift
XDG_DATA_HOME="$(mktemp -d)"
export XDG_DATA_HOME
trap 'rm -rf "$XDG_DATA_HOME"' EXIT
dir="$XDG_DATA_HOME/keyrings"
mkdir -p "$dir" && chmod 700 "$dir"
printf '[keyring]\ndisplay-name=login\nctime=0\nmtime=0\nlock-on-idle=false\nlock-after=false\n' > "$dir/login.keyring"
printf 'login' > "$dir/default"
chmod 600 "$dir"/*
gnome-keyring-daemon --start --components=secrets >/dev/null
"$@"
