import assert from 'node:assert/strict'
import test from 'node:test'
import { additions, exportable, formatConfig, parseConfig } from '../src/ssh-config.ts'

const host={label:'开发机',host:'2001:db8::5',username:'demo',port:2222}
const desktop='Host 开发机\n    HostName 2001:db8::5\n    User demo\n    Port 2222\n'

test('desktop OpenSSH literal aliases, IPv6, comments and defaults round-trip',()=>{
  assert.deepEqual(parseConfig(desktop),{hosts:[host]})
  assert.equal(formatConfig([host]),desktop)
  const portable='\uFEFF# comment\r\nHOST = Foo\r\n  user=Demo # comment\r\n\tHostName HOST.EXAMPLE\r\nHost dev.example\nUser _test'
  const parsed=parseConfig(portable)
  assert.deepEqual(parsed.hosts,[
    {label:'Foo',host:'host.example',username:'Demo',port:22},
    {label:'dev.example',host:'dev.example',username:'_test',port:22}
  ])
  assert.deepEqual(parseConfig(formatConfig(parsed.hosts)),parsed)
})

test('unsafe or ambiguous syntax anywhere rejects the entire file without exposing the source',()=>{
  for (const extra of ['Host *','Host !dev','Host x y','Host 开发机','Host -x','Host ?',
    'ProxyJump example','pRoxyCommand bogus','Include other','IdentityFile demo','Match all',
    'HostName x','User x','Port 23','ForwardAgent yes','LocalCommand example','Password example',
    'Host new\nUser a\nPort 0','Host new\nUser a\nPort 65536','Host new\nUser a\nHostName %h',
    'Host bad\nUser user:demo','Host ab\u202e','Host bad\nUser "a"','Host hi\0\nUser a',
    'Host İ\nUser bob','Host new\nUser bob\nHostName [::1]','Host bad\rUser x','Host '+('a'.repeat(97))]) {
    const result=parseConfig(desktop+extra)
    assert.equal(result.error,'invalid',extra)
    assert.deepEqual(Object.keys(result).sort(),['error','line'])
  }
  assert.deepEqual(parseConfig('Host no-user'),{error:'user',line:1})
  assert.equal(parseConfig(' # no hosts').error,'empty')
  assert.equal(parseConfig('测'.repeat(90_000)).error,'large')
  assert.equal(parseConfig(Array.from({length:257},(_,i)=>`Host h${i}\nUser u`).join('\n')).error,'large')
})

test('export projects direct hosts only, skips alias collisions and never includes secrets',()=>{
  const local={...host,id:'private',group:'sensitive',password:'secret',privateKey:'secret',fingerprint:'secret'}
  const hosts=[local,{...local,host:'dev.example'},{...local,label:'via',jumpId:'bastion'},
    {...local,label:'one\nProxyJump other'},{...local,label:'alias',username:'a b'}]
  assert.deepEqual(exportable(hosts),[host])
  assert.equal(formatConfig(hosts),desktop)
  assert.equal(exportable([{...host,label:''}])[0].label,host.host)
})

test('import skips repeated accounts without overwriting local metadata or authentication',()=>{
  const other={...host,username:'user'}
  const changed={...host,port:2223}
  const same={...host,label:'alias'}
  assert.deepEqual(additions([same,other,{...other},host,changed],[host]),[other,changed])
  assert.deepEqual(additions([same],[{...host,jumpId:'via'}]),[])
})
