#!/data/data/com.termux/files/usr/bin/bash
# Consent-based Termux client for personal-device-manager.
# No remote shell commands are accepted; only the predefined command kinds are dispatched.

set -u
set -o pipefail

CONFIG_FILE="${PDM_CONFIG:-$HOME/.config/personal-device-manager/config}"
if [ ! -r "$CONFIG_FILE" ]; then
    echo "Missing readable config: $CONFIG_FILE" >&2
    exit 1
fi
# The config is owned by the phone user and contains the device credential.
# shellcheck disable=SC1090
. "$CONFIG_FILE"

: "${SERVER_URL:?SERVER_URL is required}"
: "${DEVICE_ID:?DEVICE_ID is required}"
: "${DEVICE_TOKEN:?DEVICE_TOKEN is required}"
ALLOW_LIST="${ALLOW_LIST:-location,battery,device_info,wifi,sensors,vibrate,tts}"
SENSITIVE_OPT_IN="${SENSITIVE_OPT_IN:-0}"
POLL_INTERVAL="${POLL_INTERVAL:-5}"
ARTIFACT_DIR="${ARTIFACT_DIR:-$HOME/pdm-artifacts}"
FILE_ROOT="${FILE_ROOT:-$HOME/pdm-files}"
SERVER_ALLOWED=""

for dependency in curl jq; do
    if ! command -v "$dependency" >/dev/null 2>&1; then
        echo "Missing dependency: $dependency (pkg install curl jq)" >&2
        exit 1
    fi
done
mkdir -p "$ARTIFACT_DIR" "$FILE_ROOT" "$(dirname "$CONFIG_FILE")"

json_or_string() {
    local value="$1"
    if printf '%s' "$value" | jq -e . >/dev/null 2>&1; then
        printf '%s' "$value"
    else
        printf '%s' "$value" | jq -Rs .
    fi
}

api_get() {
    curl -fsS --connect-timeout 10 --max-time 30 \
        -H "Authorization: Bearer $DEVICE_TOKEN" \
        "$SERVER_URL$1"
}

log_event() {
    local level="$1"
    local message="$2"
    local payload
    payload=$(jq -n --arg level "$level" --arg message "$message" \
        '{level:$level,message:$message}')
    curl -fsS --connect-timeout 5 --max-time 15 -o /dev/null \
        -X POST "$SERVER_URL/api/v1/logs" \
        -H "Authorization: Bearer $DEVICE_TOKEN" \
        -H 'Content-Type: application/json' \
        -d "$payload" >/dev/null 2>&1 || true
}

notify() {
    if command -v termux-notification >/dev/null 2>&1; then
        termux-notification --id pdm-active --ongoing \
            --title "Device Manager active" --content "$1" >/dev/null 2>&1 || true
    fi
}

clear_notification() {
    if command -v termux-notification-remove >/dev/null 2>&1; then
        termux-notification-remove --id pdm-active >/dev/null 2>&1 || true
    fi
}

approve_sensitive_action() {
    local kind="$1"
    local response approved
    if [ "$SENSITIVE_OPT_IN" = "1" ]; then
        return 0
    fi
    if ! command -v termux-dialog >/dev/null 2>&1; then
        echo "On-device approval is unavailable because termux-dialog is missing" >&2
        return 1
    fi
    # Current termux-dialog requires the hint via -i; positional text is rejected.
    response=$(termux-dialog confirm -i "Allow '$kind' on this phone?" \
        -t "Device Manager approval" 2>&1) || {
        echo "Approval dialog failed: $response" >&2
        return 1
    }
    printf 'Approval response: %s\n' "$response" >&2
    # Accept either the Android positive result code or Termux:API's explicit yes text.
    approved=$(printf '%s' "$response" | jq -r \
        'if (.code == -1) or (.text == "yes") then "yes" else "no" end' 2>/dev/null)
    [ "$approved" = "yes" ]
}

post_result() {
    local command_id="$1"
    local status="$2"
    local result="$3"
    local error_message="$4"
    local result_json payload
    result_json=$(json_or_string "$result")
    payload=$(jq -n --arg status "$status" --argjson result "$result_json" \
        --arg error "$error_message" \
        '{status:$status,result:$result,error:(if $error == "" then null else $error end)}')
    curl -fsS --connect-timeout 10 --max-time 30 -o /dev/null \
        -X POST "$SERVER_URL/api/v1/commands/$command_id/result" \
        -H "Authorization: Bearer $DEVICE_TOKEN" \
        -H 'Content-Type: application/json' \
        -d "$payload" >/dev/null
}

upload_artifact() {
    local file="$1"
    local command_id="$2"
    local mime_type="$3"
    local file_name
    file_name=$(basename "$file")
    curl -fsS --connect-timeout 10 --max-time 180 \
        -X POST "$SERVER_URL/api/v1/artifacts" \
        -H "Authorization: Bearer $DEVICE_TOKEN" \
        -H "X-Command-ID: $command_id" \
        -H "X-File-Name: $file_name" \
        -H "X-Mime-Type: $mime_type" \
        --data-binary "@$file"
}

require_termux_api() {
    if ! command -v "$1" >/dev/null 2>&1; then
        echo "Missing Termux:API command: $1" >&2
        return 1
    fi
}

payload_string() {
    local payload="$1"
    local key="$2"
    printf '%s' "$payload" | jq -r --arg key "$key" '.[$key] // empty' 2>/dev/null
}

dispatch_command() {
    local kind="$1"
    local payload="$2"
    local command_id="$3"
    local output file seconds provider sensor count pattern milliseconds limit relative target camera_id

    case "$kind" in
        location)
            require_termux_api termux-location || return 1
            provider=$(payload_string "$payload" provider)
            if [ -n "$provider" ]; then
                termux-location -p "$provider"
            else
                termux-location
            fi
            ;;
        battery)
            require_termux_api termux-battery-status || return 1
            termux-battery-status
            ;;
        device_info)
            output="{}"
            if command -v termux-telephony-deviceinfo >/dev/null 2>&1; then
                output=$(termux-telephony-deviceinfo 2>/dev/null || printf '{}')
            fi
            output=$(json_or_string "$output")
            if command -v getprop >/dev/null 2>&1; then
                jq -n --argjson telephony "$output" --arg properties "$(getprop 2>/dev/null)" \
                    '{telephony:$telephony,properties:$properties}'
            else
                printf '%s\n' "$output"
            fi
            ;;
        wifi)
            require_termux_api termux-wifi-connectioninfo || return 1
            if [ "$(payload_string "$payload" scan)" = "true" ]; then
                require_termux_api termux-wifi-scaninfo || return 1
                local connection scan
                connection=$(json_or_string "$(termux-wifi-connectioninfo)")
                scan=$(json_or_string "$(termux-wifi-scaninfo)")
                jq -n --argjson connection "$connection" --argjson scan "$scan" \
                    '{connection:$connection,scan:$scan}'
            else
                termux-wifi-connectioninfo
            fi
            ;;
        sensors)
            require_termux_api termux-sensor || return 1
            sensor=$(payload_string "$payload" sensor)
            count=$(payload_string "$payload" count)
            count=${count:-1}
            if [ -n "$sensor" ]; then
                termux-sensor -s "$sensor" -n "$count"
            else
                termux-sensor -l
            fi
            ;;
        vibrate)
            require_termux_api termux-vibrate || return 1
            pattern=$(payload_string "$payload" pattern)
            milliseconds=$(payload_string "$payload" milliseconds)
            if [ -n "$pattern" ]; then
                echo 'vibrate patterns are unsupported; use milliseconds instead' >&2
                return 1
            fi
            milliseconds=${milliseconds:-1000}
            termux-vibrate -d "$milliseconds"
            ;;
        tts)
            require_termux_api termux-tts-speak || return 1
            local text
            text=$(payload_string "$payload" text)
            # Deliberate pipe: command/result text is spoken by the device TTS engine.
            printf '%s' "$text" | termux-tts-speak || return 1
            printf '{"spoken":true}\n'
            ;;
        camera_photo)
            require_termux_api termux-camera-photo || return 1
            camera_id=$(payload_string "$payload" camera_id)
            camera_id=${camera_id:-0}
            file="$ARTIFACT_DIR/photo-$(date +%Y%m%d-%H%M%S).jpg"
            if [ "$camera_id" = "0" ]; then
                termux-camera-photo "$file" || return 1
            else
                termux-camera-photo -c "$camera_id" "$file" || return 1
            fi
            upload_artifact "$file" "$command_id" 'image/jpeg' || return 1
            ;;
        camera_video)
            # Current Termux:API documentation does not expose a camera-video command.
            # Fail closed instead of bypassing Android or installing an unofficial addon.
            echo 'camera_video is unsupported by the current Termux:API' >&2
            return 1
            ;;
        record_audio)
            require_termux_api termux-microphone-record || return 1
            seconds=$(payload_string "$payload" seconds)
            seconds=${seconds:-10}
            file="$ARTIFACT_DIR/audio-$(date +%Y%m%d-%H%M%S).m4a"
            local info recording elapsed
            termux-microphone-record -f "$file" -l "$seconds" -e aac >/dev/null || return 1
            # termux-microphone-record starts asynchronously; wait for the limit to finish.
            sleep 1
            info=$(termux-microphone-record -i 2>/dev/null || true)
            recording=$(printf '%s' "$info" | jq -r '.isRecording // false' 2>/dev/null)
            if [ "$recording" != "true" ]; then
                echo "Recorder did not report an active recording: $info" >&2
                return 1
            fi
            elapsed=1
            while [ "$recording" = "true" ] && [ "$elapsed" -lt "$((seconds + 15))" ]; do
                sleep 1
                elapsed=$((elapsed + 1))
                info=$(termux-microphone-record -i 2>/dev/null || true)
                recording=$(printf '%s' "$info" | jq -r '.isRecording // false' 2>/dev/null)
            done
            if [ "$recording" = "true" ]; then
                termux-microphone-record -q >/dev/null 2>&1 || true
                echo 'Recording did not stop within the expected time' >&2
                return 1
            fi
            sleep 1
            if [ ! -s "$file" ]; then
                echo 'Recording produced an empty file' >&2
                return 1
            fi
            upload_artifact "$file" "$command_id" 'audio/mp4' || return 1
            ;;
        call_log)
            require_termux_api termux-call-log || return 1
            limit=$(payload_string "$payload" limit)
            limit=${limit:-20}
            termux-call-log -l "$limit"
            ;;
        file_list)
            relative=$(payload_string "$payload" path)
            if [ -z "$relative" ]; then
                target="$FILE_ROOT"
            else
                case "$relative" in
                    /*|*..*|*\\*)
                        echo 'file_list path must stay inside FILE_ROOT' >&2
                        return 1
                        ;;
                esac
                target="$FILE_ROOT/$relative"
            fi
            if [ ! -d "$target" ]; then
                echo "Directory does not exist: $target" >&2
                return 1
            fi
            find "$target" -maxdepth 1 -type f -print | jq -R . | jq -s .
            ;;
        *)
            echo "Unsupported command kind: $kind" >&2
            return 1
            ;;
    esac
}

process_command() {
    local command_json="$1"
    local command_id kind payload sensitive result status
    command_id=$(printf '%s' "$command_json" | jq -r '.id')
    kind=$(printf '%s' "$command_json" | jq -r '.kind')
    payload=$(printf '%s' "$command_json" | jq -c '.payload // {}')

    case ",$ALLOW_LIST," in
        *",$kind,"*) ;;
        *)
            post_result "$command_id" denied '{"reason":"not allowed in phone config"}' \
                'Phone allowlist denied command' || true
            return
            ;;
    esac
    case ",$SERVER_ALLOWED," in
        *",$kind,"*) ;;
        *)
            post_result "$command_id" denied '{"reason":"not allowed by server policy"}' \
                'Server policy denied command' || true
            return
            ;;
    esac

    sensitive=0
    case "$kind" in
        camera_photo|camera_video|record_audio|call_log|file_list)
            sensitive=1
            ;;
    esac
    if [ "$sensitive" = "1" ]; then
        if ! approve_sensitive_action "$kind"; then
            post_result "$command_id" denied '{"reason":"on-device approval denied"}' \
                'User denied on-device approval' || true
            clear_notification
            return
        fi
        notify "Approved action running: $kind"
    fi

    result=$(dispatch_command "$kind" "$payload" "$command_id" 2>&1)
    status=$?
    clear_notification
    if [ "$status" -eq 0 ]; then
        post_result "$command_id" completed "$result" '' || true
    else
        post_result "$command_id" failed "$result" "Command exited with status $status" || true
    fi
}

cleanup() {
    clear_notification
    exit 0
}
trap cleanup TERM INT

if ! identity=$(api_get /api/v1/me); then
    echo 'Could not authenticate to the server; check SERVER_URL and DEVICE_TOKEN' >&2
    exit 1
fi
SERVER_ALLOWED=$(printf '%s' "$identity" | jq -r '.allowed_commands | join(",")')
log_event info 'Termux client started'
if [ "$SENSITIVE_OPT_IN" = "1" ]; then
    log_event info 'Sensitive-action opt-in enabled'
fi

while true; do
    if pending=$(api_get /api/v1/commands/pending); then
        while IFS= read -r command_json; do
            [ -n "$command_json" ] && process_command "$command_json"
        done < <(printf '%s' "$pending" | jq -c '.[]')
    else
        log_event warn 'Could not poll pending commands'
    fi
    [ "${PDM_ONCE:-0}" = "1" ] && break
    sleep "$POLL_INTERVAL"
done
clear_notification
