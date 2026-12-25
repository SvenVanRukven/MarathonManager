-- Apply only to the independent spectator project. Keep live_private out of
-- PostgREST's exposed schemas. The desk/club databases never connect here.
create schema live_private;
revoke all on schema live_private from public, anon, authenticated;
grant usage on schema live_private to anon, authenticated;

create table public.live_venues (
    slug text primary key check (slug ~ '^[a-z0-9]+(-[a-z0-9]+)*$' and length(slug) <= 64),
    name text not null check (btrim(name) <> ''),
    allow_names boolean not null default false
);

create table live_private.operators (
    user_id uuid references auth.users(id) on delete cascade,
    venue_slug text references public.live_venues(slug) on delete cascade,
    primary key (user_id, venue_slug)
);
create index operators_venue_idx on live_private.operators (venue_slug);

-- The last snapshot survives reconnects. Even a blanked board retains its
-- revision, so a delayed write cannot resurrect a previous race.
create table live_private.boards (
    venue_slug text primary key references public.live_venues(slug) on delete cascade,
    revision bigint not null default 0 check (revision >= 0),
    request_id uuid,
    updated_at timestamptz,
    snapshot jsonb
);

alter table public.live_venues enable row level security;
alter table live_private.operators enable row level security;
alter table live_private.boards enable row level security;
revoke all on public.live_venues, live_private.operators, live_private.boards
    from public, anon, authenticated;
grant select on public.live_venues to anon, authenticated;
grant select on live_private.operators to authenticated;
grant select (venue_slug, revision, updated_at, snapshot) on live_private.boards to anon;
grant select, insert, update on live_private.boards to authenticated;

create policy venue_directory on public.live_venues for select to anon, authenticated using (true);
create policy own_assignments on live_private.operators for select to authenticated
    using (user_id = (select auth.uid()));
create policy spectator_reads on live_private.boards for select to anon, authenticated using (true);
create policy assigned_inserts on live_private.boards for insert to authenticated
    with check (venue_slug in (select o.venue_slug from live_private.operators o));
create policy assigned_updates on live_private.boards for update to authenticated
    using (venue_slug in (select o.venue_slug from live_private.operators o))
    with check (venue_slug in (select o.venue_slug from live_private.operators o));

create view public.live_boards with (security_invoker = true) as
    select v.slug as venue_slug, v.name as venue_name, coalesce(b.revision, 0) as revision,
           b.updated_at,
           case when v.allow_names or not jsonb_path_exists(
               b.snapshot, '$.standings[*] ? (@.name != null)'
           ) then b.snapshot end as snapshot
    from public.live_venues v left join live_private.boards b on b.venue_slug = v.slug;

create view public.live_operator_venues with (security_invoker = true) as
    select v.slug, v.name, v.allow_names, coalesce(b.revision, 0) as revision
    from live_private.operators o join public.live_venues v on o.venue_slug = v.slug
    left join live_private.boards b on b.venue_slug = v.slug;

revoke all on public.live_boards, public.live_operator_venues from public, anon, authenticated;
grant select on public.live_boards to anon, authenticated;
grant select on public.live_operator_venues to authenticated;

-- Strict v1 allowlist. No raw passings, chip IDs, internal rider IDs, relation
-- numbers, registration details, free-text log records or Auth data.
create function live_private.valid_snapshot(doc jsonb, allow_names boolean)
returns boolean language plpgsql immutable security invoker set search_path = '' as $$
declare
    fields constant text[] := array[
        'schema_version','event_id','event_name','event_date','race_id','race_name',
        'phase','lap_length_m','planned_laps','elapsed_ms','captured_at','kop','peloton',
        'remaining','active','standings','passings','sprints'
    ];
    riders constant text[] := array[
        'position','bib','name','laps','time_ms','last_lap_ms','fastest_lap_ms',
        'average_kmh','group','status','behind','interval','finish_rank'
    ];
    item jsonb;
begin
    if jsonb_typeof(doc) <> 'object' or not (doc ?& fields) or doc - fields <> '{}'
       or doc->'schema_version' <> '1'::jsonb
       or (doc->>'phase' in ('idle','begun','started','paused','finished')) is not true
       or jsonb_typeof(doc->'standings') <> 'array'
       or jsonb_typeof(doc->'passings') <> 'array'
       or jsonb_typeof(doc->'sprints') <> 'array'
       or jsonb_array_length(doc->'passings') > 40
       or exists (select from jsonb_each(doc - array['standings','passings','sprints'])
                  where jsonb_typeof(value) in ('object','array'))
       or exists (select from jsonb_each(doc) where key in
                  ('lap_length_m','planned_laps','elapsed_ms','kop','peloton','remaining','active')
                  and jsonb_typeof(value) <> 'number')
       or exists (select from jsonb_each(doc) where key in
                  ('event_id','event_name','race_id','race_name','captured_at')
                  and jsonb_typeof(value) <> 'string')
    then return false; end if;

    for item in select * from jsonb_array_elements(doc->'standings') loop
        if not (item ?& riders) or item - riders <> '{}'
           or jsonb_typeof(item->'bib') <> 'string'
           or jsonb_typeof(item->'name') not in ('null','string')
           or (not allow_names and item->'name' <> 'null'::jsonb)
           or exists (select from jsonb_each(item) where jsonb_typeof(value) in ('object','array'))
        then return false; end if;
    end loop;
    for item in select * from jsonb_array_elements(doc->'passings') loop
        if not (item ?& array['bib','lap','at']) or item - array['bib','lap','at'] <> '{}'
           or jsonb_typeof(item->'bib') <> 'string' or jsonb_typeof(item->'lap') <> 'number'
           or jsonb_typeof(item->'at') <> 'string'
        then return false; end if;
    end loop;
    for item in select * from jsonb_array_elements(doc->'sprints') loop
        if not (item ?& array['lap','bibs']) or item - array['lap','bibs'] <> '{}'
           or jsonb_typeof(item->'lap') <> 'number' or jsonb_typeof(item->'bibs') <> 'array'
           or exists (select from jsonb_array_elements(item->'bibs') where jsonb_typeof(value) <> 'string')
        then return false; end if;
    end loop;
    return true;
end $$;

create function public.publish_live_timing(
    p_venue text, p_expected bigint, p_request uuid, p_snapshot jsonb
) returns bigint language plpgsql security invoker set search_path = '' as $$
declare
    current_board live_private.boards;
    names_allowed boolean;
begin
    select v.allow_names into names_allowed
      from public.live_venues v join live_private.operators o on o.venue_slug = v.slug
     where v.slug = p_venue and o.user_id = (select auth.uid());
    if not found then
        raise exception 'No permission to publish for this venue' using errcode = '42501';
    end if;
    if p_request is null or p_expected is null or (p_snapshot is not null and (
        octet_length(p_snapshot::text) > 524288
        or not live_private.valid_snapshot(p_snapshot, names_allowed)
    )) then
        raise exception 'Invalid live timing snapshot' using errcode = '22023';
    end if;

    insert into live_private.boards(venue_slug) values (p_venue) on conflict do nothing;
    select * into strict current_board from live_private.boards where venue_slug = p_venue for update;
    if current_board.request_id = p_request and current_board.snapshot is not distinct from p_snapshot then
        return current_board.revision; -- lost acknowledgement; do not notify twice
    end if;
    if current_board.revision <> p_expected or current_board.request_id = p_request then
        raise exception 'Venue was updated by another publisher' using errcode = 'PT409';
    end if;
    update live_private.boards
       set revision = revision + 1, snapshot = p_snapshot, request_id = p_request, updated_at = now()
     where venue_slug = p_venue returning * into strict current_board;
    return current_board.revision;
end $$;

revoke execute on function live_private.valid_snapshot(jsonb, boolean),
    public.publish_live_timing(text, bigint, uuid, jsonb) from public, anon, authenticated;
grant execute on function live_private.valid_snapshot(jsonb, boolean),
    public.publish_live_timing(text, bigint, uuid, jsonb) to authenticated;

-- Database-issued notification only. Never accept race data from a public
-- channel. Clients reload the read-only view, also on initial join/reconnect.
-- Run the Realtime insert as the migration owner, not the desk's Auth role.
create function live_private.notify_board() returns trigger
language plpgsql security definer set search_path = '' as $$
begin
    if not exists (select from live_private.operators
                   where user_id = (select auth.uid()) and venue_slug = new.venue_slug) then
        raise exception 'Unassigned publisher' using errcode = '42501';
    end if;
    perform realtime.send(jsonb_build_object('revision', new.revision),
                          'stand', 'baan:' || new.venue_slug, false);
    return new;
end $$;
revoke execute on function live_private.notify_board() from public, anon, authenticated;
create trigger live_board_changed after update on live_private.boards
    for each row execute function live_private.notify_board();
