-- Only for an EMPTY, disposable vanilla PostgreSQL cluster. Never run on
-- Supabase. This lets CI exercise real grants, RLS and trigger arguments
-- without project keys or a hosted Auth / Realtime server.
create role anon nologin;
create role authenticated nologin;
create schema auth;
create table auth.users(
    id uuid primary key, email text, email_confirmed_at timestamptz,
    deleted_at timestamptz, is_anonymous boolean not null default false, banned_until timestamptz
);
create function auth.uid() returns uuid language sql stable as $$
    select nullif(current_setting('request.jwt.claim.sub', true), '')::uuid
$$;
grant usage on schema auth to authenticated;
create schema realtime;
create table realtime.test_messages(payload jsonb, event_name text, topic text, private boolean);
create function realtime.send(jsonb, text, text, boolean) returns void language sql as $$
    insert into realtime.test_messages values ($1, $2, $3, $4)
$$;
