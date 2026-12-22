import test from 'node:test'
import assert from 'node:assert/strict'
import { directory } from '../src/directory.ts'

const base = { username: 'test', host: 'ssh.example.org', port: 2222, available: true, group: '开发' }
const hosts = [{ ...base, label: 'Dev10' }, { ...base, label: 'dev2', available: false },
  { ...base, label: 'main', group: '' }]

test('all hosts remain searchable with group summaries and natural ordering', () => {
  const all = directory(hosts, '', '', 'all', false)
  assert.equal(all.matches.length, 3)
  assert.deepEqual(all.groups, [['开发', 2]])
  assert.deepEqual(directory(hosts, '开发', 'DEV', 'all', false).matches.map(x => x.label), ['dev2', 'Dev10'])
  assert.equal(directory(hosts, '', '开发', 'ready', true).matches[0].label, 'Dev10')
  assert.deepEqual(directory(hosts, '', 'test@ssh.example.org:2222', 'missing', false).matches, [hosts[1]])
  assert.equal(directory(hosts, '开发', 'main', 'all', false).matches.length, 0)
  assert.equal(hosts[0].label, 'Dev10')
})
