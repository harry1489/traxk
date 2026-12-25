#!/usr/bin/env bash
# Queue one predefined command for an enrolled phone.
# Usage: command.sh DEVICE_ID KIND [PAYLOAD_JSON]
# Example: command.sh "$DEVICE_ID" tts '{"text":"Battery is low"}'
set -euo pipefail

SERVER_URL="${SERVER_URL:-http://192.168.10.148:8080}"
: "${ADMIN_TOKEN:?Set ADMIN_TOKEN to the server admin token}"

if [ "$#" -lt 2 ] || [ "$#" -gt 3 ]; then
    echo "Usage: $0 DEVICE_ID KIND [PAYLOAD_JSON]" >&2
    exit 2
fi
DEVICE_ID="$1"
KIND="$2"
PAYLOAD="${3:-{}}"
jq -e . >/dev/null <<<"$PAYLOAD"

PAYLOAD=$(jq -n --arg device_id "$DEVICE_ID" --arg kind "$KIND" \
    --argjson payload "$PAYLOAD" \
    '{device_id:$device_id,kind:$kind,payload:$payload}')

curl -fsS -X POST "$SERVER_URL/api/v1/admin/commands" \
    -H "Authorization: Bearer $ADMIN_TOKEN" \
    -H 'Content-Type: application/json' \
    -d "$PAYLOAD" | jq .
