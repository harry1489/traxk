#!/data/data/com.termux/files/usr/bin/bash
# Keep the device-management client running and restart it if it exits.
set -u

CLIENT="${PDM_CLIENT:-$PREFIX/bin/pdm-client}"
LOGFILE="${PDM_LOGFILE:-$HOME/pdm-client.log}"
child=""

shutdown() {
    if [ -n "$child" ]; then
        kill "$child" 2>/dev/null || true
    fi
    exit 0
}
trap shutdown TERM INT

while true; do
    "$CLIENT" >>"$LOGFILE" 2>&1 &
    child=$!
    wait "$child"
    status=$?
    child=""
    printf '%s pdm-client exited (status %s); restarting in 5 seconds\n' \
        "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$status" >>"$LOGFILE"
    sleep 5
done
