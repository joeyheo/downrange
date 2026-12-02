#!/usr/bin/env bash
# Build a release archive that someone can download, unpack and double-click.
#
#   scripts/package.sh linux     # on Linux. Needs cargo-zigbuild and zig, so it runs on glibc 2.31+
#   scripts/package.sh windows   # on Linux. Needs the mingw-w64 cross compiler
#   scripts/package.sh macos        # on a Mac. Makes Downrange.app in a zip, and the plain archive,
#                                   # for Apple silicon
#   scripts/package.sh macos-intel  # the same for Intel Macs, cross-compiled on either kind of Mac.
#                                   # Needs `rustup target add x86_64-apple-darwin`
#
# Output goes to dist/. Each archive is downrange-v<version>-<platform>.<tar.gz|zip>, with the
# programs in a bin/ folder, which is the layout `downrange update` expects. A SHA256SUMS file
# goes beside each one.
#
# Signing is off unless the environment asks for it, so a build on your own machine works as
# before. Without it macOS and Windows warn the first time; the README.txt inside says what to
# click. docs/09-versioning.md has the secrets the release workflow passes in.
#
#   DOWNRANGE_MAC_IDENTITY   a Developer ID Application identity in the keychain. Signs every
#                            program and the app, with the hardened runtime and a timestamp
#   APPLE_ID, APPLE_TEAM_ID, APPLE_APP_PASSWORD
#                            with the identity: notarize the archive and staple the app
#   DOWNRANGE_WIN_PFX, DOWNRANGE_WIN_PFX_PASSWORD
#                            a .pfx code-signing certificate and its password. Signs each .exe
#                            with osslsigncode and a timestamp
set -euo pipefail
cd "$(dirname "$0")/.."

what=${1:?usage: scripts/package.sh linux|windows|macos|macos-intel}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
tag="v$version"
programs=(downrange downrange-app downranged downrange-ui downrange-gen downrange-feed downrange-update downrange-tiles)
crates=(-p downranged -p downrange-ui -p downrange-gen -p downrange-tiles)
export CARGO_PROFILE_RELEASE_DEBUG=0 CARGO_PROFILE_RELEASE_STRIP=symbols
mkdir -p dist

sha() { if command -v sha256sum >/dev/null; then sha256sum "$@"; else shasum -a 256 "$@"; fi; }

# Copy templates/<id>/imagery.pmtiles to $1/<id>.pmtiles for each template that has one.
imagery() {
  local out=$1 t id
  for t in templates/*/imagery.pmtiles; do
    [ -f "$t" ] || continue
    id=$(basename "$(dirname "$t")")
    mkdir -p "$out"
    cp "$t" "$out/$id.pmtiles"
  done
}

# Everything a user gets besides the programs.
extras() {
  local dir=$1 start=$2 how=$3
  cp LICENSE LICENSING.md THIRD-PARTY-NOTICES.txt "$dir/"
  cp -r examples missions systems "$dir/"
  # Map imagery for the templates, one pack each. The programs look for it in share/imagery
  # beside bin/.
  imagery "$dir/share/imagery"
  cat > "$dir/README.txt" <<EOF
Downrange $version, early preview

To start: $start

$how

What to try first
  Pick a template on the start screen: a sounding rocket (a real flight's data), a satellite,
  an engine test stand, a pump loop, a CubeSat ground pass, a thermal vacuum test, a
  high-altitude balloon or a survey drone. Each one opens with data already flowing, so you
  see live values straight away. Then try "Open" on one of
  the folders in "missions", or drop a CSV log of your own onto the start screen.

Feedback
  The "feedback" button in the app opens https://github.com/joeyheo/downrange/issues/new/choose
  Nothing is sent from the app itself. Downrange makes no network connections unless you press
  "Check for updates" or download map imagery (Map imagery..., which runs downrange-tiles).

Not for flight
  This is experimental software. It is not certified and must not be used to make safety
  decisions about a vehicle.

Licence
  Open source under the GNU AGPL v3, see LICENSE and LICENSING.md. Source code:
  https://github.com/joeyheo/downrange
EOF
}

case "$what" in
linux)
  target=x86_64-unknown-linux-gnu
  platform=linux-x86_64
  cargo zigbuild --release --locked --target "$target.2.31" "${crates[@]}"
  bin=target/$target/release
  name=downrange-$tag-$platform
  rm -rf "dist/$name" && mkdir -p "dist/$name/bin"
  for p in "${programs[@]}"; do cp "$bin/$p" "dist/$name/bin/"; done
  mv "dist/$name/bin/downrange-app" "dist/$name/start-downrange"
  cp packaging/icon/downrange-256.png "dist/$name/downrange.png"
  cat > "dist/$name/add-to-menu.sh" <<'EOF'
#!/bin/sh
# Adds Downrange to your desktop's application menu, pointing at this folder.
here=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$HOME/.local/share/applications"
cat > "$HOME/.local/share/applications/downrange.desktop" <<EOD
[Desktop Entry]
Type=Application
Name=Downrange
Comment=Mission control and telemetry
Exec="$here/bin/downrange"
Icon=$here/downrange.png
Terminal=false
Categories=Science;Engineering;
EOD
echo "Added. Look for Downrange in your application menu."
EOF
  chmod +x "dist/$name/add-to-menu.sh" "dist/$name/start-downrange"
  extras "dist/$name" "run ./start-downrange in this folder, or bin/downrange from a terminal." \
    "Optional: ./add-to-menu.sh puts Downrange in your application menu. Needs glibc 2.31 or newer (Ubuntu 20.04, Debian 11, Fedora 32 and later)."
  (cd dist && tar czf "$name.tar.gz" "$name" && sha "$name.tar.gz" > "SHA256SUMS-$platform.txt")
  ;;
windows)
  target=x86_64-pc-windows-gnu
  platform=windows-x86_64
  # rustup can't always fetch the Windows standard library, so build it from source.
  RUSTC_BOOTSTRAP=1 CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc \
    cargo build --release --locked -Z build-std=std,panic_unwind --target "$target" "${crates[@]}"
  bin=target/$target/release
  name=downrange-$tag-$platform
  rm -rf "dist/$name" && mkdir -p "dist/$name/bin"
  for p in "${programs[@]}"; do cp "$bin/$p.exe" "dist/$name/bin/"; done
  mv "dist/$name/bin/downrange-app.exe" "dist/$name/Start Downrange.exe"
  first="The first time, Windows may say it protected your PC, because the program isn't signed yet. Click \"More info\", then \"Run anyway\"."
  if [ -n "${DOWNRANGE_WIN_PFX:-}" ]; then
    command -v osslsigncode >/dev/null || { echo "DOWNRANGE_WIN_PFX is set but osslsigncode isn't installed" >&2; exit 1; }
    for exe in "dist/$name/bin/"*.exe "dist/$name/Start Downrange.exe"; do
      osslsigncode sign -pkcs12 "$DOWNRANGE_WIN_PFX" -pass "${DOWNRANGE_WIN_PFX_PASSWORD:-}" \
        -n Downrange -i https://downrange.site -h sha256 -t http://timestamp.digicert.com \
        -in "$exe" -out "$exe.signed"
      mv "$exe.signed" "$exe"
      osslsigncode verify -in "$exe" >/dev/null
    done
    echo "signed the Windows programs"
    first="The programs are signed. A new signature can still get a SmartScreen warning until it has a reputation: click \"More info\", then \"Run anyway\"."
  fi
  extras "dist/$name" "double-click \"Start Downrange.exe\" in this folder." \
    "$first Windows Firewall may ask about network access: Downrange only listens on this computer (127.0.0.1), so you can choose Cancel."
  (cd dist && rm -f "$name.zip" && zip -qr "$name.zip" "$name" && sha "$name.zip" > "SHA256SUMS-$platform.txt")
  ;;
macos | macos-intel)
  if [ "$what" = macos-intel ]; then
    platform=macos-x86_64
    cargo build --release --locked --target x86_64-apple-darwin "${crates[@]}"
    bin=target/x86_64-apple-darwin/release
  else
    platform=macos-arm64
    cargo build --release --locked "${crates[@]}"
    bin=target/release
  fi
  name=downrange-$tag-$platform
  rm -rf "dist/$name" && mkdir -p "dist/$name/bin"
  for p in "${programs[@]}"; do cp "$bin/$p" "dist/$name/bin/"; done
  rm "dist/$name/bin/downrange-app"
  # The app: double-clicking runs the launcher, which shows the start screen.
  app="dist/$name/Downrange.app"
  mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
  cp packaging/icon/downrange.icns "$app/Contents/Resources/Downrange.icns"
  imagery "$app/Contents/Resources/imagery"
  for p in "${programs[@]}"; do [ "$p" = downrange-app ] || cp "$bin/$p" "$app/Contents/MacOS/"; done
  cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Downrange</string>
  <key>CFBundleDisplayName</key><string>Downrange</string>
  <key>CFBundleIdentifier</key><string>io.github.joeyheo.downrange</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleExecutable</key><string>downrange</string>
  <key>CFBundleIconFile</key><string>Downrange</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>LSMinimumSystemVersion</key><string>12.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
EOF
  first="The first time, macOS says it can't check Downrange for malicious software, because it isn't notarised yet. Open System Settings, Privacy & Security, scroll down and click \"Open Anyway\". Or in Terminal: xattr -dr com.apple.quarantine /Applications/Downrange.app"
  if [ -n "${DOWNRANGE_MAC_IDENTITY:-}" ]; then
    # Inside out: each program, then the app around them. The hardened runtime and a secure
    # timestamp are what notarization asks for.
    for f in "dist/$name/bin/"* "$app/Contents/MacOS/"*; do
      codesign --force --options runtime --timestamp --sign "$DOWNRANGE_MAC_IDENTITY" "$f"
    done
    codesign --force --options runtime --timestamp --sign "$DOWNRANGE_MAC_IDENTITY" "$app"
    codesign --verify --strict --verbose=2 "$app"
    echo "signed with $DOWNRANGE_MAC_IDENTITY"
    if [ -n "${APPLE_ID:-}" ] && [ -n "${APPLE_TEAM_ID:-}" ] && [ -n "${APPLE_APP_PASSWORD:-}" ]; then
      # Submit the whole folder, so the bin programs are notarized too. Only the app can carry
      # a stapled ticket; a bare program is checked online the first time it runs.
      (cd dist && rm -f "$name-notary.zip" && ditto -c -k --keepParent "$name" "$name-notary.zip")
      xcrun notarytool submit "dist/$name-notary.zip" --apple-id "$APPLE_ID" --team-id "$APPLE_TEAM_ID" \
        --password "$APPLE_APP_PASSWORD" --wait --timeout 30m | tee "dist/notary-$platform.txt"
      grep -q "status: Accepted" "dist/notary-$platform.txt" || { echo "notarization was not accepted" >&2; exit 1; }
      rm "dist/$name-notary.zip"
      xcrun stapler staple "$app"
      spctl --assess --type execute --verbose "$app"
      first="Downrange is signed and notarized, so it opens like any other app."
    else
      first="Downrange is signed but not notarized yet, so the first time macOS may still ask. Open System Settings, Privacy & Security, scroll down and click \"Open Anyway\"."
    fi
  else
    # Ad-hoc signature: required on Apple silicon, but not a Developer ID, so Gatekeeper still asks.
    codesign --force --deep --sign - "$app"
  fi
  extras "dist/$name" "drag Downrange.app into Applications, then open it." \
    "$first
The bin folder has the same programs for use from a terminal. \"Check for updates\" works for the bin folder; for the app, download the new version instead."
  (cd dist && rm -f "$name.zip" "$name.tar.gz" \
    && ditto -c -k --keepParent "$name" "$name.zip" \
    && tar czf "$name.tar.gz" --exclude Downrange.app "$name" \
    && sha "$name.tar.gz" > "SHA256SUMS-$platform.txt" \
    && sha "$name.zip" >> "SHA256SUMS-$platform.txt")
  ;;
*)
  echo "unknown platform $what" >&2
  exit 2
  ;;
esac
ls -l dist/ | grep -E "$tag|SHA256"
