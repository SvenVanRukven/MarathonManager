# Paste into Bolt.new with `liveTiming.ts`

Build my **spectator website** in Dutch for marathon speed skating. The native timing desk already publishes to my Supabase project. I will provide the style and branding. Use the supplied `liveTiming.ts` as the single source of API types and read logic. It is a browser module, not an Edge Function. Do not create a database, run migrations, change grants or policies, add a publisher, or contact any third-party timing service.

1. Put the supplied file in `src/lib/liveTiming.ts`. Use `@supabase/supabase-js` v2. Reuse the site's Supabase client, or make one with `VITE_SUPABASE_URL` and `VITE_SUPABASE_PUBLISHABLE_KEY`. Never ask for a secret key, operator login, JWT or database password. Visitors do not sign in.
2. At `/` list the venues from `await live.listVenues()`. Use the returned `venue_slug` for stable links like `/baan/thialf`, and the returned `venue_name` for display. Support direct loading of these routes.
3. At `/baan/:slug` subscribe with `live.watchVenue(slug, onBoard, onError)`. It fetches the initial snapshot and handles rejoining and fallback polling. Share this single subscription with all components. Return the unsubscribe callback from the effect. Clear the previous venue's state when the slug changes. Do not open another socket or render Broadcast payloads directly.
4. Provide distinct states for loading, no board yet (`board === null`), cleared board (`board.snapshot === null`), live, paused, finished and disconnected. New banen in the event manager may not have a board until first publication. Use `board.snapshot.phase`, not the older flat `phase` column. Preserve the latest good board during transient errors. When `race_id` changes, reset any rider selections.
5. Show event and race name, race phase, clock, laps to go, Kop and Peloton lap numbers, and active rider count. Derive the ticking clock locally using `raceClockMs` and check `isStale`. Never send writes or poll on every clock tick. Format wall-clock timestamps for Europe/Amsterdam.
6. Render `standings` in the supplied order with bib, optional name, laps, gaps, group, status, speed, lap times and finish rank. Bibs are **strings** with possible leading zeros. For missing names show only the bib. Null is not zero. Add latest `passings` and `sprints`, resolving each sprint bib against the same race. Highlight the fastest non-null lap. Show final results when the phase is `finished`.
7. Use responsive, accessible layouts for mobile and a large scoreboard display. Render all API text as plain text. The optional `sample-board.json` is design data only; never silently substitute it for an unavailable live race. Do not add operator management or operator emails to this spectator site.

Integration example (adapt imports and state names to the project):

```tsx
import { createLiveTiming, type LiveBoard } from './lib/liveTiming'
import { supabase } from './lib/supabase'
import { useEffect, useState } from 'react'

const live = createLiveTiming(supabase)

export function useBoard(slug: string) {
  const [board, setBoard] = useState<LiveBoard | null>()
  const [error, setError] = useState<unknown>()
  useEffect(() => {
    setBoard(undefined)
    setError(undefined)
    try {
      return live.watchVenue(slug, next => {
        setError(undefined)
        setBoard(next)
      }, setError)
    } catch (err) {
      setError(err)
    }
  }, [slug])
  return { board: board?.venue_slug === slug || board === null ? board : undefined, error }
}
```
