/*!
MIT License

Copyright (c) 2026 taeyoon0137

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
*/

// Safari on the iPhone shows :active only while the page listens for touches.
addEventListener('touchstart', () => {}, { passive: true })
// How far a control goes in depends on its size. The edge of a larger one moves further, but less far for its size. Before this runs, the CSS has a value for it.
addEventListener('pointerdown', ({ target }) => {
  for (const it of [target.closest?.('button, a, label'), target.closest?.('input')]) {
    if (reduced()) it?.style.removeProperty('--sized')
    else it?.style.setProperty('--sized', (1 - .4 / Math.sqrt(Math.max(it.offsetWidth, it.offsetHeight, 16))).toFixed(4))
  }
}, { passive: true, capture: true })

const digits = text => text.replace(/\D/g, ''), written = (n, places = 0) => (+n).toLocaleString(document.documentElement.lang, { minimumFractionDigits: places })

// Whether people want less motion. The setting of the system says so, or data-design-motion="reduce" on the root for a switch of your own.
const reduced = () => matchMedia('(prefers-reduced-motion: reduce)').matches || document.documentElement.dataset.designMotion === 'reduce'

// The first link of a .top leads back to the page people came from, at the place where they left it. Its address is only for those who came from elsewhere. Places on the same page are passed over. It counts the steps itself, because the list in window.navigation can be out of date in Safari.
{
  const page = url => new URL(url, location.href).pathname, stamp = steps => { try { history.replaceState({ ...history.state, steps }, '') } catch {} }
  let steps = history.state?.steps
  if (steps === undefined) {
    const from = document.referrer && new URL(document.referrer)
    stamp(steps = from && from.origin === location.origin && from.pathname !== location.pathname && history.length > 1 ? 0 : -1)
  }
  addEventListener('hashchange', () => { if (history.state?.steps === undefined) stamp(steps < 0 ? -1 : steps + 1); steps = history.state?.steps ?? -1 })
  addEventListener('click', event => {
    const link = event.target.closest?.('.top > a:first-child')
    if (!link || event.defaultPrevented || event.button || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey || page(link.href) === location.pathname) return
    if (!(history.state?.steps >= 0)) return
    event.preventDefault()
    // A browser can fail to go back without saying so. Then the page people came from opens by its address, so a press always leads there.
    const late = setTimeout(() => location.assign(document.referrer || link.href), 700)
    addEventListener('pagehide', () => clearTimeout(late), { once: true })
    history.go(-1 - history.state.steps)
  })
}

// The title of a .top comes when the large title below it has gone past the middle of the bar, and leaves when that one returns. It plays by itself, however fast people scroll. A page that opens further down has it from the start.
const barTitle = bar => {
  const large = bar.nextElementSibling?.matches('h1') ? bar.nextElementSibling : bar.nextElementSibling?.querySelector('h1'), small = bar.querySelector(':scope > b')
  if (!large || !small) return
  let watch
  const look = () => {
    watch?.disconnect()
    watch = new IntersectionObserver(entries => {
      const { isIntersecting, boundingClientRect } = entries.at(-1)
      if (!boundingClientRect.height) return // it is on a screen that is not open
      const first = bar.dataset.passed === undefined
      if (first) small.style.transition = 'none'
      bar.dataset.passed = !isIntersecting
      if (first) { small.offsetWidth; small.style.removeProperty('transition') }
    }, { rootMargin: `${-Math.round(bar.offsetHeight / 2)}px 0px 9999999px` })
    watch.observe(large)
  }
  new ResizeObserver(look).observe(bar) // the bar grows with the text
}
{
  const start = () => { for (const bar of document.querySelectorAll('.top:has(+ :is(h1, header))')) barTitle(bar) }
  document.readyState === 'loading' ? addEventListener('DOMContentLoaded', start) : start()
}

// One of several buttons becomes the chosen one. The mark travels by itself.
const choose = button => { for (const b of button.parentElement.children) if (b.matches('button')) b.setAttribute('aria-pressed', b === button) }

// What changes in place blurs away, changes while nobody can read it and comes back into focus. A second change joins the first.
// Give it the words, never a card, a bar or a button that holds them: what has a ground of its own would let through what lies behind it.
const refocus = (element, change) => {
  element.next = change
  if (element.classList.contains('away')) return
  const run = element.run = {}
  element.classList.add('refocus')
  element.offsetWidth // the transition starts from what is on the screen
  element.classList.add('away')
  Promise.allSettled(element.getAnimations().map(move => move.finished)).then(() => { if (element.run !== run) return; element.next(); element.classList.remove('away') })
}
// The change is called off before anyone has seen it. What is on its way out comes back from where it is.
refocus.stay = element => { element.run = null; element.classList.remove('away') }

// The page of one tab becomes the page of another. It also moves a little along the bar, from the side where the chosen tab stands. was and now are the two tabs.
refocus.place = (page, change, was, now) => {
  const [from, to] = [was, now].map(tab => tab.getBoundingClientRect()), x = to.x - from.x, y = to.y - from.y, across = Math.abs(x) >= Math.abs(y)
  page.style.setProperty('--to-x', across ? Math.sign(x) : 0)
  page.style.setProperty('--to-y', across ? 0 : Math.sign(y))
  page.classList.add('place')
  refocus(page, () => {
    change()
    page.classList.add('comes') // the new page stands on the other side before it is seen
    page.offsetWidth
    page.classList.remove('comes')
  })
}

// A text comes into focus word by word, in the order people read it. The first words are sharp at once, so nobody waits for the last ones. Afterwards it is one text again, for a selection and a screen reader.
const read = (element, delay = 0, apart = 9) => {
  if (reduced()) { element.animate({ opacity: [0, 1] }, { duration: 150, delay, easing: 'ease-out', fill: 'backwards' }); return } // as a whole and without the blur
  const texts = [], walk = document.createTreeWalker(element, NodeFilter.SHOW_TEXT)
  while (walk.nextNode()) if (walk.currentNode.data.trim()) texts.push(walk.currentNode)
  const runs = texts.map(text => {
    const run = document.createElement('span')
    run.append(...text.data.split(/(\s+)/).filter(Boolean).map(part => { if (!part.trim()) return part; const word = document.createElement('span'); word.style.display = 'inline-block'; word.textContent = part; return word }))
    text.replaceWith(run)
    return [run, text]
  })
  const words = runs.flatMap(([run]) => [...run.children]), step = Math.min(apart, 700 / words.length)
  const moves = words.map((word, n) => word.animate({ opacity: [0, 1], filter: ['blur(.5em)', 'blur(0)'] }, { duration: 550, delay: delay + n * step, easing: 'ease-out', fill: 'backwards' }))
  element.reading = Promise.allSettled(moves.map(move => move.finished)).then(() => { for (const [run, text] of runs) run.replaceWith(text); element.reading = null })
}

// One short line becomes its result, letter by letter in the order of reading, such as a number that was right and is now the news. Any other change of words is refocus() as a whole.
refocus.letters = (element, text) => {
  if (reduced()) return refocus(element, () => { element.textContent = text })
  const run = element.run = {}, old = [...element.textContent], next = [...text], look = document.createElement('span'), away = { opacity: 0, filter: 'blur(.5em)' }
  look.ariaHidden = 'true' // it is read aloud once, when it is one text again
  look.append(...Array.from({ length: Math.max(old.length, next.length) }, (_, n) => { const part = document.createElement('span'); part.style.cssText = 'display: inline-block; white-space: pre'; part.textContent = old[n] ?? ''; return part }))
  element.replaceChildren(look)
  const step = Math.min(50, 500 / look.children.length)
  return Promise.allSettled([...look.children].map(async (part, n) => {
    const gone = part.animate(away, { duration: 150, delay: n * step, easing: 'ease-in', fill: 'both' })
    await gone.finished
    part.textContent = next[n] ?? ''
    gone.cancel()
    await part.animate([away, { opacity: 1, filter: 'blur(0)' }], { duration: 250, easing: 'ease-out' }).finished
  })).then(() => { if (element.run === run) element.textContent = text })
}

// Two children of .layers have one place. The one people see leaves as a whole, and the text of the other comes into focus. The way back is short, because people know what comes. Either way it can turn around in the middle.
const giveWay = (from, to, back) => {
  const calm = reduced(), time = { duration: calm ? 150 : 300, easing: 'ease-out' }, away = { opacity: 0, filter: calm ? 'none' : 'blur(.5em)' }
  const [gone, here] = [from, to].map(layer => { const { opacity, filter } = getComputedStyle(layer); return +opacity ? { opacity, filter } : away })
  for (const layer of [from, to]) for (const move of layer.getAnimations()) move.cancel()
  from.inert = true; to.inert = false
  from.animate([gone, away], time)
  if (calm || back || +here.opacity || to.reading) to.animate([here, { opacity: 1, filter: calm ? 'none' : 'blur(0)' }], time)
  else read(to, 220) // it starts while the other one can no longer be read, so there is no empty moment and no moment with two texts
}

// main.split shows the item whose link was followed. The address says which one, so the browser's own Back returns to the list, and the list is where it was.
// In a narrow window the item takes the place of the list. The name of the row travels to the title of the item and brings the item with it, and back to its row, while the list blurs away. Both screens hang on one number, so a press on the way turns all of it around from where it is. The new screen works from the start.
const follow = (main, fill) => {
  const [list, item] = main.children, wide = () => getComputedStyle(main).display === 'grid', open = () => list.querySelector('[aria-current="true"]')
  const find = () => [...list.querySelectorAll('a[href^="#"]')].find(row => row.hash.length > 1 && row.hash === location.hash) ?? null
  const share = (at, from, to) => Math.min(1, Math.max(0, (at - from) / (to - from))), between = (a, b, at) => a + (b - a) * at
  // Its words are readable only near the end, so nothing readable lies under the name that passes
  const focus = (element, seen) => { element.style.opacity = seen; element.style.filter = seen === 1 ? 'none' : `blur(calc(${Math.sqrt(1 - seen)} * var(--design-blur-change)))` }
  let place = 0, seen = scrollY, swiped = false, flight = null
  const mark = row => { open()?.removeAttribute('aria-current'); row?.setAttribute('aria-current', 'true') }
  const land = () => { for (const undo of flight?.undo ?? []) undo(); flight = null }
  // Where the words of an element stand, line by line, without what is written smaller beside them
  const stand = element => {
    const lines = [], walk = document.createTreeWalker(element, NodeFilter.SHOW_TEXT), range = document.createRange(), look = getComputedStyle(element), side = look.direction === 'rtl' ? 'right' : 'left'
    let words = ''
    while (walk.nextNode()) {
      const text = walk.currentNode
      if (text.parentElement.closest('small, .tag, .count')) continue
      words += text.data
      range.selectNode(text)
      for (const { left, right, top, height, width } of range.getClientRects()) {
        const line = lines.at(-1)
        if (!width) continue
        if (line && top < line.top + line.height / 2) { line.left = Math.min(line.left, left); line.right = Math.max(line.right, right) } else lines.push({ left, right, top, height })
      }
    }
    return lines.length ? { words: words.replace(/\s+/g, ' ').trim(), widths: lines.map(line => line.right - line.left), size: parseFloat(look.fontSize), x: lines[0][side], y: lines[0].top, height: lines.at(-1).top + lines.at(-1).height - lines[0].top } : null
  }
  const fly = (row, goal, change) => {
    const from = seen, { at, speed } = flight ?? { at: 1 - goal, speed: 0 }
    land()
    scrollTo({ top: from, behavior: 'instant' }) // the browser may have scrolled already
    // The old screen stays where people see it, above the new one, until it is gone.
    const old = goal ? list : item, bar = old.querySelector(':scope > .top'), { left, top, width } = old.getBoundingClientRect(), pinned = bar?.getBoundingClientRect().top
    const heading = item.querySelector('h1, h2'), small = item.querySelector(':scope > .top > b'), under = !goal && small?.textContent.trim() && heading && heading.getBoundingClientRect().bottom < small.parentElement.offsetHeight
    const display = getComputedStyle(old).display
    change()
    const now = flight = { at, speed, undo: [] }
    const dress = (element, styles) => {
      for (const [name, value] of Object.entries(styles)) element.style.setProperty(name, value)
      now.undo.push(() => { for (const name in styles) element.style.removeProperty(name) })
    }
    dress(old, { display, position: 'fixed', 'z-index': 1, margin: 0, left: `${left}px`, top: `${top}px`, width: `${width}px`, 'box-sizing': 'border-box' })
    old.inert = true
    now.undo.push(() => { old.inert = false })
    dress(main, { 'overflow-x': 'clip' })
    if (bar) dress(bar, { translate: `0 ${pinned - bar.getBoundingClientRect().top}px`, background: 'none' })
    const cell = row.querySelector(':scope > span:not(.person, .tag, .count)') ?? row, title = under ? small : item.querySelector('h1, h2'), name = stand(cell), head = title && stand(title)
    if (small && !goal && !under) dress(small, { animation: 'none', transition: 'none', opacity: 0 }) // it would lose sight of the title that hides it
    const rest = []
    if (name && head) for (let part = title; part !== item; part = part.parentElement) rest.push(...[...part.parentElement.children].filter(other => other !== part))
    else rest.push(item)
    for (const part of [list, ...rest]) dress(part, { transition: 'none', opacity: 1, filter: 'none', 'pointer-events': 'auto' })
    const beside = rest.filter(part => part !== item && !part.closest('.top') && !['sticky', 'fixed'].includes(getComputedStyle(part).position)) // the screen comes with its title, so the title never passes over it
    for (const part of beside) dress(part, { translate: 'none' })
    if (goal) dress(item.querySelector(':scope > .top') ?? item, { 'pointer-events': 'auto' }) // Back works from the start
    let carry = () => {}
    if (name && head) {
      // The name is a part of its row, so a copy of it travels.
      const copy = document.createElement('div'), look = getComputedStyle(cell)
      for (const style of look) copy.style.setProperty(style, look.getPropertyValue(style))
      copy.append(...[...cell.cloneNode(true).childNodes].filter(part => !part.matches?.('small, .tag, .count')))
      for (const [style, value] of Object.entries({ position: 'absolute', inset: 'auto', left: 0, top: 0, margin: 0, background: 'none', transition: 'none', animation: 'none' })) copy.style.setProperty(style, value)
      const air = document.createElement('div') // as large as the page and scrolling with it, so what grows in it never makes the page wider
      air.setAttribute('aria-hidden', 'true')
      air.style.cssText = `position: absolute; z-index: 1; left: 0; top: 0; width: 100%; height: ${document.documentElement.scrollHeight}px; overflow: clip; pointer-events: none`
      air.append(copy)
      document.body.append(air)
      now.undo.push(() => air.remove())
      const zero = copy.getBoundingClientRect(), home = cell.getBoundingClientRect(), own = title.getBoundingClientRect()
      copy.style.left = `${home.left - zero.left}px`
      copy.style.top = `${home.top - zero.top}px`
      copy.style.transformOrigin = `${name.x - home.left}px ${name.y - home.top}px`
      dress(cell, { color: 'transparent', transition: 'none' })
      dress(title, { transition: 'none', animation: 'none', transform: 'none', opacity: 1, filter: 'none', 'transform-origin': `${head.x - own.left}px ${head.y - own.top}px` })
      const grow = head.size / name.size, wider = head.widths.map((width, n) => width / name.widths[n] / grow), same = name.words === head.words && head.widths.length === name.widths.length && wider.every(ratio => Math.abs(ratio - 1) < .1)
      const fits = Math.max(1, own.width / Math.max(...name.widths)) // a longer line would leave the screen
      const goalY = Math.max(-head.height, head.y) // a title far above the screen comes from its edge
      carry = at => {
        const x = between(name.x, head.x, at), y = between(name.y, goalY, at), size = between(1, grow, at), large = Math.min(size, fits), stretch = same ? between(1, wider[0], at) : 1
        // The same words become larger and bolder. Other words take their place on the way, each out of focus while the other can be read.
        const [out, into] = same ? [1 - share(at, .6, .8), share(at, .2, .6)] : [1 - share(at, .3, .6), share(at, .45, .8)]
        copy.style.transform = `translate(${x - name.x}px, ${y - name.y}px) scale(${large * stretch}, ${large})`
        title.style.transform = `translate(${x - head.x}px, ${y - head.y}px) scale(${size / grow * stretch / (same ? wider[0] : 1)}, ${size / grow})`
        for (const part of beside) part.style.translate = `0 ${y - head.y}px`
        copy.style.opacity = out; title.style.opacity = into
        if (!same) { focus(copy, out); focus(title, into) }
      }
    }
    const pose = at => {
      // One screen is still leaving while the other comes, both too blurred to read, because an empty screen looks like a blink
      focus(list, 1 - share(at, 0, .6))
      for (const part of rest) {
        const clear = share(at, .2, 1)
        focus(part, clear)
        if (goal && !part.matches('.top')) part.style.pointerEvents = clear < .5 ? 'none' : 'auto' // the second press of two quick ones does not open what nobody has seen yet
      }
      if (bar && from) bar.style.background = `color-mix(in srgb, var(--under) ${100 * (goal ? 1 - share(at, .35, .45) : share(at, .4, .5))}%, transparent)` // what had gone under it stays hidden
      carry(at)
    }
    const pull = travel(at, goal, speed)
    let start
    const step = time => {
      if (flight !== now) return
      const [left, speed] = pull(time - (start ??= time))
      if (!left && !speed) return land()
      now.at = goal + left; now.speed = speed
      pose(now.at)
      requestAnimationFrame(step)
    }
    pose(at)
    requestAnimationFrame(step)
  }
  const show = () => {
    const was = open(), row = find(), still = swiped
    swiped = false
    if (was === row) return
    if (wide() || was && row) { land(); mark(row); return refocus(item, () => { if (open() !== row) return; if (row) fill(row, item); scrollTo(0, 0) }) }
    if (row) place = seen
    const change = () => {
      const keys = !!document.activeElement?.matches(':focus-visible') // who came with the keyboard still sees where the focus is
      mark(row); if (row) fill(row, item)
      scrollTo(0, row ? 0 : place)
      const at = was?.getBoundingClientRect()
      if (at && (at.bottom <= 0 || at.top >= innerHeight)) was.scrollIntoView({ block: 'center', behavior: 'instant' }) // people came here by a link and have not seen the list
      seen = scrollY;
      (row ? item.querySelector('a, button') : was)?.focus({ preventScroll: true, focusVisible: keys })
    }
    if (!still && !reduced()) return fly(row ?? was, +!!row, change)
    land()
    change()
    if (!still) main.animate({ opacity: [0, 1] }, { duration: 150, easing: 'ease-out' }) // without travel, and without first fading out what people have left
  }
  addEventListener('scroll', () => { if (find() === open()) seen = scrollY; else show() }, { passive: true }) // the browser may scroll before it says that the address has changed, and nobody should see that
  addEventListener('popstate', event => { swiped = event.hasUAVisualTransition }) // the browser has moved the screens itself, as for a swipe
  addEventListener('hashchange', show)
  const row = find(); mark(row); if (row) fill(row, item)
}

// The button shows progress until the work is done. Pressing it again meanwhile does nothing.
const busy = async (button, work) => {
  if (button.hasAttribute('aria-busy')) return new Promise(() => {}) // never settles, so what follows in the caller does not run twice
  button.setAttribute('aria-busy', 'true')
  try { return await work() } finally { button.removeAttribute('aria-busy') }
}

// nav.side has the places of an app. In a narrow window its address, such as #places, brings it over the open one, so the browser's own Back leads there and away again. In a wide one the button with aria-controls puts it away.
const side = nav => {
  const narrow = matchMedia('(width < 56rem), (height < 30rem)'), button = document.querySelector(`[aria-controls="${nav.id}"]`), under = [...nav.parentElement.children].filter(it => it.matches('main, .bar'))
  const over = () => narrow.matches && location.hash === `#${nav.id}`
  const set = () => { for (const it of under) it.inert = over(); button?.setAttribute('aria-expanded', !nav.classList.contains('away')) }
  let was = over()
  addEventListener('hashchange', () => {
    set()
    if (was !== over()) (over() ? nav.querySelector('[aria-current="true"]') ?? nav.querySelector('a, button') : under[0]?.querySelector('a, button'))?.focus({ preventScroll: true, focusVisible: false })
    was = over()
  })
  narrow.addEventListener('change', set)
  button?.addEventListener('click', () => { nav.classList.toggle('away'); set() })
  set()
}

// The number in an element counts on from the one it shows. A second call takes over from there. It runs as long as motion.enter, but on a curve, because the tail of a spring would keep the last digits changing. places is how many decimals it shows, 2 for cents.
const count = (element, to, places = 0) => {
  const text = element.firstChild, unit = 10 ** places, whole = places && !RegExp(`\\d\\D\\d{${places}}(?!.*\\d)`).test(text.data), from = digits(text.data) / (whole ? 1 : unit), start = performance.now(), run = element.counting = {}
  const time = reduced() ? 0 : 450
  const step = now => {
    if (element.counting !== run) return
    const t = time ? Math.min(1, Math.max(0, now - start) / time) : 1
    text.data = text.data.replace(/\d.*\d|\d/, written(Math.round((from + (to - from) * (1 - (1 - t) ** 3)) * unit) / unit, places))
    if (t < 1) requestAnimationFrame(step)
  }
  step(start)
}

// Separators appear with each digit. The caret keeps its place, and the browser's own undo still works.
const separate = input => {
  let writing = false
  const write = (all, after) => {
    const next = all && written(all)
    writing = true
    input.select()
    document.execCommand(next ? 'insertText' : 'delete', false, next)
    writing = false
    let caret = next.length
    for (let left = after.length; left > 0 && caret > 0; caret--) if (/\d/.test(next[caret - 1])) left--
    input.setSelectionRange(caret, caret)
  }
  input.addEventListener('beforeinput', event => {
    if (writing || !event.cancelable || /^history|LineBreak$/.test(event.inputType)) return // Return sends the form
    event.preventDefault()
    let { value, selectionStart: from, selectionEnd: to } = input
    if (from === to && event.inputType.startsWith('delete')) {
      if (event.inputType.endsWith('Forward')) to += value.slice(to).search(/\d/) + 1
      else from = /Word|Line/.test(event.inputType) ? 0 : Math.max(0, value.slice(0, from).search(/\d\D*$/))
    }
    const after = digits(value.slice(to)), all = digits(value.slice(0, from)) + digits(event.data ?? event.dataTransfer?.getData('text') ?? '') + after
    if (all.length <= 12) write(all, after)
  })
  input.addEventListener('input', event => {
    const { value } = input, all = digits(value)
    if (event.inputType?.startsWith('history')) input.setSelectionRange(value.length, value.length)
    else if (!writing && value !== (all && written(all))) write(all.slice(0, 12), digits(value.slice(input.selectionEnd)))
  })
}

// An offer to undo. It stays until people undo, close it or get the next offer, and end runs in the last two cases. In the notice stand a span, the button that undoes and one that closes. Move the focus to the row that has changed, or to where people go on, before you call it. The page scrolls so that the row, or in a wide window the main button if the row is in sight already, stands above the notice, and closing brings the focus back there.
const offer = (notice, text, undo, end) => {
  notice.finish?.()
  const [message, button, shut] = notice.children, from = document.activeElement, close = then => { notice.finish = null; notice.inert = true; then?.() }
  message.textContent = ''
  notice.inert = false
  requestAnimationFrame(() => { // a change in what is already there is read aloud
    notice.removeAttribute('data-long')
    message.textContent = text
    notice.toggleAttribute('data-long', message.offsetHeight > 2 * parseFloat(getComputedStyle(message).lineHeight)) // more than two lines
    document.documentElement.style.setProperty('--told', `${notice.offsetHeight}px`) // the page and the bar make room for its height
    const row = from !== document.body && from.isConnected && !from.closest('.bar, .notice, dialog') && (from.closest('.list > *, .panel > *') ?? from), at = row && row.getBoundingClientRect()
    const main = document.querySelector('.bar > .main:not(.new)'), lies = main && getComputedStyle(main.parentElement).position !== 'sticky' // it scrolls with the page
    const seen = lies && (!row || at.top >= 0 && at.bottom <= innerHeight - notice.offsetHeight) ? main : row
    if (seen) seen.scrollIntoView({ block: 'nearest', behavior: reduced() ? 'auto' : 'smooth' })
  })
  notice.finish = () => close(end)
  button.onclick = () => close(undo)
  if (shut) shut.onclick = () => { close(end); if (from?.isConnected) from.focus({ preventScroll: true }) }
}

// Where a spring is, t ms after it starts: how far from its goal, and how fast in px per ms. x and v are the same two at the start, so it can take over any speed.
const spring = (x, v, response, damping = 1) => {
  const fall = damping * 2 * Math.PI / response, wave = Math.sqrt(1 - damping ** 2) * 2 * Math.PI / response, push = v + fall * x
  return t => {
    const left = Math.exp(-fall * t), turn = Math.cos(wave * t), swing = wave ? Math.sin(wave * t) / wave : t
    const at = left * (x * turn + push * swing)
    return [at, left * (push * turn - x * wave ** 2 * swing) - fall * at]
  }
}

// Rows make room: the spring motion.move, from where it is and with the speed it has.
const settle = (at, goal, speed) => spring(at - goal, speed, 350, .88)

// What goes from one place to another: the curve motion.travel. It gathers speed from rest and slows down to rest. Turned around on its way, it begins with the speed it has instead, and that speed has less influence the higher it is, so it swings only a little further.
const travel = (at, goal, speed) => {
  const time = 450, way = goal - at, slope = way ? speed * time / way : 0, x1 = Math.min(.6, .3 / Math.abs(slope)), y1 = slope * x1, x2 = .4, y2 = 1
  const along = (a, b, t) => 3 * a * t * (1 - t) ** 2 + 3 * b * t * t * (1 - t) + t ** 3, rate = (a, b, t) => 3 * a * (1 - t) ** 2 + 6 * (b - a) * t * (1 - t) + 3 * (1 - b) * t * t
  return passed => {
    if (passed >= time || !way) return [0, 0]
    let low = 0, high = 1
    for (let n = 0; n < 20; n++) { const half = (low + high) / 2; if (along(x1, x2, half) < passed / time) low = half; else high = half }
    return [way * (along(y1, y2, low) - 1), way * rate(y1, y2, low) / rate(x1, x2, low) / time]
  }
}

// A place opens or closes, such as a row that is added, deleted or taken back, and what stands below makes room. Turned around on its way, it goes on from the height and the speed it has. Put a new row in its list first, move the focus away before one closes, and take it out in then, which runs only if it got there.
const room = (place, open, then) => {
  const list = place.parentElement, row = list.matches('.list, .panel'), calm = reduced(), parts = [place]
  place.classList.add('leave')
  if (list.matches('section > .list')) { // a group closes with its last row, as in controls.css
    const section = list.parentElement, titles = [...section.children].filter(child => child.matches('h2, h3')), gone = list => [...list.children].every(row => row.matches('.leave'))
    if ([...section.children].filter(child => child.matches('.list')).every(gone)) parts.push(section, ...titles)
    else if (gone(list) && list.previousElementSibling?.matches('h3')) parts.push(list.previousElementSibling)
  }
  const were = parts.map(part => part.opening)
  for (const part of parts) part.style.transition = 'none'
  place.classList.remove('leave')
  place.hidden = false
  if (!place.getClientRects().length) { // its list is not on the screen, so there is nothing to measure or to see
    for (const part of parts) { part.opening?.move.cancel(); part.opening = null; part.style.removeProperty('transition') }
    place.classList.toggle('leave', !open)
    place.hidden = place.inert = !open
    return then?.()
  }
  // Only a place at rest is measured. One that moves knows how large it is.
  const sizes = parts.map((part, index) => {
    if (were[index]) return were[index].size
    const look = getComputedStyle(part), size = {}
    if (part.matches('section') && part !== place) return { paddingTop: parseFloat(look.paddingTop) }
    for (const name of ['paddingTop', 'paddingBottom', 'marginTop', 'marginBottom']) size[name] = parseFloat(look[name])
    return { height: part.getBoundingClientRect().height, ...size }
  })
  place.classList.toggle('leave', !open)
  place.inert = !open
  parts.forEach((part, index) => {
    const was = were[index], size = sizes[index], goal = +open, [at, speed] = was ? was.where() : [1 - goal, 0]
    const pull = settle(at, goal, speed)
    const path = t => { if (calm) return [open ? Math.min(1, at + t / 150) : Math.max(0, at - t / 150), 0]; const [left, speed] = pull(t); return [goal + left, speed] }
    const frame = share => {
      const all = Object.fromEntries(Object.entries(size).map(([name, value]) => [name, `${value * (calm ? 1 : Math.max(0, share))}px`]))
      if (!('height' in size)) return all
      const seen = calm ? share : Math.min(1, Math.max(0, (share - (size.paddingTop ? .3 : .5)) * 2)) // the text shows only while there is room for it, which ends sooner without space around it
      if (row && part === place) all.gridTemplateRows = 'minmax(0, 1fr)'
      return { ...all, minHeight: 0, overflow: 'visible clip', opacity: seen, filter: `blur(calc(${1 - seen} * var(--design-blur-change)))` }
    }
    const frames = [], step = 1000 / 120
    for (let t = 0; ; t += step) {
      const [share, speed] = path(t), rest = calm ? share === goal : Math.abs(share - goal) < .001 && Math.abs(speed) < .00005
      frames.push(frame(rest ? goal : share))
      if (rest) break
    }
    const move = part.animate(frames, { duration: Math.max(1, (frames.length - 1) * step), fill: 'both' })
    was?.move.cancel()
    const now = part.opening = { move, size, where: () => path(move.currentTime ?? 0) }
    move.onfinish = () => {
      if (part.opening !== now) return
      part.opening = null
      if (part === place) place.hidden = !open
      move.cancel()
      part.offsetWidth // it is at rest before its own transitions come back
      part.style.removeProperty('transition')
      if (part === place) then?.()
    }
  })
}

// How fast the hand is at the end, from what it did in the last 80 ms. Zero if it rested for 40 ms. trail holds [time, place].
const pace = (trail, now) => {
  const recent = trail.filter(([time]) => now - time < 80), [first, last] = [recent[0], recent.at(-1)]
  return recent.length > 1 && now - last[0] < 40 ? (last[1] - first[1]) / (last[0] - first[0]) : 0
}

// A sheet follows the finger that pulls its .top down. Let go, it takes over the speed of the hand and comes back or leaves, and a press catches it on its way.
const drag = sheet => {
  const response = 300 // motion.enter
  let y = 0, edge = 1, frame = 0, hold = null, leaving = false
  const place = to => { y = to; sheet.style.translate = `0 ${y}px`; sheet.style.setProperty('--gone', Math.min(1, Math.max(0, y / edge))) }
  const rest = () => { cancelAnimationFrame(frame); hold = null; y = 0; for (const name of ['transition', 'translate', 'touch-action', '--gone']) sheet.style.removeProperty(name) }
  const leave = () => {
    leaving = true
    if (reduced()) sheet.style.transition = '' // it fades where the finger left it
    sheet.close()
    sheet.offsetWidth
    Promise.allSettled(sheet.getAnimations().map(move => move.finished)).then(() => { if (leaving) rest(); leaving = false })
  }
  const settle = (speed, start) => {
    const away = y + speed * 200 > sheet.offsetHeight / 2, goal = away ? edge * 1.5 : 0 // it leaves if half of it would be gone in 0.2 s
    if (reduced()) return away ? leave() : rest()
    // Thrown up, it goes at most 18 px too far. Leaving, its goal lies past the edge, so it never slows down in sight, and the spring is softer, so the longer way does not tear it out of the hand.
    const move = spring(y - goal, away ? speed : Math.max(speed, -2 * Math.PI / response * y - 1), away ? 2 * response : response)
    const step = now => {
      const [left, speed] = move(Math.max(0, now - start))
      place(goal + left)
      if (away && y >= edge) leave()
      else if (!away && Math.abs(left) < .2 && Math.abs(speed) < .01) { place(0); sheet.offsetWidth; rest() }
      else frame = requestAnimationFrame(step)
    }
    frame = requestAnimationFrame(step)
  }
  sheet.querySelector('.top').style.cssText += 'touch-action: none; user-select: none; -webkit-user-select: none'
  sheet.addEventListener('pointerdown', event => {
    const box = sheet.getBoundingClientRect(), moving = sheet.style.translate || sheet.getAnimations().length
    if (hold || leaving || event.button || event.clientY < box.top || event.clientY > box.bottom || !(moving || event.target.closest('.top'))) return
    cancelAnimationFrame(frame)
    sheet.style.transition = sheet.style.touchAction = 'none'
    sheet.style.translate = '0'
    const top = sheet.getBoundingClientRect().top
    edge = innerHeight - top + 24
    place(box.top - top)
    hold = { id: event.pointerId, at: event.clientY, trail: [] }
  })
  sheet.addEventListener('pointermove', event => {
    if (event.pointerId !== hold?.id) return
    if (hold.from === undefined) {
      if (Math.abs(event.clientY - hold.at) < 3) return // still a press
      sheet.setPointerCapture(hold.id)
      hold.from = event.clientY - (y < 0 ? y / (1 + y / 60) : y)
    }
    const to = event.clientY - hold.from
    place(to < 0 ? to / (1 - to / 60) : to) // above its place it gives way less and less
    hold.trail.push([event.timeStamp, y])
  })
  for (const type of ['pointerup', 'pointercancel']) sheet.addEventListener(type, event => {
    if (event.pointerId !== hold?.id) return
    const speed = type === 'pointerup' ? pace(hold.trail, event.timeStamp) : 0
    hold = null
    settle(speed, event.timeStamp)
  })
  sheet.addEventListener('beforetoggle', event => {
    if (leaving && event.newState === 'closed') return
    const gone = y / edge
    leaving = false
    rest()
    if (event.newState === 'closed') sheet.style.setProperty('--gone', Math.max(0, gone)) // closed by a button or Escape on its way, so the shade fades from where it is
  })
}

// An element gets its new height at once when its content changes. Here it goes there, from where it is, such as a field that gets a line, or a .bar where a question takes the place of the field. After text was typed the change is there already, so call it once before with no change.
// While the page gets lower, the browser pulls it down to its new end. The lines people see stay where they are and move only with the element.
const resize = (element, change) => {
  const seen = scrollY, from = element.resizing?.playState === 'running' || change || !element.tall ? element.offsetHeight : element.tall
  element.resizing?.cancel()
  change?.()
  const to = element.tall = element.offsetHeight, [time, ...curve] = getComputedStyle(element).getPropertyValue('--design-motion-move').trim().split(/\s(?=linear|cubic|ease)/)
  if (from !== to && !reduced()) element.resizing = element.animate({ height: [`${from}px`, `${to}px`], minHeight: [0, 0], maxHeight: ['none', 'none'] }, { duration: parseFloat(time), easing: curve.join(' ') || 'ease-out' })
  if (scrollY !== seen) scrollTo({ top: seen, behavior: 'instant' })
}
