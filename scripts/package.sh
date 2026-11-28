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
# The programs are not signed. macOS and Windows warn the first time they're opened; the
# README.txt inside says what to click.
set -euo pipefail
cd "$(dirname "$0")/.."

what=${1:?usage: scripts/package.sh linux|windows|macos|macos-intel}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
tag="v$version"
programs=(downrange downrange-app downranged downrange-ui downrange-gen downrange-feed downrange-update)
crates=(-p downranged -p downrange-ui -p downrange-gen)
export CARGO_PROFILE_RELEASE_DEBUG=0 CARGO_PROFILE_RELEASE_STRIP=symbols
mkdir -p dist

sha() { if command -v sha256sum >/dev/null; then sha256sum "$@"; else shasum -a 256 "$@"; fi; }

# Copy templates/<id>/tiles to $1/<id> for each template that has them.
tiles() {
  local out=$1 t id
  for t in templates/*/tiles; do
    [ -f "$t/source.toml" ] || continue
    id=$(basename "$(dirname "$t")")
    mkdir -p "$out"
    cp -r "$t" "$out/$id"
  done
}

# Everything a user gets besides the programs.
extras() {
  local dir=$1 start=$2 how=$3
  cp LICENSE LICENSING.md THIRD-PARTY-NOTICES.txt "$dir/"
  cp -r examples missions systems "$dir/"
  # Map imagery for the templates, if scripts/fetch-template-tiles.sh has been run. The
  # programs look for it in share/tiles beside bin/.
  tiles "$dir/share/tiles"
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
  "Check for updates".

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
  extras "dist/$name" "double-click \"Start Downrange.exe\" in this folder." \
    "The first time, Windows may say it protected your PC, because the program isn't signed yet. Click \"More info\", then \"Run anyway\". Windows Firewall may ask about network access: Downrange only listens on this computer (127.0.0.1), so you can choose Cancel."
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
  tiles "$app/Contents/Resources/tiles"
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
  # Ad-hoc signature: required on Apple silicon, but not a Developer ID, so Gatekeeper still asks.
  codesign --force --deep --sign - "$app"
  extras "dist/$name" "drag Downrange.app into Applications, then open it." \
    "The first time, macOS says it can't check Downrange for malicious software, because it isn't notarised yet. Open System Settings, Privacy & Security, scroll down and click \"Open Anyway\". Or in Terminal: xattr -dr com.apple.quarantine /Applications/Downrange.app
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
