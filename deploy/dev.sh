#!/bin/sh
# Runs the server and rebuilds it whenever the source changes.
# A failed build leaves the last good version running.
trap 'kill "$server" 2>/dev/null; exit 0' TERM INT
server= seen=
while :; do
    now=$(find Cargo.toml Cargo.lock engine server -type f -printf '%T@ %s %p\n' | sort | cksum)
    if [ "$now" != "$seen" ]; then
        seen=$now
        if cargo build -q --locked -p server; then
            [ -z "$server" ] || { kill "$server"; wait "$server"; } 2>/dev/null
            cp "$CARGO_TARGET_DIR/debug/server" /tmp/server
            /tmp/server &
            server=$!
        else
            echo 'Build failed. Still running the last good version.'
        fi
    fi
    sleep 1 & wait $!
done
