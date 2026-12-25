#!/data/data/com.termux/files/usr/bin/bash
# One-time explicit opt-in for sensitive device actions.
set -u

CONFIG_FILE="${PDM_CONFIG:-$HOME/.config/personal-device-manager/config}"
if [ ! -r "$CONFIG_FILE" ]; then
    echo "Missing readable config: $CONFIG_FILE" >&2
    exit 1
fi
if ! command -v jq >/dev/null 2>&1; then
    echo 'jq is required (pkg install jq)' >&2
    exit 1
fi

set_opt_in() {
    local value="$1"
    if grep -q '^SENSITIVE_OPT_IN=' "$CONFIG_FILE"; then
        sed -i "s|^SENSITIVE_OPT_IN=.*|SENSITIVE_OPT_IN=\"$value\"|" "$CONFIG_FILE"
    else
        printf '\nSENSITIVE_OPT_IN="%s"\n' "$value" >>"$CONFIG_FILE"
    fi
    chmod 600 "$CONFIG_FILE"
}

case "${1:-}" in
    enable)
        if grep -q '^SENSITIVE_OPT_IN="1"$' "$CONFIG_FILE"; then
            echo 'Sensitive-action opt-in is already enabled.'
            exit 0
        fi
        if ! command -v termux-dialog >/dev/null 2>&1; then
            echo 'termux-dialog is required; install the matching Termux:API add-on.' >&2
            exit 1
        fi
        response=$(termux-dialog confirm \
            -i 'Allow camera, microphone, call log, and file listing without repeated prompts? Android permissions and active notifications still apply.' \
            -t 'Device Manager sensitive-action opt-in' 2>&1) || {
            echo "Opt-in dialog failed: $response" >&2
            exit 1
        }
        approved=$(printf '%s' "$response" | jq -r \
            'if (.code == -1) or (.text == "yes") then "yes" else "no" end' 2>/dev/null)
        if [ "$approved" != "yes" ]; then
            echo 'Opt-in denied; no changes were made.'
            exit 1
        fi
        set_opt_in 1
        echo 'Sensitive-action opt-in enabled. Restart pdm-client or pdm-service.'
        ;;
    disable)
        set_opt_in 0
        echo 'Sensitive actions will require approval again. Restart pdm-client or pdm-service.'
        ;;
    status)
        if grep -q '^SENSITIVE_OPT_IN="1"$' "$CONFIG_FILE"; then
            echo 'Sensitive-action opt-in: enabled'
        else
            echo 'Sensitive-action opt-in: disabled'
        fi
        ;;
    *)
        echo "Usage: $0 {enable|disable|status}" >&2
        exit 2
        ;;
esac
