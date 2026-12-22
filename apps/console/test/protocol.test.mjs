import test from 'node:test'
import assert from 'node:assert/strict'
import { dimensions, socketURL, parseControl, inputChunks } from '../src/protocol.ts'

test('gateway dimensions stay within negotiated limits', () => {
  assert.deepEqual(dimensions(100, 40), { cols: 100, rows: 40 })
  assert.deepEqual(dimensions(9999, 0), { cols: 500, rows: 1 })
  assert.deepEqual(dimensions(NaN, 400), { cols: 2, rows: 300 })
})

test('terminal URL is same-host, without credentials or query data', () => {
  assert.equal(socketURL('https://example.org:9000/login?code=ignored').href, 'wss://example.org:9000/terminal')
  assert.equal(socketURL('http://localhost:8080').href, 'ws://localhost:8080/terminal')
  assert.throws(() => socketURL('http://example.org'))
})

test('only gateway control messages affect the session state', () => {
  assert.deepEqual(parseControl('{"type":"ready"}'), { type: 'ready' })
  assert.deepEqual(parseControl('{"type":"exit","reason":"closed"}'), { type: 'exit', reason: 'closed' })
  for (const bad of ['{}', 'null', '{"type":"error"}', '{"type":"command"}', 'x'.repeat(2048), new Uint8Array()]) {
    assert.throws(() => parseControl(bad))
  }
})

test('long multibyte input is split into bounded binary frames without loss', () => {
  const bytes = new TextEncoder().encode('中文'.repeat(20000))
  const parts = [...inputChunks(bytes)]
  assert.ok(parts.every(chunk => chunk.length <= 32768))
  assert.deepEqual(new Uint8Array(Buffer.concat(parts)), bytes)
})
