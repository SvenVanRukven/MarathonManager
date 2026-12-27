# MarathonManager 0.6 race rules

These are the desk's own operational rules, not official KNSB classification or tie-break rules.

## Start and laps

- **Begin · Verwerken** freezes the start list for one race. Only signed-on competitors start. A finished race keeps its result. **Opnieuw starten** opens a new race in the same event with the same roster and rink settings. **Nieuw evenement** starts a separate event.
- **Start** starts the clock. **Stil leggen** pauses it and **Hervatten** resumes it, including after reopening. Race times, lap times and gaps exclude pauses. Timestamps are stored as UTC instants and displayed in Amsterdam time; `+` indicates race-relative time. During accelerated replay the displayed race clock is never earlier than the last measured lap.
- While the race is running, the desk wakes the native window for the next display frame, independently of mouse or keyboard input. That keeps the millisecond clocks on **Wedstrijd** and **Live Marathon**, and the moving **Baanbeeld**, drawing in real time. The clock is calculated from elapsed time, never from the number of frames. The built-in simulator supplies its own playback timeline between crossings. It can run at 1×, 5× or 10×, and changing that speed keeps the current race time and reschedules only the remaining passings. The display does not determine a rider's stored time, missed passings or finish order.
- **Start bij finish** on: the first valid crossing completes lap 1. Off: the first crossing sets a baseline (`startmeting`), and the next completes lap 1. The total time still begins at Start.
- A passing counts only while the race is running, from a rider still in the race, at or after Start. The minimum interval applies across **all** chips of that rider (default 2000 ms). Multiple chips can be entered separated by commas. One chip can belong to only one rider per event.
- Pre-start, paused, unknown and too-close detections are recorded but do not count. Exact retransmissions are skipped entirely: simulator, P3 and Ubidium readings by source, race, device and passing ID; other live readings by source, race, decoder/finish loop, transponder and UTC timestamp at microsecond precision. A late reading outside the minimum interval of **both** neighbouring readings recalculates the rider's laps in time order.
- **Gemist +1** creates a manual crossing at the current race time. While paused, select a measurement in **Wedstrijd → Doorkomsten** or **Tijdwaarneming** to exclude or restore it. The raw record and correction log remain; adjacent lap times, best time and lap numbers are recalculated. Corrections do not reopen closed riders or rewrite a finished race. Incomplete historical evidence blocks recalculation.
- **Premie** logs the announced count, from 1 to 10. **Premiebel** logs an announcement. **Premie vastleggen** records an ordered list of 1–10 currently racing riders. A bib is enough when only one rider still racing has it. If Men and Ladies share that bib, enter the relation number or `bib/categorie`, for example `12/Dames`. The lap is captured when the form opens, so a pack crossing during data entry cannot move a sprint to another lap. No point scale is invented.
- In **Logboek**, click a **Premie**, **PremieBel** or **Sprint** line to change the note or delete that line. Begin, Start, Stil leggen, Finish, Einde, Gemist and passing corrections stay fixed.

## Kop, peloton, and gaps

- **Kop** is the highest lap among riders still racing. The final board shows the highest completed lap after finish.
- **Peloton** is the lap held by the largest group of riders still racing. If two lap counts have the same number of riders, the higher lap is the peloton.
- **Totaal** is the number of riders still racing.
- **Ronden te gaan** is planned laps minus Kop, never below zero; the board shows zero when finished.
- **Baanbeeld** uses the last measured lap duration to estimate each active rider's location until another lap would be due. It freezes on pause and never adds laps or changes the result. The leader may be in the peloton even when no riders are a lap ahead. See [equipment and display behavior](apparatuur.md).
- **Voor** and **Kop** on the stand use the same simple gap to the current leader: a time if both riders are on the same lap, otherwise `+N ronde` or `+N ronden`.
- **Int** is that same gap to the rider immediately ahead in the stand.
- Gap times use the moment each rider reached the shared lap. Average km/h is distance completed (laps × configured metres per lap) divided by elapsed race time to that crossing. A missing measurement is not a zero.

## Finish

- **Finish rijder** finishes one rider and gives the next rank.
- **Finish ronde** finishes every rider still racing whose counted laps are at least the entered lap, in the current stand order. Riders below that lap stay in the race. **Ververs** fills the lap field with the current Kop lap. If nobody eligible remains, the race closes and the result is stored. This is a desk control, not an official KNSB rule.
- **Finish** ranks every rider still racing by laps, then by the time they reached that lap, then by bib, and stores the result.
- **Auto finish**, when checked, finishes a rider as soon as that rider's counted laps reach the planned distance.
- **Ronden achterstand**: after someone has finished the planned distance, a rider still racing is closed as `achterstand` when the lap deficit is at least this number. Default 1 means a rider one or more laps behind the finisher is closed; a rider on the same lap continues.
- **Maximum interval**: after a rider has finished the planned distance, if no counted passing arrives for this many racing seconds, remaining riders are closed as `uitgevallen`. The desk polls this without reloading the database on every frame.
- **Einde** is allowed after the race is finished. The result rows are already stored at finish.

## Deelnemers tab

- **Inlezen** loads the selected event from the local Postgres database. The race list stays disabled until an event is loaded.
- **Actief** must be on before **Verwerken** or a passing is accepted. **Verwerken** opens the race the same way **Begin** does.
- **Uitvoer · PDF** prints the roster or finished results to a local A4 file, without relation numbers or chips. Toggle **Namen** off to omit names and clubs. **TSV** writes the full local spreadsheet data including names. The serial scoreboard and public live board have separate name settings and require permission.
- **Vertraging** is a warning threshold in seconds since the last feed detection (0 disables it); it never holds passings back.
- **Niet getekend / niet gezien** lists unsigned riders or signed-on riders without a valid measurement. **Laatst** is the last valid crossing time, or blank.
- **Onbekende transponders** lists each chip that matched no rider on the loaded event. **In andere wedstrijd** is ja when that chip is stored on a rider of another local event.
- **Startlijst** and **Rondetijden** show identification, status, laps, times, group and gaps. **Groep** is `Kop`, `Peloton`, or `Veld` while the rider is racing, otherwise the status. Relation numbers and transponders stay unique in the event. The same bib may be used in different categories, for example Dames and Heren. A blank category still conflicts with the same bib.
- **Klassement** on **Wedstrijd** and **Uitslag** shows the current stand, or the stored classification after finish. PDF and TSV export that desk classification. It is not a federation result.
- The desk shows up to 200 recent readings, and the unknown-chip list uses the whole race. The **Live Marathon** public snapshot includes at most 40 recent counted readings and no chip IDs. See [the API contract](live-timing.md).

## What these rules do not decide

Official sprint points, official tie breaks, multi-loop rink sectors, hardware clock calibration and a federation-specific printed uitslag are outside these rules. The printable results are a desk report, not federation certification.
