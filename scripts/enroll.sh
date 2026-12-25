#!/usr/bin/env bash
# Enroll one phone. The enrollment key is required and the device token is shown once.
set -euo pipefail

SERVER_URL="${1:-http://192.168.10.148:8080}"
DEVICE_NAME="${2:-Nothing Phone (2a)}"
ALLOWED_COMMANDS="${3:-location,battery,device_info,wifi,sensors,vibrate,tts}"
: "${ENROLLMENT_KEY:?Set ENROLLMENT_KEY to the server enrollment key}"

PAYLOAD=$(jq -n --arg name "$DEVICE_NAME" --arg allowed "$ALLOWED_COMMANDS" \
    '{name:$name,allowed_commands:($allowed | split(",") | map(select(length > 0)))}')

curl -fsS -X POST "$SERVER_URL/api/v1/enroll" \
    -H "X-Enrollment-Key: $ENROLLMENT_KEY" \
    -H 'Content-Type: application/json' \
    -d "$PAYLOAD" | jq .

cat <<'EOF'
Put DEVICE_ID and token from the JSON above into the phone config:
  ~/.config/personal-device-manager/config
Keep that config mode 600. The token cannot be recovered later.
EOF
