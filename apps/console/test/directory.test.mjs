import test from 'node:test'
import assert from 'node:assert/strict'
import { directory, detail } from '../src/directory.ts'

const base = { username: 'test', host: 'ssh.example.org', port: 2222, available: true, group: '开发' }
const hosts = [{ ...base, label: 'Dev10' }, { ...base, label: 'dev2', available: false },
  { ...base, label: 'main', group: '' }]

test('all hosts remain searchable with group summaries and desktop ordering', () => {
  const all = directory(hosts, '', '', 'all', false)
  assert.deepEqual(all.matches, [hosts[2]])
  assert.deepEqual(all.groups, [['label:开发', {name:'开发', count:2}]])
  assert.deepEqual(directory(hosts, 'label:开发', 'DEV', 'all', false).matches.map(x => x.label), ['Dev10', 'dev2'])
  assert.equal(directory(hosts, '', '开发', 'ready', true).matches[0].label, 'Dev10')
  assert.deepEqual(directory(hosts, '', 'test@ssh.example.org:2222', 'missing', false).matches, [hosts[1]])
  assert.equal(directory(hosts, 'label:开发', 'main', 'all', false).matches.length, 0)
  assert.equal(hosts[0].label, 'Dev10')
})

test('group identity, phone-width list detail and combined filters', () => {
  const same = hosts.slice(0,2).map((h,i)=>({...h, group_id:String(i),tags:['ci']}))
  assert.equal(directory(same,'','','all',false).groups.length,2)
  assert.deepEqual(directory(same,'id:0','','all',false).matches,[same[0]])
  assert.deepEqual(directory(same,'','ci','missing',false).matches,[same[1]])
  assert.equal(directory(same,'','','all',false,'ci').matches.length,2)
  assert.equal(detail(same[0],false),'ssh, test  ·  2222')
  assert.equal(detail(same[0],true),'ssh, test  ·  2222  ·  ssh.example.org  ·  ci')
})
