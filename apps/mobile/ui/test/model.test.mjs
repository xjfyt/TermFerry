import test from 'node:test'
import assert from 'node:assert/strict'
import { defaults,directoryPath,endpoint,matchHost,osChoices,parseTarget,profile,pinKey,splitPin,
  validNote,validTag } from '../src/model.ts'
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
test('account hosts may ask for a username at login without weakening standalone validation', () => {
  const p=defaults()
  p.hosts.push({id:'a',label:'Prompt',group:'',username:'',host:'demo.example',port:22,favorite:false})
  assert.throws(()=>profile(p))
  assert.equal(profile(p,true).hosts[0].username,'')
  p.hosts[0].username=' '
  assert.throws(()=>profile(p,true))
})

test('v1 device host preferences stay out of account saves and contain no credentials',()=>{
  const host={id:'a',label:'A',group:'',username:'demo',host:'lab.example',port:22,favorite:false}
  const saved={tags:['测试','team'],note:'first\r\n\tsecond',theme:'paper',osIcon:'debian',
    backspace:'bs',auth:'key',keyId:'a'.repeat(32),sftpPath:'/work/ 项目 '}
  const options={...saved,password:'do-not-store',secret:{privateKey:'do-not-store'},identityId:'other',
    sftpPath:saved.sftpPath+'/'}
  const raw={...defaults(),hosts:[{...host,options}]}
  const local=profile(raw)
  assert.deepEqual(local.hosts[0],{...host,options:saved})
  assert.deepEqual(profile(local),local)
  assert.deepEqual(profile(local,true).hosts,[host])
  local.hosts[0].options.tags.push('other')
  assert.equal(raw.hosts[0].options.tags.length,2)
  for (const empty of [undefined,{}, {tags:[],theme:'',osIcon:'',note:'',sftpPath:'',keyId:''}]) {
    assert.deepEqual(profile({...raw,hosts:[{...host,options:empty}]}).hosts,[host])
  }
})

test('device metadata accepts only valid paths, display text, login hints and fixed presets',()=>{
  const host={id:'a',label:'A',group:'',username:'demo',host:'lab.example',port:22,favorite:false}
  const restore=options=>profile({...defaults(),hosts:[{...host,options}]}).hosts[0].options
  assert.equal(osChoices.length,24)
  for (const [osIcon] of osChoices) assert.deepEqual(restore({osIcon}),{osIcon})
  for (const auth of ['key','password','interactive']) assert.deepEqual(restore({auth}),{auth})
  for (const options of [null,[],false,{osIcon:'constructor'},{theme:'desk-paper'},{theme:'__proto__'},
      {theme:['homebrew']},{backspace:8},{auth:'manual'},{keyId:'b'.repeat(32)},{auth:'key',keyId:'../key'},
      {tags:'team'},{tags:['one',false]},{tags:Array(65).fill('x')},{tags:['']},{tags:['\ufeff']},
      {tags:['a\nb']},{note:'x\u0085y'},{note:'a\u2066'},{sftpPath:42},{sftpPath:'../x'}]) {
    assert.throws(()=>restore(options))
  }
  assert.equal(validNote('🚢'.repeat(2048)),true)
  assert.equal(validNote('🚢'.repeat(2048)+'x'),false)
  assert.equal(validTag('🚢'.repeat(48)),true)
  assert.equal(validTag('🚢'.repeat(48)+'x'),false)
  for (const bad of ['\u001b','\u009b','\u202e','\u2069','\ud800']) {
    assert.equal(validNote('a'+bad),false)
    assert.equal(validTag('a'+bad),false)
  }
  for (const path of ['.','..','relative','//','/a//','/a/../b','/a/./b','/a\\b','/a\n','/a\u2067','/'+'文'.repeat(1366)]) {
    assert.equal(directoryPath(path),undefined)
  }
  assert.equal(directoryPath('/'),'/')
  assert.equal(directoryPath('/one/two/'),'/one/two')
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

test('recovery stores only saved host IDs and jump trust is separate from a direct connection',()=>{
  const a={id:'a'.repeat(32),label:'jump',group:'',username:'demo',host:'jump.example',port:22,favorite:false}
  const b={...a,id:'b'.repeat(32),host:'target.example',jumpId:a.id}
  const p={...defaults(),hosts:[a,b],resume:[b.id,a.id]}
  assert.notEqual(pinKey(b),endpoint(b))
  assert.deepEqual(splitPin(pinKey(b)),{jumpId:a.id,addr:endpoint(b)})
  p.pins[pinKey(b)]='SHA256:'+'A'.repeat(43)
  p.pins[endpoint(b)]='SHA256:'+'B'.repeat(43)
  assert.deepEqual(profile(p),p)
  for (const resume of [['unknown'],[a.id,a.id],[{id:a.id}],null]) assert.throws(()=>profile({...p,resume}))
  const {resume,...legacy}=p
  assert.deepEqual(profile(legacy).resume,[])
  for (const jumpId of [b.id,'c'.repeat(32),'',false,null]) {
    assert.throws(()=>profile({...p,hosts:[a,{...b,jumpId}]}))
  }
  assert.throws(()=>profile({...p,hosts:[{...a,jumpId:b.id},b]}))
  assert.throws(()=>profile({...defaults(),pins:p.pins}))
})
