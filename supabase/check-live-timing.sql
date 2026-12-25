-- Read-only. Run in the SQL Editor of the same project as the desk.
-- This checks the database contract, not an operator's password.
with objects as (
    select to_regclass('public.live_operator_venues') as venues,
           to_regclass('public.live_boards') as boards,
           to_regprocedure('public.publish_live_timing(text,bigint,uuid,jsonb)') as publish
), management_api(fn) as (
    values (to_regprocedure('public.live_is_superadmin()')),
           (to_regprocedure('public.live_list_operators()')),
           (to_regprocedure('public.live_assign_operator(text,text)')),
           (to_regprocedure('public.live_remove_operator(uuid,text)'))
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
    coalesce(has_function_privilege('authenticated', publish, 'EXECUTE')
             and not has_function_privilege('anon', publish, 'EXECUTE'), false) as operator_rpc_ok,
    (select bool_and(fn is not null and has_function_privilege('authenticated', fn, 'EXECUTE')
                     and not has_function_privilege('anon', fn, 'EXECUTE'))
       from management_api) as operator_management_api_ok,
    (select count(*) = 2 and bool_and(relrowsecurity and
                not has_table_privilege('authenticated', oid, 'INSERT,UPDATE,DELETE,TRUNCATE')
                and not has_table_privilege('anon', oid, 'SELECT,INSERT,UPDATE,DELETE,TRUNCATE'))
       from pg_class where oid in (to_regclass('live_private.operators'),
                                   to_regclass('live_private.superadmins'))) as assignments_protected,
    coalesce(has_table_privilege('anon', boards, 'SELECT'), false) as spectator_read_ok
from objects;
