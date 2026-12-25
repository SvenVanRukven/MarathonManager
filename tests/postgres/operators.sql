-- pg_virtualenv only. Run after the two operator migrations, with either the
-- standalone v1 migration or the existing Bolt table fixture installed first.
\set ON_ERROR_STOP on
begin;
create temp table example(line text);
\copy example from 'bolt/sample-board.json'
select (string_agg(line, E'\n')::jsonb -> 'snapshot')::text as fixture from example \gset
set local mm.fixture = :'fixture';
select relkind = 'r' as bolt from pg_class where oid = 'public.live_boards'::regclass \gset
\if :bolt
do $$
begin
    assert (select count(*) from public.live_boards) = 1;
    assert (select revision = 19 and snapshot = '{"schema_version":1,"prior":true}'::jsonb
            from public.live_boards where venue_slug = 'practice');
    assert (select count(*) from public.races) = 2;
    assert (select count(*) from public.live_venues) = 3;
end $$;
\else
insert into public.live_venues(slug,name)
    values ('practice','Practice'), ('north-rink','North Rink'), ('south-rink','South Rink');
\endif
insert into auth.users(id,email,email_confirmed_at) values
    ('00000000-0000-4000-a000-000000000001','owner@example.test',now()),
    ('00000000-0000-4000-a000-000000000002','operator@example.test',now()),
    ('00000000-0000-4000-a000-000000000003','pending@example.test',null);
insert into live_private.superadmins(user_id) values ('00000000-0000-4000-a000-000000000001');

set local role anon;
do $$
begin
    assert not has_function_privilege('public.live_assign_operator(text,text)', 'EXECUTE');
    assert not has_function_privilege('public.live_remove_operator(uuid,text)', 'EXECUTE');
    assert not has_function_privilege('public.live_list_operators()', 'EXECUTE');
    assert not has_table_privilege('public.live_operator_venues', 'SELECT');
end $$;

set local role authenticated;
set local request.jwt.claim.sub = '00000000-0000-4000-a000-000000000002';
do $$
begin
    assert not public.live_is_superadmin();
    assert not exists (select from public.live_operator_venues);
    assert not has_table_privilege('live_private.superadmins','INSERT');
    assert not has_table_privilege('live_private.operators','INSERT');
    assert not has_table_privilege('live_private.boards','TRUNCATE');
    begin
        perform public.live_assign_operator('operator@example.test','practice');
        raise exception 'Self-assignment succeeded';
    exception when insufficient_privilege then null; end;
    begin
        perform * from public.live_list_operators();
        raise exception 'Operator gained access to directory';
    exception when insufficient_privilege then null; end;
    begin
        insert into public.live_venues(slug,name) values ('bogus','Bogus');
        raise exception 'Operator created a rink';
    exception when insufficient_privilege then null; end;
end $$;
\if :bolt
do $$
begin
    update public.live_boards set revision=99 where venue_slug='practice';
    assert not found;
    delete from public.live_boards where venue_slug='practice';
    assert not found;
    begin
        insert into public.live_boards(venue_slug) values ('new-unauthorized');
        raise exception 'Unassigned direct insert succeeded';
    exception when insufficient_privilege then null; end;
end $$;
\endif

set local request.jwt.claim.sub = '00000000-0000-4000-a000-000000000001';
do $$
declare
    doc jsonb := current_setting('mm.fixture')::jsonb;
    req uuid := gen_random_uuid();
    prior bigint;
begin
    assert public.live_is_superadmin();
    assert (select count(*) from public.live_operator_venues) = 3;
    assert not has_column_privilege('public.live_venues','allow_names','INSERT');
    assert not has_table_privilege('live_private.superadmins','INSERT,UPDATE,DELETE,TRUNCATE');
    insert into public.live_venues(slug,name) values ('new-rink','New Rink');
    assert (select count(*) from public.live_operator_venues) = 4;
    assert public.publish_live_timing('new-rink', 0, gen_random_uuid(), doc) = 1;
    select revision into strict prior from public.live_operator_venues where slug = 'practice';
    assert public.publish_live_timing('practice', prior, req, doc) = prior + 1;
    assert public.publish_live_timing('practice', prior, req, doc) = prior + 1;
    begin
        perform public.publish_live_timing('practice',prior,gen_random_uuid(),doc);
        raise exception 'Concurrent stale write accepted';
    exception when sqlstate 'PT409' then null; end;
    assert public.live_assign_operator(' OPERATOR@example.test ', 'south-rink');
    assert not public.live_assign_operator('operator@example.test','south-rink');
    assert public.live_assign_operator('operator@example.test','north-rink');
    assert (select count(*) from public.live_list_operators()) = 2;
    begin
        perform public.live_assign_operator('pending@example.test','practice');
        raise exception 'Unconfirmed account accepted';
    exception when invalid_parameter_value then null; end;
    begin
        perform public.live_assign_operator('operator@example.test','unknown-baan');
        raise exception 'Unregistered venue accepted';
    exception when invalid_parameter_value then null; end;
    begin
        perform public.live_remove_operator(auth.uid(),null);
        raise exception 'Admin could remove own admin access';
    exception when invalid_parameter_value then null; end;
    assert public.live_remove_operator('00000000-0000-4000-a000-000000000002','north-rink') = 1;
end $$;

set local request.jwt.claim.sub = '00000000-0000-4000-a000-000000000002';
do $$
declare
    doc jsonb := current_setting('mm.fixture')::jsonb;
begin
    assert (select array_agg(slug) = array['south-rink'] from public.live_operator_venues);
    begin
        perform public.publish_live_timing('south-rink',0,gen_random_uuid(),
            jsonb_set(doc, '{standings,0,name}', '"Test"'));
        raise exception 'Names published without venue permission';
    exception when invalid_parameter_value then null; end;
    assert public.publish_live_timing('south-rink',0,gen_random_uuid(),doc) = 1;
    assert public.publish_live_timing('south-rink',1,gen_random_uuid(),doc || '{"phase":"paused"}') = 2;
    begin
        perform public.publish_live_timing('north-rink',0,gen_random_uuid(),doc);
        raise exception 'Unauthorized publish succeeded';
    exception when insufficient_privilege then null; end;
    begin
        perform public.live_remove_operator(auth.uid(),null);
        raise exception 'Non-admin operator revoked access';
    exception when insufficient_privilege then null; end;
end $$;
\if :bolt
do $$
begin
    assert (select phase = 'ready' and snapshot->>'phase' = 'paused' and revision = 2
            and standings = snapshot->'standings' and race_name = snapshot->>'race_name'
            from public.live_boards where venue_slug='south-rink');
    update public.live_boards set revision=99 where venue_slug='practice';
    assert not found;
    begin
        update public.live_boards set venue_slug='north-rink' where venue_slug='south-rink';
        raise exception 'Operator moved a board to another venue';
    exception when insufficient_privilege then null; end;
end $$;
\endif

set local request.jwt.claim.sub = '00000000-0000-4000-a000-000000000001';
do $$
begin
    assert public.live_remove_operator('00000000-0000-4000-a000-000000000002',null) = 1;
    assert not exists (select from public.live_list_operators());
    assert public.publish_live_timing('new-rink',1,gen_random_uuid(),null) = 2;
end $$;
set local request.jwt.claim.sub = '00000000-0000-4000-a000-000000000002';
do $$
begin
    assert not exists (select from public.live_operator_venues);
    begin
        perform public.publish_live_timing('south-rink',2,gen_random_uuid(),null);
        raise exception 'Revoked operator still has access';
    exception when insufficient_privilege then null; end;
end $$;
set local role anon;
do $$
begin
    assert (select snapshot is null and revision = 2 from public.live_boards where venue_slug='new-rink');
    assert (select snapshot->>'phase' = 'paused' from public.live_boards where venue_slug='south-rink');
end $$;
reset role;
do $$
begin
    assert (select count(*) from auth.users where email = 'operator@example.test') = 1;
    assert (select count(*) from realtime.test_messages) = 5;
end $$;
rollback;
