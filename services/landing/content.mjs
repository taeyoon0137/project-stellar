// Adapted from Headquarters services/landing at e16a758d.
import { readFileSync } from 'node:fs'

export const name = 'Stellar'
export const site = process.env.SITE_URL || 'http://127.0.0.1:4173'
export const repo = 'https://github.com/taeyoon0137/project-stellar'
export const github = repo
export const rights = '© 2026 Taeyoon Lee'
export const description = 'Stellar is an ultra-high-performance design tool for digital products, from initial planning to visual design and detailed specifications.'

export const groups = [
  ['API', ['api', 'api/host', 'api/types', 'api/sdk']],
  ['MCP', ['api/tools', 'api/resources']],
  ['Interfaces', ['api/cli', 'api/ffi']],
]

export const korean = {
  API: 'API', MCP: 'MCP', Interfaces: '인터페이스',
  [description]: 'Stellar는 디지털 프로덕트의 기획부터 디자인, 설계까지 아우르는 초고성능 디자인 도구입니다.',
  'Search the API': 'API 검색',
}

const svg = readFileSync(new URL('../../assets/icons/stellar-mark.svg', import.meta.url), 'utf8')
const points = svg.match(/points="([^"]+)"/)[1].split(' ').map(pair => pair.split(',').map(n => +(n - 100).toFixed(2)))
const rays = `<polygon points="${points.join(' ')}"/>`
export const icon = svg.replace('currentColor', '#000').replace('<title>', '<style>@media (prefers-color-scheme: dark){polygon{fill:white}}</style><title>')
export const icons = () => ({
  'icon-light.svg': svg.replace('currentColor', '#000'),
  'icon-dark.svg': svg.replace('currentColor', '#fff'),
})

export const screens = {}, sequences = {}, rests = {}, sceneCaptions = {}, samples = {}, tokenWords = {}
export const tokens = false, demos = false

// The first page and About, in index.html: the English ones, and in template#korean what is Korean.
export const front = (ko, html) => {
  const take = (from, start, end) => { const parts = from.match(new RegExp(`${start}([\\s\\S]*?)${end}`)); if (!parts) throw new Error(`index.html: ${start} is missing`); return parts }
  const [template, inside] = take(html, '<template id="korean">', '</template>'), english = html.replace(template, ''), own = ko ? inside : english
  const headline = take(english, '<h1>', '</h1>')[1], told = take(own, '<section class="told"[^>]*>', '</section>')[1].replace(/\s+/g, ' ').trim()
  const [main] = take(english, '<main class="home"[^>]*>', '</main>')
  return { headline, told, main: (field, chooser) => {
    let page = main.replace('<!-- rays -->', rays)
    for (const [mark, part] of [['<!-- field -->', field], ['<!-- chooser -->', chooser]]) { if (page.split(mark).length !== 2) throw new Error(`index.html: write ${mark} once in main`); page = page.replace(mark, () => part) }
    return page
  } }
}
