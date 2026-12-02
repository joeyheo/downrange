# Earth imagery for the globe and world map

`natural-earth-2.jpg` is Natural Earth II, shaded relief coloured by land cover and with
drainages, at 2048 x 1024 pixels in an equirectangular projection (longitude -180 to 180 left
to right, latitude 90 to -90 top to bottom).

- Source: Natural Earth, naturalearthdata.com. Public domain: "No permission is needed to use
  Natural Earth. Crediting the authors is unnecessary." The app credits it anyway.
- Taken from the 256-pixel tiles CesiumJS ships at level 2
  (`Source/Assets/Textures/NaturalEarthII` in the `cesium` npm package, version 1.148.0), which
  CesiumJS lists in its LICENSE.md as public domain data from Natural Earth. Cesium recoloured it
  slightly (the tile set's title is `NE2_HR_LC_SR_W_DR_recolored.tif`).
- The 32 tiles were stitched in order (TMS rows, south at the bottom) and saved once as JPEG at
  quality 84. Nothing else was changed.

It is a map painted from relief and land-cover data, not a photograph. At the globe's scale
the two look alike; close up it has no clouds, cities or fields. Local maps use real
satellite tiles from a folder instead (`scripts/fetch-tiles.py`).
