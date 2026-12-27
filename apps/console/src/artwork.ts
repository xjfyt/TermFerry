/// <reference types="vite/client" />
// Shared by the console and mobile shell. Avoid importing either host's UI
// bootstrap here. A host value can only select known desktop artwork.
const masks = import.meta.glob<string>('../../../crates/icons/assets/*.svg', { eager: true, query: '?url', import: 'default' })
const ramps: Record<string, [string, string, number]> = {
  server: ['309eff','185ccd',80], ubuntu: ['ff7335','d43e10',84], debian: ['e51c62','a30037',84],
  group: ['064a7a','064a7a',50], centos: ['9b4dba','572477',86], fedora: ['418dd2','214d9d',82],
  rocky: ['0fbc91','00785f',80], alma: ['248fa3','09446b',80], rhel: ['ef413c','af081d',82],
  alpine: ['218bbb','084d72',84], arch: ['22a9e6','066da6',84], suse: ['60b841','23702d',84],
  alinux: ['ff922e','e64e00',84], anolis: ['00b6a3','00577c',84], tencentos: ['16baff','104be0',86],
  opencloudos: ['587df8','3334aa',86], hce: ['f34e58','a50a35',86], euleros: ['db3c59','83205e',80],
  openeuler: ['3895ff','2938ba',82],
  linux: ['d9e8fa','87a5cb',86], macos: ['f1f5ff','b1bfd7',76], windows: ['1aaff5','0851cf',75],
  freebsd: ['ee483c','9b191a',80], openbsd: ['e9a428','b66a00',85], android: ['10bd7f','007457',83],
  raspbian: ['d63e71','97163d',80]
}
const aliases: Record<string,string> = {
  'centos-stream':'centos', rockylinux:'rocky', almalinux:'alma', redhat:'rhel', redhatenterpriseserver:'rhel',
  aliyunlinux:'alinux', tlinux:'tencentos',
  alpinelinux:'alpine', archlinux:'arch', opensuse:'suse', 'opensuse-leap':'suse', 'opensuse-tumbleweed':'suse',
  sles:'suse', sled:'suse', 'gnu/linux':'linux', darwin:'macos', mac:'macos', osx:'macos', windows_nt:'windows',
  win32:'windows', win64:'windows', raspberrypi:'raspbian', 'raspberrypi-os':'raspbian'
}
export function mask(name: string, color='#fff') {
  const layer = document.createElement('span')
  layer.className = 'glyph'
  layer.setAttribute('aria-hidden','true')
  layer.style.mask = 'url("' + masks['../../../crates/icons/assets/' + name + '.svg'] + '") center / contain no-repeat'
  layer.style.backgroundColor = color
  return layer
}
export function badge(slug = '') {
  const key = slug.trim().toLowerCase()
  const id = Object.hasOwn(ramps,key) ? key : Object.hasOwn(aliases,key) ? aliases[key] : 'server'
  const [a,b,scale] = ramps[id]
  const tile = document.createElement('span')
  tile.className = 'badge'
  tile.append(mask(id, id === 'linux' ? '#182334' : id === 'macos' ? '#222d41' : '#fff'))
  if (id === 'linux') tile.append(mask('linux-bib'),mask('linux-gold','#ffb12e'))
  tile.style.background = 'linear-gradient(155deg,#' + a + ',#' + b + ')'
  tile.style.setProperty('--scale',scale+'%')
  return tile
}
