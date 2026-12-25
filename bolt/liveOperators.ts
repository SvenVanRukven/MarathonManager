// Optional module for the signed-in event manager, not the public scoreboard.
// Use the existing Supabase browser client. The database authorizes each call.
import type { SupabaseClient } from '@supabase/supabase-js'

export interface OperatorVenue {
  slug: string
  name: string
  allow_names: boolean
  revision: number
}

export interface OperatorAssignment {
  user_id: string
  email: string
  venue_slug: string
  venue_name: string
}

function venueSlug(value: string) {
  const slug = value.trim()
  if (slug.length > 64 || !/^[a-z0-9]+(-[a-z0-9]+)*$/.test(slug)) {
    throw new Error('Ongeldige baancode')
  }
  return slug
}

export function createLiveOperators(client: SupabaseClient) {
  async function isSuperadmin(): Promise<boolean> {
    const { data, error } = await client.rpc('live_is_superadmin')
    if (error) throw error
    return data === true
  }

  // All registered banen for an admin, only assigned banen for an operator.
  async function listVenues(): Promise<OperatorVenue[]> {
    const { data, error } = await client.from('live_operator_venues')
      .select('slug,name,allow_names,revision').order('name')
    if (error) throw error
    return data
  }

  async function registerVenue(slug: string, name: string): Promise<void> {
    if (!name.trim()) throw new Error('Vul de naam van de baan in')
    const { error } = await client.from('live_venues')
      .insert({ slug: venueSlug(slug), name: name.trim() })
    if (error) throw error
  }

  async function listOperators(): Promise<OperatorAssignment[]> {
    const { data, error } = await client.rpc('live_list_operators')
    if (error) throw error
    return data
  }

  // Returns false if already assigned. Does not create or invite an Auth user.
  async function assignOperator(email: string, slug: string): Promise<boolean> {
    if (!email.trim()) throw new Error('Vul het bevestigde e-mailadres in')
    const { data, error } = await client.rpc('live_assign_operator', {
      p_email: email.trim(), p_venue: venueSlug(slug),
    })
    if (error) throw error
    return data
  }

  // Only an explicit null, after confirmation, removes ALL venue assignments.
  // The Auth account is never deleted. Returns the number of assignments removed.
  async function removeOperator(userId: string, slug: string | null): Promise<number> {
    if (!userId.trim()) throw new Error('Selecteer een operator')
    const { data, error } = await client.rpc('live_remove_operator', {
      p_user: userId.trim(), p_venue: slug === null ? null : venueSlug(slug),
    })
    if (error) throw error
    return data
  }

  return { isSuperadmin, listVenues, registerVenue, listOperators, assignOperator, removeOperator }
}
