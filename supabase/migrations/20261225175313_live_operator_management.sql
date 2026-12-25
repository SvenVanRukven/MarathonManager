-- Also works as the first step on an existing Bolt live_boards table. Do not
-- run the fresh-project 20261225151204 migration against that table.
do $$
begin
    if to_regclass('public.live_boards') is null then
        raise exception 'Install the v1 live board contract before operator management';
    end if;
end $$;

create schema if not exists live_private;
revoke all on schema live_private from public, anon, authenticated;
grant usage on schema live_private to anon, authenticated;

create table if not exists public.live_venues (
    slug text primary key check (slug ~ '^[a-z0-9]+(-[a-z0-9]+)*$' and length(slug) <= 64),
    name text not null check (btrim(name) <> ''),
    allow_names boolean not null default false
);
create table if not exists live_private.operators (
    user_id uuid references auth.users(id) on delete cascade,
    venue_slug text references public.live_venues(slug) on delete cascade,
    primary key (user_id, venue_slug)
);
create index if not exists operators_venue_idx on live_private.operators(venue_slug);

-- No public command may create or promote an administrator. Bootstrap via
-- the project owner's SQL editor after confirming the intended Auth user.
create table live_private.superadmins (
    user_id uuid primary key references auth.users(id) on delete cascade
);
alter table live_private.superadmins enable row level security;
alter table live_private.operators enable row level security;
alter table public.live_venues enable row level security;
revoke all on live_private.superadmins, live_private.operators, public.live_venues
    from public, anon, authenticated;
grant select on live_private.superadmins, live_private.operators to authenticated;
grant select on public.live_venues to anon, authenticated;
create policy own_admin_status on live_private.superadmins for select to authenticated
    using (user_id = (select auth.uid()));
drop policy if exists own_assignments on live_private.operators;
create policy own_assignments on live_private.operators for select to authenticated
    using (user_id = (select auth.uid()));
drop policy if exists venue_directory on public.live_venues;
create policy venue_directory on public.live_venues for select to anon, authenticated using (true);

create function public.live_is_superadmin() returns boolean
language sql stable security invoker set search_path = '' as $$
    select exists (select from live_private.superadmins where user_id = (select auth.uid()))
$$;

-- Always check the actual caller, even from a trigger or privileged function.
-- Do not rely on user-editable JWT metadata or a fixed list of current rinks.
create function live_private.can_publish(target text) returns boolean
language sql stable security invoker set search_path = '' as $$
    select (select auth.uid()) is not null and (
        (select public.live_is_superadmin()) or exists (
            select from live_private.operators
            where user_id = (select auth.uid()) and venue_slug = target
        )
    )
$$;

-- The only elevated operations are kept outside the exposed schema. They
-- need to resolve confirmed Auth identities and manage private assignments.
create function live_private.require_admin() returns void
language plpgsql stable security invoker set search_path = '' as $$
begin
    if (select auth.uid()) is null or not public.live_is_superadmin() then
        raise exception 'Live Marathon superadmin required' using errcode = '42501';
    end if;
end $$;

create function live_private.operator_list()
returns table (user_id uuid, email text, venue_slug text, venue_name text)
language plpgsql stable security definer set search_path = '' as $$
begin
    perform live_private.require_admin();
    return query
        select o.user_id, u.email::text, o.venue_slug, v.name
          from live_private.operators o
          join auth.users u on u.id = o.user_id
          join public.live_venues v on v.slug = o.venue_slug
         order by lower(u.email), v.name;
end $$;

create function live_private.assign_operator(p_email text, p_venue text) returns boolean
language plpgsql security definer set search_path = '' as $$
declare
    target uuid;
begin
    perform live_private.require_admin();
    if not exists (select from public.live_venues where slug = p_venue) then
        raise exception 'Unknown venue' using errcode = '22023';
    end if;
    select id into strict target from auth.users
     where lower(email) = lower(btrim(p_email)) and email_confirmed_at is not null
       and deleted_at is null and not is_anonymous and (banned_until is null or banned_until < now());
    if exists (select from live_private.superadmins where user_id = target) then
        raise exception 'Superadmin already has all venues' using errcode = '22023';
    end if;
    insert into live_private.operators(user_id, venue_slug)
        values (target, p_venue) on conflict do nothing;
    return found;
exception
    when no_data_found or too_many_rows then
        raise exception 'Expected one active, confirmed operator account' using errcode = '22023';
end $$;

create function live_private.remove_operator(p_user uuid, p_venue text) returns integer
language plpgsql security definer set search_path = '' as $$
declare
    removed integer;
begin
    perform live_private.require_admin();
    if p_user is null or exists (select from live_private.superadmins where user_id = p_user) then
        raise exception 'Choose a regular operator' using errcode = '22023';
    end if;
    -- A deliberate null venue removes all assignments, never the Auth account.
    delete from live_private.operators where user_id = p_user
       and (p_venue is null or venue_slug = p_venue);
    get diagnostics removed = row_count;
    return removed;
end $$;

create function public.live_list_operators()
returns table (user_id uuid, email text, venue_slug text, venue_name text)
language sql stable security invoker set search_path = '' as $$
    select * from live_private.operator_list()
$$;
create function public.live_assign_operator(p_email text, p_venue text) returns boolean
language sql security invoker set search_path = '' as $$
    select live_private.assign_operator(p_email, p_venue)
$$;
create function public.live_remove_operator(p_user uuid, p_venue text) returns integer
language sql security invoker set search_path = '' as $$
    select live_private.remove_operator(p_user, p_venue)
$$;

-- A new venue can only be registered by an app administrator. Publishing
-- names stays off unless a database owner explicitly enables it.
grant insert (slug, name) on public.live_venues to authenticated;
create policy admin_registers_venue on public.live_venues for insert to authenticated
    with check ((select public.live_is_superadmin()) and not allow_names);

revoke execute on function live_private.require_admin(), live_private.can_publish(text),
    live_private.operator_list(), live_private.assign_operator(text,text),
    live_private.remove_operator(uuid,text), public.live_is_superadmin(),
    public.live_list_operators(), public.live_assign_operator(text,text),
    public.live_remove_operator(uuid,text) from public, anon, authenticated;
grant execute on function live_private.can_publish(text), live_private.operator_list(),
    live_private.assign_operator(text,text), live_private.remove_operator(uuid,text),
    public.live_is_superadmin(), public.live_list_operators(),
    public.live_assign_operator(text,text), public.live_remove_operator(uuid,text) to authenticated;
