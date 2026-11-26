#!/usr/bin/env bash
# Download the map imagery the built-in templates show, into templates/<id>/tiles.
# Needs python3 and a network. About 230 tiles, 5 MB, a minute or two.
set -euo pipefail
cd "$(dirname "$0")/.."
f=scripts/fetch-tiles.py
# Sounding rocket: Spaceport America, New Mexico, where the Prometheus flight's data comes from.
python3 $f --source usgs --lat 32.9445 --lon -106.9144 --radius-km 1.8 --zoom 11-16 --out templates/rocket/tiles
# Survey drone: farm fields near Davis, California.
python3 $f --source usgs --lat 38.5313 --lon -121.7880 --radius-km 0.8 --zoom 12-16 --out templates/drone/tiles
# High-altitude balloon: western Maryland, launch near Hancock, drifting east.
python3 $f --source usgs --lat 39.56 --lon -77.80 --radius-km 70 --zoom 7-10 --out templates/balloon/tiles
echo "done: templates/*/tiles"
