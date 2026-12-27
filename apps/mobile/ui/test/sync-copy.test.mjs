import test from 'node:test'
import assert from 'node:assert/strict'
import { defaults } from '../src/model.ts'
import { copyPlan } from '../src/sync-plan.ts'

const gateway={id:'a',host:'gateway.example',username:'demo',port:22,group:'work',favorite:true,label:''}
const routed={...gateway,id:'b',host:'db.example',jumpId:gateway.id}
const local={...defaults(),hosts:[routed,gateway],snippets:[{id:'c',name:'Date',command:'date'}],
  pins:{sample:'private'},resume:['a']}
let n=0
const next=()=>String(++n)
test('account copy maps dependencies to new IDs and excludes device state',()=>{
  const options={note:'device-only',auth:'key',keyId:'a'.repeat(32),sftpPath:'/home/demo'}
  const plan=copyPlan({...local,hosts:local.hosts.map(h=>({...h,options}))},defaults(),next)
  assert.equal(plan.hosts.length,2)
  const [hop,target]=plan.hosts
  assert.equal(target.requires,hop.copy.id)
  assert.equal(target.copy.jumpId,hop.copy.id)
  assert.equal(hop.copy.favorite,false)
  assert.equal(target.copy.favorite,false)
  assert(!('options' in hop.copy) && !('options' in target.copy))
  const account={...defaults(),hosts:[hop.copy,target.copy],snippets:[plan.snippets[0].copy]}
  assert.equal(copyPlan(local,account,next).duplicates,3)
  assert(!JSON.stringify(plan).includes('private'))
  assert.throws(()=>copyPlan({...local,hosts:[routed]},defaults(),next))
})
test('reuses only exact gateway accounts, with destination kept separate from direct',()=>{
  const account={...defaults(),hosts:[{...gateway,id:'other'},{...routed,id:'direct',jumpId:undefined}]}
  const plan=copyPlan(local,account,next)
  assert.equal(plan.hosts.length,1)
  assert.equal(plan.hosts[0].copy.jumpId,'other')
  assert.equal(plan.hosts[0].requires,undefined)
  account.hosts[0].username='different'
  assert.equal(copyPlan(local,account,next).hosts.length,2)
})
