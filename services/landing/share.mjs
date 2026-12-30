// Regenerate the share card and web icons from the app mark with node share.mjs on macOS.
import { execFileSync } from 'node:child_process'
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { icons } from './content.mjs'

const temp = mkdtempSync(join(tmpdir(), 'stellar-share-'))
const render = (width, height, side, dark) => {
  const icon = icons()[dark ? 'icon-dark.svg' : 'icon-light.svg']
  const mark = icon.replace(/<svg[^>]*>/, `<svg x="${(width - side) / 2}" y="${(height - side) / 2}" width="${side}" height="${side}" viewBox="0 0 200 200">`)
  const background = dark ? `<rect width="${width}" height="${height}" fill="black"/>` : ''
  const source = join(temp, 'og.svg')
  const output = join(temp, 'icon.png')
  writeFileSync(source, `<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="${height}">${background}${mark}</svg>`)
  execFileSync('sips', ['-s', 'format', 'png', source, '--out', output])
  return readFileSync(output)
}
try {
  writeFileSync(join(import.meta.dirname, 'og.png'), render(1200, 630, 96, true))
  writeFileSync(join(import.meta.dirname, 'apple-touch-icon.png'), render(180, 180, 108, true))

  // A single 32-bit PNG follows the ICO header and directory entry.
  const png = render(32, 32, 32, false)
  const header = Buffer.alloc(22)
  header.set([0, 0, 1, 0, 1, 0, 32, 32, 0, 0, 1, 0, 32, 0])
  header.writeUInt32LE(png.length, 14)
  header.writeUInt32LE(header.length, 18)
  writeFileSync(join(import.meta.dirname, 'favicon.ico'), Buffer.concat([header, png]))
} finally {
  rmSync(temp, { recursive: true })
}
