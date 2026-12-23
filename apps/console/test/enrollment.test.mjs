import test from 'node:test'
import assert from 'node:assert/strict'
import { enrollment, nextStep } from '../src/enrollment.ts'

test('automatic enrollment guides old pending clients through a fresh login', () => {
  const pending = { status: 'pending', managed_ready: true }
  assert.equal(enrollment(pending), 'legacy')
  assert.equal(enrollment({ ...pending, auto_enroll: true }), 'automatic')
  assert.equal(nextStep({ ...pending, auto_enroll: true }), 'sign-in')
  assert.equal(nextStep({ ...pending, managed_ready: false, auto_enroll: true }), 'desktop')
})

test('only a recent manual request can be approved on the web', () => {
  const pending = { status: 'pending', managed_ready: true, auto_enroll: false, request_active: true }
  assert.equal(nextStep(pending), 'approve')
  assert.equal(nextStep({ ...pending, request_active: false }), 'expired')
  assert.equal(nextStep({ ...pending, request_active: false, authorized: true }), 'approved')
  for (const status of ['trusted', 'revoked']) assert.equal(nextStep({ ...pending, status }), null)
})
