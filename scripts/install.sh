#!/bin/zsh
# Installe maTrUIx pour l'utilisateur courant (macOS) :
#   - ~/.local/bin/matruix : version optimisée ;
#   - ~/Applications/maTrUIx.app : application d'alertes (un clic ouvre la
#     cible dans Rex) ;
#   - ~/Library/LaunchAgents/io.github.cookigram.matruix.engine.plist : moteur
#     lancé à l'ouverture de session, qui reste actif sans fenêtre (alertes) ;
#   - règle de confiance de Rex (~/.config/rex/init.lua) vers ce programme.
# Relancer le script après chaque mise à jour : il redémarre le moteur.
#
#   scripts/install.sh              installer ou mettre à jour
#   scripts/install.sh --uninstall  tout retirer (la session et les données
#                                   locales restent)
set -euo pipefail

ROOT=${0:A:h:h}
BIN="$HOME/.local/bin/matruix"
APP="$HOME/Applications/maTrUIx.app"
LABEL="io.github.cookigram.matruix.engine"
PLIST="$HOME/Library/LaunchAgents/$LABEL.plist"
DOMAIN="gui/$(id -u)"
REX_INIT="$HOME/.config/rex/init.lua"

if [[ ${1:-} == --uninstall ]]; then
  launchctl bootout "$DOMAIN/$LABEL" 2>/dev/null || true
  rm -f "$PLIST" "$BIN"
  rm -rf "$APP"
  echo "maTrUIx désinstallé (session, configuration et données locales conservées)."
  echo "La règle de confiance de Rex dans $REX_INIT est à retirer à la main."
  exit 0
fi

export PATH="/opt/homebrew/opt/rustup/bin:$PATH"

echo "1/4 Compilation (version optimisée)…"
cargo build --release -p tui --manifest-path "$ROOT/Cargo.toml"
mkdir -p "${BIN:h}"
install -m 755 "$ROOT/target/release/matruix" "$BIN"

echo "2/4 Application d'alertes…"
BUILD=$(mktemp -d)
trap 'rm -rf "$BUILD"' EXIT
mkdir -p "$BUILD/maTrUIx.app/Contents/MacOS" "$BUILD/maTrUIx.app/Contents/Resources"
xcrun swiftc -O -swift-version 5 -o "$BUILD/maTrUIx.app/Contents/MacOS/maTrUIx" \
  "$ROOT/notifier/main.swift"
mkdir -p "$BUILD/AppIcon.iconset"
for size in 16 32 128 256 512; do
  sips -z $size $size "$ROOT/assets/brand/icon-512.png" \
    --out "$BUILD/AppIcon.iconset/icon_${size}x${size}.png" >/dev/null
  double=$((size * 2))
  (( double <= 512 )) && sips -z $double $double "$ROOT/assets/brand/icon-512.png" \
    --out "$BUILD/AppIcon.iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$BUILD/AppIcon.iconset" -o "$BUILD/maTrUIx.app/Contents/Resources/AppIcon.icns"
cat > "$BUILD/maTrUIx.app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>io.github.cookigram.matruix</string>
  <key>CFBundleName</key><string>maTrUIx</string>
  <key>CFBundleDisplayName</key><string>maTrUIx</string>
  <key>CFBundleExecutable</key><string>maTrUIx</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.1</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>LSUIElement</key><true/>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
</dict>
</plist>
PLIST
codesign --force --sign - "$BUILD/maTrUIx.app" >/dev/null 2>&1
mkdir -p "${APP:h}"
rm -rf "$APP"
cp -R "$BUILD/maTrUIx.app" "$APP"
/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$APP" 2>/dev/null || true

echo "3/4 Moteur lancé à l'ouverture de session…"
SOCKET=$("$BIN" --live-socket)
mkdir -p "${PLIST:h}"
cat > "$PLIST" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>$LABEL</string>
  <key>ProgramArguments</key>
  <array>
    <string>$BIN</string>
    <string>--engine-server</string>
    <string>$SOCKET</string>
    <string>--resident</string>
  </array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>
  <key>ProcessType</key><string>Interactive</string>
  <key>StandardOutPath</key><string>/dev/null</string>
  <key>StandardErrorPath</key><string>/dev/null</string>
</dict>
</plist>
PLIST
launchctl bootout "$DOMAIN/$LABEL" 2>/dev/null || true
# L'arrêt n'est pas immédiat : relancer trop tôt échoue (« Input/output error »).
for _ in {1..50}; do
  launchctl print "$DOMAIN/$LABEL" >/dev/null 2>&1 || break
  sleep 0.2
done
launchctl bootstrap "$DOMAIN" "$PLIST" || { sleep 2; launchctl bootstrap "$DOMAIN" "$PLIST"; }

echo "4/4 Règle de confiance de Rex…"
if [[ -f $REX_INIT ]] && grep -q 'target/debug/matruix' "$REX_INIT"; then
  cp -p "$REX_INIT" "$REX_INIT.avant-installation"
  sed -i '' "s#\"[^\"]*/target/debug/matruix\"#\"$BIN\"#" "$REX_INIT"
  echo "   $REX_INIT pointe maintenant sur $BIN (ancienne version : init.lua.avant-installation)."
elif [[ -f $REX_INIT ]] && grep -q "$BIN" "$REX_INIT"; then
  echo "   déjà à jour."
else
  echo "   pas de règle trouvée : voir le README pour l'ajouter."
fi

echo
echo "Installé : lance « matruix » dans Rex."
if pgrep -f "target/(debug|release)/matruix --engine-server" >/dev/null; then
  echo "Un moteur lancé depuis le dossier du projet tourne encore : le moteur installé"
  echo "prendra le relais à son arrêt. Pour basculer tout de suite : quitte tes fenêtres"
  echo "maTrUIx, puis pkill -f 'target/debug/matruix --engine-server'."
fi
