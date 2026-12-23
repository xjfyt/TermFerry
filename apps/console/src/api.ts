import { t } from './ui'

export type Account = { subject: string, csrf: string, kind: 'web' | 'desktop' }
export type Target = {
  id: string, label: string, group: string, host: string, port: number,
  group_id?: string | null, tags?: string[], icon?: string, jump_icon?: string | null,
  terminal?: { theme:string, font:string, font_size:number, bright_bold:boolean },
  colors?: { background:number, foreground:number, cursor:number, ansi:number[] },
  username: string, fingerprint: string, version: string, managed: boolean, available: boolean, can_prompt?: boolean
}
export type Device = {
  id: string, name: string, platform: string, arch: string, version: string,
  auto_enroll?: boolean, request_active?: boolean, authorized?: boolean,
  managed_ready?: boolean, delegated?: boolean, last_active: number, last_sync: number | null, status: 'pending' | 'trusted' | 'revoked'
}
export type Audit = { at: number, event: string, target_id: string, session_id: string }

export class ApiError extends Error {
  constructor(readonly status: number) {
    super(status === 401 ? t('请重新登录。', 'Please sign in again.')
      : status === 403 ? t('没有权限。请重新登录后重试。', 'Access denied. Sign in again and retry.')
      : status === 404 ? t('项目已不存在，请刷新。', 'Item no longer available. Refresh the list.')
      : status === 409 ? t('状态已更新，请刷新。', 'State changed. Refresh and retry.')
      : status === 429 ? t('请求过于频繁，请稍后重试。', 'Too many requests. Try again later.')
      : status === 400 || status === 422 ? t('请检查输入内容。', 'Check your input.')
      : t('服务暂时不可用，请检查网络后重试。', 'Service unavailable. Check your connection and retry.'))
  }
}

let csrf = ''
export const authenticate = (token: string) => { csrf = token }

export async function request<T>(path: string, method = 'GET', body?: unknown): Promise<T> {
  const headers = new Headers({ Accept: 'application/json' })
  if (method !== 'GET') {
    if (!csrf) throw new ApiError(401)
    headers.set('X-CSRF-Token', csrf)
    if (body !== undefined) headers.set('Content-Type', 'application/json')
  }
  try {
    const response = await fetch('/v1/' + path, {
      method, headers, body: JSON.stringify(body), cache: 'no-store',
      credentials: 'same-origin', redirect: 'error', signal: AbortSignal.timeout(15000)
    })
    if (response.status === 401 && csrf) window.dispatchEvent(new Event('termferry-expired'))
    if (!response.ok) throw new ApiError(response.status)
    if (response.status === 204) return undefined as T
    return await response.json() as T
  } catch (error) {
    throw error instanceof ApiError ? error : new ApiError(0)
  }
}

export function targetPath(target: Target) {
  return 'web-targets/' + encodeURIComponent(target.id)
}

export function remote(target: Target) {
  const host = target.host.includes(':') ? '[' + target.host + ']' : target.host
  return (target.username ? target.username + '@' : '') + host + (target.port === 22 ? '' : ':' + target.port)
}
