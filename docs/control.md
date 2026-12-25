# Process control and place telemetry (`smriti-control`)

Process control decides **which piece of work starts when**. It never stops a piece of work that
has started. It holds no thread and reads no clock: every call brings the engine's moment
(`TimeMs`), so a manual clock gives the same answers every time. Requirements are
`REQ-CONTROL-001` to `-011` in [requirements.md](requirements.md).

## Words

| Word | Meaning |
|---|---|
| Job | A named piece of work, `JobKind`: `Adopt`, `FetchBack`, `RepairSweep`, `Sync`, `CheckSweep`. Has a `JobId` (from 1, never reused in one log), a class, a state and progress. |
| Ticket | One piece of work of a job: in the engine, one wish. `{ job, item, bytes, place }`; `item` is the host's handle, unique within the job. |
| Class | `New > Person > Repair > Check > Sync`. The first four are the core's `WorkClass`es (`Class::core_class`, `Class::from_core`); the core has no sync queue. |
| Hold | Why a class is held now: `PausedAll`, `PausedClass`, `Gate(reason)`, `Window(opens_at)`. |
| Control log | `control.log` in a folder the host chooses: one checksummed line per decision. |

## The loop (for the daemon, `smriti run`)

```rust
let (mut ctl, opened) = Persisted::open(&home, config, engine_now)?;   // rebuilds from the log
// after a restart: reconcile progress from the index, give queued work again
ctl.apply(|c| c.reconcile(now, job, (done_items, done_bytes)))??;
loop {
    match ctl.apply(|c| c.next(now))? {
        Next::Run(ticket) => { /* carry out the wish */ ctl.apply(|c| c.finished(now, ticket, Outcome::Done))??; }
        Next::Wait { until: Some(at) } => sleep_until(at.min(engine_deadline)),
        Next::Wait { until: None } => wait_for_a_command(),   // only paused work is queued
        Next::Idle => break_or_sleep_to_engine_deadline(),
    }
}
```

`next` asks the health gates that are due before it chooses. A ticket returned by `Run` is
running from then on; report its end with `finished` (`Outcome::Done` counts its bytes,
`Outcome::Failed` does not). The engine's own loop is not yet routed through the controller:
the host submits the engine's wishes as tickets (see [deviations.md](deviations.md)).

## Signatures

For the CLI and the control API. All are methods of `Control`; `Persisted::apply` runs any of
them and writes their records before returning.

```rust
// construction and the log
Control::new(config: ControlConfig, now: TimeMs) -> Result<Control, ControlError>
Control::restore(config: ControlConfig, now: TimeMs, records: &[Numbered]) -> Result<Control, ControlError>
Control::take_records(&mut self) -> Vec<Numbered>
Persisted::open(folder: &Path, config: ControlConfig, now: TimeMs) -> Result<(Persisted, LogOpened), LogError>
Persisted::apply<T>(&mut self, command: impl FnOnce(&mut Control) -> T) -> Result<T, LogError>
Persisted::control(&self) -> &Control
LogFile::open(folder: &Path) -> Result<(LogFile, Vec<Numbered>, LogOpened), LogError>
LogFile::append(&mut self, records: &[Numbered]) -> Result<(), LogError>

// jobs and tickets (the host)
Control::open_job(&mut self, now: TimeMs, spec: JobSpec) -> Result<JobId, ControlError>
Control::extend(&mut self, now: TimeMs, job: JobId, (items, bytes): (u64, u64)) -> Result<(), ControlError>
Control::close(&mut self, now: TimeMs, job: JobId) -> Result<(), ControlError>
Control::submit(&mut self, now: TimeMs, ticket: Ticket) -> Result<(), ControlError>
Control::next(&mut self, now: TimeMs) -> Next
Control::finished(&mut self, now: TimeMs, ticket: Ticket, outcome: Outcome) -> Result<(), ControlError>
Control::reconcile(&mut self, now: TimeMs, job: JobId, (done_items, done_bytes): (u64, u64)) -> Result<(), ControlError>
Control::add_gate(&mut self, now: TimeMs, spec: GateSpec) -> GateId

// a person's commands (the control API's pause / resume / cancel endpoints)
Control::pause(&mut self, now: TimeMs, target: Target) -> Result<(), ControlError>
Control::resume(&mut self, now: TimeMs, target: Target) -> Result<(), ControlError>
Control::cancel(&mut self, now: TimeMs, job: JobId) -> Result<Vec<Ticket>, ControlError>
Control::cancel_all(&mut self, now: TimeMs) -> Vec<Ticket>
// Target = All | Class(Class) | Job(JobId)

// queries
Control::job(&self, job: JobId) -> Option<JobView>
Control::jobs(&self) -> Vec<JobView>
Control::bounds(&self) -> Vec<ClassBound>
Control::bound(&self, class: Class) -> ClassBound
Control::class_hold(&self, class: Class, now: TimeMs) -> Option<Hold>
Control::gates(&self) -> Vec<GateView>
Control::is_paused(&self) -> bool
Control::paused_classes(&self) -> ClassSet
Control::running(&self) -> Vec<Ticket>
```

`JobView { id, kind, class, state, progress, queued, running, eta }`, `Progress { done_items,
failed_items, total_items, done_bytes, total_bytes, active_ms }`, `Eta = Unknown | Stopped |
Over | In(ms)`, `JobState = Running | Paused | Cancelling | Cancelled | Finished`.

A job opened with `items: 0` is open-ended: it ends only when the host calls `close`. A job
opened with a count finishes once that many items are done or failed and nothing of it is
queued or running; tickets beyond the count raise it.

Pause and resume are idempotent and record only a change. `resume(All)` clears the global
pause only; a class or a job paused one by one stays paused. `cancel` returns the queued
tickets it dropped: the host forgets those wishes (they never started).

## Classes and the stated bound (guarantee 8)

One cycle of turns, built from `shares` (default `[4, 2, 2, 1, 1]`) round by round, as the
core's scheduler is. Within a class, first in is first out. A ticket of a class with share `s`
and `Q` queue slots, in a cycle of `L` turns, starts within `ceil(Q / s) × L` turns while its
class is not held. A turn is taken only when a ticket starts: a ticket waiting for the cap keeps
its class's turn, so the cap cannot reorder the classes.

With a cap, a turn waits at most `w = ceil(ticket_bytes_max / rate)` ms for it (the credit is
never lower than `burst − ticket_bytes_max`, and a ticket needs at most `burst`). With work that
takes no time, a ticket so waits at most `turns × (w + 1) + 1` ms; `ClassBound::bound_ms` shows
it, and `waited_ms_max` / `waited_turns_max` show the worst seen. Time a class is held (paused,
gated, window closed) does not count against the bound, and the hold is shown.

## The cap and the windows

The cap is a token bucket (`Cap { bytes_per_second, burst_bytes }`) for all tickets, and one
per place (`place_caps`). Credit is kept in thousandths of a byte, refilled by the moments
given; a ticket starts when the credit covers `min(bytes, burst)`, and its bytes are then
taken. So by any moment `t` at most `max(burst, ticket_bytes_max) + rate × t` bytes have
started.

A window rule (`WindowRule { scope: Class(c) | Place(p), windows: [DayWindow] }`) is open when
any of its windows is. `DayWindow::hours((1, 0), (5, 0))` is 01:00–05:00; a window whose end is
before its start runs over midnight. Local time is the engine's moment plus
`LocalOffset { minutes }`, which the host reads from its own time zone; no time-zone table is
read, so the same offset gives the same answers.

## The health gate

`GateSpec { classes: ClassSet, every: DurationMs, probe: Box<dyn HealthProbe> }`. The probe
answers `Health::Sound` or `Health::Failing(GateReason)`, `GateReason = LowSpace | HighLoad |
OnBattery | LinkDown | Quiet | ProbeFailed`. A host that wants to run a command wraps it in a
probe and maps its result to a reason. While a gate fails, only its classes are held; the
controller asks again `every` ms, and `Next::Wait` names that moment.

## After a power cut

Every decision is a record, flushed (`sync_data`) before `Persisted::apply` returns:
`open`, `progress` (a checkpoint every `checkpoint_items` items, and at every open, extend,
close, cancel and end), `pause`, `resume`, `cancel`, `cancelled`, `finished`. A line is
`<seq> <words> #<fnv-1a of the rest>`.

At opening the log is read in order. A last line that does not read (torn by the power) is cut
off. A bad line followed by good ones is damage, and the opening stops with
`LogProblem::Damaged`; a number skipped stops it with `LogProblem::Gap`. Nothing runs after a
restart, so a job that was being cancelled is cancelled and recorded. Queued tickets are not
kept: the core gives its wishes again when it opens, and the host submits them again. Progress
comes back from the last checkpoint; `reconcile` raises it from the index, never lowers it.

## Place telemetry

`smriti_control::telemetry` keeps, per place, the latest space, a bounded ring of samples, and
the last error, and answers a query. Requirements are `REQ-TELEMETRY-001` to `-004`.

```rust
Telemetry::new(config: TelemetryConfig) -> Result<Telemetry, TelemetryError>
Telemetry::sample(&mut self, now: TimeMs, place: PlaceId, probe: &dyn SpaceProbe) -> Result<(), TelemetryError>
Telemetry::record(&mut self, now: TimeMs, place: PlaceId, reading: Result<Space, SpaceError>) -> Result<(), TelemetryError>
Telemetry::note_failure(&mut self, now: TimeMs, place: PlaceId, failure: WishFailure) -> Result<(), TelemetryError>
Telemetry::report(&self, now: TimeMs, place: PlaceId) -> Option<PlaceReport>
Telemetry::reports(&self, now: TimeMs) -> Vec<PlaceReport>

trait SpaceProbe { fn space(&self) -> Result<Space, SpaceError>; }
FolderSpace::new(folder: impl Into<PathBuf>) -> FolderSpace          // implements SpaceProbe
```

- `TelemetryConfig { places_max: 64, samples_max: 720, spacing: 1 h, window: 30 days }` by
  default: a sample an hour for thirty days, 720 × 16 bytes a place.
- `Space { total, free, available }`, `used()`. `SpaceError = NotFound | Denied | Unsupported |
  Away | Inconsistent | Failed`.
- `PlaceReport { place, space: Option<(TimeMs, Space)>, growth: Result<Growth, NoForecast>,
  forecast: Forecast, window_from: TimeMs, last_error: Option<LastError> }`.
- `Growth { per_day: i64, from, to, samples }`: the fitted line over the samples at or after
  `window_from`; `from` and `to` are the first and last sample used.
- `Forecast = FullIn { days, growth } | NotGrowing(growth) | Unknown(NoForecast)`,
  `NoForecast = TooFewSamples | NoSpace | OutOfRange`. "Full in N days" is
  `available / per_day`, rounded down, linear, and always carries the growth and window it
  came from.
- `LastError { at, fault: PlaceFault, in_a_row }`, `PlaceFault = Space(SpaceError) |
  Wish(WishFailure)`. A good reading sets `in_a_row` to 0 and keeps the last error shown.

The host samples each place at its own pace (the daemon: every few minutes) and reports wish
failures from the engine's step failures. A folder place uses `FolderSpace`; an object store or a
removable volume implements `SpaceProbe`.
