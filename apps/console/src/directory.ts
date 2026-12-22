export type Availability = 'all' | 'ready' | 'missing'
type HostRow = {
  group: string, group_id?: string | null, label: string, username: string, host: string,
  port: number, available: boolean, tags?: string[]
}

export function groupKey(h: HostRow) {
  return h.group ? (h.group_id ? 'id:' + h.group_id : 'label:' + h.group) : ''
}

export function directory<T extends HostRow>(
  hosts: T[], group: string, search: string, availability: Availability, descending: boolean, tag = ''
) {
  const query = search.trim().toLowerCase()
  const groups = new Map<string, { name: string, count: number }>()
  const matches = hosts.filter(host => {
    if (availability !== 'all' && (host.available !== false) !== (availability === 'ready')) return false
    if (tag && !host.tags?.includes(tag)) return false
    const key = groupKey(host)
    if (key && !group && !query && !tag && availability === 'all') {
      const count = groups.get(key)?.count ?? 0
      groups.set(key, { name: host.group, count: count + 1 })
    }
    if (group && key !== group) return false
    if (!query) return !!group || !!tag || !key || availability !== 'all'
    const addr = host.host.includes(':') ? '[' + host.host + ']' : host.host
    const login = (host.username ? host.username + '@' : '') + addr + ':' + host.port
    return [host.label, host.group, login, ...(host.tags ?? [])].some(v => v.toLowerCase().includes(query))
  })
  // Same lexical order as the desktop's lower-cased labels.
  const compare = (a: string, b: string) => Number(a.toLowerCase() > b.toLowerCase()) - Number(a.toLowerCase() < b.toLowerCase())
  const sign = descending ? -1 : 1
  return {
    matches: matches.sort((a, b) => sign * compare(a.label, b.label)),
    groups: [...groups].sort(([,a], [,b]) => sign * compare(a.name, b.name))
  }
}

export function detail(h: HostRow, list: boolean) {
  const fields = [h.username ? 'ssh, ' + h.username : 'ssh']
  if (h.port !== 22) fields.push(String(h.port))
  if (list && h.label !== h.host) fields.push(h.host)
  if (list && h.tags?.length) fields.push(h.tags.join('  '))
  return fields.join('  ·  ')
}
