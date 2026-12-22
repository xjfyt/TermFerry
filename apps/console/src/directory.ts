export type Availability = 'all' | 'ready' | 'missing'
type HostRow = {
  group: string, label: string, username: string, host: string,
  port: number, available: boolean
}

export function directory<T extends HostRow>(
  hosts: T[], group: string, search: string, availability: Availability, descending: boolean
) {
  const query = search.trim().toLowerCase()
  const groups = new Map<string, number>()
  const matches = hosts.filter(host => {
    if (availability !== 'all' && (host.available !== false) !== (availability === 'ready')) return false
    const addr = host.host.includes(':') ? '[' + host.host + ']' : host.host
    const login = (host.username ? host.username + '@' : '') + addr + ':' + host.port
    if (query && ![host.label, host.group, login].some(v => v.toLowerCase().includes(query))) return false
    if (host.group) groups.set(host.group, (groups.get(host.group) ?? 0) + 1)
    return !group || host.group === group
  })
  const compare = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' }).compare
  const sign = descending ? -1 : 1
  return {
    matches: matches.sort((a, b) => sign * compare(a.label, b.label)),
    groups: [...groups].sort(([a], [b]) => sign * compare(a, b))
  }
}
