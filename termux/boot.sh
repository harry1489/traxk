#!/data/data/com.termux/files/usr/bin/bash
# Termux:Boot script: start the supervised client after Android boots.
sleep 10
if [ -x "$PREFIX/bin/pdm-service" ]; then
    "$PREFIX/bin/pdm-service" start
fi
