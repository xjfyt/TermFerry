import type { Device } from './api'

// Older services report managed_ready, but have no enrollment controls.
export function enrollment(device: Device) {
  if (!device.managed_ready) return 'desktop'
  if (device.auto_enroll === undefined) return 'legacy'
  return device.auto_enroll ? 'automatic' : 'manual'
}

export function nextStep(device: Device) {
  if (device.status !== 'pending') return null
  const mode = enrollment(device)
  if (mode === 'desktop') return 'desktop'
  if (mode !== 'manual') return 'sign-in'
  if (device.authorized) return 'approved'
  return device.request_active ? 'approve' : 'expired'
}
