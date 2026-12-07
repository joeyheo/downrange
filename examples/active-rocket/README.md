# A made-up active rocket

`flight.csv` is a flight that never happened, written by `make-flight.py`. Nothing in it was
measured. It's here to show the attitude view's moving parts with something to move them:

- four fin servos, `servo1` to `servo4`, in microseconds, doing roll control until apogee
- `airbrake`, 0 to 100 %, opening in steps through the coast
- `fairing`, 0 then 1 just after apogee
- `phase`: PAD, BOOST, COAST, APOGEE, CHUTE, LANDED
- `camera`, 1 while it records
- an attitude quaternion `qw` to `qz`, and velocity `vx`, `vy`, `vz` with z up

Import it and open it:

```
downranged import examples/active-rocket/flight.csv --out active-rocket
downrange open active-rocket
```

The import finds the parts from the column names and puts them on the Flight page's
attitude view: the fins turning with their servos, the airbrakes sliding out, the fairing
halves parting after apogee, the parachute in the CHUTE phase, and the camera lit while it
records, with the velocity as an arrow. Press analyze and point at the altitude plot to see
any moment. Layout, Edit this page, then edit on the attitude widget, shows every part and
lets you add your own. docs/12-dashboards.md, "Parts that move", has the details.

To change the flight, edit `make-flight.py` and run it again:

```
python3 examples/active-rocket/make-flight.py
```
