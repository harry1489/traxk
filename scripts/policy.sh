#!/usr/bin/env bash
# Replace a device's server-side command allowlist.
# Usage: policy.sh DEVICE_ID location,battery,tts,camera_photo
set -euo pipefail

SERVER_URL="${SERVER_URL:-http://192.168.10.148:8080}"
: "${ADMIN_TOKEN:?Set ADMIN_TOKEN to the server admin token}"
if [ "$#" -ne 2 ]; then
    echo "Usage: $0 DEVICE_ID comma,separated,kinds" >&2
    exit 2
fi
DEVICE_ID="$1"
ALLOWED="$2"
PAYLOAD=$(jq -n --arg allowed "$ALLOWED" \
    '{allowed_commands:($allowed | split(",") | map(select(length > 0)))}')

curl -fsS -X PATCH "$SERVER_URL/api/v1/admin/devices/$DEVICE_ID" \
    -H "Authorization: Bearer $ADMIN_TOKEN" \
    -H 'Content-Type: application/json' \
    -d "$PAYLOAD" | jq .

echo "Also add the same kinds to ALLOW_LIST in the phone config; sensitive kinds still require approval."
