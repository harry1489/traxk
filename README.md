# Personal Device Manager

A consent-based device-management project for one owner's Nothing Phone (4a), Termux, Termux:API, and a dedicated Debian 13 Proxmox LXC.

## What this project does

The Rust backend stores devices, queued commands, results, artifacts, and audit logs in SQLite. The Termux client polls for pending commands and executes only predefined actions through Termux:API. There is no remote shell and no silent background collection.

```text
Administrator
    │  authenticated admin API
    ▼
Rust API + SQLite on Proxmox LXC
    │  pending-command queue
    ▼
Termux client (polls; phone-side allowlist)
    │  visible approval for sensitive actions
    ▼
Termux:API / Android
    │  JSON result or authenticated artifact upload
    ▼
SQLite + artifact storage on the LXC
```

## Current deployment

- Project folder: `/home/harry/Projects/personal-device-manager`
- Proxmox host: `notahomelab2` (`192.168.10.147`)
- LXC: CTID `148`, hostname `device-manager`
- OS: Debian 13 (trixie), unprivileged container
- Static address: `192.168.10.148/24`
- Gateway: `192.168.10.1`
- Resources: 2 cores, 2048 MiB RAM, 512 MiB swap, 8 GiB root disk on `local-lvm`
- Initial API address: `http://192.168.10.148:8080`
- Public name: `https://gps.notahomelab.com` (Cloudflare Tunnel; forwarded HTTPS health check verified)
- Enrolled phone profile: `Nothing Phone (4a)`
- Device ID: `d563e7b0-303a-477d-bed3-315e4ca153f1`
- Previous Nothing Phone (2a) enrollment: disabled
- Ready-to-copy phone config: `/home/harry/Projects/personal-device-manager/termux/config` (mode `600`; contains the device token)
- Your existing SSH public key was installed for `root@192.168.10.148`.

## Supported phone actions

| Command kind | Termux:API implementation | Extra on-device approval | Notes |
|---|---|---|---|
| `location` | `termux-location` | Phone allowlist + Android location permission | Provider can be `gps`, `network`, or `passive`. |
| `battery` | `termux-battery-status` | Phone allowlist | Battery status and charging information. |
| `device_info` | `termux-telephony-deviceinfo`, `getprop` | Phone allowlist | Available fields depend on Android and Termux:API. |
| `wifi` | `termux-wifi-connectioninfo`, `termux-wifi-scaninfo` | Phone allowlist | Scan info is the last scan, not a new scan. |
| `sensors` | `termux-sensor` | Phone allowlist | Hardware support varies. |
| `vibrate` | `termux-vibrate` | Phone allowlist | Optional duration in milliseconds; patterns are unsupported. |
| `tts` | `termux-tts-speak` | Phone allowlist | Speaks the supplied text; output can also be piped into TTS. |
| `camera_photo` | `termux-camera-photo` | Confirmation dialog + Android camera permission | JPEG is uploaded to the authenticated artifact endpoint. |
| `camera_video` | Not available in current Termux:API | — | Returns an unsupported error; no permission bypass is used. |
| `record_audio` | `termux-microphone-record` | Confirmation dialog + Android microphone permission | Default 10 seconds; maximum 300 seconds; waits for completion before upload. |
| `call_log` | `termux-call-log` | Confirmation dialog + Android call-log permission | Android/OEM policy may deny or restrict access. |
| `file_list` | `find` inside `FILE_ROOT` | Confirmation dialog | Cannot traverse outside the dedicated file root. |

Phone-to-server file transfer is implemented by uploading a captured photo or recording as an authenticated artifact. The administrator can list and download artifacts. Arbitrary server-to-phone file push is not implemented.

## Security model

- Every phone request uses a per-device bearer token; only its SHA-256 hash is stored.
- Enrollment requires a separate `ENROLLMENT_KEY`; the device token is returned only once.
- Administration requires a separate `ADMIN_TOKEN`.
- The server and phone each have independent command allowlists. Sensitive kinds are excluded by default.
- Camera, microphone, call-log, and file-list actions require a visible `termux-dialog` confirmation by default. A one-time explicit `pdm-opt-in enable` can skip repeated dialogs; `pdm-opt-in disable` restores per-action approval.
- Active sensitive actions show an ongoing Android notification, including when the one-time opt-in is enabled.
- Commands are limited to a fixed enum. The API never executes a shell command supplied by a client.
- File names and relative paths are validated; artifacts are stored under random names.
- Uploads are limited to 100 MiB and artifact downloads require the admin token.
- This project does **not** request `MANAGE_EXTERNAL_STORAGE` or `PACKAGE_USAGE_STATS`; scoped app-private folders are sufficient for the implemented features.

## Server setup on Debian 13

```bash
sudo apt update
sudo apt install -y curl sqlite3 nginx
sudo useradd --system --home /var/lib/personal-device-manager --shell /usr/sbin/nologin pdm
sudo install -d -o pdm -g pdm /var/lib/personal-device-manager/artifacts
sudo install -d -o root -g root /etc/personal-device-manager
```

Build the release binary on a machine with Rust, then copy it to `/opt/personal-device-manager/personal-device-manager`, or build on the LXC with Rust installed. Create `/etc/personal-device-manager/env` from `.env.example` and replace both secrets:

```bash
ENROLLMENT_KEY=$(openssl rand -hex 32)
ADMIN_TOKEN=$(openssl rand -hex 32)
```

Install the systemd unit:

```bash
sudo install -m 644 deploy/personal-device-manager.service /etc/systemd/system/personal-device-manager.service
sudo systemctl daemon-reload
sudo systemctl enable --now personal-device-manager
sudo systemctl status personal-device-manager
curl http://127.0.0.1:8080/api/v1/health
```

The current deployment uses a Cloudflare Tunnel public hostname for `gps.notahomelab.com`, forwarding to `http://192.168.10.148:8080`; the phone uses `https://gps.notahomelab.com` as its `SERVER_URL`. The included nginx file is only an alternative reverse-proxy option. Do not expose the plain-HTTP API to untrusted networks.

## Phone setup in Termux

Install Termux and the **matching** Termux:API add-on from the same source (F-Droid or Google Play). Then run the included installer inside Termux:

```bash
pkg install -y termux-api curl jq
# Copy the project's termux directory to the phone, then:
bash termux/install.sh
```

Enroll the phone from a computer that can reach the API:

```bash
export ENROLLMENT_KEY='the-enrollment-key'
bash scripts/enroll.sh http://192.168.10.148:8080 'Nothing Phone (4a)'
```

Copy the returned `device_id` and `token` into:

```text
~/.config/personal-device-manager/config
```

Set that file to mode `600`. Start the client:

```bash
pdm-service start
pdm-service status
pdm-service logs
```

Grant Android permissions only when Termux:API displays the system prompt. For camera, microphone, call-log, or file-list commands, approve the additional in-app confirmation dialog. To approve once and skip repeated dialogs, run `pdm-opt-in enable` and confirm; use `pdm-opt-in disable` to restore per-action approval. Active notifications remain visible either way.

### Boot startup and persistence

Install the matching **Termux:Boot** add-on. The installer creates `~/.termux/boot/pdm-device-manager`, which starts `pdm-service` after Android boots. `pdm-service` now uses `pdm-supervisor` to restart the client if it exits.

For continuous background polling, also set **Android Settings → Apps → Termux → Battery → Unrestricted** (or allow background/unrestricted battery usage). Android can still kill apps despite these settings, so “never close” cannot be guaranteed. Without the one-time sensitive-action opt-in, run `pdm-client` in the foreground when approval dialogs are required; with the opt-in enabled, the supervised background client can run continuously.

## Administrator examples

List devices:

```bash
export ADMIN_TOKEN='the-admin-token'
export SERVER_URL='http://192.168.10.148:8080'
curl -fsS "$SERVER_URL/api/v1/admin/devices" \
  -H "Authorization: Bearer $ADMIN_TOKEN" | jq .
```

Enable a sensitive command in the server policy (the phone config must also allow it):

```bash
bash scripts/policy.sh DEVICE_ID 'location,battery,tts,camera_photo,record_audio,call_log,file_list'
```

Queue commands:

```bash
bash scripts/command.sh DEVICE_ID location '{"provider":"gps"}'
bash scripts/command.sh DEVICE_ID battery
bash scripts/command.sh DEVICE_ID tts '{"text":"Device check complete"}'
bash scripts/command.sh DEVICE_ID camera_photo '{"camera_id":0}'
bash scripts/command.sh DEVICE_ID record_audio '{"seconds":10}'
bash scripts/command.sh DEVICE_ID call_log '{"limit":20}'
bash scripts/command.sh DEVICE_ID file_list '{"path":""}'
```

Inspect queued commands and logs:

```bash
curl -fsS "$SERVER_URL/api/v1/admin/commands" -H "Authorization: Bearer $ADMIN_TOKEN" | jq .
curl -fsS "$SERVER_URL/api/v1/admin/logs?limit=100" -H "Authorization: Bearer $ADMIN_TOKEN" | jq .
curl -fsS "$SERVER_URL/api/v1/admin/artifacts" -H "Authorization: Bearer $ADMIN_TOKEN" | jq .
```

Download an artifact:

```bash
curl -fsS "$SERVER_URL/api/v1/admin/artifacts/ARTIFACT_ID/download" \
  -H "Authorization: Bearer $ADMIN_TOKEN" -o artifact.jpg
```

### TTS pipe

The remote `tts` command pipes its text into the device TTS engine:

```bash
printf '%s' 'Hello from the server' | termux-tts-speak
```

You can also pipe a local command result directly:

```bash
termux-battery-status | termux-tts-speak
```

## API overview

| Method | Path | Auth | Purpose |
|---|---|---|---|
| GET | `/api/v1/health` | None | Health check |
| POST | `/api/v1/enroll` | `X-Enrollment-Key` | Create a device and one-time token |
| GET | `/api/v1/me` | Device token | Read device policy |
| GET | `/api/v1/commands/pending` | Device token | Poll allowed pending commands |
| POST | `/api/v1/commands/{id}/result` | Device token | Return a command result |
| POST | `/api/v1/logs` | Device token | Write a client audit event |
| POST | `/api/v1/artifacts` | Device token | Upload a captured artifact |
| GET/PATCH | `/api/v1/admin/devices` / `/api/v1/admin/devices/{id}` | Admin token | List or update device policy |
| GET/POST | `/api/v1/admin/commands` | Admin token | List or queue commands |
| POST | `/api/v1/admin/commands/{id}/cancel` | Admin token | Cancel a pending command |
| GET | `/api/v1/admin/artifacts` | Admin token | List artifacts |
| GET | `/api/v1/admin/artifacts/{id}/download` | Admin token | Download an artifact |
| GET | `/api/v1/admin/logs` | Admin token | Read audit logs |

## Limitations and troubleshooting

- **Video:** current Termux:API documentation does not provide `termux-camera-video`; this project reports that limitation instead of bypassing Android.
- **Call log:** requires Android permission and may be restricted by the phone manufacturer.
- **Background polling:** Android battery optimization can pause Termux. Exclude Termux from battery optimization if continuous polling is needed.
- **Location/Wi-Fi/sensors:** accuracy and available fields depend on hardware, Android version, and permissions.
- **Storage:** file listing is confined to `FILE_ROOT`; shared-storage access is not requested by default.
- **HTTP 401:** check the device token, device enabled state, and server URL.
- **HTTP 503 on admin/enroll:** the corresponding `ADMIN_TOKEN` or `ENROLLMENT_KEY` is not configured.
- **Approval unavailable:** install Termux:API and ensure `termux-dialog` is present.

## Verification

```bash
cargo fmt --check
cargo test
bash -n termux/client.sh termux/service.sh termux/install.sh
```

The backend unit tests cover token hashing, payload validation, path traversal rejection, and the default exclusion of sensitive commands.
