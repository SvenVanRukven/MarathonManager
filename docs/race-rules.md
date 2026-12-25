# Race rules in version 1

These are desk rules for MarathonManager 0.4. They are not official KNSB uitslag rules. RMI 1.99.7 screenshots show the labels, not filled gap values or a live finish. Where the source behaviour is unknown, this file states the simple rule the desk uses.

## Start and laps

- **Begin** opens the race and resets laps.
- **Start** starts the clock. A later **Start** after **Stil leggen** resumes the same clock.
- **Start bij finish** is stored from the IJsbaan tab. Version 1 counts finish-line passings only. With the box checked or cleared, the first counted passing after Start is lap 1.
- A passing counts when the race is started, the transponder belongs to a rider still racing, the time is not before Start, and the same transponder was not already counted inside the duplicate window (default 2000 ms).
- Passings before Start, while paused, or from an unknown chip are stored and not counted.
- **Gemist** adds one lap for the selected rider at the current time. It is an operator correction, not a reconstructed decoder time.

## Kop, peloton, and gaps

- **Kop** is the highest lap among riders still racing.
- **Peloton** is the lap held by the largest group of riders still racing. If two lap counts have the same number of riders, the higher lap is the peloton.
- **Totaal** is the number of riders still racing.
- **Ronden te gaan** is planned laps minus Kop, and never below zero.
- **Voor** and **Kop** on the stand use the same simple gap to the current leader: a time if both riders are on the same lap, otherwise `+N ronde` or `+N ronden`.
- **Int** is that same gap to the rider immediately ahead in the stand.
- Gap times use the moment each rider reached the shared lap. Units were not visible on the idle RMI screens.

## Finish

- **Finish rijder** finishes one rider and gives the next rank.
- **Finish** ranks every rider still racing by laps, then by the time they reached that lap, then by bib, and stores the result.
- **Auto finish**, when checked, finishes a rider as soon as that rider's counted laps reach the planned distance.
- **Ronden achterstand**: after someone has finished the planned distance, a rider still racing is closed as `achterstand` when the lap deficit is at least this number. Default 1 means a rider one or more laps behind the finisher is closed; a rider on the same lap continues.
- **Maximum interval**: after a rider has finished the planned distance, if no counted passing arrives for this many seconds, remaining riders are closed as `uitgevallen`. The check runs when the desk asks for state.
- **Einde** is allowed after the race is finished. The result rows are already stored at finish.

## Deelnemers tab

- **Inlezen** loads the selected event from the local Postgres database. The race list stays disabled until an event is loaded.
- **Actief** must be on before **Verwerken** or a passing is accepted. **Verwerken** opens the race the same way **Begin** does.
- **Uitvoer** writes the participant table to a text file the operator chooses.
- **Namen** shows or hides rider names.
- **Vertraging** is stored on the desk. This version keeps the value and does not hold passings back.
- **Niet getekend / Niet gedetecteerd** lists an entered rider who is not signed on, or who is signed on and has no counted or stored passing yet. **Laatst** is the last passing time, or blank.
- **Onbekende transponders** lists each chip that matched no rider on the loaded event. **In andere wedstrijd** is ja when that chip is stored on a rider of another local event.
- **Deelnemers aan de wedstrijd** shows laps, race time, group, status, signed-on, competition, last seen, last lap, and fastest lap. **Rnd** repeats the lap count. **Kop** and **Int** use the gap rules above. **Groep** is `Kop`, `Peloton`, or `Veld` while the rider is racing, otherwise the status.
- The status bar stays **Niet verbonden** with **Connections: 0**. **Verbinden** may find that the decoder port accepts TCP. The desk still does not read the MYLAPS P3 protocol, so passings do not arrive from hardware.
- The **Live** tab shows the loaded race: clock, Kop, Peloton, Totaal, ronden te gaan, the current stand, and the latest passings. It is the desk’s own live view.

## What these rules do not decide

Sprint points, official tie breaks, multi-loop rink sectors, decoder time versus PC time, and printed uitslag layout are left for a later version.
