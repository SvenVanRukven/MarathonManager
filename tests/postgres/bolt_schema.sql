-- Disposable fixture of the web app's existing table, not a deployment script.
create table public.races(location text not null, venue text);
insert into public.races values ('North Rink', null), ('South Rink', null);
create table public.live_boards (
    venue_slug text primary key,
    schema_version integer not null default 1,
    event_id uuid, race_id uuid, event_name text, event_date date, race_name text,
    phase text not null default 'ready' check (phase in ('ready', 'started', 'finished')),
    lap_length_m integer not null default 400, planned_laps integer, elapsed_ms bigint,
    captured_at timestamptz, kop integer, peloton integer, remaining integer, active integer,
    standings jsonb not null default '[]', passings jsonb not null default '[]',
    sprints jsonb not null default '[]', updated_at timestamptz not null default now(),
    venue_name text not null default '', revision bigint not null default 0, snapshot jsonb
);
alter table public.live_boards enable row level security;
grant select on public.live_boards to anon, authenticated;
grant insert,update,delete on public.live_boards to authenticated;
create policy live_boards_public_read on public.live_boards for select to anon, authenticated using (true);
create policy live_boards_operator_insert on public.live_boards for insert to authenticated
    with check (auth.uid() is not null);
create policy live_boards_operator_update on public.live_boards for update to authenticated
    using (auth.uid() is not null) with check (auth.uid() is not null);
create policy live_boards_operator_delete on public.live_boards for delete to authenticated
    using (auth.uid() is not null);
insert into public.live_boards(venue_slug, venue_name, phase, revision, snapshot)
    values ('practice', 'Practice', 'started', 19, '{"schema_version":1,"prior":true}');
