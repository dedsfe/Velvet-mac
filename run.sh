#!/bin/bash
# Compila em release, monta ~/Applications/Velvet.app e abre.
set -e
cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:$PATH"
cargo build --release
APP="$HOME/Applications/Velvet.app"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp icon/Velvet.icns "$APP/Contents/Resources/Velvet.icns"
rm -f "$APP/Contents/MacOS/Velvet"; cp target/release/velvet "$APP/Contents/MacOS/Velvet"
# WhatsApp built in: wacli (MIT) goes next to Velvet, with its license.
WACLI="$HOME/Programação/vendor/wacli/dist/wacli"
if [ -f "$WACLI" ]; then
  mkdir -p "$APP/Contents/Helpers"
  cp "$WACLI" "$APP/Contents/Helpers/wacli"
  codesign --force -s - "$APP/Contents/Helpers/wacli" >/dev/null 2>&1 || true
  cp "$HOME/Programação/vendor/wacli/LICENSE" "$APP/Contents/Resources/wacli-LICENSE.txt"
fi
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleIdentifier</key><string>local.velvet</string>
  <key>CFBundleName</key><string>Velvet</string>
  <key>CFBundleExecutable</key><string>Velvet</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.1</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>CFBundleIconFile</key><string>Velvet</string>
  <key>LSMinimumSystemVersion</key><string>14.0</string>
  <key>NSMicrophoneUsageDescription</key><string>O Velvet usa o microfone pra você falar em vez de digitar (Whisper, tudo no seu Mac).</string>
</dict></plist>
PLIST
touch "$APP"
codesign --force -s - "$APP" >/dev/null 2>&1
pkill -x Velvet 2>/dev/null || true
pkill -x velvet 2>/dev/null || true
sleep 0.3
open "$APP"
echo "Velvet aberto."
