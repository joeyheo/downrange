#!/usr/bin/env bash
# Download the map imagery the built-in templates show, into templates/<id>/tiles.
# Needs python3 and a network. About 260 tiles, 7 MB, a few minutes.
set -euo pipefail
cd "$(dirname "$0")/.."
f=scripts/fetch-tiles.py
# Sounding rocket: Spaceport America, New Mexico, where the Prometheus flight's data comes from.
python3 $f --source usgs --lat 32.9445 --lon -106.9144 --radius-km 1.8 --zoom 11-16 --out templates/rocket/tiles
# Survey drone: farm fields near Davis, California.
python3 $f --source usgs --lat 38.5313 --lon -121.7880 --radius-km 0.8 --zoom 12-16 --out templates/drone/tiles
# High-altitude balloon: western Maryland, launch near Hancock, drifting east.
python3 $f --source usgs --lat 39.56 --lon -77.80 --radius-km 70 --zoom 7-10 --out templates/balloon/tiles
# Formula SAE, combustion and electric: the made-up lap near Brooklyn, Michigan. Same tiles for both.
python3 $f --source usgs --lat 42.0700 --lon -84.2440 --radius-km 0.4 --zoom 13-16 --out templates/fsae/tiles
mkdir -p templates/fsae-ev/tiles
cp -R templates/fsae/tiles/. templates/fsae-ev/tiles/
# Baja SAE: the made-up dirt loop in western Nevada.
python3 $f --source usgs --lat 39.4800 --lon -119.3300 --radius-km 0.45 --zoom 13-16 --out templates/baja/tiles
# CanSat: the launch field near Monterey, Virginia.
python3 $f --source usgs --lat 38.4150 --lon -79.5780 --radius-km 1.2 --zoom 12-16 --out templates/cansat/tiles
# The solar car's route is 300 km long, too far for tiles worth keeping: its map draws the coastline.
echo "done: templates/*/tiles"
