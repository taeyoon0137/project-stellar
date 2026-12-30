// Preview clean URLs locally without a deployment or an external file server.
import { createServer } from 'node:http'
import { existsSync, readFileSync } from 'node:fs'

const base = new URL('dist/', import.meta.url)
const types = { html: 'text/html', json: 'application/json', css: 'text/css', js: 'text/javascript',
  ico: 'image/x-icon', png: 'image/png', svg: 'image/svg+xml', md: 'text/markdown', xml: 'application/xml', txt: 'text/plain' }

createServer((req, res) => {
  const path = req.url.split('?')[0].replace(/\/$/, '')
  if (!/^([/][A-Za-z0-9_.-]+)*$/.test(path) || path.includes('..')) {
    res.writeHead(400).end()
    return
  }
  const name = path.slice(1)
  const file = [name + '.html', name ? name + '/index.html' : 'index.html', name]
    .find(key => types[key.split('.').at(-1)] && existsSync(new URL(key, base)))
  const target = file ?? (path.startsWith('/ko/') ? 'ko/404.html' : '404.html')
  try {
    const content = readFileSync(new URL(target, base))
    res.writeHead(file ? 200 : 404, {
      'Content-Type': types[target.split('.').at(-1)] + (/\.(png|ico)$/.test(target) ? '' : '; charset=utf-8'),
      'Cache-Control': 'no-store',
    }).end(content)
  } catch {
    res.writeHead(503).end('Preview is rebuilding. Reload the page.')
  }
}).listen(4173, '127.0.0.1', () => console.log('Stellar http://127.0.0.1:4173/'))
