#!/data/data/com.termux/files/usr/bin/bash
# Simple Termux service wrapper; Termux does not provide systemd.
set -u

PIDFILE="$HOME/.local/var/run/pdm-client.pid"
LOGFILE="$HOME/pdm-client.log"
CLIENT="${PDM_CLIENT:-$PREFIX/bin/pdm-client}"
SUPERVISOR="${PDM_SUPERVISOR:-$PREFIX/bin/pdm-supervisor}"
mkdir -p "$(dirname "$PIDFILE")"

is_running() {
    [ -r "$PIDFILE" ] && kill -0 "$(cat "$PIDFILE")" 2>/dev/null
}

case "${1:-}" in
    start)
        if is_running; then
            echo "pdm-client already running (PID $(cat "$PIDFILE"))"
            exit 0
        fi
        if [ -x "$SUPERVISOR" ]; then
            nohup "$SUPERVISOR" >>"$LOGFILE" 2>&1 &
        else
            nohup "$CLIENT" >>"$LOGFILE" 2>&1 &
        fi
        echo $! >"$PIDFILE"
        echo "Started pdm-client supervisor (PID $(cat "$PIDFILE")); log: $LOGFILE"
        ;;
    stop)
        if is_running; then
            kill "$(cat "$PIDFILE")"
            echo "Stopped pdm-client"
        else
            echo "pdm-client is not running"
        fi
        rm -f "$PIDFILE"
        ;;
    restart)
        "$0" stop
        "$0" start
        ;;
    status)
        if is_running; then
            echo "pdm-client supervisor running (PID $(cat "$PIDFILE"))"
        else
            echo "pdm-client not running"
            exit 1
        fi
        ;;
    logs)
        tail -100 "$LOGFILE"
        ;;
    *)
        echo "Usage: $0 {start|stop|restart|status|logs}" >&2
        exit 2
        ;;
esac
