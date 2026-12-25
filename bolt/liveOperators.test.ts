import assert from 'node:assert/strict'
import { test } from 'node:test'
import { createClient } from '@supabase/supabase-js'
import { createLiveOperators } from './liveOperators.ts'

function manager(fetch: typeof globalThis.fetch) {
  return createLiveOperators(createClient('https://local.invalid', 'sb_publishable_test', {
    global: { fetch },
    accessToken: async () => 'test-session',
  }))
}

test('the manager reuses the signed-in session and only sends scoped operations', async () => {
  const venue = { slug: 'south', name: 'South', allow_names: false, revision: 0 }
  const user = '00000000-0000-4000-a000-000000000002'
  const email = 'operator@example.test'
  const row = { user_id: user, email, venue_slug: venue.slug, venue_name: venue.name }
  const calls: [string, unknown][] = []
  const api = manager(async (input, init) => {
    const url = new URL(input.toString())
    const headers = new Headers(init?.headers)
    assert.equal(headers.get('apikey'), 'sb_publishable_test')
    assert.equal(headers.get('authorization'), 'Bearer test-session')
    const body = init?.body ? JSON.parse(String(init.body)) : null
    const path = url.pathname.replace(/^\/rest\/v1\//, '')
    calls.push([path, body])
    if (path === 'live_operator_venues') {
      assert.equal(init?.method, 'GET')
      assert.equal(url.searchParams.get('select'), 'slug,name,allow_names,revision')
      return Response.json([venue])
    }
    assert.equal(init?.method, 'POST')
    switch (path) {
      case 'rpc/live_is_superadmin': return Response.json(true)
      case 'live_venues': return new Response(null, { status: 201 })
      case 'rpc/live_list_operators': return Response.json([row])
      case 'rpc/live_assign_operator': return Response.json(false)
      case 'rpc/live_remove_operator': return Response.json(body.p_venue === null ? 2 : 1)
      default: throw new Error(`Unexpected manager route: ${path}`)
    }
  })
  assert.equal(await api.isSuperadmin(), true)
  await api.registerVenue('south', ' South ')
  assert.deepEqual(await api.listVenues(), [venue])
  assert.equal(await api.assignOperator(` ${email} `, 'south'), false)
  assert.deepEqual(await api.listOperators(), [row])
  assert.equal(await api.removeOperator(user, 'south'), 1)
  assert.equal(await api.removeOperator(user, null), 2)
  assert.deepEqual(calls, [
    ['rpc/live_is_superadmin', {}],
    ['live_venues', { slug: 'south', name: 'South' }],
    ['live_operator_venues', null],
    ['rpc/live_assign_operator', { p_email: email, p_venue: 'south' }],
    ['rpc/live_list_operators', {}],
    ['rpc/live_remove_operator', { p_user: user, p_venue: 'south' }],
    ['rpc/live_remove_operator', { p_user: user, p_venue: null }],
  ])
})

test('an empty venue never becomes a request to remove all assignments', async () => {
  let requests = 0
  const api = manager(async () => { requests++; return Response.json(null) })
  await assert.rejects(api.removeOperator('user', '  '), /baancode/)
  await assert.rejects(api.removeOperator(' ', null), /operator/)
  await assert.rejects(api.assignOperator('', 'south'), /e-mailadres/)
  await assert.rejects(api.registerVenue('not/a/slug', 'Test'), /baancode/)
  await assert.rejects(api.registerVenue('a'.repeat(65), 'Test'), /baancode/)
  await assert.rejects(api.registerVenue('south', '  '), /naam/)
  assert.equal(requests, 0)
})

test('role detection fails closed and revoked access is not treated as an empty list', async () => {
  const api = manager(async input => {
    if (input.toString().endsWith('/live_is_superadmin')) return Response.json('true')
    return Response.json({ code: '42501', message: 'Live Marathon superadmin required' }, { status: 403 })
  })
  assert.equal(await api.isSuperadmin(), false)
  await assert.rejects(api.listOperators(), { code: '42501' })
  await assert.rejects(api.assignOperator('operator@example.test', 'south'), { code: '42501' })
  await assert.rejects(api.removeOperator('user', null), { code: '42501' })
  await assert.rejects(api.registerVenue('south', 'South'), { code: '42501' })
})
