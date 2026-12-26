import type { Identity } from './identities'
import type { TunnelEvent } from './tunnels'
import type { FileResult } from './files'

export type Challenge = { id:string; type:'challenge'; challenge:string; name:string; instructions:string; prompts:{text:string; echo:boolean}[] }
export type Frame = FileResult | TunnelEvent | Challenge
  | { id: string; type: 'fingerprint'; fingerprint: string }
  | { id: string; type: 'ready' }
  | { id: string; type: 'output'; data: string }
  | { id: string; type: 'closed'; reason: string }

interface Response { ok: boolean; identities?: Identity[]; kind?: 'key' | 'password' | null; value?: string | null; events?: Frame[]; error?: string }
declare global {
  interface Window {
    TermFerry?: { request(message: string): string }
    webkit?: { messageHandlers: { termferry: { postMessage(message: string): Promise<string> } } }
    termferryBack?: () => boolean
  }
}

export async function request<T=Response>(op: string, data: object = {}): Promise<T> {
  const message = JSON.stringify({op,...data})
  const raw = window.TermFerry ? window.TermFerry.request(message) :
    await window.webkit?.messageHandlers.termferry.postMessage(message)
  if (!raw) throw Error('platform')
  const response: T & {ok:boolean;error?:string} = JSON.parse(raw)
  if (!response.ok) throw Error(response.error || 'network')
  return response
}

export function identifier() {
  return Array.from(crypto.getRandomValues(new Uint8Array(16)), n => n.toString(16).padStart(2,'0')).join('')
}

export function decode(text: string) { return Uint8Array.from(atob(text), c => c.charCodeAt(0)) }

export function chunks(bytes: Uint8Array) {
  const result: string[] = []
  for (let i=0; i<bytes.length; i+=8192)
    result.push(btoa(String.fromCharCode(...bytes.subarray(i,i+8192))))
  return result
}
