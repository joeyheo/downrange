# Ground devices

Some ground equipment already has its own format. Downrange reads two of them directly, so there's no mission file to write. Pick the device and its mission and layout come with it.

| Device | What it reads | Where it's usually found |
|---|---|---|
| `aprs` | Position, altitude, speed and course from an APRS GPS tracker, through Dire Wolf or a hardware KISS TNC | Dire Wolf's KISS port, TCP 127.0.0.1:8001 |
| `altos` | State, height, speed, acceleration, pressure, GPS and TeleMega batteries from an Altus Metrum flight computer, through a TeleDongle | The dongle's serial port: /dev/ttyACM0 on Linux, /dev/cu.usbmodem… on a Mac |

## From the start screen

"Connect a device" lists them. Type where yours is, and optionally which sender to follow, then "Set up and listen". That makes a workspace in your workspaces folder with the device's mission and layout and opens it live. An address with a colon is a TCP port; anything else is a serial device.

## From a terminal

```
downranged run --mission missions/gps-tracker.toml --record
downrange-feed --device aprs --tcp 127.0.0.1:8001 --callsign KD9XYZ-11
```

```
downranged run --mission missions/altus-metrum.toml --record
downrange-feed --device altos --serial /dev/ttyACM0 --callsign 335
```

`--callsign` picks one sender: an APRS callsign with its SSID, or an Altus Metrum serial number. Without it, everything heard is taken. Every 5 seconds the feed prints how many bytes, readings and frames it has seen, and everyone it has heard, which is how you find the callsign to use. `--file` reads a saved capture instead of a live port.

The frames go into the recording like any other, so a flight recorded from a device replays, exports and verifies the usual way.

For recovery, give the map the pad or ground station as `station = [lat, lon]` in the layout. It then shows the distance and bearing from there to the last fix, and how old the fix is.

## APRS

Read: uncompressed and compressed positions, objects, and Mic-E. Altitude comes from `/A=` in the comment, from a compressed report's altitude type, or from Mic-E's altitude field. Anything else heard (messages, weather, status) is counted and skipped.

## Altus Metrum

Read: the TeleMetrum v2+ sensor packet, the TeleMega IMU packets for pressure and temperature, the TeleMega Kalman and voltage packets, GPS location, and configuration. Layouts come from altusmetrum.org/AltOS/doc/telemetry.html. The page's own example line is a test.

A line is dropped if its checksum is wrong or the dongle says the radio CRC failed. A GPS fix the receiver calls invalid gives a satellite count but no position, so the map doesn't jump to 0, 0. Speed, course and climb rate are only taken when the receiver says they're valid.

Downrange only listens. It sends the TeleDongle nothing, so the dongle has to be on the right frequency and already monitoring.

## In a browser

The browser version reads both through Web Serial (Chrome, Edge or Opera on a computer): "A ground device" on its start screen opens the device's console, and "input" connects the port. Dire Wolf on TCP isn't reachable from a browser, so APRS there needs a TNC on a serial port. See `docs/17-web-version.md`.

## Not tried on hardware yet

Both decoders are checked against the published formats and the examples in them, and the whole path (a fake Dire Wolf, the feed, the daemon, a recording, an export) has been run end to end. Neither has been run against a real TNC, tracker, TeleDongle or flight computer. If you have one, a capture with `--file` and a note of what the rocket was doing is the most useful bug report there is.
