#!/usr/bin/env bash
# Build the imagery pack each map template ships: templates/<id>/imagery.pmtiles.
# Downloads from USGS (public domain), re-encodes to WebP if Pillow is there, packs.
# Needs a network, cargo and python3. About 700 tiles, a few minutes. Run it again to refresh.
# Name templates to build only those: scripts/build-template-imagery.sh solar baja
set -euo pipefail
only=" $* "
cd "$(dirname "$0")/.."
cargo build --release -p downrange-tiles --locked
T=target/release/downrange-tiles
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

build() {  # build ID "NAME" AREA... --zoom Z0-Z1
  local id=$1 name=$2
  shift 2
  [ "$only" = "  " ] || [[ "$only" == *" $id "* ]] || return 0
  echo "== $id"
  "$T" fetch --source usgs "$@" --folder "$work/$id" --name "$name"
  python3 scripts/recode-tiles.py "$work/$id" 70
  "$T" pack "$work/$id" "templates/$id/imagery.pmtiles" --name "$name"
}

# Sounding rocket: Spaceport America, New Mexico, where the Prometheus flight's data comes from.
build rocket "Spaceport America" --around 32.9445,-106.9144 --radius-km 1.8 --zoom 11-16
# Survey drone: a field west of Davis, California.
build drone "Field west of Davis" --around 38.5349,-121.7973 --radius-km 0.8 --zoom 12-16
# High-altitude balloon: western Maryland, launch near Hancock, drifting east.
build balloon "Western Maryland" --around 39.56,-77.80 --radius-km 70 --zoom 7-10
# Formula SAE, combustion and electric: Blue Max Kart Club, Davis, California.
build fsae "Blue Max Kart Club" --around 38.57578,-121.73306 --radius-km 0.6 --zoom 13-16
[ "$only" = "  " ] || [[ "$only" == *" fsae "* ]] && cp templates/fsae/imagery.pmtiles templates/fsae-ev/imagery.pmtiles
# Baja SAE: Budds Creek Motocross Park, Mechanicsville, Maryland.
build baja "Budds Creek Motocross Park" --around 38.40376,-76.84204 --radius-km 0.5 --zoom 13-16
# CanSat: the launch field near Monterey, Virginia.
build cansat "Near Monterey, Virginia" --around 38.4208,-79.5739 --radius-km 1.2 --zoom 12-16
# Solar car: 2 km either side of US-24 and I-70 west from Topeka, Kansas.
build solar "US-24 west from Topeka" --along apps/downrange-gen/src/courses/us-24-kansas.csv --buffer-m 2000 --zoom 6-10
ls -la templates/*/imagery.pmtiles
