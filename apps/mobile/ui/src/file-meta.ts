import { t } from './ui'

export type Entry = { name:string; kind:'dir'|'file'|'other'; size:number }
export const limit=128*1024*1024

export function fileSize(n:number) {
  if (n<1024) return n+' B'
  if (n<1024*1024) return (n/1024).toFixed(1)+' KiB'
  return (n/(1024*1024)).toFixed(1)+' MiB'
}

export function message(reason:string) {
  switch (reason) {
    case 'exists':return t('远端已存在同名项，未覆盖。请换一个名称。','That name already exists. Nothing was overwritten. Choose another name.')
    case 'limit':return t('单个文件不能超过 128 MiB。','Files must be 128 MiB or smaller.')
    case 'storage':return t('本机文件操作失败，请检查权限和剩余空间。','Check device permissions and free space.')
    case 'binary':return t('无法预览此文件。可返回目录后点下载图标。','No text preview. Return to the folder to download this file.')
    case 'timeout':return t('文件操作超时，请重试。','File operation timed out. Try again.')
    case 'unsupported':return t('服务器或文件类型不支持此操作。','The server or file type does not support this operation.')
    case 'busy':return t('正在处理其他文件请求，请重试。','File request in progress. Try again.')
    default:return t('文件操作失败。请检查路径和访问权限。','File operation failed. Check the path and permissions.')
  }
}

export function child(dir:string,name:string) { return (dir==='/'?'':dir)+'/'+name }

function component(name:string) {
  return !!name && name!=='.' && name!=='..' &&
    !/[\\/\x00-\x1f\x7f-\x9f\u061c\u200e\u200f\u2028-\u202e\u2066-\u2069]/u.test(name)
}

export function directoryPath(input:string) {
  // Keep whitespace and Unicode in remote names intact. Rust repeats the
  // checks and requires the server's canonical path before listing.
  const path=input.length>1?input.replace(/\/$/,''):input
  if (path==='/' && input==='/') return path
  if (path.startsWith('/') && new TextEncoder().encode(path).length<=4096 &&
      path.slice(1).split('/').every(component)) return path
}

export function validName(dir:string,name:string) {
  const utf8=new TextEncoder()
  return !!name.trim() && component(name) &&
    utf8.encode(name).length<=255 && utf8.encode(child(dir,name)).length<=4096
}
