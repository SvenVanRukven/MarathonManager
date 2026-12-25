-- Run from the repository root against the disposable test cluster, not production.
\set ON_ERROR_STOP on
begin;
create temp table example(line text);
\copy example from 'bolt/sample-board.json'
select (string_agg(line, E'\n')::jsonb -> 'snapshot')::text as fixture from example \gset
set local mm.fixture = :'fixture';
insert into public.live_venues(slug, name) values ('testbaan', 'Testbaan'), ('other', 'Other');
insert into auth.users(id) values ('b283ae24-12bd-44b6-889d-b1af6e4dcaf6');
insert into live_private.operators values ('b283ae24-12bd-44b6-889d-b1af6e4dcaf6', 'testbaan');

set local role anon;
do $$
begin
    assert (select count(*) from public.live_boards where revision = 0 and snapshot is null) = 2;
    assert not has_table_privilege('public.live_venues', 'UPDATE');
    assert not has_table_privilege('public.live_operator_venues', 'SELECT');
    assert has_table_privilege('public.live_publish_venues', 'SELECT');
    assert not has_table_privilege('live_private.boards', 'INSERT');
    assert not has_table_privilege('public.live_boards', 'INSERT');
    assert not has_table_privilege('live_private.operators', 'SELECT');
    assert has_function_privilege('public.publish_live_timing(text,bigint,uuid,jsonb)', 'EXECUTE');
end $$;

set local role authenticated;
set local request.jwt.claim.sub = 'b283ae24-12bd-44b6-889d-b1af6e4dcaf6';
do $$
declare
    doc jsonb := current_setting('mm.fixture')::jsonb;
    req uuid := gen_random_uuid();
begin
    assert (select count(*) from public.live_publish_venues) = 2;
    assert not has_table_privilege('live_private.operators', 'INSERT');
    begin
        perform public.publish_live_timing('missing', 0, req, doc);
        raise exception 'Unknown rink accepted';
    exception when insufficient_privilege then null;
    end;
    begin
        perform public.publish_live_timing('testbaan', 0, req, jsonb_set(doc, '{standings,0,name}', '"Test"'));
        raise exception 'Names accepted without permission';
    exception when invalid_parameter_value then null;
    end;
    begin
        perform public.publish_live_timing('testbaan', 0, req, jsonb_set(doc, '{passings,0,transponder}', '"chip"'));
        raise exception 'Raw transponder accepted';
    exception when invalid_parameter_value then null;
    end;
    assert public.publish_live_timing('testbaan', 0, req, doc) = 1;
    assert public.publish_live_timing('testbaan', 0, req, doc) = 1;
    begin
        perform public.publish_live_timing('testbaan', 0, gen_random_uuid(), doc);
        raise exception 'Stale publisher accepted';
    exception when sqlstate 'PT409' then null;
    end;
end $$;

set local role anon;
do $$
begin
    assert (select snapshot = current_setting('mm.fixture')::jsonb
            from public.live_boards where venue_slug = 'testbaan');
    assert (select snapshot is null from public.live_boards where venue_slug = 'other');
end $$;

reset role;
do $$
begin
    assert (select count(*) from realtime.test_messages) = 1;
    assert (select event_name = 'stand' and topic = 'baan:testbaan' and not private
            and payload = '{"revision":1}'::jsonb from realtime.test_messages);
end $$;
update public.live_venues set allow_names = true where slug = 'testbaan';
set local role authenticated;
select public.publish_live_timing('testbaan', 1, gen_random_uuid(),
    jsonb_set(current_setting('mm.fixture')::jsonb, '{standings,0,name}', '"Test"'));
reset role;
update public.live_venues set allow_names = false where slug = 'testbaan';
set local role anon;
do $$
begin
    assert (select snapshot is null from public.live_boards where venue_slug = 'testbaan');
end $$;
set local role authenticated;
do $$
begin
    assert public.publish_live_timing('testbaan', 2, gen_random_uuid(), null) = 3;
    assert (select revision = 3 and snapshot is null from public.live_boards where venue_slug = 'testbaan');
end $$;
rollback;
