import test from 'node:test'
import assert from 'node:assert/strict'
import { browserTarget } from '../src/browser-target.ts'

test('browser uses remote loopback for ports and preserves the requested origin, path and query',()=>{
  for (const [value,host,port,https,path='/'] of [
    ['8080','127.0.0.1',8080,false],
    ['443','127.0.0.1',443,false],
    ['app.example','app.example',443,true],
    ['http://app.example','app.example',80,false],
    ['app.example:8080','app.example',8080,false],
    ['app.example:80/health','app.example',80,false,'/health'],
    ['app.lan/log','app.lan',80,false,'/log'],
    ['localhost:443','localhost',443,true],
    ['https://[::1]:8443/path?name=a b#fragment','::1',8443,true,'/path?name=a%20b#fragment'],
    ['127.0.0.1:3000','127.0.0.1',3000,false],
  ]) assert.deepEqual(browserTarget(value),{host,port,https,path},value)
})

test('reject credentials, ambiguous paths, invalid ports and non-web schemes',()=>{
  for (const value of ['', '0', '65536', 'localhost:0', 'localhost:65536', 'ftp://example.org/', '//bad.example',
    'http:///site', 'https://bad.example//other', 'https://user@site', 'http://@site', 'http://site:',
    'file:///test','data:text/html,Hello','javascript:alert(1)','http://localhost/hello\rtest',
    'http://localhost/\\hidden','https://site/'+'a'.repeat(8192)]) assert.equal(browserTarget(value),undefined)
})
