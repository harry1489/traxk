#!/data/data/com.termux/files/usr/bin/bash
# Run inside Termux from the project's termux directory.
set -eu

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
pkg install -y termux-api curl jq
install -d -m 700 "$HOME/.config/personal-device-manager"
install -m 755 "$SCRIPT_DIR/client.sh" "$PREFIX/bin/pdm-client"
install -m 755 "$SCRIPT_DIR/service.sh" "$PREFIX/bin/pdm-service"
install -m 755 "$SCRIPT_DIR/opt-in.sh" "$PREFIX/bin/pdm-opt-in"
install -m 755 "$SCRIPT_DIR/supervisor.sh" "$PREFIX/bin/pdm-supervisor"
install -d -m 755 "$HOME/.termux/boot"
install -m 755 "$SCRIPT_DIR/boot.sh" "$HOME/.termux/boot/pdm-device-manager"
if [ ! -e "$HOME/.config/personal-device-manager/config" ]; then
    install -m 600 "$SCRIPT_DIR/config.example" "$HOME/.config/personal-device-manager/config"
    echo "Created $HOME/.config/personal-device-manager/config"
else
    echo "Kept existing $HOME/.config/personal-device-manager/config"
fi

cat <<'EOF'
Next steps:
  1. Install the matching Termux:API add-on from F-Droid or Google Play.
  2. Enroll this phone with scripts/enroll.sh and put the returned ID/token in
     ~/.config/personal-device-manager/config.
  3. Grant Android permissions only when Termux:API asks for them.
  4. Start with: pdm-service start
  5. For camera/microphone/call-log/file-list actions, approve the visible dialog.
     Optional: run `pdm-opt-in enable` once to skip repeated approval dialogs.
  6. Install the matching Termux:Boot add-on for boot startup. In Android settings,
     set Termux battery usage to Unrestricted to reduce background killing.

Video capture is not implemented because the current Termux:API does not expose
termux-camera-video. No Android permission bypass is used.
EOF
