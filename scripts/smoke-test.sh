#!/usr/bin/env bash
# End-to-end API smoke test using a temporary database and artifact directory.
set -euo pipefail

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
BIN="${1:-$ROOT/target/debug/personal-device-manager}"
PORT="${PDM_TEST_PORT:-18080}"
BASE="http://127.0.0.1:$PORT"
TMP=$(mktemp -d)
PID=""

cleanup() {
    if [ -n "$PID" ]; then
        kill "$PID" 2>/dev/null || true
        wait "$PID" 2>/dev/null || true
    fi
    rm -rf "$TMP"
}
trap cleanup EXIT

BIND_ADDR="127.0.0.1:$PORT" \
DATABASE_PATH="$TMP/device-manager.db" \
ARTIFACT_DIR="$TMP/artifacts" \
ENROLLMENT_KEY='test-enrollment-key' \
ADMIN_TOKEN='test-admin-token' \
RUST_LOG=error \
    "$BIN" >"$TMP/server.log" 2>&1 &
PID=$!

for _ in $(seq 1 50); do
    if curl -fsS "$BASE/api/v1/health" >/dev/null 2>&1; then
        break
    fi
    sleep 0.1
done
curl -fsS "$BASE/api/v1/health" | jq -e '.status == "ok"' >/dev/null

ENROLLMENT=$(curl -fsS -X POST "$BASE/api/v1/enroll" \
    -H 'X-Enrollment-Key: test-enrollment-key' \
    -H 'Content-Type: application/json' \
    -d '{"name":"Smoke Test Phone","allowed_commands":["tts"]}')
DEVICE_ID=$(jq -r '.device_id' <<<"$ENROLLMENT")
DEVICE_TOKEN=$(jq -r '.token' <<<"$ENROLLMENT")

curl -fsS -X PATCH "$BASE/api/v1/admin/devices/$DEVICE_ID" \
    -H 'Authorization: Bearer test-admin-token' \
    -H 'Content-Type: application/json' \
    -d '{"allowed_commands":["tts"]}' | jq -e '.allowed_commands == ["tts"]' >/dev/null

COMMAND=$(curl -fsS -X POST "$BASE/api/v1/admin/commands" \
    -H 'Authorization: Bearer test-admin-token' \
    -H 'Content-Type: application/json' \
    -d "$(jq -n --arg device_id "$DEVICE_ID" '{device_id:$device_id,kind:"tts",payload:{text:"smoke test"}}')")
COMMAND_ID=$(jq -r '.id' <<<"$COMMAND")

PENDING=$(curl -fsS "$BASE/api/v1/commands/pending" -H "Authorization: Bearer $DEVICE_TOKEN")
jq -e --arg id "$COMMAND_ID" 'map(select(.id == $id and .kind == "tts")) | length == 1' \
    <<<"$PENDING" >/dev/null

curl -fsS -X POST "$BASE/api/v1/commands/$COMMAND_ID/result" \
    -H "Authorization: Bearer $DEVICE_TOKEN" \
    -H 'Content-Type: application/json' \
    -d '{"status":"completed","result":{"spoken":true}}' \
    | jq -e '.status == "completed" and .result.spoken == true' >/dev/null

printf 'smoke-test-artifact\n' >"$TMP/test.txt"
ARTIFACT=$(curl -fsS -X POST "$BASE/api/v1/artifacts" \
    -H "Authorization: Bearer $DEVICE_TOKEN" \
    -H "X-Command-ID: $COMMAND_ID" \
    -H 'X-File-Name: test.txt' \
    -H 'X-Mime-Type: text/plain' \
    --data-binary "@$TMP/test.txt")
ARTIFACT_ID=$(jq -r '.id' <<<"$ARTIFACT")

curl -fsS "$BASE/api/v1/admin/artifacts/$ARTIFACT_ID/download" \
    -H 'Authorization: Bearer test-admin-token' -o "$TMP/downloaded.txt"
cmp "$TMP/test.txt" "$TMP/downloaded.txt"

curl -fsS "$BASE/api/v1/admin/logs?limit=100" -H 'Authorization: Bearer test-admin-token' \
    | jq -e 'length > 0' >/dev/null

echo 'Smoke test passed: enroll, policy, queue, poll, result, artifact upload/download, logs.'
