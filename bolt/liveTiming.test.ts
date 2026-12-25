import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { test } from 'node:test'
import { createClient, type SupabaseClient } from '@supabase/supabase-js'
import { createLiveTiming, isStale, raceClockMs, type LiveBoard } from './liveTiming.ts'

const board: LiveBoard = JSON.parse(readFileSync(new URL('./sample-board.json', import.meta.url), 'utf8'))
const snapshot = board.snapshot!
const now = Date.parse(snapshot.captured_at)

test('clock runs between heartbeats, freezes on pause/finish and stops extrapolating stale data', () => {
  assert.equal(raceClockMs(snapshot, now + 1250), 65250)
  assert.equal(raceClockMs({ ...snapshot, phase: 'paused' }, now + 1250), 64000)
  assert.equal(raceClockMs({ ...snapshot, phase: 'finished' }, now + 1250), 64000)
  assert.equal(isStale(snapshot, now + 46_000), true)
  assert.equal(raceClockMs(snapshot, now + 60_000), 109000)
  assert.equal(isStale({ ...snapshot, phase: 'finished' }, now + 60_000), false)
})

function browser(fetch: typeof globalThis.fetch) {
  return createClient('https://local.invalid', 'sb_publishable_test', {
    global: { fetch },
    auth: { persistSession: false, autoRefreshToken: false },
  })
}

test('public reader uses one filtered PostgREST GET and handles empty boards', async () => {
  const api = createLiveTiming(browser(async (input, init) => {
    const url = new URL(input.toString())
    assert.equal(init?.method, 'GET')
    assert.equal(url.pathname, '/rest/v1/live_boards')
    assert.equal(new Headers(init?.headers).get('apikey'), 'sb_publishable_test')
    switch (url.searchParams.get('venue_slug')) {
      case 'eq.testbaan': return Response.json([board])
      case 'eq.empty': return Response.json([{ ...board, snapshot: null }])
      case null:
        assert.equal(url.searchParams.get('select')?.includes('snapshot'), false)
        return Response.json([{ venue_slug: 'testbaan' }])
      default: return Response.json([])
    }
  }))
  assert.equal((await api.listVenues())[0].venue_slug, 'testbaan')
  assert.deepEqual(await api.getBoard('testbaan'), board)
  assert.equal((await api.getBoard('empty'))?.snapshot, null)
  assert.equal(await api.getBoard('unknown'), null)
  await assert.rejects(api.getBoard('bad/venue'))
})

test('join, burst, reconnect and unsubscribe use the database, not broadcast payloads', { timeout: 5000 }, async () => {
  let reads = 0
  let removed = 0
  let notify!: (payload: unknown) => void
  let status!: (s: string) => void
  const db = browser(async () => Response.json([{ ...board, revision: ++reads }]))
  const stub = {
    from: db.from.bind(db),
    channel(topic: string) {
      assert.equal(topic, 'baan:testbaan')
      return {
        on(type: string, filter: unknown, cb: typeof notify) {
          assert.equal(type, 'broadcast')
          assert.deepEqual(filter, { event: 'stand' })
          notify = cb
          return this
        },
        subscribe(cb: typeof status) { status = cb; return this },
      }
    },
    removeChannel() { removed++ },
  }
  const api = createLiveTiming(stub as unknown as SupabaseClient)
  const received: number[] = []
  await new Promise<void>((resolve, reject) => {
    const stop = api.watchVenue('testbaan', value => {
      received.push(value!.revision)
      if (received.length === 1) {
        status('SUBSCRIBED')
        notify({ revision: 9999, snapshot: { race_name: 'not trusted' } })
        notify({})
      } else if (received.length === 2) {
        status('SUBSCRIBED')
      } else {
        stop()
        stop()
        notify({})
        resolve()
      }
    }, reject)
  })
  assert.deepEqual(received, [1, 2, 3])
  assert.equal(removed, 1)
})

test('immediate cleanup and remount wait for the previous channel to leave', async () => {
  const db = browser(async () => Response.json([board]))
  const turn = () => new Promise<void>(resolve => setImmediate(resolve))
  let joins = 0
  let release!: () => void
  const left = new Promise<void>(resolve => { release = resolve })
  const api = createLiveTiming({
    from: db.from.bind(db),
    channel() {
      joins++
      return { on() { return this }, subscribe() { return this } }
    },
    removeChannel() { return left },
  } as unknown as SupabaseClient)
  let lateCallbacks = 0
  const cleanup = api.watchVenue('testbaan', () => { lateCallbacks++ })
  cleanup()
  const first = api.watchVenue('testbaan', () => {})
  await turn()
  first()
  const second = api.watchVenue('testbaan', () => {})
  try {
    await turn()
    assert.equal(joins, 1)
    release()
    await turn()
    assert.equal(joins, 2)
    assert.equal(lateCallbacks, 0)
  } finally {
    second()
  }
})
