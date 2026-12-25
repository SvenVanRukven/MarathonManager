-- Two supported installs: the original desk view, or Bolt's existing table.
-- Keep the table's OID, foreign dependencies, publication and existing rows.
-- On Bolt, live_private.boards stores only the last request receipt, never a
-- second copy of the live state. The existing public table remains canonical.
create table if not exists live_private.boards (
    venue_slug text primary key references public.live_venues(slug) on delete cascade,
    revision bigint not null default 0 check (revision >= 0),
    request_id uuid,
    updated_at timestamptz,
    snapshot jsonb
);
alter table live_private.boards enable row level security;
revoke all on live_private.boards from public, authenticated;
grant select, insert, update on live_private.boards to authenticated;
drop policy if exists assigned_inserts on live_private.boards;
drop policy if exists assigned_updates on live_private.boards;
create policy assigned_inserts on live_private.boards for insert to authenticated
    with check (live_private.can_publish(venue_slug));
create policy assigned_updates on live_private.boards for update to authenticated
    using (live_private.can_publish(venue_slug)) with check (live_private.can_publish(venue_slug));

do $$
declare
    kind "char" := (select relkind from pg_class where oid = 'public.live_boards'::regclass);
begin
    if kind = 'v' then return; end if;
    if kind <> 'r' or not (select relrowsecurity from pg_class where oid = 'public.live_boards'::regclass)
       or (select count(*) from information_schema.columns where table_schema='public' and table_name='live_boards'
           and column_name = any(array['venue_slug','venue_name','revision','updated_at','snapshot',
             'schema_version','event_id','event_name','event_date','race_id','race_name','phase','lap_length_m',
             'planned_laps','elapsed_ms','captured_at','kop','peloton','remaining','active','standings','passings','sprints'])) <> 23
    then raise exception 'Expected the existing Bolt v1 live_boards table with RLS'; end if;

    revoke all on live_private.boards from anon;
    create policy own_receipts on live_private.boards for select to authenticated
        using (live_private.can_publish(venue_slug));
    -- Narrow the three known Bolt policies in place. A different permissive
    -- writer policy could grant additional access, so fail closed on drift.
    if exists (select from pg_policies where schemaname='public' and tablename='live_boards'
        and permissive='PERMISSIVE' and cmd <> 'SELECT' and policyname not in
        ('live_boards_operator_insert','live_boards_operator_update','live_boards_operator_delete'))
    then raise exception 'Unexpected live_boards writer policy; check access before upgrading'; end if;
    revoke insert, update, delete, truncate on public.live_boards from public, anon;
    revoke truncate on public.live_boards from authenticated;
    alter policy live_boards_operator_insert on public.live_boards to authenticated
        with check (live_private.can_publish(venue_slug));
    alter policy live_boards_operator_update on public.live_boards to authenticated
        using (live_private.can_publish(venue_slug)) with check (live_private.can_publish(venue_slug));
    alter policy live_boards_operator_delete on public.live_boards to authenticated
        using (live_private.can_publish(venue_slug));

    insert into public.live_venues(slug, name)
        select venue_slug, coalesce(nullif(btrim(venue_name), ''), venue_slug)
          from public.live_boards on conflict do nothing;
    -- Register the web manager's current locations without copying any race,
    -- entry, rider or contact records. Never add a synthetic board to the site.
    if to_regclass('public.races') is not null then
        insert into public.live_venues(slug, name)
            select distinct slug, name from (
                select trim(both '-' from regexp_replace(lower(name), '[^a-z0-9]+', '-', 'g')) as slug, name
                from (select coalesce(nullif(btrim(venue), ''), btrim(location)) as name from public.races) r
            ) names where length(slug) between 1 and 64
            on conflict do nothing;
    end if;
end $$;

create or replace view public.live_operator_venues with (security_invoker = true) as
    select v.slug, v.name, v.allow_names, coalesce(b.revision, 0) as revision
      from public.live_venues v left join public.live_boards b on b.venue_slug = v.slug
     where live_private.can_publish(v.slug);
revoke all on public.live_operator_venues from public, anon, authenticated;
grant select on public.live_operator_venues to authenticated;

-- Bolt's original install did not include the desk's private v1 validator.
create or replace function live_private.valid_snapshot(doc jsonb, allow_names boolean)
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

create or replace function public.publish_live_timing(
    p_venue text, p_expected bigint, p_request uuid, p_snapshot jsonb
) returns bigint language plpgsql security invoker set search_path = '' as $$
declare
    receipt live_private.boards;
    venue public.live_venues;
    bolt boolean := (select relkind = 'r' from pg_class where oid = 'public.live_boards'::regclass);
    current_revision bigint;
    current_snapshot jsonb;
begin
    select * into venue from public.live_venues where slug = p_venue;
    if not found or not live_private.can_publish(p_venue) then
        raise exception 'No permission to publish for this venue' using errcode = '42501';
    end if;
    if p_request is null or p_expected is null or (p_snapshot is not null and (
        octet_length(p_snapshot::text) > 524288
        or not live_private.valid_snapshot(p_snapshot, venue.allow_names)
    )) then
        raise exception 'Invalid live timing snapshot' using errcode = '22023';
    end if;

    insert into live_private.boards(venue_slug) values (p_venue) on conflict do nothing;
    select * into strict receipt from live_private.boards where venue_slug = p_venue for update;
    if bolt then
        select b.revision, b.snapshot into current_revision, current_snapshot
          from public.live_boards b where b.venue_slug = p_venue for update;
        current_revision := coalesce(current_revision, 0);
    else
        current_revision := receipt.revision;
        current_snapshot := receipt.snapshot;
    end if;
    if receipt.request_id = p_request and receipt.revision = current_revision
       and current_snapshot is not distinct from p_snapshot then return current_revision; end if;
    if current_revision <> p_expected or receipt.request_id = p_request then
        raise exception 'Venue was updated by another publisher' using errcode = 'PT409';
    end if;

    if bolt then
        -- Preserve both the rich snapshot and the older flattened website
        -- fields. The original phase constraint only accepts three values.
        insert into public.live_boards as b
            (venue_slug, venue_name, revision, updated_at, snapshot, schema_version,
             event_id, event_name, event_date, race_id, race_name, phase, lap_length_m,
             planned_laps, elapsed_ms, captured_at, kop, peloton, remaining, active,
             standings, passings, sprints)
        values (p_venue, venue.name, current_revision + 1, now(), p_snapshot, 1,
            (p_snapshot->>'event_id')::uuid, p_snapshot->>'event_name', (p_snapshot->>'event_date')::date,
            (p_snapshot->>'race_id')::uuid, p_snapshot->>'race_name',
            case p_snapshot->>'phase' when 'started' then 'started' when 'finished' then 'finished' else 'ready' end,
            coalesce((p_snapshot->>'lap_length_m')::integer, 400),
            (p_snapshot->>'planned_laps')::integer, (p_snapshot->>'elapsed_ms')::bigint,
            (p_snapshot->>'captured_at')::timestamptz, (p_snapshot->>'kop')::integer,
            (p_snapshot->>'peloton')::integer, (p_snapshot->>'remaining')::integer,
            (p_snapshot->>'active')::integer, coalesce(p_snapshot->'standings', '[]'::jsonb),
            coalesce(p_snapshot->'passings', '[]'::jsonb), coalesce(p_snapshot->'sprints', '[]'::jsonb))
        on conflict (venue_slug) do update set
            venue_name=excluded.venue_name, revision=excluded.revision, updated_at=excluded.updated_at,
            snapshot=excluded.snapshot, schema_version=excluded.schema_version, event_id=excluded.event_id,
            event_name=excluded.event_name, event_date=excluded.event_date, race_id=excluded.race_id,
            race_name=excluded.race_name, phase=excluded.phase, lap_length_m=excluded.lap_length_m,
            planned_laps=excluded.planned_laps, elapsed_ms=excluded.elapsed_ms, captured_at=excluded.captured_at,
            kop=excluded.kop, peloton=excluded.peloton, remaining=excluded.remaining, active=excluded.active,
            standings=excluded.standings, passings=excluded.passings, sprints=excluded.sprints
        where b.revision = p_expected;
        if not found then
            raise exception 'Venue was updated by another publisher' using errcode = 'PT409';
        end if;
    end if;
    update live_private.boards
       set revision = current_revision + 1, request_id = p_request, updated_at = now(),
           snapshot = case when bolt then null else p_snapshot end
     where venue_slug = p_venue;
    if not found then raise exception 'Access revoked' using errcode = '42501'; end if;
    return current_revision + 1;
end $$;
revoke execute on function live_private.valid_snapshot(jsonb, boolean),
    public.publish_live_timing(text, bigint, uuid, jsonb) from public, anon, authenticated;
grant execute on function live_private.valid_snapshot(jsonb, boolean),
    public.publish_live_timing(text, bigint, uuid, jsonb) to authenticated;

create or replace function live_private.notify_board() returns trigger
language plpgsql security definer set search_path = '' as $$
begin
    if (select auth.uid()) is null or not live_private.can_publish(new.venue_slug) then
        raise exception 'Unassigned publisher' using errcode = '42501';
    end if;
    perform realtime.send(jsonb_build_object('revision', new.revision),
                          'stand', 'baan:' || new.venue_slug, false);
    return new;
end $$;
revoke execute on function live_private.notify_board() from public, anon, authenticated;
create or replace trigger live_board_changed after update on live_private.boards
    for each row execute function live_private.notify_board();
notify pgrst, 'reload schema';
