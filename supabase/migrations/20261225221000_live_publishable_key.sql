-- Desk publication uses the project URL and publishable key only.
-- The publishable key is public, so this intentionally lets any holder of
-- that key replace a registered venue board through the validated RPC.
-- Direct table writes stay closed. Operator assignment no longer gates a write.
do $$
begin
    if to_regclass('public.live_boards') is null
       or to_regprocedure('public.publish_live_timing(text,bigint,uuid,jsonb)') is null then
        raise exception 'Install the live board contract before publishable-key publication';
    end if;
end $$;

create or replace view public.live_publish_venues with (security_invoker = true) as
    select v.slug, v.name, v.allow_names, coalesce(b.revision, 0) as revision
      from public.live_venues v
      left join public.live_boards b on b.venue_slug = v.slug;
revoke all on public.live_publish_venues from public, anon, authenticated;
grant select on public.live_publish_venues to anon, authenticated;

create or replace function public.publish_live_timing(
    p_venue text, p_expected bigint, p_request uuid, p_snapshot jsonb
) returns bigint language plpgsql security definer set search_path = '' as $$
declare
    receipt live_private.boards;
    venue public.live_venues;
    bolt boolean := (select relkind = 'r' from pg_class where oid = 'public.live_boards'::regclass);
    current_revision bigint;
    current_snapshot jsonb;
begin
    select * into venue from public.live_venues where slug = p_venue;
    if not found then
        raise exception 'Unknown live venue' using errcode = '42501';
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
    if not found then raise exception 'Live board receipt missing' using errcode = '42501'; end if;
    return current_revision + 1;
end $$;
revoke execute on function public.publish_live_timing(text, bigint, uuid, jsonb)
    from public, anon, authenticated;
grant execute on function public.publish_live_timing(text, bigint, uuid, jsonb)
    to anon, authenticated;

create or replace function live_private.notify_board() returns trigger
language plpgsql security definer set search_path = '' as $$
begin
    perform realtime.send(jsonb_build_object('revision', new.revision),
                          'stand', 'baan:' || new.venue_slug, false);
    return new;
end $$;
revoke execute on function live_private.notify_board() from public, anon, authenticated;
notify pgrst, 'reload schema';
