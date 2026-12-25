// Copy this one file into Bolt. Pass your existing browser Supabase client
// (project URL + publishable key) to createLiveTiming. No operator login.
import type { SupabaseClient } from '@supabase/supabase-js'

export type Phase = 'idle' | 'begun' | 'started' | 'paused' | 'finished'

export interface Standing {
  position: number
  bib: string // preserve e.g. "09" and "A3"
  name: string | null
  laps: number
  time_ms: number | null
  last_lap_ms: number | null
  fastest_lap_ms: number | null
  average_kmh: number | null
  group: string
  status: 'ingeschreven' | 'onderweg' | 'finish' | 'achterstand' | 'uitgevallen'
  behind: string
  interval: string
  finish_rank: number | null
}

export interface RaceSnapshot {
  schema_version: 1
  event_id: string
  event_name: string
  event_date: string | null
  race_id: string
  race_name: string
  phase: Phase
  lap_length_m: number
  planned_laps: number
  elapsed_ms: number
  captured_at: string
  kop: number
  peloton: number
  remaining: number
  active: number
  standings: Standing[]
  passings: { bib: string; lap: number; at: string }[]
  sprints: { lap: number; bibs: string[] }[]
}

export interface Venue {
  venue_slug: string
  venue_name: string
  revision: number
  updated_at: string | null
}

export interface LiveBoard extends Venue {
  snapshot: RaceSnapshot | null // null = no public race at this venue
}

export function isStale(race: RaceSnapshot, now = Date.now()) {
  return race.phase !== 'finished' && now - Date.parse(race.captured_at) > 45_000
}

/** Drive the display locally. No database write or network request per tick. */
export function raceClockMs(race: RaceSnapshot, now = Date.now()) {
  if (race.phase !== 'started') return race.elapsed_ms
  const sinceUpdate = Math.max(0, now - Date.parse(race.captured_at))
  return race.elapsed_ms + Math.min(sinceUpdate, 45_000)
}

function checkSlug(slug: string) {
  if (slug.length > 64 || !/^[a-z0-9]+(-[a-z0-9]+)*$/.test(slug)) {
    throw new Error('Ongeldige baancode')
  }
}

export function createLiveTiming(client: SupabaseClient) {
  // Supabase reuses channels by topic. A React Strict Mode re-mount may
  // arrive while removeChannel is still waiting for the previous leave.
  const leaving = new Map<string, Promise<unknown>>()

  async function listVenues(): Promise<Venue[]> {
    const { data, error } = await client.from('live_boards')
      .select('venue_slug,venue_name,revision,updated_at').order('venue_name')
    if (error) throw error
    return data
  }

  async function getBoard(slug: string): Promise<LiveBoard | null> {
    checkSlug(slug)
    const { data, error } = await client.from('live_boards')
      .select('venue_slug,venue_name,revision,updated_at,snapshot')
      .eq('venue_slug', slug).abortSignal(AbortSignal.timeout(10_000))
      .maybeSingle<LiveBoard>()
    if (error) throw error
    if (data?.snapshot && data.snapshot.schema_version !== 1) {
      throw new Error('Onbekende versie van het livebord')
    }
    return data
  }

  /**
   * Use one subscription at the root of the race page and share its state.
   * The public Broadcast topic carries hints, never trusted race data.
   * Reload on join/rejoin and periodically, even when WebSockets are blocked.
   */
  function watchVenue(
    slug: string,
    onBoard: (board: LiveBoard | null) => void,
    onError: (error: unknown) => void = console.warn,
  ): () => void {
    checkSlug(slug)
    let closed = false
    let fetching = false
    let pending = false
    let timer: ReturnType<typeof setTimeout> | undefined

    // Coalesce bursts; never let an older HTTP response replace a newer one.
    function refresh() {
      if (closed) return
      if (fetching) { pending = true; return }
      if (timer !== undefined) return
      timer = setTimeout(() => {
        timer = undefined
        void load()
      }, 250)
    }

    async function load() {
      fetching = true
      try {
        const board = await getBoard(slug)
        if (!closed) onBoard(board)
      } catch (error) {
        if (!closed) onError(error)
      } finally {
        fetching = false
        if (pending) { pending = false; refresh() }
      }
    }

    void load()
    let channel: ReturnType<SupabaseClient['channel']> | undefined
    async function join() {
      try {
        await leaving.get(slug)
        if (closed) return
        channel = client.channel(`baan:${slug}`)
          .on('broadcast', { event: 'stand' }, refresh)
          .subscribe(status => {
            if (closed) return
            if (status === 'SUBSCRIBED') refresh()
            if (status === 'CHANNEL_ERROR' || status === 'TIMED_OUT') {
              onError(new Error('Liveverbinding onderbroken; de stand wordt periodiek opgehaald.'))
            }
          })
      } catch (error) {
        if (!closed) onError(error)
      }
    }
    void join()
    const fallback = setInterval(refresh, 15_000)
    return () => {
      if (closed) return
      closed = true
      clearInterval(fallback)
      clearTimeout(timer)
      if (channel) {
        const done = Promise.resolve(client.removeChannel(channel)).catch(() => undefined)
        leaving.set(slug, done)
        void done.then(() => { if (leaving.get(slug) === done) leaving.delete(slug) })
      }
    }
  }

  return { listVenues, getBoard, watchVenue }
}
