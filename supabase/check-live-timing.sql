-- Read-only. Run in the SQL Editor of the same project as the desk.
-- This checks the database contract for publishable-key publication.
with objects as (
    select to_regclass('public.live_publish_venues') as venues,
           to_regclass('public.live_boards') as boards,
           to_regprocedure('public.publish_live_timing(text,bigint,uuid,jsonb)') as publish
)
select
    venues is not null as venue_view_exists,
    (select count(*) = 4 from information_schema.columns
     where table_schema = 'public' and table_name = 'live_publish_venues'
       and column_name in ('slug', 'name', 'allow_names', 'revision')) as venue_columns_ok,
    coalesce(has_table_privilege('anon', venues, 'SELECT')
             and has_table_privilege('anon', to_regclass('public.live_venues'), 'SELECT')
             and has_table_privilege('anon', boards, 'SELECT'),
             false) as venue_read_grants_ok,
    coalesce(has_function_privilege('anon', publish, 'EXECUTE')
             and has_function_privilege('authenticated', publish, 'EXECUTE'), false) as publish_rpc_ok,
    coalesce(not has_table_privilege('anon', boards, 'INSERT')
             and not has_table_privilege('anon', boards, 'UPDATE')
             and not has_table_privilege('anon', to_regclass('live_private.boards'), 'INSERT'),
             false) as direct_writes_closed,
    coalesce(has_table_privilege('anon', boards, 'SELECT'), false) as spectator_read_ok
from objects;
