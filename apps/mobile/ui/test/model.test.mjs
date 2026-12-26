import test from 'node:test'
import assert from 'node:assert/strict'
import { defaults,endpoint,matchHost,parseTarget,profile } from '../src/model.ts'
import { chunks,decode } from '../src/bridge.ts'

test('quick connect accepts user, DNS names and bracketed IPv6', () => {
  assert.deepEqual(parseTarget(' 王@Demo.EXAMPLE:2200 '),{username:'王',host:'demo.example',port:2200})
  assert.equal(endpoint(parseTarget('alice@[2001:db8:0::1]:2022')),'[2001:db8::1]:2022')
  assert.equal(endpoint(parseTarget('2001:db8::1')),'[2001:db8::1]:22')
  for (const input of ['x@','@example.org','ssh://x','a:b@x','u@u@host','a:0','a:65536','x:','x:1.1','[x]','a b','[::]:-2','x\nfoo','x\u202e']) {
    assert.equal(parseTarget(input),null,input)
  }
})
test('storage schema rejects malformed data and strips any transient secrets', () => {
  const p=defaults()
  p.hosts.push({id:'a',label:'终端',group:'测试',username:'alice',host:'demo.example',port:22,favorite:true,password:'secret'})
  assert.ok(matchHost(p.hosts[0],'DEMO'))
  assert.ok(matchHost(p.hosts[0],'测试'))
  assert.ok(!JSON.stringify(profile({...p,privateKey:'secret'})).includes('secret'))
  assert.throws(()=>profile({...p,hosts:[...p.hosts,...p.hosts]}))
  assert.throws(()=>profile({...p,pins:{'demo.example:22':'wrong'}}))
  assert.throws(()=>profile({...p,version:2}))
  p.pins['demo.example:22']='SHA256:'+'a'.repeat(43)
  assert.deepEqual(profile(p).pins,p.pins)
})
test('binary input crosses chunk boundaries without decoding UTF-8', () => {
  const payload=new TextEncoder().encode('你好\0🛰'.repeat(5000))
  assert.deepEqual(Uint8Array.from(chunks(payload).flatMap(x=>Array.from(decode(x)))),payload)
})

test('v1 profiles keep existing hosts and accept only single line command snippets', () => {
  const {snippets,...old}=defaults()
  assert.deepEqual(profile(old).snippets,[])
  const sample={id:'a',name:'目录',command:'ls -lah '}
  const restore=(...items)=>profile({...old,snippets:items}).snippets
  assert.deepEqual(restore({...sample,secret:'no'}),[sample])
  assert.throws(()=>restore(sample,sample))
  assert.throws(()=>profile({...old,snippets:null}))
  for (const command of ['','  ','a\r','echo\nls','a\x1b','\x03','\t','\u009b','\u2028','\u2029','\u202e','a'.repeat(4097)]) {
    assert.throws(()=>restore({...sample,command}))
  }
})
