// Black-box integration using a disposable loopback-only PostgreSQL database.
// Supply TF_TEST_DATABASE_URL ending in /termferry_test_<unique>.
// No bypasses in the application. This process acts as a local test OIDC provider.
import assert from 'node:assert/strict';
import {randomBytes, generateKeyPairSync, createHash, sign} from 'node:crypto';
import {createServer} from 'node:http';
import {once} from 'node:events';
import {spawn} from 'node:child_process';
import {setTimeout as sleep} from 'node:timers/promises';
import {resolve} from 'node:path';

const managed=process.env.TF_EXPECT_MANAGED==='1';
const db=new URL(process.env.TF_TEST_DATABASE_URL);
assert(['localhost','127.0.0.1'].includes(db.hostname) && /^\/termferry_test_[a-z0-9_]+$/.test(db.pathname));
assert(!db.search && !db.hash && db.protocol==='postgres:');
const secret=()=>randomBytes(32).toString('base64url');
const hash=(s,enc='base64url')=>createHash('sha256').update(s).digest(enc);
const webSecret=secret(),gatewaySecret=secret();
const {privateKey,publicKey}=generateKeyPairSync('rsa',{modulusLength:2048});
const codes=new Map();
let issuer,origin;
const idp=createServer(async(req,res)=>{
  const json=x=>{res.setHeader('Content-Type','application/json');res.end(JSON.stringify(x))};
  const url=new URL(req.url,issuer);
  try {
    switch(url.pathname) {
      case '/.well-known/openid-configuration':
        return json({issuer,authorization_endpoint:issuer+'/authorize',token_endpoint:issuer+'/token',jwks_uri:issuer+'/keys'});
      case '/keys':
        return json({keys:[{...publicKey.export({format:'jwk'}),kid:'fixture',use:'sig',alg:'RS256'}]});
      case '/authorize': {
        const p=Object.fromEntries(url.searchParams);
        assert.equal(p.code_challenge_method,'S256');
        const redirect=new URL(p.redirect_uri);
        assert(p.client_id==='console'?p.redirect_uri===origin+'/v1/auth/callback':
          p.client_id==='desktop' && /^http:\/\/127\.0\.0\.1:\d+\/callback$/.test(p.redirect_uri));
        const code=secret();
        codes.set(code,p);
        redirect.search=new URLSearchParams({code,state:p.state,iss:issuer});
        res.writeHead(302,{Location:redirect.href});res.end();return;
      }
      case '/token': {
        let form='';for await(const chunk of req) form+=chunk;
        const q=Object.fromEntries(new URLSearchParams(form));
        const p=codes.get(q.code);codes.delete(q.code);
        assert(p && p.client_id===q.client_id && p.redirect_uri===q.redirect_uri);
        assert(hash(q.code_verifier)===p.code_challenge);
        assert(q.client_id==='desktop'?!q.client_secret:q.client_secret===webSecret);
        const iat=Math.floor(Date.now()/1000);
        const claims={iss:issuer,sub:'fixture-user',nonce:p.nonce,aud:p.client_id,iat,exp:iat+90};
        const payload=[{alg:'RS256',typ:'JWT',kid:'fixture'},claims].map(x=>Buffer.from(JSON.stringify(x)).toString('base64url')).join('.');
        return json({id_token:payload+'.'+sign('sha256',Buffer.from(payload),privateKey).toString('base64url')});
      }
      default:res.writeHead(404);res.end();
    }
  } catch {res.writeHead(400);res.end()}
});

async function listen(s) {
  s.listen(0,'127.0.0.1');await once(s,'listening');
  return 'http://127.0.0.1:'+s.address().port;
}
async function webSession() {
  const request=(url,headers={})=>fetch(url,{headers,redirect:'manual'});
  const start=await request(origin+'/v1/auth/login');
  const loginCookie=start.headers.get('set-cookie')?.split(';')[0];
  assert(loginCookie?.startsWith('tf_login='));
  const auth=await request(start.headers.get('location'));
  const back=await request(auth.headers.get('location'),{Cookie:loginCookie});
  const cookie=back.headers.getSetCookie().find(c=>c.startsWith('tf_session='))?.split(';')[0];
  assert(cookie);
  const headers={Cookie:cookie,Origin:origin};
  const me=await (await request(origin+'/v1/me',headers)).json();
  assert.equal(me.kind,'web');
  const summary=await (await request(origin+'/v1/sync-summary',headers)).json();
  assert.deepEqual(Object.keys(summary).sort(),['last_sync','records']);
  assert.equal(summary.records,managed?2:1); // Identity remains after the synchronized host deletion.
  assert(summary.last_sync>0);
  const devices=await (await request(origin+'/v1/devices',headers)).json();
  assert(devices.length===3 && devices.every(d=>!d.envelope));
  const targets=await (await request(origin+'/v1/web-targets',headers)).json();
  assert.equal(targets.length,managed?2:1);
  const path=origin+'/v1/web-targets/'+targets.find(t=>t.id==='demo').id;
  const issue=()=>fetch(path+'/tickets',{headers,method:'POST'});
  assert.equal((await issue()).status,403);
  headers['X-CSRF-Token']=me.csrf;
  const {ticket}=await (await issue()).json();
  assert(ticket);
  const internal=(route,body)=>fetch(origin+'/internal/web/'+route,{method:'POST',
    headers:{Authorization:'Bearer '+gatewaySecret,'Content-Type':'application/json'},body:JSON.stringify(body)});
  const redeem=()=>internal('redeem',{ticket,cookie_hash:hash(cookie.slice('tf_session='.length),'hex')});
  const lease=await (await redeem()).json();
  assert(lease.trace);
  assert(!(await redeem()).ok);
  assert((await internal('heartbeat',lease.trace)).ok);
  assert((await fetch(path,{method:'DELETE',headers})).ok);
  assert.equal((await (await request(origin+'/v1/web-targets',headers)).json()).length,managed?1:0);
  assert.equal((await (await request(origin+'/v1/sync-summary',headers)).json()).records,managed?2:1);
  assert(!(await internal('heartbeat',lease.trace)).ok);
  if(managed){
    const host=targets.find(t=>t.managed);
    assert(host.available && host.username==='dev');
    const endpoint=origin+'/v1/web-targets/'+host.id;
    const create=()=>fetch(endpoint+'/tickets',{method:'POST',headers:{...headers,'Content-Type':'application/json'},body:JSON.stringify({version:host.version})});
    const delegated=await (await create()).json();
    assert(delegated.ticket);
    const route=await (await internal('redeem',{ticket:delegated.ticket,cookie_hash:hash(cookie.slice('tf_session='.length),'hex')})).json();
    assert(route.managed && route.trace && !JSON.stringify(route).includes('test-only-marker'));
    const pin={trace:route.trace,host:host.host,port:host.port,fingerprint:'SHA256:'+'A'.repeat(43)};
    assert((await internal('pin',pin)).ok);
    assert(!(await internal('pin',{...pin,fingerprint:'SHA256:'+'B'.repeat(43)})).ok);
    assert.equal((await create()).status,409);
    assert((await fetch(endpoint,{method:'DELETE',headers})).ok);
    assert(!(await internal('heartbeat',route.trace)).ok);
    assert(!(await create()).ok);
    console.log('Managed Web SSH, sealed route, host verification and revocation OK');
  }
  assert((await fetch(origin+'/v1/logout',{method:'POST',headers})).ok);
  assert.equal((await request(origin+'/v1/me',headers)).status,401);
  console.log('Web login, CSRF, opaque ticket, one-time redemption, revocation, logout OK');
}
let service;
try {
  issuer=await listen(idp);
  const port=createServer();
  origin=await listen(port);
  port.close();
  const target=resolve(process.env.CARGO_TARGET_DIR||'target','debug','termferry-server'+(process.platform==='win32'?'.exe':''));
  const env={...process.env,TF_PUBLIC_URL:origin,TF_BIND:origin.slice(7),DATABASE_URL:db.href,
    TF_ALLOW_BOOTSTRAP:'true',TF_OIDC_ISSUER:issuer,TF_OIDC_SUBJECT:'fixture-user',
    TF_WEB_CLIENT_ID:'console',TF_WEB_CLIENT_SECRET:webSecret,TF_DESKTOP_CLIENT_ID:'desktop',
    TF_GATEWAY_SECRET:gatewaySecret};
  for (const key of ['TF_MIGRATION_DATABASE_URL','TF_OIDC_DISCOVERY_URL','TF_OIDC_DESKTOP_SUBJECT','TF_CONSOLE_DIR']) delete env[key];
  if (managed) env.TF_MANAGED_KEY=secret(); else delete env.TF_MANAGED_KEY;
  service=spawn(target,[],{env,stdio:'inherit'});
  for(let i=0;i<100;i++){
    if(service.exitCode!==null)throw new Error('API exited before ready');
    if(await fetch(origin+'/healthz').then(r=>r.ok).catch(()=>false))break;
    await sleep(150);
  }
  assert((await fetch(origin+'/healthz')).ok);
  const test=spawn('cargo',['test','--locked','-p','termferry-vault','--test','sync_roundtrip','--','--ignored'],{
    env:{...process.env,TF_E2E_URL:origin,TERMFERRY_CALLBACK_PORT:'0'},stdio:'inherit',timeout:300000});
  const [code]=await once(test,'exit');
  assert.equal(code,0);
  await webSession();
} finally {
  service?.kill();
  idp.closeAllConnections();
  idp.close();
}
