#!/usr/bin/env bash
# installs CircuitLord's VR Mod Installer on the Steam Frame and adds it to the Steam library, the installer updates itself afterwards
# run from Konsole in desktop mode: curl -fsSL https://raw.githubusercontent.com/CircuitLord/CircuitLordVRModInstaller/main/install-frame.sh | bash
# CIRCUITLORD_REPO=file://<dir> installs from an unpublished copy of the repo
set -euo pipefail
NAME="CircuitLord's VR Mod Installer"
REPO=${CIRCUITLORD_REPO:-https://raw.githubusercontent.com/CircuitLord/CircuitLordVRModInstaller/main}
DIR=$HOME/.local/share/CircuitLordVRModInstaller
EXE=$DIR/CircuitLordVRModInstaller
DESKTOP=$HOME/.local/share/applications/circuitlord-vr-mod-installer.desktop

MANIFEST=$(curl -fsSL "$REPO/manifest-v4.json?t=$(date +%s)")
read -r VERSION URL SHA256 < <(python3 -c 'import json, sys; i = json.loads(sys.argv[1])["installerLinux"]; print(i["version"], i["url"], i["sha256"])' "$MANIFEST")

echo "Downloading $NAME v$VERSION"
mkdir -p "$DIR/steam" "$(dirname "$DESKTOP")"
curl -fL --progress-bar -o "$EXE.download" "$URL"
echo "$SHA256  $EXE.download" | sha256sum -c --quiet
chmod +x "$EXE.download"
mv "$EXE.download" "$EXE"
for art in portrait wide hero logo icon; do curl -fsSL -o "$DIR/steam/$art.png" "$REPO/steam/$art.png"; done

cat > "$DESKTOP" <<EOF
[Desktop Entry]
Type=Application
Name=$NAME
Exec="$EXE"
Icon=$DIR/steam/icon.png
Categories=Game;
EOF

SHORTCUTS=("$HOME"/.local/share/Steam/userdata/*/config/shortcuts.vdf)
if grep -qs "$EXE" "${SHORTCUTS[@]}"; then
    echo "$NAME is already in your Steam library"
else
    steamos-add-to-steam "$DESKTOP"
    # steam writes the shortcut a moment later
    for _ in $(seq 20); do grep -qs "$EXE" "${SHORTCUTS[@]}" && break; sleep 0.5; done
    echo "Added $NAME to your Steam library"
fi

# library art goes in each user's grid folder, named by the shortcut's app id
for vdf in $(grep -ls "$EXE" "${SHORTCUTS[@]}"); do
    APPID=$(python3 -c '
import struct, sys
data = open(sys.argv[1], "rb").read()
key = b"\x02appid\x00"
start = data.rindex(key, 0, data.index(sys.argv[2].encode())) + len(key)
print(struct.unpack("<I", data[start:start + 4])[0])' "$vdf" "$EXE")
    GRID=$(dirname "$vdf")/grid
    mkdir -p "$GRID"
    cp "$DIR/steam/portrait.png" "$GRID/${APPID}p.png"
    cp "$DIR/steam/wide.png" "$GRID/$APPID.png"
    cp "$DIR/steam/hero.png" "$GRID/${APPID}_hero.png"
    cp "$DIR/steam/logo.png" "$GRID/${APPID}_logo.png"
done
echo "Done. Open it from your Steam library to install Titanfall 2 VR."
