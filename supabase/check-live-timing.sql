-- Read-only. Run in the SQL Editor of the same project as the desk.
-- This checks the database contract, not an operator's password.
with objects as (
    select to_regclass('public.live_operator_venues') as venues,
           to_regclass('public.live_boards') as boards,
           to_regprocedure('public.publish_live_timing(text,bigint,uuid,jsonb)') as publish
)
select
    venues is not null as venue_view_exists,
    (select count(*) = 4 from information_schema.columns
     where table_schema = 'public' and table_name = 'live_operator_venues'
       and column_name in ('slug', 'name', 'allow_names', 'revision')) as venue_columns_ok,
    coalesce(has_schema_privilege('authenticated', to_regnamespace('live_private'), 'USAGE')
             and has_table_privilege('authenticated', venues, 'SELECT')
             and has_table_privilege('authenticated', to_regclass('public.live_venues'), 'SELECT')
             and has_table_privilege('authenticated', to_regclass('live_private.operators'), 'SELECT')
             and has_table_privilege('authenticated', to_regclass('live_private.boards'), 'SELECT'),
             false) as operator_read_grants_ok,
    coalesce(has_function_privilege('authenticated', publish, 'EXECUTE'), false) as operator_rpc_ok,
    coalesce(has_table_privilege('anon', boards, 'SELECT'), false) as spectator_read_ok
from objects;
