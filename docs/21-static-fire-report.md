# Static fire report

After a hot fire, most teams owe someone the same few things: a thrust curve, total impulse, burn time, peak and average thrust, chamber pressure, and a motor class. IREC asks for a CSV of time, pressure and thrust with an instrumented hot fire (Design, Test & Evaluation Guide, 5.16.5). `downranged hotfire` makes all of it from a recording or a CSV log.

```
downranged hotfire stand.mcap --propellant-kg 0.65
downranged hotfire test3.csv --thrust load_cell --pressure pc --out reports/
```

It writes three files, next to the input unless `--out` says otherwise:

| File | What's in it |
|---|---|
| `<name>-hotfire.csv` | `Time (sec),Pressure (Pa),Thrust (N)`, from 1 s before ignition to 1 s after burnout, time zero at ignition |
| `<name>-hotfire.html` | Thrust and pressure plots and the numbers below. One self-contained page, no scripts, prints as is |
| `<name>.eng` | The thrust curve as a RASP engine file for OpenRocket and RockSim, about 64 points at most. Only with `--diameter-mm`, `--length-mm`, `--propellant-kg` and `--total-kg`, because a sim needs all four |

It also prints the results as JSON, for a script or a spreadsheet.

## Which channels

Without `--thrust`, it takes the channel whose unit is a force (N, kN, lbf, kgf). If several are, it takes the one whose name starts with thrust, load or force, and if that still leaves more than one it stops and lists them. Pressure works the same way with pressure units (Pa, kPa, MPa, bar, psi, and a few more) and the names chamber, pc, cc or combustion, so a tank transducer doesn't get picked over chamber pressure. Pressure is optional: with none, the CSV's pressure column is left empty and the page says so. Units are converted, so a load cell logged in lbf comes out in newtons.

A CSV log goes through the same importer as `downranged import`, so its columns need units it can read: a header like `thrust (lbf)` or `pc_psi` works. docs/16-first-run.md says what the importer guesses.

## How the numbers are found

So they can be checked by hand.

- **Tare.** The median thrust of the first 10% of samples, at most 200 of them, is the load cell's zero and comes off every sample. So the recording has to start before ignition. `--no-tare` keeps the raw values.
- **Ignition and burnout.** The first and last sample at or above 5% of peak thrust. `--threshold 0.1` changes the fraction. Burn time is the time between them.
- **Total impulse.** Thrust over the burn, by the trapezoid rule. Average thrust is total impulse over burn time.
- **Motor class.** The NAR and Tripoli letter for that impulse: A up to 2.5 N·s, and each letter after doubles. A motor at 1402 N·s is a K.
- **Isp.** Total impulse over propellant weight, only with `--propellant-kg`.
- **Pressure.** Kept as recorded: gauge stays gauge, absolute stays absolute. Pressure samples are matched to thrust samples by linear interpolation in time.

The page also lists what limits the numbers: no pressure channel, samples dropped because the run outgrew the mission's store, or so few samples in the burn that the figures are rough.

## What it doesn't do

It doesn't correct for load cell drift during the burn, thermal shift, or a stand's own dynamics. It reads one motor per recording.

## From the start screen

A workspace that has a recording and a channel in a force unit gets a "Static fire report" button in the list of recent workspaces. It runs the same command into a `hotfire` folder inside the workspace, puts the total impulse, class, burn time and peak thrust in the message line, and opens the page. The options above (`--propellant-kg`, the .eng details) are terminal only for now.
