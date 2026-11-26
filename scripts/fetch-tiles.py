#!/usr/bin/env python3
"""Download map imagery tiles for one area, so a workspace can show them with no network.

    scripts/fetch-tiles.py --source usgs --lat 32.9395 --lon -106.9114 --radius-km 2.5 \
        --zoom 10-17 --out templates/rocket/tiles

Writes <out>/<z>/<x>/<y>.jpg in the usual web-map (Web Mercator, XYZ) layout, and
<out>/source.toml saying where the pictures came from and the credit they need.

Sources, both free to keep and share with the credit shown:
  usgs         USGS The National Map orthoimagery. US only. Public domain.
  s2cloudless  EOX Sentinel-2 cloudless 2016. Worldwide, about 10 m per pixel. CC BY 4.0.

Downrange itself never downloads tiles while it runs. This script, or `downrange tiles`, is run on
purpose, once, while there is a network.
"""

import argparse
import math
import os
import sys
import time
import urllib.request

SOURCES = {
    "usgs": {
        "url": "https://basemap.nationalmap.gov/arcgis/rest/services/USGSImageryOnly/MapServer/tile/{z}/{y}/{x}",
        "name": "USGS The National Map: Orthoimagery",
        "credit": "Imagery: USGS The National Map",
        "licence": "Public domain (US Government work)",
        "max_zoom": 16,
    },
    "s2cloudless": {
        "url": "https://tiles.maps.eox.at/wmts/1.0.0/s2cloudless_3857/default/g/{z}/{y}/{x}.jpg",
        "name": "Sentinel-2 cloudless 2016 by EOX IT Services GmbH",
        "credit": "Sentinel-2 cloudless 2016 by EOX (contains modified Copernicus Sentinel data 2016)",
        "licence": "CC BY 4.0",
        "max_zoom": 14,
    },
}


def tile_xy(lat, lon, z):
    n = 2**z
    x = (lon + 180.0) / 360.0 * n
    y = (1.0 - math.asinh(math.tan(math.radians(lat))) / math.pi) / 2.0 * n
    return x, y


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--source", choices=SOURCES, required=True)
    ap.add_argument("--lat", type=float, required=True)
    ap.add_argument("--lon", type=float, required=True)
    ap.add_argument("--radius-km", type=float, default=3.0)
    ap.add_argument("--zoom", default="10-16", help="lowest-highest, e.g. 10-16")
    ap.add_argument("--out", required=True)
    a = ap.parse_args()
    src = SOURCES[a.source]
    z0, z1 = (int(v) for v in a.zoom.split("-"))
    z1 = min(z1, src["max_zoom"])
    dlat = a.radius_km / 111.32
    dlon = a.radius_km / (111.32 * math.cos(math.radians(a.lat)))
    total, got, failed = 0, 0, 0
    for z in range(z0, z1 + 1):
        xa, ya = tile_xy(a.lat + dlat, a.lon - dlon, z)
        xb, yb = tile_xy(a.lat - dlat, a.lon + dlon, z)
        for x in range(int(xa), int(xb) + 1):
            for y in range(int(ya), int(yb) + 1):
                total += 1
                path = os.path.join(a.out, str(z), str(x), f"{y}.jpg")
                if os.path.exists(path):
                    got += 1
                    continue
                url = src["url"].format(z=z, x=x, y=y)
                req = urllib.request.Request(url, headers={"User-Agent": "Downrange tile fetch (https://github.com/joeyheo/downrange)"})
                try:
                    with urllib.request.urlopen(req, timeout=30) as r:
                        data = r.read()
                    os.makedirs(os.path.dirname(path), exist_ok=True)
                    with open(path, "wb") as f:
                        f.write(data)
                    got += 1
                except Exception as e:
                    failed += 1
                    print(f"failed {z}/{x}/{y}: {e}", file=sys.stderr)
                time.sleep(0.05)  # be gentle with a free service
    with open(os.path.join(a.out, "source.toml"), "w") as f:
        f.write(f'# Map tiles for Downrange. Written by scripts/fetch-tiles.py.\n')
        f.write(f'name = "{src["name"]}"\ncredit = "{src["credit"]}"\nlicence = "{src["licence"]}"\n')
        f.write(f'url = "{src["url"]}"\nscheme = "xyz"\nformat = "jpg"\n')
        f.write(f"zoom = [{z0}, {z1}]\ncentre = [{a.lat}, {a.lon}]\nradius_km = {a.radius_km}\n")
    print(f"{got} of {total} tiles in {a.out}, {failed} failed")
    sys.exit(1 if failed and got == 0 else 0)


if __name__ == "__main__":
    main()
