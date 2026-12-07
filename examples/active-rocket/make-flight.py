#!/usr/bin/env python3
"""Writes flight.csv: a made-up flight of a rocket with four fin servos, airbrakes, a payload
fairing, a parachute and a camera. Nothing in it was measured. It's here to show the attitude
view's parts moving; see README.md.

    python3 examples/active-rocket/make-flight.py
"""
import math
import os
import random

random.seed(7)
HZ = 25
G = 9.81


def quat_mul(a, b):
    aw, ax, ay, az = a
    bw, bx, by, bz = b
    return (
        aw * bw - ax * bx - ay * by - az * bz,
        aw * bx + ax * bw + ay * bz - az * by,
        aw * by - ax * bz + ay * bw + az * bx,
        aw * bz + ax * by - ay * bx + az * bw,
    )


def about(axis, deg):
    h = math.radians(deg) / 2
    s = math.sin(h)
    return (math.cos(h), axis[0] * s, axis[1] * s, axis[2] * s)


rows = []
alt, vz, vx, roll = 0.0, 0.0, 0.0, 0.0
apogee_t = None
for k in range(int(-5 * HZ), int(100 * HZ) + 1):
    t = k / HZ
    dt = 1 / HZ
    # Thrust for 2.6 s, then drag and gravity; under the chute from 1 s after apogee.
    if t < 0:
        phase, az_ = "PAD", 0.0
    elif t < 2.6:
        phase, az_ = "BOOST", 9.0 * G - G
    elif apogee_t is None:
        phase, az_ = "COAST", -G - 0.0009 * vz * abs(vz)
    elif t < apogee_t + 1.0:
        phase, az_ = "APOGEE", -G
    elif alt > 0.5:
        phase, az_ = "CHUTE", -G + 0.044 * vz * vz if vz < 0 else -G
    else:
        phase, az_, vz, alt = "LANDED", 0.0, 0.0, 0.0
    if phase not in ("PAD", "LANDED"):
        vz += az_ * dt
        alt = max(alt + vz * dt, 0.0)
        vx = 4.0 if phase == "CHUTE" else vx + 0.15 * dt
    if apogee_t is None and t > 3 and vz <= 0:
        apogee_t = t
    after = apogee_t is not None and t >= apogee_t
    # Airbrakes open in the coast to hold the climb back, in steps as the controller asks.
    brake = 0.0
    if phase == "COAST" and t > 4.0:
        brake = max(0.0, min(100.0, 35 + 30 * math.sin((t - 4.0) * 0.9) + 20 * (t > 8)))
    # Fin servos: roll control from launch until apogee, a 1500 us centre, each fin its own.
    servos = [1500] * 4
    if phase in ("BOOST", "COAST"):
        cmd = 180 * math.sin(t * 1.7) * math.exp(-t / 9) + random.uniform(-8, 8)
        servos = [round(1500 + cmd * s + random.uniform(-4, 4)) for s in (1, -1, 1, -1)]
    roll_rate = 0.0 if phase in ("PAD", "LANDED") else (40 * math.sin(t * 0.6) if not after else 25)
    roll = (roll + roll_rate * dt) % 360
    # Tilt: weathercocks a few degrees on the climb, then swings under the chute.
    if phase == "PAD":
        tilt = 2.0
    elif not after:
        tilt = 2.0 + 0.6 * t
    elif phase == "CHUTE":
        tilt = 25 + 12 * math.sin(t * 1.3)
    elif phase == "LANDED":
        tilt = 88.0
    else:
        tilt = 2.0 + 0.6 * t + 40 * (t - apogee_t)
    q = quat_mul(about((0, 0, 1), 30), quat_mul(about((1, 0, 0), tilt), about((0, 0, 1), roll)))
    fairing = 1 if after and t > apogee_t + 0.4 else 0
    camera = 1 if t > -3 and phase != "LANDED" else 0
    rows.append(
        [f"{t:.2f}", *(f"{c:.5f}" for c in q), f"{vx:.2f}", "0.00", f"{vz:.2f}", f"{alt:.1f}", *map(str, servos), f"{brake:.0f}", str(fairing), phase, str(camera)]
    )

head = "time [s],qw,qx,qy,qz,vx [m/s],vy [m/s],vz [m/s],alt [m],servo1 [us],servo2 [us],servo3 [us],servo4 [us],airbrake [%],fairing,phase,camera"
out = os.path.join(os.path.dirname(os.path.abspath(__file__)), "flight.csv")
with open(out, "w") as f:
    f.write("# A made-up flight, written by make-flight.py. Nothing here was measured.\n")
    f.write(head + "\n")
    f.writelines(",".join(r) + "\n" for r in rows)
print(f"{len(rows)} rows, apogee at T+{apogee_t:.1f} s, {max(float(r[8]) for r in rows):.0f} m: {out}")
