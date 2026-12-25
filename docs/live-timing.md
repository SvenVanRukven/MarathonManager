# Live Marathon · Supabase API v1

The Rust desk publishes one current board per **baan**. Your Bolt.new spectator site reads that board over HTTPS and watches for updates. A visitor joining mid-race gets the entire current state without signing in. Operator management is separate from the public scoreboard.

## 1. Manage access

**Already upgraded the web event manager?** Skip the SQL setup. In **Live Marathon**, sign in with the confirmed superadmin account. No race needs to be loaded or published.

1. Open **Operators beheren** before starting publication. The **Superadmin** badge means you can manage assignments and publish for every registered baan, including future ones. It does not grant Supabase project administration or additional rights to other web-manager tables.
2. Enter the operator's confirmed email address, select a baan and choose **Baan toewijzen**. Repeat for additional banen. If the person has no account, invite them via **Supabase → Authentication → Users** or the existing event manager first. Granting a baan does not create a login or send an invitation.
3. Choose **Intrekken…** on a row. Confirm removal for this baan, or explicitly tick the option to remove access to all banen for that operator. This never deletes the Auth account, race data or the last published board. Access is checked on every new write, even for a signed-in operator.
4. **Vernieuwen** refreshes the assignments. Return to **Live Marathon** to select a publishing target. Use **Banen opnieuw laden** to refresh the allowed venues, or sign in again after switching projects or roles.

### Installing on another project

Use a project you control, separate from the local desk and archive databases. Back it up first. Check [check-live-timing.sql](../supabase/check-live-timing.sql) before making changes. If all seven checks pass, the contract is already installed. Apply only the missing migrations **once**, in order, using the project's own migration workflow or SQL Editor. Never run `tests/postgres`, the desk migrations or an unconditional `db push` against an existing Bolt project.

- **New, empty spectator project:** start with [the original v1 migration](../supabase/migrations/20261225151204_live_marathon.sql), then apply the two upgrades below.
- **Existing v1 desk view or compatible Bolt v1 table:** apply [operator management](../supabase/migrations/20261225180049_live_operator_management.sql) followed by [the board adapter](../supabase/migrations/20261225180053_bolt_live_boards.sql). **Do not run the original migration on an existing table.** The adapter retains the table, current boards, revisions and Realtime publication. It narrows the three existing Bolt write policies to assigned operators and superadmins; public reads stay available. Check the table and its policies against the adapter before upgrading a different schema.

Use Postgres 15+ with the Data API enabled, `public` exposed and `live_private` **not exposed**. Allow public Realtime Broadcast channels for refresh hints. Never add the private tables to a Postgres Changes publication.

Only the project owner should bootstrap the first Live Marathon superadmin. In **Authentication → Users**, verify the intended active, confirmed account. Replace the placeholder below with that exact email, then run this only in the trusted SQL Editor, never in the desktop, website or a client migration:

```sql
do $$
declare target uuid;
begin
    select id into strict target from auth.users
    where lower(email) = lower('admin@example.test')
      and email_confirmed_at is not null and deleted_at is null and not is_anonymous
      and (banned_until is null or banned_until < now());
    insert into live_private.superadmins(user_id) values (target) on conflict do nothing;
end $$;
```

The Bolt upgrade registers current board slugs and existing race venues or locations once. For a new baan, register it in the event manager with `registerVenue` below, or as project owner run `insert into public.live_venues (slug, name) values ('thialf', 'Thialf');`. A new race in `public.races` alone does not register a new baan. Reuse a stable slug of lowercase letters or digits separated by single hyphens, at most 64 characters.

Rider names are off by default. Only the project owner should enable `allow_names` when permitted. The desk operator must also opt in per publication. Before withdrawing permission, hide or republish the board without names. The standalone view masks a named snapshot when permission is off, but changing the setting does not erase an existing Bolt table row.

### Signed in but no baan list?

The website login and the desk's publishing permission are separate. **Aangemeld als** means that Supabase Auth accepted the sign-in. The next step is a read of `public.live_operator_venues`; it does not publish anything and does not require a loaded race. Earlier builds could display *Publicatie geweigerd* for this read.

1. Check that the project URL and publishable key are from the **same Supabase project** as the site. In its SQL Editor run [check-live-timing.sql](../supabase/check-live-timing.sql). It is read-only; all seven checks should be `true` for the latest contract. Older v1 installations can still publish without the management API.
2. **HTTP 404**: make sure the Data API is enabled and `public` is exposed. Check the installation path above. **HTTP 400/406**: compare the view's columns with the migration. **HTTP 403**: check the migration's explicit `authenticated` grants. Do not rerun the entire migration over a partial installation, expose `live_private`, disable RLS or use an admin key. For objects recently added but not visible in PostgREST, run `notify pgrst, 'reload schema';` in the SQL Editor.
3. **Geen baan toegewezen** means the query succeeded with no rows visible. Have the superadmin verify the specific account in **Operators beheren**. Signing in does not automatically make someone an operator.
4. Choose **Banen opnieuw laden** after the fix. If the session has expired, sign out and sign back in. Never share a password, refresh token or privileged key when reporting errors.

## 2. Publish from the desktop

- Open **Live Marathon**. Set the project URL (`https://<project-ref>.supabase.co`) and publishable `sb_publishable_…` key from the Supabase **Connect** dialog. Optionally set `SUPABASE_URL` and `SUPABASE_PUBLISHABLE_KEY` in the desk's `.env`. Plain HTTP is allowed only for a local development stack on loopback. Never use a database password, `sb_secret_…` or `service_role` as a project key.
- Load the event and race. Sign in, choose the assigned baan, check the event/race **and target** and confirm. **Start publicatie** replaces the current board for that venue. Use a dedicated test venue for practice. It is possible to publish an idle start list before timing starts.
- A confirmed **versie** is the server acknowledgment, not just a TCP connection. Committed changes are batched, with up to four updates per second and a 15-second heartbeat until finish. **Stoppen en afmelden** disconnects, retaining the last confirmed snapshot. **Bord verbergen** publishes a blank board: wait for the server's confirmation before leaving. Stop publishing before changing the active race.
- A connection failure never stops local timing. During a session the publisher retries with backoff, repeats a possibly committed request idempotently, then sends the latest state. A conflicting revision stops the publisher rather than overwriting another operator. On app restart or sign-out, the session and unsent queue are gone; reload the local race, sign in and publish again. This is a live board, not a remote archive.

## 3. Connect Bolt.new

Give Bolt [the prompt](../bolt/BOLT-PROMPT.md), [liveTiming.ts](../bolt/liveTiming.ts) and optionally the [sample board](../bolt/sample-board.json). The sample uses fictional bibs and a fixed timestamp. It's deliberately stale, not a production fallback. The reader needs `@supabase/supabase-js` v2 (tested with `2.121.0`). Use one browser client. For a Vite project, configure `VITE_SUPABASE_URL` and `VITE_SUPABASE_PUBLISHABLE_KEY` in the website's environment. **Never put operator email/password, a privileged key or a Postgres URL in Bolt.**

```ts
import { createClient } from '@supabase/supabase-js'
import { createLiveTiming, isStale, raceClockMs } from './liveTiming'

const client = createClient(import.meta.env.VITE_SUPABASE_URL,
  import.meta.env.VITE_SUPABASE_PUBLISHABLE_KEY)
export const live = createLiveTiming(client)

const venues = await live.listVenues()
const current = await live.getBoard('thialf') // optional one-off fetch
const unsubscribe = live.watchVenue('thialf', board => {
  const race = board?.snapshot
  if (!race) return console.log('Geen openbare wedstrijd')
  console.log(race.standings, raceClockMs(race), isStale(race))
}, error => console.warn('Laatste stand bewaren', error))
// Call unsubscribe() when leaving this venue.
```

`watchVenue` includes the first fetch. Use it once per venue page and share the resulting state between components. Unsubscribe on unmount and before changing venues. The anonymous reader only reads `live_boards`. The standalone view includes unstarted venues. The existing Bolt table only lists boards after first publication; a newly registered baan is immediately available to the superadmin without creating a public result.

### Optional operator page for the signed-in event manager

Give Bolt [the separate management prompt](../bolt/BOLT-OPERATORS-PROMPT.md) and [liveOperators.ts](../bolt/liveOperators.ts). Reuse the event manager's existing Supabase client and signed-in session. Keep this page and operator emails out of the public reader.

```ts
import { createLiveOperators } from './liveOperators'
const operators = createLiveOperators(client)
if (await operators.isSuperadmin()) {
  const [venues, assignments] = await Promise.all([
    operators.listVenues(), operators.listOperators()
  ])
  // Show these in the private staff page. Only call mutations on explicit actions:
  // await operators.registerVenue('new-rink', 'New Rink')
  // await operators.assignOperator(confirmedEmail, venue.slug)
  // await operators.removeOperator(row.user_id, row.venue_slug)
  // await operators.removeOperator(row.user_id, null) // confirm ALL first
}
```

`listVenues()` reads `live_operator_venues`. `registerVenue` inserts only `slug` and `name`. The other methods call `live_is_superadmin`, `live_list_operators`, `live_assign_operator` and `live_remove_operator`. The list has one row per assignment. Assignment returns `false` for an existing grant; revocation returns the number of affected assignments. Re-fetch after changes. On sign-out, account change or denied access, discard the private list and hide the controls. The database enforces the role independently of the UI.

## HTTP and Realtime contract

All paths are relative to the **Supabase project URL**. Set the HTTP header `apikey: <publishable key>`. No JWT is required for a spectator.

```http
GET /rest/v1/live_boards?select=venue_slug,venue_name,revision,updated_at&order=venue_name
GET /rest/v1/live_boards?venue_slug=eq.thialf&select=venue_slug,venue_name,revision,updated_at,snapshot
```

Raw REST returns an array. `getBoard(slug)` returns one object or `null` if no board exists yet. An explicitly cleared board has `snapshot: null`. `revision` increases per venue, including clears and switches to a new `race_id`. `updated_at` is the database write time. Read `snapshot.phase` for the actual phase: the older Bolt `phase` column only accepts `ready`, `started` and `finished`, so pauses map to `ready` in that column. See [the exact TypeScript types](../bolt/liveTiming.ts) for all fields.

- **Race:** `schema_version: 1`, event and race IDs, names, optional `event_date`, phase (`idle`, `begun`, `started`, `paused`, `finished`), lap length in metres, planned laps, elapsed milliseconds, ISO `captured_at`, `kop`, `peloton`, `remaining`, `active`. Kop and Peloton are **lap numbers**, not people counts.
- **Standings:** position, string `bib`, nullable `name`, laps, numeric times in ms or `null`, `average_kmh`, group, status, display-ready gaps and optional `finish_rank`. The desk orders the array. Only signed-on competitors are published. Never use the position as a stable rider ID; use race ID plus bib.
- **Passings:** up to 40 recent counted readings, newest first: bib, lap, ISO timestamp `at`. Practice/replay timestamps use the scenario clock. Ignored detections, chips, signal details, relation numbers and private log notes are never published.
- **Sprints:** `lap` and ordered `bibs`. Do not infer points. Terminal results remain available until replaced or cleared.
- **Clock:** use `raceClockMs(snapshot)` in a local timer. Only `started` advances. `isStale` reports lost contact after 45 seconds without an update (excluding final results). Keep the last good data and mark it stale instead of inventing positions. Store ISO timestamps and render wall-clock times with `Europe/Amsterdam`.
- **Realtime:** public Broadcast topic `baan:<venue_slug>`, event `stand`, payload `{ revision }`. Anyone may send a public-channel hint. **Never render a Broadcast payload as a result.** The helper coalesces notifications and reads authoritative state over the read-only API. It refetches on join/rejoin and every 15 seconds as a fallback, so a missed WebSocket message does not lose results.

The desk signs in with Supabase Auth and selects a target from `GET /rest/v1/live_operator_venues`. Only the desk should publish using `POST /rest/v1/rpc/publish_live_timing`. The RPC accepts `p_venue`, `p_expected` (revision), `p_request` (UUID) and `p_snapshot` (v1 object or SQL null). It returns the confirmed revision. A retry of the last request with the same ID and body returns the same revision. HTTP 403 means no assignment, 409 means a competing write, 400 can indicate an invalid or oversized snapshot (512 KiB limit). Do not add publishing to the website.

## Commissioning checklist

Test with a non-production baan. The configured board should first be empty. Publish an exercise race, open the site midway through, check that a second venue stays unchanged, pause/resume, drop and restore network connectivity, and finish. Verify that **Bord verbergen** empties the site after acknowledgment. Confirm public Broadcast delivery in your own project's Realtime Inspector and check plan limits before a large audience. Local tests do not provision a hosted project.
