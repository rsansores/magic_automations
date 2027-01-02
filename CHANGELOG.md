# Changelog

## 0.28.0 — unreleased

**Breaking: the schema's version 9.** A sweep reads the rows that changed
since the last one, and those whose time came, where it read every row of
its subject at every tick. A table says what changes in it once a migration
of the application has it do so (`magic_automations.watch_table`). A rule
that reads a table which does not is read as before, every row at every
tick, but a page of 500 rows at a time: no statement of it is long.

- **`magic_automations.watch_table(table, owner_column)`**, a function of
  the schema, gives a table four triggers that note its changes in the
  transaction that makes them: only of the columns an active sweep, or a
  policy that decides which rows it sees, reads; and only while an engine
  runs. A `TRUNCATE`, and a transaction under `REPEATABLE READ` or
  `SERIALIZABLE`, which cannot tell, leave one note of each table they change
  all the same. `magic_automations.unwatch_table(table)` takes them off. A rule whose
  every table does so, the related ones and the lists its calculated facts
  run over among them, is read whole once, and by its changes from then on.
- **Time passes with no change to a row**: a condition that compares a date
  with `now`, and a calculated fact's window of hours, days or weeks, say
  when a row's answer next may change, and the row is read again then.
- **What the rows do not say** the application does:
  **`Engine::recheck_in(conn, owner)`**, in the transaction that changes what
  an owner's rules may see, has each of its sweeps read every row once more;
  a trigger of **`magic_automations.note_recheck`** does the same from the
  table that decides it. **`Introspection::announces`** names the functions a
  policy asks that the application tells of so: a rule over a table whose
  policy asks any other, or another table, is read whole at every tick.
  **`Builder::revision`** says what the application's own code is at, for
  its registered facts, and **`Builder::review_every`** has every sweep read
  all its rows now and then, whatever was noted.
- **`View::over(schema, table, columns)`** says which table a view's rows
  are, one each, so that what notes the table's changes notes the view's;
  **`View::walked_by(columns)`** the order of its key an index of that table
  serves.
- **`Session::begin_keys`** sets a transaction up to list the keys of an
  owner's rows, seen by the rule or not, so that a rule which sees few rows
  of many does not read far for each page. Rows whose owner's column is null
  are listed with them, and the role it sets must see those too. It does
  nothing unless an application writes it, and is asked only for a table
  watched with an owner's column.
- **The linter**: **`Conventions::is_swept`** says which tables automations
  sweep (none, unless told), and of those it finds
  **`Finding::UnwatchedTable`** (`unwatched-table:`),
  **`Finding::UnindexedWalk`** (`unindexed-walk:`) and
  **`Finding::UntoldVisibility`** (`untold-visibility:`).
  **`Table::is_watched`** says whether a table notes its changes.
- **Sweeps run side by side**, a page of each owner's at a time, on half of
  the pool's connections and four of them at most: a long one holds back no
  other owner's.
- **What a rule's reads may take of the database** is bounded, whatever reads
  them. No statement takes over 5 seconds, nor more than one processor
  (`max_parallel_workers_per_gather` is 0 in the engine's transactions). The
  rows of sweeps, baselines, `Engine::count_holding`, `Engine::backtest` and
  `Engine::explain` are read in those same slots, and the rows an event, a
  request or a follow-up names in others, a quarter of the pool's connections
  and two of them at most. An owner has one of each at once, its baselines
  aside: what it asks beyond waits, and holds no connection as it does. So an engine has the
  database read six things at once at most. After a read of a second or more a
  sweep rests three times as long, up to 15 seconds. All of it is an engine's:
  two processes may read twice as much.
- **A row that cannot be read** no longer fails its whole sweep: the rest are
  read and decided, and it is logged with its error (`Entry::Evaluated`) and
  read again after a wait that grows up to an hour. The reads that look for it
  go by the index of the table's key, for it not to fail those of other rows
  of a small table, which the database reads whole. A run that finds 20 such
  ends there, as failed. **One that took too long is logged with no key**
  (`LogEntry::key` is `None`) unless this version of the rule fired for it: it
  may be a row the rule does not see. Its key is in a warning of `tracing`. An
  application that groups a run's entries by key meets one that is about a row
  and says none; the Vue package's log says its error.
- **The rows an event or a request names** are read so too: one that cannot be
  read is logged, by its key, and the others are decided; when none could be,
  the run fails. `Engine::handle` fails, for the event to be handed again,
  while any of its rows took too long, and not for one whose value cannot be
  computed with. After 5 times or more over an hour or more the event is
  given up, so as not to hold back those after it: `Engine::handle` answers
  `Ok`, and the run ends `RunOutcome::Failed`. An application that counted on
  an event being handed until it goes well looks for those runs.
  `jetstream::Listener` waits a minute before it hands such an event again,
  doubling, up to 30; after any other failure, a second to a minute, as
  before.
- **Baselines and `Engine::count_holding`** read by pages too. A row whose
  condition cannot be computed is recorded as in the state, and the rest of
  the baseline goes on; one that finds 20 such, or that could read no other,
  fails as before.
- **`Engine::backtest`** reads by pages where the history has no past of the
  subject, and **`Builder::most_backtest_rows`** (500,000) bounds what it
  reads over all its moments.
- **`Engine::backlog`**: how many changes wait to be told to the rules, near
  none while an engine runs.
- **Schema version 9** (`engine::SCHEMA_VERSION`, `engine::migration(9)`):
  the tables `links`, `watching`, `pending`, `spread` and `due`, the functions
  above, and columns of `rules` and `engine`. `Engine::prune` takes away what
  was kept for sweeps that no longer run; it does not count it.
- **`testkit`**: **`plans`** and **`blocks`** say how the database runs each
  statement a changed row has a sweep run, and how much it read — what an
  application's own test holds to the same figure in a small database and a
  large one; **`noted`** says whether a rule is read by its changes. `hold`
  and `release` have the row read at the next sweep.

What it does not do:

- **Some rules are still read whole at every tick**, by pages: over a view
  that joins, groups or says no table, or a continuous aggregate; over a
  table without the triggers; over one whose policy or view reads another
  table, the time, or a function not announced; with `now` in an
  aggregation's filter, or in a comparison other than of a date moved by a
  constant; with a window of hours or days, or a time and no window, over a
  `timestamp` without time zone in a named zone; with a registered fact and
  no `Builder::revision`.
- **Some changes have a rule read whole once**: an activation; an edit of its
  condition or its subject; a shared or owner's fact it reads, or a policy,
  defined anew; a related row that over 50,000 rows hang from; over 50,000
  changes waiting for it; a `TRUNCATE`; half an hour with no engine running.
- **Reading one row still costs what its facts do**: a sum with no window
  over a customer's orders reads them all each time one arrives.
- **Triggers do not see everything.** TimescaleDB's `drop_chunks` and
  retention, `session_replication_role = replica`, `DISABLE TRIGGER`, and a
  statement on a partition rather than its table leave no note: call
  `Engine::recheck_in` after one, or set `Builder::review_every`.
- **In the hour a zone's clock is set back across midnight**, a condition over
  dates may be read late, until the row changes or is read whole.

What changes for a rule:

- **A row that enters the state while its baseline is read** may be taken for
  one that was in it already, until the page it is on is read. Before, it
  was until the read began.
- **A statement that reads a rule's rows is given 5 seconds**, where it had
  no limit: one that takes longer is made again of fewer rows, down to one,
  and a single row that takes longer is logged as one that cannot be read, and
  read again later, or given up with its event, as above.
- **A row whose key holds a moment is found again** by what keeps its key as
  text, a follow-up among them: it was logged as one that could not be read.
- **A key that is no value of its column's enum is refused** by the database
  (`22P02`), and so cannot be read; it was one there is no row of.
- **A window of hours over a `timestamp` without time zone** is read; the
  database refused its statement.
- **The rules of an owner may interleave** while the AI answers one of them:
  another's page is read and decided meanwhile. One sweep of a rule at a time
  is still all there is.
- **`Engine::backtest` is refused** (`Error::Period`) for a period that reads
  over `Builder::most_backtest_rows`, or whose rows take too long to read at
  one moment: test a shorter one.
- **`Engine::explain`** still explains a read of every row, which a rule read
  by its changes does not make: what it costs is what such a rule costs once.

Upgrading:

- **The schema.** A build of 0.28 refuses a database at version 8, and a
  build of 0.27 one at version 9. `engine::install` runs the step by itself;
  an application that runs the engine's steps in migrations of its own adds
  one running `engine::migration(9)`. Stop the processes of the earlier build
  first. Nothing fires for the upgrade: what each rule held stands, and its
  next sweep reads every row, by pages. There is no step back.
- **The tables.** Nothing is lighter until they say what changes. In a
  migration after the engine's own, run by the owner of the tables and, as
  the functions are granted to nobody, as the role that made the schema or
  one it grants `EXECUTE` on them and `USAGE` on the schema to:

  ```sql
  SELECT magic_automations.watch_table('customers', 'tenant_id');
  SELECT magic_automations.watch_table('districts');  -- shared by every owner
  ```

  The column's text must be what the application gives as a rule's owner.
  The triggers of a table whose columns no active sweep reads cost it a
  lookup a statement. Renaming a table asks for `watch_table` again.
- **The indexes.** A table swept needs one that leads with its owner's column
  and its key, and a list a calculated fact runs over one that leads with its
  foreign key, as before. Say `Conventions::is_swept` and the linter names
  those missing.
- **Views and policies.** Declare `View::over` for a view of one table, and
  `Introspection::announces` for each function a policy asks, once whatever
  changes its answer calls `Engine::recheck_in` or has a `note_recheck`
  trigger. Announced and not told, a rule misses what changed.
- **Who a rule reads as.** An application whose `Session` reads as somebody
  calls `Engine::recheck_in` when it changes who, or what they may see.
- **Registered facts.** Set `Builder::revision` to what changes with their
  code — the release's version, say — the same in every process.
- **An application that calls `Engine::sweep_due` itself** needs nothing new:
  it tells the rules what changed first.
- **Tests.** Call `testkit::hold` and `testkit::release` as before. A test
  that read the plan of a sweep's statement asks `testkit::plans`.

## 0.27.0 — 2026-12-31

**Breaking: the schema's version 8**, a new argument of `Engine::activate`,
and a new cause and a new outcome in the log's JSON. A sweep that fires on
entering a state no longer fires, when it is activated, for the rows that
were in it already. Until 0.26 its first sweep took every one of them for
new, `max_per_run` at a time until none was left, and an edit that widened
the condition did the same.

- **`Engine::activate(rule, existing)`** and **`Engine::activate_in(conn,
  rule, existing)`** take what to do with those rows: **`Existing::Skip`**
  (the default of the type) records them as in the state and fires nothing;
  each fires once it left the state and entered it again.
  **`Existing::Include`** fires for them at the first sweep, those the rule
  fired for before it was deactivated among them, within the cooldown and
  the other limits. It says nothing to a rule of another trigger, nor to a
  sweep that fires at every run: both activate as they did.
- **A sweep's baseline.** The activation only marks the rule, in the
  application's transaction, and reads no row there. The engine records the
  rows in a pass of its own (**`Engine::take_baselines`**, which
  `Engine::start` runs every poll, apart from the sweeps and the jobs): read
  in the rule's `Session` as a sweep reads them, under the rule's sweep
  lease, by one process however many run. It makes no firing and no job,
  counts for no limit and asks the AI nothing.
  **`Engine::take_baseline(rule)`** records one now, and
  **`Rule::awaits_baseline`** says whether a rule waits. Until it is
  recorded no sweep of the rule runs: a tick that comes due waits, and
  `Engine::sweep` is refused with **`Error::BaselinePending`**. One that
  fails is logged and tried again after `Builder::retries`' waits, doubling
  up to five minutes, one that takes over 30 minutes to read included; one
  its process did not finish is taken by another when its lease runs out,
  and an edit, a deactivation or an archive meanwhile cuts it short; none of
  them fires. The engine reads four at once at most, on half the pool's
  connections at most, and only of owners `Owners` does not hold back;
  `take_baseline`, as a sweep asked for, does not ask it.
- **A sweep under way as its rule's condition is edited**, or whether it
  fires at every run, ends as `RunOutcome::Superseded` before it records what
  it read, where it did only before it fired; and `Engine::sweep` of a rule
  edited since it was read sweeps it as it is now.
- **An edit of an active sweep's condition** records, the same way, the rows
  the new condition holds of and the one before did not. Those the one
  before held of, waiting for the next sweep, still fire, unless the one
  before could not be read three times over (too slow, refused by the
  database or naming a fact there is no longer): every row is recorded then,
  and the log says why (`RunOutcome::Recorded`'s `unread`). What a condition
  reads is its text, the time zone and the rule's own facts it names: an
  edit of a text, a recipient, the schedule or a limit records nothing. An
  edit of the subject, or one that makes a sweep of a rule that was none,
  records every row.
- **A sweep that fires at every run** holds every row its condition holds of,
  where it held only those it had decided: edited to fire on entering, it no
  longer fires for those a limit, a question that failed or a stop had kept
  it from.
- **`Engine::count_holding(rule)`**: how many rows a rule's condition holds
  of now, read as a sweep reads them, whatever its trigger, active or not —
  what an application says beside the choice of `Existing`.
- **The log**: **`Cause::Baseline { since }`** (`{"trigger": "baseline"}`,
  with the version the edited condition was compared with) and
  **`RunOutcome::Recorded { rows, unread }`** (`{"outcome": "recorded", "rows": 3}`).
  `Engine::rule_runs` lists these runs, and those of a baseline that failed,
  beside the ones that fired or could not read a row.
- **`Engine::backtest`** of a sweep that fires on entering is of a rule
  activated at the period's start: the rows its condition held of then fire
  nothing, where the `History` has the subject's past. Without it which rows
  those were is not known, and the first moment fires for all the condition
  holds of now, as before (`Backtest::as_of` is false).
- **Schema version 8** (`engine::SCHEMA_VERSION`, `engine::migration(8)`):
  five columns of `magic_automations.rules` (`holding_of`, `baseline_at`,
  `baseline_error`, `baseline_tries`, `baseline_unread`) with an index of the rules that wait; and the table
  `magic_automations.unread` is **`magic_automations.listed`**, as it now
  holds the runs that recorded a baseline too.
- With `utoipa`, `Existing` as `AutomationExisting`, for the body of an
  application's own activation, and `AutomationRunCauseBaseline` and
  `AutomationRunOutcomeRecorded`, alternatives of `AutomationRunCause` and
  `AutomationRunOutcome`.
- **Vue**: `RunLog` and `useRunLog` say both, in English and Spanish
  (`log.cause.baseline`, `log.cause.baseline.since`,
  `log.finished.recorded`, `log.finished.recorded.unread`); `BacktestPanel` says when its firings count the
  rows there were before the period (`backtest.existing`,
  `BacktestSummary.existing`).

What it does not do:

- What enters the state between the activation's commit and the baseline's
  read — a second or so, more when the engine is not running or the rows
  could not be read, until they are — is recorded with the rest and does not
  fire. What enters after it, before the first tick, fires.
- A rule whose condition always takes over 30 minutes to read is never
  swept: its baseline is tried again, and its log says why.
- Only the rule's own edits are compared. When a shared fact or an owner's
  fact a condition names changes so that it holds of more rows, be it in the
  save that edits the rule, those rows fire at the next sweep, as before.

Upgrading:

- **The schema.** A build of 0.27 refuses a database at version 7, and a
  build of 0.26 one at version 8. `engine::install` runs the step by
  itself; an application that runs the engine's steps in migrations of its
  own adds one running `engine::migration(8)`. It reads the rules and their
  versions alone and builds nothing over the log, but it locks `rules` and
  the table it renames: stop the processes of the earlier build first, as
  one that still ran would write to `unread` and sweep without waiting for a
  baseline. The rules active as it runs do not change: nothing is recorded
  of them, and what they had not fired for yet fires at their next sweep.
- **Rust.** Every call of `Engine::activate` and `Engine::activate_in` says
  what it does with the rows there are: `Existing::Include` is what 0.26 did
  for a rule never active before, `Existing::Skip` what a person who switches
  a rule on expects. A `match` over `Cause`, `RunOutcome` or `Error` (all
  `#[non_exhaustive]`) already has a wildcard.
- **An application that calls `Engine::sweep_due` itself**, without
  `Engine::start`, calls `Engine::take_baselines` too, in a task of its own,
  as one may take long: a rule activated or edited is not swept until its
  baseline is recorded.
- **The pool and the session.** The pool needs two connections or more, for
  a baseline to renew its lease as it is read, and sqlx 0.8.2 or later. A
  `Session` leaves `application_name` as it finds it: the engine finds by it
  the read it cancels.
- **Tests.** A sweep asked for right after an activation is refused with
  `Error::BaselinePending`: call `Engine::take_baseline(rule)` in between,
  and `testkit::hold` or `testkit::release` after it.
- **TypeScript.** `Cause` and `RunOutcome` have one more alternative each: a
  `switch` over either adds it, and a host that words the log in a language
  of its own words the four keys above and `backtest.existing`.

## 0.26.0 — 2026-12-22

**Breaking: the schema's version 7**, and a change to the log's JSON.
What an application wired the engine with by hand — folding a run's log on
the server, reading the engine's tables for its lists and its tests,
writing money and dates for a locale, reading the writes an execute action
may run out of its own OpenAPI document — the crate and the Vue package do
now, with the same answers.

- **`Entry::Quiet` names its job's place**: `step` and `action` (`"0"`,
  `"send"`) beside `job` and `until`, so a run's log says which job waits
  for quiet hours to end without reading the jobs. An entry logged before
  0.26 reads with both empty. `LogEntry` is `Deserialize` too: what a host
  stores of a log reads back.
- **`RunView`** (`RunView::of`, `RunView::runs_of`) and the views it holds
  (`RowView`, `AiView`, `FiredView`, `JobView`, `JobMoment`,
  `DeliveryView`): a run's log folded as the Vue package's `runOf` folds
  it, field for field and in its JSON (camelCase, `started` and `finished`
  in milliseconds); the crate's tests write fixtures — a complete run, an
  AI's run, and a page of a partial run and a run with an entry about no
  row — the package's tests hold `runOf` and `runsOf` to. A row's `id` is
  its key as JavaScript writes it: a number past 2^53 is the double
  nearest it, in both folds.
- **`Engine::run_summaries(rule, &runs)`** (`RunSummary`, `JobSummary`): each
  run's cause, start, end and counts, how many of its jobs ended each way
  (`ended`, by their last outcome's kind: **`OutcomeKind`**, from
  **`Outcome::kind`**, in JSON its name) and how many have not
  (`unfinished`), and the first that failed for good (`failed`) — two
  statements however many runs, what they read growing with the jobs a run
  made and never with the rows it decided, what they answer with neither.
  `first` is the run's first entry the log still keeps. **`RunSummary::of`**
  makes the same of a run's whole log. **`Engine::run_jobs(rule, &runs,
  limit)`** (`RunJobs`): each run's first `limit` jobs by id, in the order
  of `runs`, and whether it made more (`more`) — one statement, bounded per
  run. **`Engine::waiting(rule)`**
  (`Waiting`): the follow-ups and approvals that wait.
  **`Engine::fired_since(&rules, since)`**: how often each rule fired, in
  one statement. **`Engine::rules_in(conn, &rules)`**, and `Engine::rule_in`
  public: rules read in the caller's transaction.
- **Schema version 7** (`engine::SCHEMA_VERSION`, `engine::migration(7)`):
  three indexes, no table changed — **`jobs_run`** on
  `magic_automations.jobs (rule_id, run, id)`, for `run_jobs` and the jobs
  not ended of `run_summaries`; and two partial indexes of
  `magic_automations.log`, **`log_run_ends`** `(run, id)` of the
  `triggered` and `finished` entries and **`log_run_actions`**
  `(run, (entry->>'job'), id)` of the `action` entries, for
  `run_summaries`.
- **`Grouped`**, a `Formatter` set up rather than written: a currency sign,
  thousands and decimal separators, and a `strftime` pattern for a date and
  a moment (`PatternError` for one that does not read). Money of a whole
  number is written whole however large; a double that is no number or of
  more cents than it holds exactly (2^53), and every other format, as
  `Neutral` writes it.
- **`Explain::summary`** (`PlanSummary`): a plan's execution time, rows,
  rows scanned sequentially and whether a conjunct runs in memory.
- With `utoipa`, **the schemas of what the engine answers**:
  `AutomationLogEntry` (an `AutomationEntry` `oneOf` by `kind`, each job
  and run outcome by `outcome`, a cause by `trigger`), `AutomationRunView`,
  `AutomationRunSummary`, `AutomationWaiting`, `AutomationListing`,
  `AutomationVocabulary`, `AutomationBacktest`, `AutomationDrafted` and
  `AutomationPlanSummary`, every type and property described.
- With `utoipa`, **`openapi::OfferedOperation`**: the writes of an
  application's own document an execute action may run
  (`OfferedOperation::of_document`) and the input each takes — its
  parameters by name, those its path declares for every operation and
  those named in `#/components/parameters/` among them, and its body under
  `openapi::BODY`; one with a `writeOnly` field however deep, or a `$ref`
  it cannot read, is held back. What of an input it does not take
  (`refusal`, `InputRefusal`, a body's fields read through
  `#/components/schemas/` and `allOf`) and which record it changes
  (`target`). `OperationInputs::offered` makes them the execute action's
  alternatives.
- **The `testkit` feature** (`testkit`), for `[dev-dependencies]` only:
  what an application's tests do to the engine's tables that the engine
  never would — `run`, `log`, `fired`, `hold`, `release`, `holds`,
  `age_jobs`, `next_tick`, `jobs_about`, `snapshot`.
- **Vue**: Spanish is built in (`builtinMessages.es`, every key), so a
  `locale` of `es` or `es-MX` is said in Spanish with no messages of the
  host's. A `JobView` keeps its `history` (`JobMoment`: each outcome and
  quiet-hours wait, in the order logged), and a quiet entry fills the
  job's `step` and `action`. A run's AI answer no longer carries the
  entry's `kind`.

Upgrading:

- **The schema.** A build of 0.26 refuses a database at version 6, and a
  build of 0.25 one at version 7. `engine::install` runs the step by
  itself; an application that runs the engine's steps in migrations of its
  own adds one running `engine::migration(7)`. The step builds three
  indexes, each locking its table against writes until it commits:
  `jobs_run` reads every job, and the two of the log read the run log's
  rows — under TimescaleDB, those of its chunks not compressed: a
  compressed chunk takes no index, and is read by its rule as before.
  Run it when the engine is not firing.
- **Rust.** A pattern that names every field of `Entry::Quiet`
  (`Entry::Quiet { job, until }`) adds `..`; an `Entry::Quiet` built by
  hand gives `step` and `action`.
- **TypeScript.** The package's `Entry` of `kind: 'quiet'` has `step` and
  `action` (strings, empty for an entry logged before 0.26): a host or a
  test that builds one adds them. A `JobView` has `history`
  (`JobMoment[]`): one built by hand adds it.
- **Spanish.** A host whose locale is `es` or `es-MX` sees in Spanish every
  key it did not word itself, where it saw English: its own messages still
  win, key by key. One whose `es` messages were the whole table can drop
  them.

## 0.25.1 — 2026-12-17

The `magic_fields` feature reads a field of several references
(`magic_fields` 0.1.2's `Rules::MultiReference`) as one fact of its owner's:
whether it holds any, read from `value_<kind>_id` as a single reference is.
0.25.0 made it no fact.

Upgrading: the feature needs `magic_fields` 0.1.2. Nothing changes in the
API, in what the catalogue reads or the linter finds, nor in the Vue
package.

## 0.25.0 — 2026-12-16

**Breaking: `magic_channels` 0.4.** The engine's traits — `Channels`, and
the `Mailer`, `WhatsApp` and `Chat` they hand back — and `Failure`'s
`From<SendError>` are `magic_channels` 0.4's, whose `SendError::Refused`
carries a `Refusal` (`kind`, `said`) instead of a `String`, so an
application can word a provider's refusal by its kind. Nothing the engine
does changes: a refusal is a `Failure` that is not transient, its reason
what the provider said.

Upgrading: an application depends on `magic_channels` 0.4 — two versions
of its traits do not meet — and builds a refusal as `Refusal::other(said)`
or `SendError::refused(kind, said)` where it wrote `Refused(said)`, and
reads `refusal.said` (or `SendError::refusal()`) where it matched
`Refused(said)`.
Nothing changes in what the catalogue reads or the linter finds, nor in the
Vue package.

## 0.24.1 — 2026-12-16

An application holds an owner's rules back without touching them.

- **`engine::Owners`** — `async fn run(&self, owner: &str) -> Result<bool, Failure>` — and **`Builder::owners`**: which owners' rules run now, as the application decides (a tenant whose subscription to the automations lapsed, say). The engine asks before an event (`Engine::handle`) runs an owner's rules — only when it has a rule listening — and before a sweep that came due (`Engine::sweep_due`, and the engine's own ticks) runs one, once per owner per pass and before its rules are read — every poll while a held-back owner's sweeps stay due, so it answers from memory. An owner held back runs nothing and logs nothing of it: its rules, versions, jobs and log stay as they are, and a sweep rule stays due, its tick untaken, so once the owner runs again it is swept once, at its latest tick — no tick of the time it was held back is swept on its own; an event handed meanwhile is not run later. A `Failure` fails the event, to be handed again, and leaves the owner's sweeps due for the next pass. A rule run or swept on request (`Engine::run`, `Engine::sweep`) and the jobs of firings already made are not asked about. Without one, every owner's rules run, as before.

Upgrading: nothing changes for a caller that gives no `Owners`. No schema change; the Vue package is unchanged.

## 0.24.0 — 2026-12-16

**Breaking: the schema's version 6.** A run that could not read a row is
kept beside the runs that fired, and pruned with them. A build of 0.24
refuses a database at version 5, and a build of 0.23 one at version 6.

- **`Engine::rule_runs(rule, before, limit)`**: the runs of a rule that fired or could not read a row they were set off for, the latest first, a page at a time — `before` the last run of the page before. A run that read its rows and fired nothing is not one of them; each run's log is still `Engine::log`.
- **Schema version 6** (`engine::SCHEMA_VERSION`, `engine::migration(6)`): the table **`magic_automations.unread`** — `rule_id`, `version`, `run`, `at` — holds each run that logged an `Entry::NotReadable`, once however many rows it could not read, written with the first entry, at its moment; and **`fired_run`**, an index of `magic_automations.fired` on `(rule_id, run DESC)`. `Engine::rule_runs` reads both by the rule through their indexes. The step fills the table from the log's `not_readable` entries (0.22 and later), each run at its first, finished or not.
- **`Engine::prune`** deletes the rows of `magic_automations.unread` before `before` too, and counts them: a run that could not read a row is kept as long as one that fired.

Upgrading: an application that runs the engine's steps in migrations of its own adds one running `engine::migration(6)`; `engine::install` runs it by itself. The step reads the whole run log for its `not_readable` entries — under TimescaleDB, every compressed chunk is decompressed to be read — then builds `fired_run`, which locks `magic_automations.fired` against writes from then until the step commits: run it when the engine is not firing. Nothing changes in what the catalogue reads or the linter finds, nor in the Vue package.

## 0.23.0 — 2026-12-16

Every field of a `magic_fields` table of values a fact of its owner's, read
from the column of its type.

- **The `magic_fields` feature** (off by default): **`fields::OwnerFields`** — the fields each owner has, as the application keeps them: **`fields::OwnerField`**, a `magic_fields::Field` of a subject, the list of the subject's rows in a table of values `magic_fields_create_values` created, and its words (`.name`, `.description`, `.label` of an option) — and **`fields::FieldFacts`**, the `OwnerFacts` that makes each a fact (`OwnerField::facts`): text, email and phone a text, integer and decimal numbers, yes or no a boolean, a date and a moment, a choice one of its options by id and listed by label, a multiple choice whether it holds any option and, per option named by its id in hex, whether it holds it, a reference whether it is set. Its public dependencies are `magic_fields` 0.1 and `uuid` 1.
- **`KeyedValue::native`** (`bool`, `.native()`; in JSON `"native": true`, left out when false): the value column holds the type and is read as it is, with no text parsed — a condition over a number or a date compares the column's value, found through the table's key, and a number its type cannot hold is null, as a text that is none is. The column's type is checked when the fact is defined: **`DefinitionError::NativeType`**, refused as **`InvalidCode::ValueColumnType`** (`value_column_type`).
- **`KeyedType::Timestamp`** (a moment, read natively alone: **`DefinitionError::MomentAsText`**, `value_column_type` too), **`KeyedType::Choice(Vec<KeyedChoice>)`** (options compared by **`KeyedChoice::value`** and listed by **`KeyedChoice::label`**) and **`KeyedType::Present`** (whether the record has a row of the key whose value is set: a boolean, never null).
- **`ListedFact::labels`** (`Vec<String>`; left out of the JSON when empty): a keyed choice's labels, in the order of its values.
- **`magic_automations_vue`**: `ListedFact.labels?: string[]`, `FactOption.labels` (`string[]`), **`valueLabel(fact, value)`**; `namesOf`'s `value` calls a keyed choice's value by its label unless the host says otherwise, and `FactCatalogue` lists the labels.

Upgrading: nothing changes for a caller without the feature: a `KeyedValue` read as text reads as before, and its JSON is the same. A `match` over `KeyedType`, `DefinitionError` or `InvalidCode` (all `#[non_exhaustive]`) already has a wildcard. What the package reads gained `labels?` on a listed fact and `value_column_type` among the refusals' codes; a `ListedFact` built by hand needs nothing new. The catalogue and the linter are unchanged.

## 0.22.1 — 2026-12-15

A rule says which of its owner's facts it names.

- **`Definition::owner_uses(facts, shared, owned)`**: the facts of `owned` (`OwnerFact`, an owner's keyed values) the rule names, in the order of `owned`, wherever `Definition::shared_uses` looks — its condition, its question to the AI and the facts it is told, every `{{…}}` of its actions, its follow-ups' rechecks — read off the engine's own parse: a path from the subject or through its relations, the value a method is called on included (`customer.region.startsWith('N')`), and nothing in a quoted text; and in the field and the filter of an aggregation, of a fact of the rule's own or a shared fact the rule names (`count(orders_by_customer).filter("express")` reads the owner's `orders.express`). Of two of `owned` of one subject and name, the first; an application-wide keyed value of the same name is not the owner's. An owner's fact a shared fact or a fact of the rule's own takes the place of is not named. What an application asks to say which of its own values a rule reads.

Upgrading: nothing changes for a caller; the Vue package is unchanged.

## 0.22.0 — 2026-12-15

A run says which rows it could not read, and a firing that told nobody
holds no row back.

- **`Entry::NotReadable`** (`{"kind": "not_readable"}`): a row an event or a request names that the run could not read — its reader may not see it, or it is gone — is logged as such, at its key, rather than as `Evaluated { holds: false, facts: {} }`; it is not evaluated and does not fire. **`Entry::Finished::not_readable`** (`u64`) counts them, apart from `evaluated`; a `finished` entry logged before 0.22 reads it as 0.
- A keyed read (`Scope::Keys`: an event's, a request's, a follow-up's recheck) evaluates the whole condition beside the facts instead of filtering by the part the database computes, so a row it reads whose condition is false is logged `Evaluated { holds: false }` **with its facts**, where it had none. It decides as the database did: a condition the database would compute and cannot evaluate (a null compared) does not hold, with no `error`. A sweep's read is unchanged.
- **`Outcome::NotReadable`**: a follow-up whose row its reader can no longer read says so, rather than `NoLongerHolds`; nothing more runs.
- A firing whose every job ended dead no longer counts toward the **cooldown** or the **most per hour**, for nobody was told; once one of its jobs is retried by hand (`Engine::retry`) it counts again. The same event or request handed again still fires once (`Entry::Repeated`). No schema change: the read uses the jobs' unique index.
- **`magic_automations_vue`**: `RowView.notReadable` (`boolean`) and `RunView.notReadable` (`number | null`); `jobStateOf` is `cancelled` for a follow-up that could not read its row; `RunLog` says both.

Upgrading:

- **`Entry::Finished` has a `not_readable` field**: match it with `Entry::Finished { evaluated, fired, outcome, .. }`.
- What the package reads changed (`vue/src/core/contract/`): `Entry` has `not_readable`, its `finished` has `not_readable: number`, `Outcome` has `not_readable`. A `finished` entry built by hand needs `not_readable`.
- A host that counted a run's unreadable rows among `evaluated` reads them in `not_readable`.
- New messages a host may reword: `log.not_readable`, `log.not_readable.count`, `log.outcome.not_readable`.

## 0.21.0 — 2026-12-15

Business events from more than one stream, registered by the application
with the subject they are about, where they name its rows and their owner.

- **`Builder::event(EventType)`** registers an event type with the engine: its subject, its words, **`EventType::key`** (`Option<EventKey>`, where it names the rows of its subject; `.key(EventKey)`) and **`EventType::owner`** (`Option<OwnerAt>`, where it names its owner; `.owner(OwnerAt)`). A rule listening to a registered type reads its rows at the type's key, whatever key it stored — by `Engine::handle` and by a backtest —, and a rule about another subject than the type's is refused when saved (`not_listed`, at `trigger.types[i]`) and, saved before the type was registered, each event, its run failed and logged. A type registered twice, one with a key and no subject, or a key or an owner at a pointer that is neither empty nor starts with `/`, panics. **`Engine::events()`** and **`Engine::event_type(ty)`** answer what was registered.
- **`OwnerAt`**: `Attribute` (the CloudEvents attribute `owner`, `ce-owner`) or `Body(pointer)` (a string, or a number as its digits, at a JSON pointer of the body); **`OwnerAt::read(attribute, body)`** reads it, `None` for none or an empty one. In JSON, `"attribute"` or `{"body": "/tenant"}`.
- `jetstream::Listener` reads the owner of an event whose type is registered with one where it says, and every other event's as before (`ce-owner`, or `Listener::owner`). **`Listener::source(stream)`** sources another stream too, from the moment it is first sourced; `Listener::filter` filters the stream named last. The engine's stream is brought to the streams named: one kept keeps its moment, one no longer named is taken out.
- A vocabulary's event types take `key` and `owner` (the Vue package's `Catalogue` too, and its fixtures say both); the AI is told neither.
- **`magic_automations_vue`**: `EventType` has `key?: EventKey` and `owner?: OwnerAt` (the type **`OwnerAt`** is exported). `useRuleEditor` keys every event rule by `eventKey` still: the engine reads a registered type at its own key, and the rule's key is for the other types it listens to.

## 0.20.0 — 2026-12-15

Schedules on some days of the week, and a sweep that fires at every run.

- **`Schedule::Daily { days: Weekdays, times }`**: a daily schedule runs on the days of the week it names, in the rule's time zone — `daily mon wed fri 09:00` — and on every day when it names none, as `daily 09:00` always has. **`Weekday`** (`Monday` … `Sunday`, `word()`: `mon` … `sun`) and **`Weekdays`** (`ALL`, `of(days)`, `contains`, `iter`, `is_empty`) are new; a schedule writes its days Monday first and leaves them out when it runs on all seven. A day named twice, a day after a time, or a `Schedule::Daily` whose `Weekdays` are empty is no schedule. The ticks of a sweep, its backtest's moments and its next tick skip the other days, across a change of the zone's clocks as before.
- **`Trigger::Sweep { schedule, fires: SweepFires }`**: which rows a sweep fires for — **`SweepFires::Entering`** (the default: those the condition became true of since the last sweep, as every sweep did until now) or **`SweepFires::EveryRun`** (every row the condition holds of, at every sweep). The cooldown, the most per hour, the most per run and quiet hours hold either; a row for which an earlier firing (a sweep's or a run's) has not finished yet — a message held by quiet hours, retried or not yet taken by the worker, a follow-up still waiting, an approval not answered — does not fire again until it has (its run logs `Entry::Repeated` with that firing's window): one chain per row at a time, so a night of sweeps sends one message in the morning, not one per sweep, and asks an approval once. The JSON is `"fires": "every_run"`; a sweep that fires on entering does not write it, and one stored without it reads as entering. **`Trigger::sweep(schedule)`** and **`Trigger::sweep_every_run(schedule)`** make one. A sweep that fires at every run keeps which rows are in the state all the same, so an edit back to entering does not fire again for the rows already in it. The published schemas (`AutomationSchedule`, `AutomationSweepTrigger`, the new `AutomationSweepFires`) and the AI's draft schema and prompt say both.
- **`magic_automations_vue`**:
  - `parseSchedule` and `scheduleOf` read and write a daily schedule's **`days`** (`When` of kind `daily` has `days: Weekday[]`, Monday first, all seven when it names none); **`WEEKDAYS`** and the type **`Weekday`** are exported, and `readWhen` gives `days` too.
  - `useRuleEditor` keeps a sweep's `fires` as its schedule changes, and gives **`fires`** and **`setFires(fires)`** (entering is not written) and **`toggleWeekday(day, on)`** (the last day is never taken away); `setDailyTimes` keeps the days. `WhenStep` draws the days and the choice.
  - The sentence says the days — "Every Monday, Wednesday, and Friday at 09:00" — and, for a sweep that fires at every run, "at every run while that holds" where one that fires on entering says "once each time that becomes true".
  - **`blocksHtml(body, values?)`**: a message's blocks as the HTML the crate sends by email, byte for byte (held to the crate's `src/engine/snapshots/blocks.html` by a test of the package), so a host previews what is sent rather than a copy of it. Each `{{…}}` `values` names is filled with its value as given — escaped, and in a button's link percent-encoded unless the link starts with it, as the crate does — and the rest is written back without spaces inside its braces (`{{ total }}` reads `{{total}}`).

Upgrading:

- **Breaking: the schema's version 5** (`sql/postgres/5.sql`): an index on `magic_automations.jobs` of the jobs not finished yet, by rule and row — no table is rewritten, though the index's build locks `jobs` against writes while it lasts. `engine::install` brings a database there; an application with migrations of its own runs `engine::migration(5)`. A build of 0.20 refuses a database at version 4.
- **`Schedule::Daily(times)` is `Schedule::Daily { days, times }`**, and **`Trigger::Sweep { schedule }` has a `fires` field**: match with `Trigger::Sweep { schedule, .. }`, and make one with `Trigger::sweep(schedule)`.
- The JSON of a rule may carry `trigger.fires` and a schedule with days: a reader of 0.19 refuses both. Stored rules read unchanged.
- The package's `When` of kind `daily` has `days`; one built by hand needs them (`[...WEEKDAYS]` for every day).
- New messages a host may reword: `sentence.when.weekdays`, `sentence.every_run`, `trigger.sweep.fires`, `trigger.sweep.entering`, `trigger.sweep.every_run`, `trigger.schedule.days`, `weekday.mon` … `weekday.sun`.

## 0.19.0 — 2026-12-15

A message written as blocks, delivered as HTML that reads on a phone, and
a notice that says what a message says.

- **`Content::Blocks { subject, body: Vec<Block> }`**, **`Block`** (`Heading { text }`, `Paragraph { text }`, `Table { rows: Vec<Row> }`, `Button { label, url }`) and **`Row { label, value }`** (`Row::new`). Every text of a block takes `{{…}}` and its formats. An email gets blocks as an HTML fragment of one column — every style inline, tables `width="100%"` and fixed layout with long values wrapping, no image, no script, no class — and as text beside it (a blank line between blocks, a row as `label: value`, a button as `label: url`); every value filled in is HTML-escaped. Any other channel gets the text. A button whose link, filled, is not `https://`, `http://` or `mailto:` fails its job for good.
- **`Action::Notify { audience, content: NoticeContent }`**: a notice says what a message says, written: **`NoticeContent`** (`Text { subject, text, html }`, `Blocks { subject, body }`) — its `subject`, required, the notice's title; never a template. `NoticeContent::content` is the same as a message's `Content`. **`Action::notify(audience, title, text)`** builds one of text. **`Notice::html`** (`Option<String>`) is the HTML of a notice written as blocks or with an HTML version. A notice stored as `{"do": "notify", "audience", "title", "body"}` still reads, as a text whose subject is the title, and is written back in the new shape.
- Checks: new `InvalidCode`s **`no_blocks`** (a message of no blocks, a table of no rows, at `actions[i].content.body` or `…body[j].rows`), **`link`** (a button's link that is no web page or address, at `…body[j].url`; one that starts with `{{…}}` is checked once filled). More than 64 blocks, or rows of a table, are `too_many`, at `…content.body` / `…body[j].rows`. A notice's blank title is `empty`, at `actions[i].content.subject`. A `{{…}}` a button's link starts with fills as the link itself; every other one in it is percent-encoded.
- The texts of written content are named by their own parts: `actions[i].content.subject`, `actions[i].content.text`, `actions[i].content.html`, `actions[i].content.body[j].text`, `…body[j].rows[k].label` / `.value`, `…body[j].label` / `.url`. A template's variables stay at `actions[i].content`. What is too long or too many in a content is named the same way when a rule is saved (`actions[i].content.html`, `actions[i].content.variables`, not `…content.text.html`, `…content.template.variables`).
- The AI draft schema asks for blocks or a short text, for a message and a notice alike, and no longer for free HTML; a draft with `html` is still read, checked and repaired alone. A notice's `subject` is required; a drafted notice without one keeps its text and says its title missing. The prompt says so.
- OpenAPI: `AutomationBlocksContent`, `AutomationBlock` (`AutomationHeadingBlock`, `AutomationParagraphBlock`, `AutomationTableBlock`, `AutomationButtonBlock`), `AutomationRow`, `AutomationNoticeContent` (`AutomationNoticeTextContent`, `AutomationNoticeBlocksContent`, `subject` required), and their `AutomationDraft…` twins; `AutomationNotifyAction` has `content` (an `AutomationNoticeContent`) in place of `title` and `body`.
- **`magic_automations_vue`**:
  - **`useBlocks(editor, path)`**: a message's or a notice's blocks — `start` (a text becomes its paragraphs; one with an HTML version, `hasHtml`, only with `{ dropHtml: true }`, and it says whether it did), `setSubject` (a notice's kept even blank, and said missing), `add(kind, at?)`, `remove`, `move`, `addRow`, `removeRow`, `moveRow`, `updateRow`, `textAt` / `setText` of a `BlockText`, `insert(at, fact, { format?, caret? })` (a fact's value put at the caret, the new caret returned), `problemAt` / `rowsProblem` / `partAt`, and `text`, what any channel but email gets.
  - Core: `BLOCK_KINDS`, `newBlock`, `addBlock`, `removeBlock`, `moveBlock`, `updateBlock`, `addRow`, `removeRow`, `updateRow`, `moveRow`, `insertValue`, `blocksOf`, `asBlocks`, `blocksText`, `isLink`. `problemsOf` checks blocks and notices as the crate does.
  - `setContentKind` takes `'blocks'`: a text becomes blocks keeping its subject and its paragraphs, and one with an HTML version is left as it is (`useBlocks().start({ dropHtml: true })` drops it); a notice keeps its title, and takes no template. `setContent` refuses a template on a notice and gives a notice left without a title a blank one; `newAction('notify')` is `{ audience: '', content: { text: { subject: '', text: '' } } }`. `ActionItem` edits a notice's title and text through its content, and offers blocks for a message and a notice (not while it has an HTML version), showing their text.

Upgrading:

- **`Action::Notify` has `content` in place of `title` and `body`**: build one with `Action::notify(audience, title, text)`, or match `content`. A `Notifier` reads `Notice::title` and `Notice::body` as before, and may read `Notice::html`.
- A part named `actions[i].title` / `.body` of a notice is now `actions[i].content.subject` / `.content.text`, and a message's text, at `actions[i].content` until now, is `actions[i].content.subject` / `.content.text`: a front end that maps refusals to fields follows.
- New messages a host may reword: `problem.no_blocks`, `problem.link`, `action.content.blocks`.
- What the package reads changed (`vue/src/core/contract/`): `Content` has `blocks`, `Action` `notify` has `content` (a `NoticeContent`), `InvalidCode` has `no_blocks`, `link`; `Block`, `Row` and `NoticeContent` are new.

## 0.18.0 — 2026-12-14

The Vue editor as logic: everything a host needs to draw each step with its
own design system, and the event key the application's alone.

- **`Operation::method`** (`Option<Method>`, `Method::Create` | `Method::Update`, builder `.method(…)`): what an operation does to its subject. A `create` makes a record of its subject from a rule about any subject: an AI draft's check accepts it on every rule, and the draft prompt says so. **`Vocabulary`** reads a catalogue's `groups` and leaves them, as its `facts`.
- **`magic_automations_vue`**:
  - `useRuleEditor` takes **`eventKey`** (`EventKey`, `'subject'` by default): where the application's events name their rows. Every event rule the editor opens or makes carries it — one stored with another is rewritten, and so is dirty — and `setEventKey` and `setKeyKind` are gone; `WhenStep` no longer draws the key, and `RuleEditor` takes an `eventKey` prop.
  - Each step said on its own: **`stepSentence`** (`when`, `only_if`, `ask`, `do`, `limits`, each a whole sentence), **`actionSentence(path)`**, and **`problemsInStep(step)`** (an action's problems included); core `stepSentences(sentence, say)`, `actionSentence`, and `Sentence.joined`. Each step has its own message, its parts as parameters, so a host words it apart from the whole sentence. The package's steps show their sentence (`.ma-step-sentence`).
  - One tree of choices: **`subjectChoices`** (the rule subjects in the host's **`Catalogue.groups`**, the rest last in a group of no name) and **`factChoices(subject?)`** (`fields`, the facts of each record a relation reaches as `related` branches, and the `calculated` facts of the rule and of its owner, `shared` marked); core `subjectGroups`, `factTree`.
  - The actions by intent: **`actionChoices`** — `communicate` (notify, send, document), `change` (each operation, where the catalogue lists them), `decide` (ask, follow-up, approval) — each with its label and description, an operation with an **`Operation.method`** offered as "Change this {the rule's subject}" (`update`) or "Create a {its subject}" (`create`, offered on every rule: `operationsOf` now includes the creates of other subjects), the record named by the new **`names.record`**; **`addChoice(parent, choice)`** adds one, its operation picked. Core `actionCatalogue`, `INTENTS`, `INTENT_OF`. `ActionList` draws its picker from it, grouped.
  - `useDescribe` gives **`phase`** (`idle`, `drafting`, `done`, `needs_input`, `failed`) and **`missing`**, what the draft left that is still missing (`gaps`, an editor's, when given), each with its `step`, its action's `path` and, given `t`, its `message`; given **`holds`** (an editor's new **`holdsDraft`**), `idle` once the editor drops the draft.
  - An `eventKey` whose body is no JSON pointer throws: it is the application's mistake, not a problem the person can fix.

Upgrading:

- **`setEventKey` and `setKeyKind` are removed**: pass `eventKey` to `useRuleEditor` (or `RuleEditor`) instead. The messages `trigger.key`, `trigger.key.subject` and `trigger.key.body` are gone.
- `ActionList`'s picker values are no longer action kinds; a host that drives it should call `addChoice` with one of `actionChoices`.
- New messages a host may reword: `intent.communicate`, `intent.change`, `intent.decide`, `action.execute.create`, `action.execute.update`, `sentence.step.when`, `sentence.step.when.enters`, `sentence.step.only_if`, `sentence.step.every_row`, `sentence.step.ask`, `sentence.step.no_ask`, `sentence.step.do`, `sentence.step.action`, `sentence.step.limits`, `sentence.step.no_limits`.
- The vocabulary the crate reads changed: `Operation.method` (`"create"` | `"update"`) and `Catalogue.groups` are read, where 0.17 refused both as unknown fields; `Operation::method` and `Method` are new.
- `names.record` defaults to the host's `names.subject`, not the raw subject.
- The `problem.pointer` message reads "… is no JSON pointer, which starts with /."

## 0.17.1 — 2026-12-11

PostgreSQL query-plan diagnostics for rules and standalone queries.

- **`Query::explain(executor, scope, at)`**: runs `EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON)` over the compiled parameterized SQL statement with its bound arguments and returns PostgreSQL's JSON plan array.
- **`Engine::explain(rule, at, timeout)`** and **`Explain`**: runs `Query::explain` for `rule`'s current version over `Scope::All` inside a rolled-back read-only transaction as the rule's session role (enforcing row-level security) with a clamped `SET LOCAL statement_timeout`, returning the JSON plan, whether `statement_timeout` (SQLSTATE `57014`) cancelled the query (`timed_out`), and the condition's `in_memory` conjuncts (`Query::in_memory`).

## 0.17.0 — 2026-12-10

Iterative AI rule drafting, optional HTML email bodies with safe variable escaping, `AND`/`OR` condition groups in the editor, and host customization slots across the Vue step components.

- **`Engine::describe_with`** (`owner`, `description`, `vocabulary`, `current: Option<&Definition>`): refines an existing rule or draft when `current` is `Some`, handing the current rule's JSON alongside the requested change as data in `DraftRequest::description` (and on **`DraftRequest::current`**) with refinement guidance in `DraftRequest::instruction` so untouched parts are preserved. `Engine::describe` delegates with `None`.
- **`Content::Text.html`** (`Option<String>`, `#[serde(default, skip_serializing_if = "Option::is_none")]`): optional HTML email body, validated for length and placeholders at `actions[i].content.html`, tracked and rewritten by `shared_uses` / `rename_shared`, included in the AI draft JSON schema and `AutomationTextContent` OpenAPI schema, filled with every interpolated `{{…}}` value HTML-escaped (`&`, `<`, `>`, `"`, `'`) while preserving template markup, and delivered via `magic_channels::Body::html`.
- **`AND` / `OR` conditions**: the AI draft prompt documents `||` alongside `&&`, and `magic_automations_vue` supports single-combinator `all` (`&&`) and `any` (`||`) condition groups (`Combinator`, `ConditionGroup`, `readConditionGroup`, `writeCondition(..., match)`), preserving mixed `&&`/`||` expressions as raw CEL text.
- **`magic_automations_vue`**:
  - `DescribeBox` renders without a nested `<form>` element, disables its textarea while drafting, exposes a `#busy` slot (`{ busy, cancel }`), accepts an optional external `state`, and `useDescribe` passes `{ signal }` (`DescribeContext`) to `describe` with `cancel()` support.
  - `WhenStep` exposes `#subject` and `#time-zone` slots (with current value, `update` handler, and `problem`); `DoStep` / `ActionList` / `ActionItem` expose `#email-preview` (`{ subject, text, html, path, update }`) for email text actions at any nesting depth; `RuleEditor` forwards all of them.
  - `OnlyIfStep` renders condition clauses (with an `All (AND)` / `Any (OR)` toggle when there are two or more clauses) above a collapsible `<details>` calculated-facts section and folds the optional AI yes/no gate inside the step (`AskStep` `embedded` prop) so `RuleEditor` renders four contiguous steps (`when`, `only_if`, `do`, `limits`).
  - `DoStep` / `ActionItem` render actions as numbered vertical step cards (step index, total count, summary `action.count`, and optional `action.<kind>.detail` subtitle from `messages`) and hide the `document` action option when `catalogue.documents` is an empty list.

Upgrading:

- **Breaking for Rust callers constructing `Content::Text` with struct literal syntax**: add `html: None` (or `html: Some(...)`). Serialized JSON without `"html"` reads back identically with `html: None`.
- **`RuleEditor` renders four steps instead of five**: the optional AI yes/no gate now lives inside `OnlyIfStep` (`data-part="ask"`), removing the standalone `data-step="ask"` step card; `AskStep` remains exported for standalone use.
- **`DescribeBox` no longer renders a `<form>` or `button[type="submit"]`**: hosts styling `.ma-describe form` or `.ma-describe button[type='submit']` should target `.ma-describe-body` and `.ma-describe-submit`.
- Hosts providing custom translations can add `condition.or`, `condition.match`, `condition.match.all`, `condition.match.any`, `describe.cancel`, `action.count`, `action.step`, and `action.<kind>.detail`.

## 0.16.0 — 2026-12-09

A drafted rule says what it lacks as data, names nothing an application
listed none of, has a schema of its own, and leaves absent the limits and
time zone its description does not state.

- **`Vocabulary::templates` and `Vocabulary::documents` are
  `Option<Vec<_>>`**, as `channels` is: `None` any name, `Some` those alone,
  and an empty list none — a message's template only one of its channel's.
  A draft naming a template of a channel with none, or a document when
  there are none, has it refused (`not_listed`) and the name emptied; the
  AI is told so, and its schema offers only an empty name. New
  **`Vocabulary::templates(..)`** and **`Vocabulary::documents(..)`** list
  exactly those (none, empty); `template` and `document` add one to the list.
- **`Missing::code`** (`Option<InvalidCode>`): why, as the check's code —
  of a part refused, and of a gap the checks found (`empty`,
  `no_action`); none of a question the AI asked, nor of a draft left out
  whole because it could not be made to check. **`Missing::unlisted`**
  (`Option<Unlisted>`): what a refused part named that the application
  does not have — **`Unlisted`** (`kind`, `name`), its **`UnlistedKind`**
  `subject`, `event`, `fact`, `audience`, `operation`, `document`,
  `template`, `variable` or `channel` — for a front end to word in its
  language rather than read `detail`, which stays the English reason.
- **`Invalid::unlisted`**: a rule refused for a fact or a subject that is
  not there names it too, in `Engine::create`, `edit` and `check`, and in
  its JSON (`"unlisted": {"kind": "fact", "name": "colour"}`, absent
  otherwise); `AutomationInvalid` has it (`AutomationUnlisted`,
  `AutomationUnlistedKind`). An empty subject or a malformed path
  (`customer..name`) names nothing, as it is no name; a path through a
  list names nothing either, as what it names is there. A
  channel refused now says which: "the owner has not set the channel
  `whatsapp`".
- **`Drafted::definition` is a `DraftDefinition`**: a rule's parts, whose
  texts and lists may be empty, with **`guards: Option<Guards>`** and
  **`time_zone: Option<String>`** absent when the description states none
  — told apart from a stated UTC or a stated "no limit" (`Some(Guards::default())`).
  The AI is told to leave them out unless the description states them.
  **`DraftDefinition::into_definition`** fills the engine's defaults (no
  limit, UTC).
- **`openapi`** (`utoipa`): `DraftDefinition` is **`AutomationDraftDefinition`**,
  its schemas the rule's but that a draft's own (`AutomationDraftAction`,
  `AutomationDraftNotifyAction`, `AutomationDraftContent`…) take an empty
  text or list, and its `guards` and `time_zone` optional with no default.
  `AiThresholds` bounds `AutomationDraftAiCondition.threshold` too;
  `OperationInputs` leaves the draft's execute action as it is, its input
  `AutomationDraftOperationInput`, any JSON within the bounds.
- **`magic_automations_vue`**:
  - `Drafted.definition` is a **`DraftDefinition`**, and `Missing` has
    `code` and `unlisted` (**`Unlisted`**, **`UnlistedKind`**).
  - `fill` keeps the editor's limits and time zone where the draft states
    none (**`draftedRule`**), and a refused gap that names what is not
    there is said by its kind and name (**`gapMessage`**: new messages
    `describe.unlisted.subject`, `.event`, `.fact`, `.audience`,
    `.operation`, `.document`, `.template`, `.variable`, `.channel`, each
    with `{name}`); any other gap with a `code` by the host's
    `refusal.<code>`, as a save refused is, else its English detail.
  - `Invalid` has `unlisted`, and a host's `refusal.<code>` is given its
    `{name}` and `{kind}` beside `{reason}` and `{part}`, of a save refused
    and of a gap alike (`refusal.unknown_fact`: "No existe el dato
    {name}").
  - A catalogue's `templates` or `documents` listed, even empty, are picked
    from a list (none to pick when empty); absent, a name is typed
    (`useRuleEditor`'s **`templatesListed`**, **`documentsListed`**).

Upgrading:

- **Breaking for a host whose vocabulary says "no templates" or "no
  documents" with an empty list**: an empty list used to be any name, and
  is none now. One that means any leaves the key out (`None`). A Rust
  caller reading `vocabulary.templates` or `.documents` reads an `Option`.
- **Breaking for a host that lists templates of some channels only**: the
  list is every template the application has, so a channel none of them is
  of has none — before, it took any name. A template of every channel has
  no `channel`; a host whose messages of a channel take any name leaves
  `templates` unsaid. The Vue editor follows: a channel with none listed
  offers an empty list, not a text field.
- **Breaking for a caller of `Engine::describe`**: `Drafted::definition` is
  a `DraftDefinition`, not a `Definition`; `guards` and `time_zone` are
  `Option`s — `None` is "the description states none", where the
  application puts its own (or `into_definition`, the engine's). A host
  that took `"UTC"` and `Guards::default()` for "not said" reads `None`.
  A host that builds a `Missing` (`non_exhaustive`, so only in the crate)
  is unaffected; one that matched `detail` for the refused name reads
  `unlisted` instead.
- A host of the Vue package that answers its own `Drafted` (a test, a
  demo) gives `definition` as a `DraftDefinition` (a `Definition` is one);
  one that rewords the package adds the `describe.unlisted.*` messages.

## 0.15.0 — 2026-12-08

The application decides the thresholds an AI condition may fire on, and
the editor's "Ask the AI" picks the facts it tells and the fields a yes
extracts as chips, and its least confidence on a slider bounded by them.

- **`Engine::builder(..).thresholds(RangeInclusive<f64>)`**: the
  confidences an AI condition's threshold may be when a rule is saved,
  both ends included — from 0 to 1 by default, and it panics on a range
  that is empty or not within 0 and 1. A rule saved with another is
  refused at `ask.threshold`, `InvalidCode::Threshold` ("a confidence is
  from 0.5 to 0.99"), by `Engine::create`, `Engine::edit`, `Engine::check`,
  `Engine::check_with` and `Engine::check_saving`. A rule saved before
  the range was narrowed still runs (a run takes any threshold from 0 to
  1), and is saved again — edited, or a shared fact it names renamed or
  changed — as long as it keeps the threshold its version had, as a fact
  of its own keeps a name a shared fact took after it. **`Engine::thresholds`**
  says them.
- **`Thresholds`** (`least`, `most`, `Thresholds::ANY`,
  `Thresholds::within(range)`, `contains`), and **`Listing::thresholds`**:
  `Engine::listing` gives the engine's, `Facts::listing` from 0 to 1.
  **`ListedRelation::columns`**: the subject's columns a relation joins
  on — a foreign key's, of a relation to one row — which tell an editor
  which fields are ids.
- `Engine::describe` tells the AI the range, and its schema bounds
  `ask.threshold` by it; a drafted threshold outside it is said
  (`ask.threshold`, refused) and made the nearest to 0.8 within it.
- **`openapi::AiThresholds`** (`utoipa`): a `Modify` that bounds and
  describes `AutomationAiCondition.threshold` as the engine checks it,
  `AiThresholds::new(engine.thresholds())`. A schema is a type's, the same
  in every document, so without it the document still says 0 to 1. The
  schema is one of what is sent and what is answered: a rule saved before
  the range was narrowed may hold, and keep, a threshold outside it.
- **`magic_automations_vue`**:
  - `AskStep` draws the facts the AI is told as chips, each named through
    `names` and taken out by its button, and a search that adds one
    (**`FactPicker`**, a combobox: the arrows move, Enter adds, Escape
    closes; **`useFactPicker`** under it). It offers the facts a condition
    can name but the ids — the numbers and uuids of the key's columns and
    of a foreign key's, of the subject and of every row a path reaches
    (**`factsToTell`**, **`namesARow`**); a key in words, a code or a
    status, is offered — searched by name and path, case and accents aside
    (**`searchFacts`**). An `ask` action's facts are picked the same way.
    The question's "Insert…" offers the facts the AI is told, the only
    ones it may quote.
  - What a yes extracts is chips too, one added at a time and each taken
    out by its button (`useRuleEditor`'s **`addAskField`**,
    **`removeAskField`**).
  - The least confidence is a slider (`input type="range"`, step 0.01)
    over the listing's thresholds, as far as a threshold the rule kept
    outside them (**`thresholdScale`**), a slide the nearest of them
    (**`slideThreshold`**), its value beside it to two decimals (an
    `<output>`, **`confidence`**). `useRuleEditor` has **`thresholds`**
    and **`tellable`**; `startAsk` starts at 0.8, or the nearest the
    thresholds allow (**`thresholdsOf`**, which reads 0 to 1 of a listing
    that says none, **`withinThresholds`**). `problemsOf` refuses a
    threshold outside the listing's, but the one the saved version had.
  - New messages: `ask.fields.add`, `tell.none`, `tell.add`,
    `tell.no_match`, `tell.remove` (`{name}`), `tell.remove.mark`;
    `problem.threshold` says `{least}` and `{most}`; `problem.untold_fact`
    says "add it" for "tick it".

Upgrading:

- **Breaking for a host that builds a listing by hand** (a test, a demo, a
  catalogue it keeps): the package's `Listing` has `thresholds` and each
  `ListedRelation` its `columns`. What the crate serializes has both.
- A host that rewords the package (`messages`) adds the new messages and
  gives its `problem.threshold` the range; one that styles `AskStep`
  styles `.ma-fact-picker` (`.ma-chips`, `.ma-chip`, `.ma-chip-label`,
  `.ma-chip-remove`, `.ma-fact-search`, `.ma-fact-options`,
  `.ma-fact-option[aria-selected]`), `.ma-ask-fields` (its chips, and
  `.ma-chip[data-invalid]`) and `.ma-threshold` (`input[type="range"]`,
  `.ma-threshold-value`) in place of its checkboxes and its text and
  number fields.
- An application that refused thresholds out of its range itself builds
  the engine with `.thresholds(..)` and lays `openapi::AiThresholds` over
  its document instead. A Rust caller that matches `Listing` or
  `ListedRelation` exhaustively is unaffected: both are `non_exhaustive`.

## 0.14.0 — 2026-12-08

What became of the messages the engine sent: each carries its job's
reference, and a status its provider posts of it is recorded against the
job and said in the run log, never going back.

- **Every message an action sends carries its job's reference**, as its
  `magic_channels` `Message::reference`: email, WhatsApp and chat, through
  `Channels`. **`JobId::reference`** writes it — `automations:job:` and the
  job's id (`automations:job:42`), at most 35 characters — the same however
  often the job runs, and **`JobId::from_reference`** reads the job back,
  `None` for any other text. Not the job's idempotency key, which may be
  longer than a provider keeps (Zoho keeps 100 characters, and refuses a
  longer reference) and does not read back unambiguously: the job's id
  names it, one to one.
- **`Origin::reference`**: the reference of the job a notifier, a write or
  a document is asked for, for a `Notifier` or an `ActionExecutor` that
  sends a message of its own to set on it; `None` for the AI condition's
  question, which is no job's.
- **`Engine::record_delivery(owner, update)`**, of a `magic_channels`
  `DeliveryUpdate`: the status of the message of the owner's job its
  reference names becomes the job's (**`Job::delivery`**, a
  **`Delivery`**: `sent`, `failed`, `delivered`, `read`), and the run log
  says so, **`Entry::Delivery`** (`job`, `step`, `status`, `message_id`,
  `at` — the provider's moment, where it gives one; the entry's own is
  when it was told — and `reason`) in the job's run. A status never goes back: each replaces only
  those before it in that order, so a read posted before the delivery
  keeps the message read, a status posted twice is logged once, and a
  failure posted after the delivery is not believed. Whether it was
  recorded: not for a reference that is no job's (a message of the
  application's own), a job of another owner's or one `Engine::prune`
  deleted, nor a status no further than the job's. A reference names one
  message: statuses of several messages given one job's reference are
  taken as one message's.
- `Engine::retry` forgets the job's delivery: what a retried job sends is
  a new message.
- **`Engine::job(owner, job)`**: one job of an owner's — its run, rule,
  version, row, step and status — `None` for another owner's or a pruned
  one.
- The provider's id of a message is logged with its statuses
  (`Entry::Delivery::message_id`), not when it is sent: a `magic_channels`
  0.3 send answers nothing but whether the provider took it.
- **Breaking: the schema's version 4** (`sql/postgres/4.sql`):
  `magic_automations.jobs` gains `delivery`, a `text` null until a status
  is recorded — no table is rewritten. `engine::install` brings a database
  there; an application with migrations of its own runs
  `engine::migration(4)`. A build of 0.14 refuses a database at version 3.
- **`magic_automations_vue`**: the type `Delivery`, and `Entry` has
  `{ kind: 'delivery' }`. `runsOf` gives each job the furthest status its
  log tells (**`JobView.delivery`**, a **`DeliveryView`**: `status`,
  `messageId`, `at`, `reason`), whatever order the entries come in —
  afresh after the job is retried by hand (`retrying` of attempt `0`) — and
  `jobStateOf` says `failed` of a job whose message did not get through.
  `RunLog` says it beside the job (`log.delivery.sent`, `.delivered`,
  `.read`, `.failed`, and `log.delivery.failed.reason` with `{reason}`),
  and `useRunLog` has **`sayDelivery`**. **`RunView.partial`**: a run of
  which the entries hold only what was logged after its start — a status
  posted days later, on the first page of a rule's log — which `RunLog`
  says is further back (`log.partial`) rather than still running.
  Upgrading: a host that switches over `Entry.kind` or builds a `JobView`
  or a `RunView` by hand has one case, or one field, more.

## 0.13.0 — 2026-12-08

A shared fact renamed without a new version of the rules that name it,
approvals answered in the application's transaction and listed by owner,
and a row's own columns in a calculated fact's formula.

- **Breaking: a shared fact renamed renames it in place.**
  `Engine::rename_shared_in` no longer saves a new version of each rule
  that names the fact: each version of each such rule is renamed where it
  is and keeps its number, so nothing that runs changes — its follow-ups
  and approvals that wait are not cancelled (before: `new_version`), and
  what the application tied to the version (a test, a firing's window)
  stays tied to it. The jobs of a renamed version that have not run —
  pending, waiting, running or dead — are renamed with it, in what they
  say and in the facts they were filled with, so an approval approved
  after the rename fills what it approves under the new name. An earlier
  version with a fact of its own of the new name keeps the old one, as an
  archived rule's current version does. A run that read a rule before the
  rename fires nothing more, `RunOutcome::Superseded`, as one that read a
  version since replaced. Upgrading: a host that counted on the rename's
  new version (to cancel what waits, or to number the change) reads the
  rename off the version instead.
- **`Version::renamed`** — a list of **`Renamed`** (`subject`, `from`,
  `to`, `by`, `at`): the shared facts renamed in a version since it was
  saved, in order; `by` is the `by` given to `rename_shared_in`.
- **Breaking: the schema's version 3** (`sql/postgres/3.sql`):
  `magic_automations.versions` gains `renamed`, a `jsonb` list, `'[]'` by
  default, and `magic_automations.rules` gains `renames`, an `int`, `0` by
  default, which a firing holds to tell a rename that came after its run
  read the rule — no table is rewritten. `engine::install` brings a database
  there; an application with migrations of its own runs
  `engine::migration(3)`. A build of 0.13 refuses a database at version 2.
- **`Engine::approve_in(conn, job, by)`** and **`Engine::reject_in(conn,
  job, by)`**, in the application's transaction, as 0.10.0's
  `activate_in`: the answer, its log entry and the jobs of what it
  approves commit with what the application records, or not at all.
  `approve` and `reject` are each in a transaction of its own, as before.
- **Breaking: an approval whose time is over is answered no more**, even
  before `Engine::work` gives it up: `Error::Job(job, "answered")`, as an
  approval answered or cancelled already. Before, one answered in the
  moments between its expiry and the next `work` ran what it approved.
- **`Engine::waiting_approvals(owner, after, limit)`**: the approvals of
  an owner's rules that wait — neither answered, expired nor cancelled —
  in the order they were made, a page of `limit` after the job `after`;
  each a **`WaitingApproval`**: its `job`, `rule`, `rule_name`, `version`,
  the row's `key`, and its notice's `audience`, `title` and `message`,
  filled as they were for the notice, and `expires_at`. An application's
  inbox of approvals, answered with `approve_in` and `reject_in`.
- **`Formula::Field`** (`{"field": "total"}`, built with
  `Formula::field`): a column of the subject's own row in a calculated
  fact's formula, so that `difference = charged - total` is a fact like
  any other (`difference > 500.0`), computed in the database with the row.
  `Facts::define` and a rule's check refuse a field that is no column of
  the row — a path through a relation, a keyed value, a fact — with
  **`DefinitionError::Field`** (`unknown_field`), and one that is no
  number where arithmetic takes it with
  **`DefinitionError::FieldNotANumber`** (`not_a_number`), at the part
  (`facts[0].formula.subtract[1].field`). A field alone is a fact of its
  type. **`Formula::fields`** lists the fields a formula names. A formula's
  most terms (16) counts its fields. `Engine::describe` is told of it.
- **The `utoipa` feature**: `AutomationFormula` has `field`;
  **`AutomationVersion`** has `renamed`, of **`AutomationRenamed`**; and
  **`AutomationWaitingApproval`**, for an application that answers the
  approvals that wait.
- **`SharedFact::switched_off`** (`switched_off`, and the builder
  `SharedFact::switched_off`): how many of the rules `SharedFact::rules`
  counts — every rule that names the shared fact, the one being edited
  among them — a change to it switches off, as the application decides,
  for an editor to say before it is changed. The engine reads nothing of
  it, as of `rules`; the `utoipa` schema has it.
- **`magic_automations_vue`**: when the host says `SharedFact.switched_off`,
  the warning before a shared fact other rules use is changed is the new
  **`calculated.shared_warning_off`** (or
  **`calculated.shared_warning_all_off`**, where no copy is offered): a
  whole message with `{off}` beside `{n}` and `{count}` (`… used by 3
  rules, this one included, …; 2 of the 3 will be switched off until
  tested`). Unsaid, the warning is `calculated.shared_warning`, as before.
- **`magic_automations_vue`**: the types `Renamed` and `WaitingApproval`,
  and `Version.renamed` (required); `Formula` has `{ field }`.
  `RuleVersions` says what was renamed in each version
  (`versions.renamed`, the facts by the host's `names`, which it now
  takes), and `log.finished.superseded` says a rename too.
  The fact builder offers a term that is a field of the rule's own row
  (`calculated.term.field`, `calculated.column`): any of its columns, and
  a number where the term is a side of arithmetic (**`columnsOf`**,
  **`columnOf`**, **`newField`**); its checks refuse a field as the crate
  does (`problem.unknown_field`, `problem.not_a_number`), and the sentence
  names the field. Upgrading: a `Version` the host builds by hand needs
  `renamed`.

## 0.12.0 — 2026-12-07

Formats in a rule's text: `{{balance | money}}`, written as the
application writes money; and an event runs, and a backtest reads, only
its owner's rules and events.

- **`{{path | format}}`**: a placeholder may ask its fact written as a
  **`Format`** — `number`, `money` or `percent` of an `int` or a `double`
  (`percent` of a fraction: `0.155` is 15.5 %), `date` or `datetime` of a
  `timestamp`, in the rule's time zone. `{{path}}` is written as before. A
  format is asked of a fact of the row, never of what the AI or an action
  said, and the AI is told the fact as any it quotes. A null fact is
  written as nothing.
- **`Formatter`**, given by **`Builder::formatter`**: asked, as an action's
  texts and a question to the AI are filled, to write each formatted fact
  for the rule's owner, once per fact and format of the texts filled
  together. It is given a **`Formatting`**: the owner, the format, the
  value and, for a timestamp, the offset of the rule's time zone at that
  moment (`utc_offset`, 0 for a date field, which is its own day whatever
  the zone). A transient `Failure` is retried as any action's. Unless the
  application gives one, the engine's is **`Neutral`**, which writes for
  no locale: `48320.5`, `48320.50`, `15.5%`, `2026-12-07`,
  `2026-12-07T09:30:00-06:00`.
- **`InvalidCode::UnknownFormat`** (`unknown_format`) for a format that is
  none, **`InvalidCode::FormatType`** (`format_type`) for one asked of a
  fact it does not write — money of a text, a date of a number, any format
  of what the AI said — at the part of the text: a rule is refused when it
  is saved, and never fails at run time for its format. A text that held a
  `|` inside its braces named no fact, and was refused before: no rule
  saved reads otherwise now.
- A shared fact renamed (`Definition::rename_shared`) is renamed in a
  formatted placeholder too, its format kept, and
  `Definition::shared_uses` finds it there.
- The AI that drafts a rule (`Engine::describe`) is told the formats.
- **Breaking: an event is its owner's.** `Event` has an `owner`, as
  `Rule::owner` names them, and `Event::new(owner, id, ty, body)` takes it
  first. `Engine::handle` runs only that owner's active rules of the
  event's type: before, it ran every owner's, and each logged the event.
  With the `jetstream` feature, the `Listener` reads the owner from the
  CloudEvents extension attribute `owner`, the header `ce-owner`
  (**`jetstream::OWNER_HEADER`**), percent-encoded as every `ce-` header,
  or as **`Listener::owner`** reads it off the message — a token of the
  subject, for a publisher that names the tenant there, as a magic_events
  0.2 relay can and writes no `ce-owner`. A message with no owner, or an
  empty one, is acknowledged, logged, and handed to no rule. Upgrading:
  give every `Event` its owner, and either publish `ce-owner` on every
  event of the stream the `Listener` sources or tell it where the owner
  is with `Listener::owner`.
- **Breaking:** `History::events(owner, types, from, to)` is given the
  rule's owner (`Rule::owner`) first, and answers that owner's events
  alone: a backtest counts each event among its `moments` and holds them
  to `Builder::most_moments`, so another owner's events disclosed that
  owner's activity and could push this owner's test past the limit. The
  backtest drops an event whose `owner` is not the rule's all the same.
  Upgrading: add `owner: &str` before `types`, and return only that
  owner's events, each with its owner.
- **Breaking: magic_channels 0.3** (from 0.1). `Channels` answers
  magic_channels' `Mailer`, `WhatsApp` and `Chat`, so an application moves
  to magic_channels 0.3 with this release: two versions' traits are two
  traits. 0.2 and 0.3 add to its API — `Message::reference`, the webhook
  traits, and `SettingsCheck`, none of which the engine asks — and 0.3 makes
  a Meta answer with a 4xx that says Meta is down, overloaded or rate
  limited `SendError::Failed` rather than `Refused`: a `Send` action
  refused so is now a transient `Failure`, retried as any. Upgrading:
  `magic_channels = "0.3"`.
- **`magic_automations_vue`**: the type **`Format`**, generated from the
  crate's, and **`FORMATS`**, `formatsOf`, `formatTakes`, `formattedIn`
  and `pieceText`; a `Piece` of a text carries its `format`, and
  `placeholdersIn` gives the names a text fills, a formatted one's without
  its format. The checks refuse a format as the crate does
  (`problem.unknown_format`, `problem.format_type`); a text's “Insert…”
  offers a number or a moment as it reads and as each of its formats
  (`text.as_read`, `format.<format>`, and the editor's `formatsByFact`); the
  sentence says a formatted fact as one (`sentence.format.<format>`:
  `balance as money`), and a shared fact or a rule's own fact renamed
  keeps its format.

## 0.11.0 — 2026-12-04

The schemas of an application's OpenAPI document, a code on every refusal,
and a rule renamed.

- **The `utoipa` feature**: `utoipa::ToSchema` for `Definition`, `Saving`,
  `Rule`, `Version`, `Invalid`, `InvalidCode`, `RuleId`, `RuleStatus` and
  every type a rule holds — triggers, event keys, schedules, intervals,
  times of day, guards and quiet hours, the question to the AI, every
  action, channels and contents, calculated and shared facts, formulas,
  aggregations, functions and windows. Each schema is named
  `Automation…`; every type and property is described; every text, number
  and list sent is bounded as the engine checks it, the bounds its own
  constants; an interval, a window, a schedule and a time of day are text
  patterned to the engine's ranges; a trigger (`on`) and an action (`do`)
  are a `oneOf` of named alternatives with a discriminator mapping, what
  runs after an action a `$ref` back to `AutomationAction`; a formula and a
  content, whose JSON is an object of one key, are objects of exactly one
  property.
- **`openapi::OperationInputs`**: the input of each operation an execute
  action runs, laid over a document (`utoipa::Modify`), so that an execute
  action is one alternative per operation, told apart by `operation`, and
  the document holds no free-form object. Unsaid, an operation's input is
  any JSON within the bounds (`AutomationOperationInput`).
- **`Invalid::code`** — **`InvalidCode`**, a snake_case code beside `part`
  and `reason` for every refusal the crate makes (`unknown_key`,
  `missing_key`, `unknown_variant`, `two_variants` and `malformed` for JSON
  that does not read; `unknown_fact`, `condition`, `too_long`,
  `no_action`… for a rule that does not check; `not_listed` for what a
  drafted rule names that the application does not list), so that a front
  end words it in its language. `Invalid` serializes as `{"part", "code",
  "reason"}`.
- **`Engine::rename_in(conn, rule, name)`**, in the application's
  transaction: the name is checked as a create checks it; refused with
  `Error::NameTaken` when another live rule of the owner has it — by the
  unique index too, when the transaction's snapshot predates that rule —
  and with `Error::Archived` for an archived rule. It holds the owner,
  saves no version and cancels nothing; it answers the rule renamed.
- **`engine::LONGEST_NAME`**: a rule's name is 255 characters at most, in
  a create and a rename (`too_long`).
- A rule saved holds no text longer than 10 000 characters and no list or
  object of more than 64 items, an operation's input and its keys
  included: a refusal says `too_long` or `too_many` at the part. A rule saved before is read
  and run as it was.
- **`Cause::Empty`**: an empty condition, recheck or filter is refused as
  empty (`empty`), rather than with the parser's message. An interval, a
  window, a schedule or a time of day that does not read is refused as
  `interval`, `window`, `schedule` or `quiet_hours`, as the package says it.
- **`magic_automations_vue`**: `Invalid` carries `code`, and the type
  `InvalidCode` is generated from the crate's; a `Problem`'s `code` is a
  **`ProblemCode`** — the crate's, or one that says more of it
  (**`REFINED`**, **`crateCode`**), the package's checks held to say the
  crate's code where the crate refuses (`fixtures/verdicts.ts`, checked as
  a save is). It refuses a list of more than **`MOST_LISTED`** (64) items,
  and an operation's input too big, as the crate does; `problem.too_many`
  says any such list, and `problem.too_many_actions` (refining `too_many`)
  a rule of too many actions. The editor
  says the server's refusal by `refusal.<code>` when the host gives that
  message, its reason otherwise.

## 0.10.0 — 2026-12-04

Rules archived and restored, the causes of a cancellation typed, and the
switches run in the application's transaction.

- **`Engine::archive_in(conn, rule, by)`**, in the application's
  transaction, so that what it records of the archive commits with it: the
  rule is inactive; every job it has not run — follow-ups, approvals that
  wait, retries — is cancelled; a sweep of it under way loses its lease and
  fires nothing more; no event, sweep, request, follow-up or approval runs
  it; and its name is free for another rule of its owner. A rule archived
  already is refused (**`Error::Archived`**), as are activating, running,
  sweeping, editing it and retrying a job of it by hand.
- **`Engine::restore_in(conn, rule)`** brings an archived rule back,
  inactive; **`Error::NotArchived`** for a live one, **`Error::NameTaken`**
  when a live rule of the owner has its name. Both hold the owner
  (`Engine::lock_owner`) and answer the rule: the README says how an
  application restores, in the same transaction, the archived shared facts
  the rule names (`Definition::shared_uses`).
- **`Rule::archived_at`**, **`Rule::archived_by`**, `Rule::is_archived`.
- **`Engine::activate_in`** and **`Engine::deactivate_in`** take the
  application's transaction; `Engine::activate` and `Engine::deactivate`
  are the same, each in a transaction of its own.
- A job running as its rule is deactivated or archived leaves nothing to
  run: what runs after it is cancelled, a failure that would have been
  retried cancels it, and an approval it asked for is cancelled. An
  approval answered as its rule is deactivated or archived waits for it,
  rather than deadlocking with it.
- **`RunOutcome::Archived`**: a run whose rule was archived while it ran.
  A sweep cut short says why — `Archived`, `Deactivated` — rather than
  `LeaseLost`, which is now only another sweep taking the rule; and a sweep
  asked for takes no inactive or archived rule (`Error::Archived`,
  `Error::Inactive`).
- `Engine::rename_shared_in` renames the shared fact in the owner's
  archived rules too, unchecked (what else they name may be archived with
  them), and an archived rule whose own fact has the new name keeps the old
  one: an archived rule never keeps a rename from happening.
- **Breaking:** `Outcome::Cancelled { cause, detail }` —
  **`CancelCause`** (`new_version`, `deactivated`, `archived`), what a front
  end words in its language, and the failure a cancelled retry would have
  run again for — replaces `Outcome::Cancelled { reason }`. A cancellation
  logged by an earlier version is read with its cause.
- **Breaking:** `Rule` and `LogEntry` are no longer built from a row
  tuple: their `From` / `TryFrom` implementations were how the engine read
  its tables, and are gone.
- **Breaking:** `Engine::rules(owner, status)` lists the live rules
  (**`RuleStatus::Live`**) or the archived (`RuleStatus::Archived`).
- **Schema version 2** (`engine::migration(2)`): `rules.archived_at` and
  `rules.archived_by`; a rule's name is unique among its owner's rules that
  are not archived; an archived rule is inactive. `engine::install` brings
  a database of version 1 there; an application with migrations of its own
  runs step 2 in one.
- **`magic_automations_vue`**: `Rule` carries `archived_at` and
  `archived_by`; a rule's state is `archived` (`state.archived`);
  `RuleList` keeps the live rules or the archived (`status`, as
  `useRuleList`'s `status`, `statusOf`, the type `RuleStatus` generated
  from the crate's), and shows an archived one a restore button when
  `restorable` — its own slot, `restore` — which emits `restore`
  (`list.restore`). The run log says a cancellation by its cause.
  **Breaking:** `log.outcome.cancelled` is
  `log.outcome.cancelled.new_version`, `.deactivated` and `.archived`, with
  `log.outcome.cancelled.detail` (`{cause} It had failed: {detail}`) when it has a
  detail; `log.finished.archived` is new.

## 0.9.0 — 2026-12-04

Facts an owner declares of its own: the fields a tenant adds to its
records, kept as rows of a key/value list rather than columns, offered to
its rules, its editor and its AI drafts — and to no other owner's.

- **`KeyedValue`** (`KeyedType`: text, integer, decimal, boolean, date, a
  list of options) — a fact read by key from a related list: the row of
  `list` — many-to-one relations, then one one-to-many relation, over a
  foreign key or a reference a view declares — whose `key_column` is
  `key`, its `value_column` read as the type declared; nullable.
  **`Facts::define_keyed`** defines one, checked against the catalogue:
  the list, both columns, the key a value of its column's type
  (`DefinitionError::NotOwnList`, `DefinitionError::NotAColumn`,
  `DefinitionError::KeyType`). A condition reads it as a field of its type,
  a list's options its values; it is a parameterized correlated subquery
  of the statement, so a condition over it, an aggregation's `field` and
  an aggregation's `filter` that name it are computed in the database. It
  is no aggregation's `time`.
- **The stored text is read as the type in SQL, and a text that is not one
  is null**, never an error of the statement: one bad value does not stop
  a sweep. An integer is `[+-]digits` within a bigint, a decimal a number
  with an exponent of two digits at most, a boolean `true`/`false`,
  `t`/`f`, `yes`/`no`, `y`/`n`, `on`/`off`, `1`/`0`, a date `YYYY-MM-DD` of
  the calendar (midnight UTC, as a date field). Of two rows with the key,
  the one last in the list's primary key is read.
- **`OwnerFact`** (a subject, a name, a `KeyedValue`) and the
  **`OwnerFacts`** trait, `Builder::owner_facts`: the engine asks for an
  owner's wherever it checks, saves (`Engine::create`, `edit`,
  `create_in`, `edit_in`, `rename_shared_in`, through their transaction),
  runs, sweeps, follows up, backtests and describes for that owner, and
  reads its rules with them alone. A fact no longer declared is no fact: a
  rule that names it is refused at `condition` naming it, and its runs
  fail saying so, without a retry.
- **Names**: an owner's fact with a field's, a relation's or a defined
  fact's name of its subject is none, and of two of one subject and name
  the first is read; **`Engine::check_owner_fact`** says so, and refuses
  another of the owner's facts' and a shared fact's name of its subject,
  for an application to ask before it keeps a field (`name`, `value.list`,
  `value.key`…). A shared fact of its subject and name takes its place —
  even one that does not check; no shared fact is created with an owner's
  fact's name (`create[i].name`), one changed keeps its place — and so does
  a fact of a rule's own, which is not saved with one's name
  (`facts[i].name`) unless the version it follows had it already. A fact
  whose formula reads a name another took the place of is checked against
  what took it.
- **`Engine::listing(owner)`**: the catalogue's facts and the owner's
  (`FactKind::Keyed`, typed, described, a list's options its `values`),
  but one a shared fact takes the place of — what an editor lists for that
  owner. **`Engine::owner_facts`** reads an owner's through a connection or
  the transaction that saves; **`Engine::facts_for`** is the facts an
  owner's rules are read with, for `Definition::shared_uses` and
  `rename_shared`.
- **`Engine::describe`** tells the AI the owner's facts — names, types,
  descriptions, a list's options — among the facts of their subjects, and
  checks the draft with them.
- **Breaking:** `Engine::check_with`, `Engine::check_shared` and
  `Engine::check_saving` take the owner's facts (`&[OwnerFact]`) after its
  shared facts; `&[]` for an owner that declares none. `check_shared`
  refuses a shared fact an owner's fact has the name of, as one made; a
  change of one that takes such a fact's place is checked with
  `check_saving` (`update`).
- **`magic_automations_vue`**: a fact of kind `keyed` is offered in every
  picker as a field of its subject; a list's options are the values a
  condition picks; a calculated fact aggregates it and filters by it, and
  never goes by it as a window's time (`rowFieldsOf`, `isTime`). The
  catalogue names the kind «Custom» (`facts.kind.keyed`).

## 0.8.0 — 2026-12-04

Shared calculated facts: a calculated fact made inside a rule is the
rule's alone, or used in every rule of its owner. The application keeps
the shared ones, as it keeps everything else of its owners; the crate
checks them, reads every rule with its owner's, finds and renames them in
a rule, and the editor makes, shares, changes and copies them without
leaving the rule.

- **`SharedFact`** (a subject, a name, a `Formula`, a description, and the
  number of rules that name it, for an editor) and the **`SharedFacts`**
  trait, `Builder::shared_facts`: the engine asks for an owner's shared
  facts — through a connection of its own, the transaction that saves a
  rule when one does — when it saves one of its rules and each time one
  runs, so a shared
  fact changed changes every rule that names it from its next run — no new
  version of any of them — and its backtests, which test the past with the
  facts as they are now. A rule names one as it names any fact: `spent_30d`
  on its subject, `customer.spent_30d` through a relation. One that no
  longer checks is none, and a rule that names it fails its runs, saying so.
- **A fact of a rule's own takes the place of a shared fact of its subject
  and name** in that rule: when it runs, it is the one read. Saved, a fact
  of a rule's own may not have a shared fact's name — refused at
  `facts[i].name` — unless the version the rule follows had it already,
  before the shared one came.
- **`Saving`** — a rule, and the shared facts it creates and those it
  changes, as an editor sends them — and **`Engine::check_saving`**, which
  checks it whole against the owner's shared facts and answers them as they
  will be once saved, each refusal at its part (`create[0].name`,
  `update[0].subject`, `update[0].formula.aggregate.window`,
  `definition.condition`); a shared fact changed keeps its subject.
  **`Engine::check_shared`** checks one shared fact against the others: its
  name unique among them, no field, relation or fact of its subject, its
  formula as `Facts::define` checks one. `Saving::from_json` reads one
  strictly.
- **`Engine::create_in` and `Engine::edit_in`** save a rule in a
  transaction of the application's, checked against the owner's shared
  facts as they will be once it commits, read once the transaction holds
  the owner (**`Engine::lock_owner`**, which every save and rename of the
  owner's rules holds, so that none comes between what was read and what
  is saved): the shared facts a saving makes or
  changes, or a shared fact renamed and every rule that names it, are
  stored with the rules or not at all. **`Engine::rename_shared_in`**
  renames a shared fact in every rule of the owner that names it, the owner
  held in that transaction, and refuses one that would not check
  renamed — its own fact named so, say — naming it (`Error::Renaming`).
  **`Engine::check_with`** checks a
  rule with shared facts given — each other rule a shared fact changed
  would change, say; `Engine::check` knows none.
- **`Definition::shared_uses`** says which of an owner's shared facts a rule
  names — in its condition, its question to the AI and the facts it is told,
  its texts and its follow-ups' rechecks, each path read on its own, so a
  condition that names something else since gone still says it — and
  **`Definition::rename_shared`** renames one wherever it does: what an
  application needs to say which rules use a shared fact, refuse to archive
  one in use, and rename one.
- **`Engine::describe`** is told the owner's shared facts
  (`Vocabulary::shared`), among the facts of their subjects: a fact the AI
  drafts whose formula a shared fact of its subject has already is left
  out, the draft naming the shared one; one that has a shared fact's name
  and another formula is named anew. A fact the AI drafts is the rule's own.
- **A rule edited, or activated, while another transaction edits it** is
  read as that transaction left it, once its lock is had: it was dropped
  as no rule (`Error::UnknownRule`), the lock taken by a join that read
  the version replaced.
- **Breaking:** `DefinitionError::NameTaken` is a field's or a relation's
  name; a defined fact's is the new `DefinitionError::FactTaken`, whose
  reason says so — so a refusal tells a field from a fact.
- **`magic_automations_vue`**: the catalogue lists the owner's shared facts
  (`Catalogue.shared`), offered beside the fields in every picker, each
  rule's own taking the place of one of its name. In "Only if", a fact made
  in the rule is used in other rules once ticked; the shared facts the rule
  names are listed, each changed for every rule that uses it — of the
  rule's subject or of another its relations reach — the editor asking
  first, when other rules use it (`others`), and offering a copy for this
  rule alone, which the rule's conditions then name, when the fact is of
  the rule's subject. A change that changes nothing is not sent. `useRuleEditor`
  says what to save (`saving`, a `Saving`; `RuleEditor` emits `saving`) and
  shows a refusal of it beside its fact, and has `factScope`, `setShared`,
  `sharedNamed`, `others`, `canCopy`, `changeShared`, `copyShared`,
  `changing`, `editShared`, `answerChange` and `listsAt`; a shared fact the catalogue
  comes to hold as the editor made it leaves the rule's facts. The core
  has `withSharedFacts`, `sharedUses`, `renameShared` and `renameUses`;
  `problemsOf` takes the catalogue's shared facts and what is being shared
  (`Sharing`). The archive of a rule's own facts is the rule's: they are
  in its definition.

## 0.7.0 — 2026-12-04

- **Breaking: a rule's JSON refuses a key it does not have.** Every shape
  of a `Definition` did but `Aggregation`, where a typo — `widow` for
  `window` — was ignored and the fact counted over all time; it refuses one
  now too, as do `Vocabulary` and its parts (a catalogue's `facts` aside).
  A key beside a formula's, an event key's or a message content's variant
  is refused as well (#25). JSON stored with such a key no longer reads.
- **`Definition::from_json`** reads a rule's JSON and refuses what does not
  read as an `Invalid`, naming its part as a check does — the key itself
  when a shape has no such key (`facts[0].formula.aggregate.widow`), the
  key missing when one is — so an editor shows it beside the part. Plain
  `serde_json` says the same path within an action, a trigger, a formula
  or a message's content (``at `then[1].to`: …``).
- **`Engine::describe`** takes out and says a key the AI wrote that a rule
  does not have, as any other part that does not read: at the fact, the
  question or the action that holds it, its reason naming the key; at the
  key itself when the rule has no such part and the key is a name; and
  otherwise, with a key of the answer beside the draft, at the draft as a
  whole (`Missing::part` empty). A gap with a key other than its part and
  its question is refused at its part, its question said.

## 0.6.0 — 2026-12-04

Calculated facts built in the editor: a rule holds calculated facts of its
own, which the crate checks and reads as it does the application's, and
the editor builds. Additive: a rule without them is unchanged, and so is
its JSON.

- **`Definition::facts`**, each a **`CalculatedFact`** (a name and a
  `Formula`), and `Definition::fact`: facts of the rule's subject for that
  rule alone, named by its condition, its questions to the AI, its texts
  and its follow-ups' rechecks as any other fact, read in the same
  statement, backtested as any other. They are checked when the rule is,
  as `Facts::define` checks one, each refusal naming its part in the
  rule's JSON (`facts[0].name`, `facts[0].formula.divide[1].aggregate.field`);
  a rule has 16 at most, each of 16 aggregations and numbers at most. A
  fact that does not check is no fact: a condition naming it is refused
  too. The application's facts (`Engine::facts`) are unchanged by them.
- **`Formula`, `Aggregation`, `Function` and `Window` are `Serialize` and
  `Deserialize` whatever the features**, where they were with `serde`
  alone; the feature now serializes values only. **`Facts` is `Clone`**:
  the catalogue and each defined fact are shared, not copied.
- **`Engine::describe`** may draft calculated facts of the rule's own: the
  instruction says when and how, and the schema of the answer holds them.
  One that does not read or check is taken out whole and said at `facts`.
- **`magic_automations_vue`**: "Only if" builds the rule's calculated facts
  (`CalculatedFacts`, `FormulaTerm`; `OnlyIfStep`'s slot `facts`): a
  function, a related list, a field, a filter of the same clauses as the
  conditions, a window of hours, days or the same weekday of weeks, numbers,
  and arithmetic between terms. Each is offered in the conditions with the
  type its formula has, a rename renames what names it, the sentence says
  what it is (`Sentence.facts`, `sayFormula`), and what the crate would
  refuse is shown beside its part. `useRuleEditor` has `ownFacts`, `lists`,
  `addFact`, `removeFact`, `setFactName`, `renameFact`, `term`, `setTerm`,
  `setFunction`, `setList`, `setField`, `setTime`, `setWindow`,
  `setTermKind`, `setNumber`, `combine`, `setArithmetic`, `keepSide`, `fieldsAt`,
  `timesAt`, `elementAt`, `filterFacts`, `filter` and `problemsInFact`;
  the core `listsOf`, `walkList`, `rowFieldsOf`, `rowField`, `fieldsFor`,
  `timesOf`, `parseWindow`, `windowOf`, the formula's tree (`termAt`,
  `replaceTerm`, `termPart`, `termsOf`, `arithmetic`, `arithmeticOf`,
  `sidesOf`, `factParts`), `valueTypeOf`, `withRuleFacts`,
  `newAggregation`, `nameTaken`, `freeName`, `withFunction`, `withList`,
  `withWindow`, `renameFact`, `isFactName`, `RESERVED`, `FUNCTIONS`,
  `ARITHMETIC`, `WINDOW_UNITS`,
  `MOST_FACTS`, `MOST_TERMS`; the types `CalculatedFact`, `Formula`,
  `Aggregation`, `AggregateFunction` and `TimeWindow`, generated from the
  crate's; `Names.list`, and `Say.listing`; messages `calculated.*`,
  `function.*`, `arithmetic.*`, `window.*`, `sentence.aggregate.*`,
  `sentence.window.*`, `sentence.arithmetic.*` and the problems of a
  calculated fact. What the pickers offer is what the crate takes, held by
  a contract fixture (`aggregations`). The demo has a rule about customers
  with a calculated fact, which its backtest computes.

## 0.5.0 — 2026-12-04

Views in the catalogue, and relations over keys that carry a tenant named
after their column. A minor version and not a patch: relation names
change, and the catalogue of a schema that has views changes with them
(see the breaking entries).

- **Breaking: a composite foreign key that carries a tenant is named after
  its other column.** A column the key shares by name with the table it
  references is not counted, so `FOREIGN KEY (tenant_id,
  responsible_user_id) REFERENCES users (tenant_id, id)` is
  `responsible_user`, and `users.agents_by_responsible_user` back; until
  0.4 both were named after the constraint
  (`agents_tenant_id_responsible_user_id_fkey`,
  `agents_by_agents_tenant_id_responsible_user_id_fkey`). A key whose
  columns all share their names, or that leaves more than one, is named
  after its constraint still, unless `Introspection::tenant_column` names
  the tenant's (below). A rule or a calculated fact whose path walks
  such a relation by its old name fails its check, naming the segment;
  `Relation::constraint` is the old name, to rewrite the paths by. No alias
  is kept: two names for one relation would be two in every picker and
  every sentence a rule reads as.
- **A relation whose name is taken is named after its
  constraint.** A relation whose name a field or another relation of its
  subject has too was left out; it is now named after its constraint
  (`orders_customer_id_fkey`; the relation back is named on its own
  subject, and keeps `orders_by_customer` unless that is taken too), and
  left out only when that name is taken too or is no name. So is a name
  no fact path can say. `Finding::NameTaken` and `Finding::InvalidName`
  are reported as before, for the name given up.
- **Breaking: views are subjects.** `Catalog::introspect` reads the views
  of the schemas as it reads tables: one the role can read is a subject,
  and every one is a `Table` (`Table::is_view`, new). A schema with views
  the role can read has new subjects and, in its lint, their columns'
  `UndescribedColumn` and `UnguardedView` findings; a view and a table of
  one name in two schemas are `Error::DuplicateSubject`, whose message
  now says "tables or views". Materialized views, which no row-level
  security applies to, and an extension's views are left out; a
  TimescaleDB continuous aggregate is a view to PostgreSQL, and is read as
  one.
- **`Catalog::introspect_with`**, with an **`Introspection`**: the schemas,
  and the keys of the views, which the database does not hold — a
  **`View`**'s primary key, and its references to tables or views, each a
  relation both ways named as a foreign key's is. An aggregation over a
  view's rows related to a subject — a count of a device's events of some
  types in 24 hours — is a grouped subquery of the one statement, as over
  a table. A reference names a key of the target: a table's primary key
  or a unique key, as a foreign key may, or a view's declared primary
  key. A declaration of what is no view the role can read, of a column it
  cannot read, of a target it cannot read or by other columns than a key,
  is `Error::InvalidView`, a new variant. `Catalog::introspect_in` is
  `introspect_with` with its schemas, kept as the shorthand `introspect`
  is. `Introspection::tenant_column` names the tenant's column for a key
  whose columns are all shared by name with the ones it references
  (`(tenant_id, user_id)` to `accounts (tenant_id, user_id)` is `user`).
- **`Finding::UnguardedView`** (`unguarded-view:<schema>.<view>`): a view
  the role can read that is neither `security_barrier` nor
  `security_invoker`. Row-level security still decides what the role
  reads and a role that bypasses it is still refused, but the tables under
  a view are read as its owner unless it is `security_invoker`: a view
  keeps the tenant boundary itself, over tables with policies as
  `security_invoker`, or with a filter of its own as `security_barrier`.

## 0.4.0 — 2026-12-04

A rule drafted by the AI from a person's words, in the crate and in the
editor; and the AI told only the facts a rule lists.

- **Breaking: a question to the AI quotes only the facts it is told.** A
  `{{fact}}` in an `AiCondition`'s question that is not among its `facts`
  is refused when the rule is checked (`Invalid` at `ask.question`, naming
  the fact), and so is one in an `Action::Ask`'s question that is not among
  that action's `facts` (`actions[…].question`). Until 0.3 such a fact was
  read and sent in the question though the rule did not list it. A question
  is now filled from its listed facts alone, so a rule saved before that
  quotes another fails its runs, saying why, and such an `Ask` job is dead
  rather than sent; list the fact, or take it out of the question. The Vue
  package's checks say the same (`problem.untold_fact`).
- **`Engine::describe`** drafts a rule from a description: the instruction
  is built from the facts (`Facts::listing`, the schema and never a row),
  a `Vocabulary` of what only the application knows (`EventType`,
  `Operation` and its input's JSON Schema, `Named` documents and audiences,
  `MessageTemplate`, channels; it reads the JSON of the Vue package's
  `Catalogue`) and the shape and limits of a rule; the answer is checked as
  a saved rule is and against the vocabulary. It answers `Drafted`: the
  draft, never saved; what is missing (`Missing`: a part, `MissingKind`
  `unresolved` with the AI's question or `refused` with why it was taken
  out); and the AI's `Cost`. A draft has no problem left but an empty part
  the person fills, each of them in `missing`: what cannot be emptied takes
  its action, or its step, with it. A description that is empty or longer
  than 4 000 characters is `Error::Description`, a new variant; an answer
  that is not a JSON object is `Error::Failure`.
- **`Ai::draft`**, a new method with a default that refuses: answers a
  `DraftRequest` (owner, instruction, the description apart from it, the
  JSON Schema of the answer) with a `DraftReply`. An `Ai` that drafts
  nothing needs no change. The crate still knows no provider.
- **`magic_automations_vue`**: `DescribeBox` and `useDescribe` send a
  description through a function the host gives and fill the editor with
  the draft; `useRuleEditor` has `fill` and `gaps`, each gap shown beside
  its part until the person changes it, and a draft that comes after the
  rule changed waits to be asked for; `valueAt`, `gapsLeft`,
  `LONGEST_DESCRIPTION` and `amount` (what the AI cost, as the run log
  says it) in the core; the types `Drafted`, `Missing` and `MissingKind`;
  messages `describe.*`. A `Catalogue` without its facts is the crate's
  `Vocabulary`, held so by a contract fixture. The demo has a new automation drafted from words by a
  stand-in for the AI that runs in the browser.

## 0.3.1 — 2026-12-04

The Vue package, `magic_automations_vue`, released with the crate at its
version from now on, and what it reads: answers of the engine and a
listing of the facts, serialized. Additive: nothing in the API changed or
went, and what the catalogue reads and the linter finds is unchanged.

- **`magic_automations_vue`** (`vue/`, on npm): the editor of rules for
  Vue 3 — the list of an owner's rules; a rule edited step by step, when,
  only if, ask the AI, do this, limits, what runs after an action nested
  inside it, each step's pickers filled from the facts and the host's
  events, operations, documents, audiences and templates; the sentence a
  rule reads as; its backtest; one run's log; the facts. Views without a
  look of their own over composables and a framework-free core
  (`magic_automations_vue/core`), every word a message a host rewords. Its
  types are generated from the crate's, and its fixtures are what the
  crate serializes (`src/engine/contract_tests.rs`).
- **`Facts::listing`** answers a `Listing`: every subject (`ListedSubject`)
  and its key, which says whether a rule can be about it and an event name
  its rows; its facts (`ListedFact`: a field, a calculated or a registered
  fact, `FactKind`; its CEL type, a field's type, `FieldKind`, and an
  enum's values) and its relations (`ListedRelation`), serialized.
- **Serialized for a front end** (`Serialize`, whatever the features):
  `engine::Rule`, `engine::Version`, `engine::LogEntry`, `engine::Backtest`
  and `engine::Firing`, each moment in RFC 3339 and each row's key and facts
  as the JSON of their values, as the log keeps them; and
  `engine::Invalid`, as `{"part": …, "reason": …}`.
- **`ValueType`** is `Serialize` and `Deserialize` whatever the features,
  where it was with `serde` alone.
- **The READMEs** and the packages' descriptions say first, in plain words,
  what the project is for; a live demo of the editor is on GitHub Pages.

## 0.3.0 — 2026-12-03

The engine, in the new module `engine`: rules kept as data, run on
events, sweeps and demand, with guards, durable jobs, a run log and
backtests. What the catalogue reads and what the linter finds are
unchanged; the facts' API is unchanged but for documentation and the
refusal below.

- **Breaking: no read past row-level security.** `Catalog::introspect` and
  `Catalog::introspect_in` refuse a role that is a superuser or has
  `BYPASSRLS` — `Error::BypassesRowSecurity`, naming the role and the
  reason (`RlsBypass`) — where 0.2 read its catalogue and documented the
  risk. The engine refuses to read a rule's facts when its `Session` leaves
  the transaction as such a role (`current_user`), for events, sweeps,
  runs, follow-ups and backtests alike; such a run fails and is not worth
  retrying, and such a follow-up is dead at once. A follow-up whose
  recheck the database refuses for what it says (SQLSTATE 22 or 42) is now
  dead at once too, as such a run already was. A table's owner, which
  bypasses row-level security on a table that does not force it, is not
  checked.

- **Rules and versions.** A rule (`Definition`: a subject, a `Trigger`, a
  CEL condition, an `AiCondition`, `Guards`, `Action`s, a time zone) is
  JSON. `Engine::create` saves one of an owner, checked against the facts
  (`Engine::check`, `Invalid` naming the part); `Engine::edit` saves the
  next `Version`, cancelling the follow-ups and approvals of the versions
  before that wait; `Engine::versions`, `Engine::rule`, `Engine::rules`.
  `Engine::activate` and `Engine::deactivate` (which cancels every job not
  run); `Engine::halt` and `Engine::resume` a rule's kill switch,
  `Engine::halt_all` every rule's.
- **Triggers.** `Trigger::Event` (`Engine::handle` an `Event`: its rows by
  `EventKey`, once per event id), `Trigger::Sweep` (`Schedule`: `every
  15m`, `daily 09:00`; `Engine::sweep_due` and `Engine::sweep` fire once
  each time a row enters the state), `Trigger::Manual`, and `Engine::run`
  for any active rule, once per request.
- **JetStream** (the `jetstream` feature): `engine::jetstream::Listener`
  reads events through a stream of the engine's own, of interest retention
  and a `max_age`, sourcing the events' stream, by a durable consumer.
- **Evaluation.** The facts a rule uses read in one statement, as its
  `Session` sets the transaction up (`AsRole` by default); an optional AI
  condition asked of the rows the condition holds of alone, once per row
  and window, through the `Ai` trait (`Question`, `Decision`, `Reply`,
  `Cost`); guards: cooldown, most per hour, most per run, quiet hours
  (`QuietHours`, `TimeOfDay`). One sweep of a rule runs at a time, start
  to end, by a lease of the rule (`Error::Sweeping`); each row is decided
  under its rule's lock.
- **Jobs.** Every action of a firing is a job (`Job`, `JobState`), run by
  `Engine::work` or `Engine::start` (`Running`, `Builder::poll`), once per
  rule version, row, window and step. A transient `Failure` — a
  `magic_channels::SendError` that `is_transient` — is retried with a
  doubling wait (`Builder::retries`); any other is dead at once
  (`Engine::jobs`, `Engine::retry`); a job whose run was interrupted, or
  ran past its lease (`Builder::lease`), is dead, never run twice.
  `Engine::prune` drops what fired and the finished jobs before a moment.
- **Actions.** `Notify` (`Notifier`, `Notice`), `Send` (`Channels`, over
  `magic_channels`: `Channel`, `Content`, `Variable`), `Execute`
  (`ActionExecutor`, `Execution`), `Document` (`Documents`,
  `DocumentRequest`, `Document`), `Ask`, `FollowUp` and `Approval`
  (`Engine::approve`, `Engine::reject`), each told its `Origin` and
  idempotency key; `{{fact}}`, `{{ai.…}}` and `{{document.…}}` in their
  text.
- **The log.** `Engine::log` and `Engine::rule_log` (paged by
  `LogEntry::cursor`, a `LogCursor` written and read as text) read
  `LogEntry`s: what
  set a run off (`Cause`), each row's facts and verdict, the AI's answer
  and cost, the `Guard` that held a row back, what fired, each job's
  `Outcome`, and how the run ended (`RunOutcome`).
- **Backtests.** `Engine::backtest` returns the rows a rule would have
  fired for over a past period (`Backtest`, `Firing`), at its sweep's ticks
  or the events a `History` has, rows read as they were where
  `History::table_at` says how (`Backtest::as_of`); it runs no action and
  asks no AI.
- **The schema.** `engine::install`, `engine::migration` and
  `engine::SCHEMA_VERSION` (1), in the schema `magic_automations`. With
  TimescaleDB installed, the run log is a hypertable kept 12 months
  (`add_retention_policy`) and compressed after a week; the idempotency
  keys are a plain table with a unique key.
- **`Scope::Keys`** says how a moment keys a timestamp without time zone,
  and a date; **`Cause::Invalid`** that a string constant holding a NUL
  character is one.
- **Dependencies.** `serde` and `serde_json` are no longer optional (a rule
  is JSON whatever the features); `magic_channels` 0.1, `async-trait`,
  `tokio` and `tracing` are new, and `async-nats` 0.50 with `jetstream`.
  **Rust 1.88** or later, as async-nats asks.

## 0.2.0 — 2026-12-03

Conditions in CEL, checked against the facts; calculated facts kept as
data; and one SQL statement that reads the facts of any number of rows.
What the catalogue reads and what the linter finds are unchanged.

- **Facts.** `Facts` wraps a `Catalog` with the facts defined on its
  subjects, which a path reaches as it reaches a field
  (`customer.spent_30d`): `Facts::define` a calculated fact, a `Formula` of
  `Aggregation`s (`Function`: count, sum, avg, min, max, last over a
  related list, of a field, with a CEL filter the database computes and a
  `Window` over the time that dates a row, `Aggregation::by`), numbers and
  `+ - * /`;
  `Facts::register_fact` a Rust function of other facts of the subject.
  Both are checked when defined, and refused with a `DefinitionError`
  naming the part: the list, the field, its type, the time, the window,
  the filter, the name.
- **Windows.** `Window::Hours` (`24h`), `Window::Days` (`30d`, calendar
  days in the read's time zone, today included; `0d` is today) and
  `Window::SameWeekday` (`4sw`, today's weekday in each of the weeks
  before), `FromStr` and `Display` in that form (`WindowError`). An
  aggregation with a time reads nothing dated after the moment of the
  read, window or not; one without a time reads every row. A count or a
  sum through a relation that leads nowhere is null, not 0.
- **Conditions.** `Facts::check` checks a CEL condition about a row of a
  subject — syntax, paths, operator types, enum values, constants — and
  `ExpressionError` names its `Position` (offset, line, column, in
  characters) and its `Cause`. `now` is the moment of the read, and no
  fact may be defined by that name. A string constant holding a NUL
  character is refused, as no text the database holds is one. No macro
  over a list, no map, no function but `size`, `startsWith`, `endsWith`,
  `contains` and the conversions.
- **Queries.** `Facts::query` reads the facts of a subject's rows
  (`Query::select`) a condition holds of (`Query::filter`), for every row
  or some keys (`Scope`), at a moment and in a time zone (`At`), in one
  statement (`Query::statement`, `Statement`) run on any sqlx executor
  (`Query::fetch`), each aggregation a grouped subquery. The conditions
  joined by `&&` the database computes as CEL would are its `WHERE`
  (`Query::in_database`) — a timestamp or duration constant finer than a
  microsecond, which the database cannot hold, is not; the rest is
  evaluated in memory
  (`Query::in_memory`) and a `Row` says whether it holds, and why a
  registered fact has no value (`Row::fault`). Every value is a bound
  parameter. A time zone is a name or an ISO 8601 offset (`-06`,
  `-06:00`); `At::in_time_zone` refuses POSIX's `UTC-6`, whose sign is
  the other (`TimeZoneError`).
- **Values.** `Value` and `ValueType`: what a fact is in a condition. A
  moment is a `std::time::SystemTime`, to the microsecond, of any year
  PostgreSQL holds; `infinity` and `-infinity` are the latest and
  earliest. A decimal NaN is null. A timestamp without time zone is a
  time of the read's time zone, whatever the session's; as a key, it is
  read in UTC, so a key is the same whatever the zone of the read, and a
  keyed read compares the key column as it is, for its index.
- **Paths.** `Catalog::walk` resolves a path of relations alone, to the
  subject it reaches (`Walk`) — an aggregation's list.
  `PathError::NotARelation` says "the path walks relations there" rather
  than "a path walks only relations before its last name", which a walk's
  last name is not.
- **Errors.** `Error::NoPrimaryKey` and `Error::KeyLength`, for a query
  scoped to keys its subject cannot be read by.
- **The `serde` feature** stores a `Formula`, an `Aggregation`, a
  `Function`, a `Window` (as `30d`), a `Value` (a timestamp in RFC 3339)
  and a `ValueType`.
- **Rust 1.86** or later, as [cel](https://docs.rs/cel) 0.16 asks. cel
  brings chrono and chrono-tz, both reported unmaintained (RUSTSEC-2026-0543,
  RUSTSEC-2026-0555, accepted in `deny.toml`); neither is in the API.

## 0.1.0 — 2026-12-03

The first release: the catalogue, fact paths and the schema linter.

- **The catalogue.** `Catalog::introspect` (the schema `public`) and
  `Catalog::introspect_in` (the schemas given) read, for a role, in one
  read-only transaction: every ordinary and partitioned table (`Table`, with its
  comment and its triggers), partitions and an extension's tables left
  out; the subjects among them, the tables the role can read (`Subject`,
  with its primary key);
  their fields, the columns it can read, typed (`FieldType`: text,
  integer, decimal, boolean, timestamp, date, uuid, json, an enum and its
  values, or `Other`) and described by their comments (`Field`); and the
  foreign keys between subjects, as a relation each way (`Relation`,
  many-to-one and one-to-many), each named after its own key alone so that
  no other change to the schema renames it. A name a fact path cannot say,
  or one two fields or relations share, is left out. `Error` refuses no
  schema, a schema or a role that does not exist, and two readable tables
  of one name.
- **Fact paths.** `Catalog::resolve` walks a path of relation names to a
  field, from a subject, to a `Fact`: the hops, the field, and whether it
  is many. `PathError` names the segment that is missing, a field the path
  goes on past, or a relation it ends on.
- **The linter.** `Catalog::lint`, with the application's `Conventions` for
  what is audited and what emits, reports a `Finding` for an audited table
  that emits nothing, a table that emits and is no subject, a field without
  a comment, a foreign key between subjects no B-tree index leads with, and
  what the catalogue left out for its name. A `Report` accepts known
  findings by key, reports an accepted key that names nothing, and asserts
  itself clean in a test.
