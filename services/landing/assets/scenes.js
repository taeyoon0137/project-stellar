// On entry, use the first language the browser and the guide share.
// Keep a direct link to Korean and remember only a choice made on the site.
{
  const key = 'stellar-language'
  const korean = document.querySelector('link[rel="alternate"][hreflang="ko"]')
  if (korean && document.documentElement.lang === 'en' && !document.referrer.startsWith(`${location.origin}/`)) {
    let language
    try { language = localStorage.getItem(key) } catch {}
    const languages = navigator.languages?.length ? navigator.languages : [navigator.language]
    language ||= languages.map(tag => tag.toLowerCase().split('-')[0]).find(tag => tag === 'en' || tag === 'ko')
    if (language === 'ko') {
      // The automatic redirect is still the first visit to the home page.
      if (location.pathname === '/') {
        try { sessionStorage.setItem('stellar-home-redirect', new URL(korean.href).pathname) } catch {}
      }
      location.replace(new URL(korean.href).pathname + location.search + location.hash)
    }
  }
  addEventListener('click', event => {
    const link = event.target.closest?.('[data-language]')
    if (!link || event.defaultPrevented) return
    link.search = location.search
    link.hash = location.hash
    try { localStorage.setItem(key, link.hreflang) } catch {}
  })
}

// How the site answers. The rest only watches: search, About and the present section work without it, and so does every page.
{
  const root = document.documentElement, $ = (one, within = document) => within.querySelector(one), $$ = (all, within = document) => [...within.querySelectorAll(all)]
  const wide = () => matchMedia('(width >= 56rem)').matches, plainly = event => !event.button && !event.metaKey && !event.ctrlKey && !event.shiftKey && !event.altKey
  // A movement of the tokens, for element.animate()
  const pace = name => { const [time, ...curve] = getComputedStyle(root).getPropertyValue(`--design-motion-${name}`).trim().split(/\s(?=linear|cubic|ease)/); return { duration: parseFloat(time) * (/^[\d.]+s/.test(time) ? 1000 : 1), easing: curve.join(' ') || 'ease-out' } }

  // Who comes from outside or loads the page anew. Between two pages of the site, scenes.css changes the text.
  // Everything has its place from the start and gets sharp there: the title first, then one group after the other in the order of reading, each with its heading. In a tab nobody sees yet, it waits.
  const from = document.referrer.startsWith(`${location.origin}/`), came = performance.getEntriesByType('navigation')[0]?.type
  let redirected = false
  try {
    redirected = sessionStorage.getItem('stellar-home-redirect') === location.pathname
    if (redirected) sessionStorage.removeItem('stellar-home-redirect')
  } catch {}
  const arrives = !reduced() && (came === 'reload' || came === 'navigate' && (!from || redirected)) && location.hash !== '#about'
  if (arrives) {
    root.classList.add('arriving')
    const begin = () => {
      if ($('#mark')) {
        root.classList.remove('arriving')
        return
      }
      const title = $('main.home:not(.samples) h1')
      root.classList.add('arrives')
      if (title) read(title, 0, 40)
      // What is in sight, in its order. The bar and the list beside the text are there with the first of it.
      const groups = $$(title ? '.home .find, .home .names section, .home .names > .list, .foot' : '.home h1, .home header p, .shelf > section, .read > header > *, .read > :not(header), .foot').filter(group => { const box = group.getBoundingClientRect(); return box.height && box.top < innerHeight && box.bottom > 0 })
      const pause = Math.min(45, 360 / groups.length)
      groups.forEach((group, n) => { group.classList.add('comes'); group.style.setProperty('--turn', `${(title ? 160 : 0) + n * pause}ms`) })
      Promise.allSettled(document.getAnimations().filter(move => move.animationName === 'come').map(move => move.finished)).then(() => { root.classList.remove('arriving', 'arrives'); for (const group of groups) { group.classList.remove('comes'); group.style.removeProperty('--turn') } })
    }
    addEventListener('DOMContentLoaded', () => document.hidden ? document.addEventListener('visibilitychange', begin, { once: true }) : begin())
  }

  // Where a row of the list will be once the outlines above it have folded, from the top of the list
  window.restingPlace = (row, list) => $$('.outline[inert]', list).reduce((top, old) => old.compareDocumentPosition(row) & Node.DOCUMENT_POSITION_FOLLOWING ? top - old.offsetHeight : top, row.getBoundingClientRect().top - list.getBoundingClientRect().top)

  // Open the next outline while the previous one folds. The list keeps its final height
  // on the way, so it can already scroll to where the selected chapter comes to rest.
  window.unfold = (side, row, links) => {
    for (const old of $$('.outline[inert]', side)) old.remove()
    const names = $('.names', side), previous = $('.outline', side), outline = document.createElement('div')
    outline.className = 'list outline'
    for (const link of links) { const part = link.cloneNode(true); part.className = 'part'; outline.append(part) }
    row.after(outline)
    names.style.minHeight = ''
    if (reduced() || !row.offsetHeight) return previous?.remove()
    const height = previous?.offsetHeight ?? 0, next = outline.offsetHeight, timing = pace('move'), moves = []
    names.style.minHeight = `${names.offsetHeight - height}px`
    if (previous) {
      previous.inert = true
      const fold = previous.animate({ height: [height + 'px', '0px'] }, timing).finished
      fold.then(() => previous.remove())
      moves.push(fold)
    }
    if (next) moves.push(outline.animate({ height: ['0px', next + 'px'] }, timing).finished)
    Promise.allSettled(moves).then(() => { if (outline.isConnected && !outline.inert) names.style.minHeight = '' })
  }

  // On the same page, a picture of the window before and one of it afterwards
  const change = (kind, act) => {
    if (reduced() || !document.startViewTransition) return act()
    root.dataset.turn = kind
    const move = document.startViewTransition(act), over = () => { if (root.moving === move) delete root.dataset.turn }
    root.moving = move
    move.finished.then(over, over)
  }
  window.blend = act => change('blend', act)

  window.watchLists = () => {
    /* ---------- The list beside the text ---------- */

    const list = $('.chapters .names')
    if (list) requestAnimationFrame(() => requestAnimationFrame(() => list.parentElement.classList.add('moving'))) // it does not scroll smoothly to where it starts

    /* ---------- Search ---------- */

    // From letter to letter, what is still found goes to its new place if that is near. Whatever would cross the page or another row appears in its place instead, because people type faster than they watch and read the first result at once.
    for (const input of $$('.find input')) {
      const home = input.closest('.chapters, #finder, .layer, main'), results = $('.results', home), names = $('.names', home), key = row => row.getAttribute('href')
      let were = new Map() // where each row is: its place, and what is left of its way there
      const places = () => { const all = new Map(); for (const row of $$('a:not(.part)', results.hidden ? names : results).slice(0, 60)) { const box = row.getBoundingClientRect(); if (box.height && box.bottom > 0 && box.top < innerHeight && !all.has(key(row))) all.set(key(row), { x: box.x, y: box.y }) } return all }
      const from = place => { const left = place.move ? 1 - (place.move.effect.getComputedTiming().progress ?? 1) : 0; return { x: place.x + left * (place.dx ?? 0), y: place.y + left * (place.dy ?? 0) } }
      const arrange = () => {
        if (reduced()) return
        const rows = $$('a:not(.part)', results.hidden ? names : results), begins = were.size > 0, next = new Map(), move = { ...pace('move'), duration: 260 }
        let above = -Infinity
        const now = new Map(rows.slice(0, 60).map(row => [row, row.getBoundingClientRect()]))
        for (const [row, box] of now) {
          if (!box.height || box.top > innerHeight || next.has(key(row))) continue
          const place = { x: box.x, y: box.y }, was = were.get(key(row))
          next.set(key(row), place)
          const start = was && from(was), dx = start?.x - box.x, dy = start?.y - box.y
          if (was && Math.abs(dx) < 1 && Math.abs(dy) < 160 && start.y >= above) {
            above = start.y + box.height
            if (Math.abs(dy) > 1) Object.assign(place, { dx, dy, move: row.animate({ translate: [`${dx}px ${dy}px`, '0 0'] }, move) })
          } else if (begins) row.animate({ opacity: [0, 1] }, { duration: 140, delay: next.size > 1 ? 80 : 0, easing: 'ease-out', fill: 'backwards' })
        }
        were = next
        if (!rows.length && results.firstElementChild && !results.dataset.empty) results.animate({ opacity: [0, 1], filter: ['blur(6px)', 'blur(0)'] }, { duration: 250, easing: 'ease-out' })
        rows.length ? delete results.dataset.empty : results.dataset.empty = ''
      }
      const note = () => { were = places() }
      input.addEventListener('beforeinput', note)
      input.addEventListener('focus', note)
      // This runs before the browser draws what has changed.
      new MutationObserver(arrange).observe(results, { childList: true, subtree: true, attributes: true, attributeFilter: ['hidden'] })
    }

  }

  // The bar and the footer are as wide as the window on the first page and as wide as the text in a chapter. One spring moves both,
  // so their edges stay in line. Turned around on its way, it goes on from the width and the speed it has, also in another document.
  const watchWidth = () => {
    const wideNow = () => $('.site').getBoundingClientRect().width, hold = size => { for (const end of $$('.site, .foot')) end.style.maxWidth = size }
    let width = 0, goal = 0, speed = 0, response = 0, frame = 0, last = 0
    const rest = () => { cancelAnimationFrame(frame); frame = speed = response = last = 0; width = goal; hold('') }
    const step = now => {
      const [left, fast] = spring(width - goal, speed, response)(last ? Math.min(now - last, 32) : 0) // a slow frame does not make it leap
      if (reduced() || Math.abs(left) < .5 && Math.abs(fast) < .01) return rest()
      last = now; width = goal + left; speed = fast
      hold(`${width}px`)
      frame = requestAnimationFrame(step)
    }
    const aim = turned => {
      if (frame) width = wideNow()
      hold('')
      goal = wideNow()
      const way = Math.abs(goal - width)
      if (reduced() || !frame && (!turned || way < 1)) return rest() // at rest it follows the window at once
      // The response of motion.move up to 120 px. Beyond that it grows with the root of the way, so a long way starts no harder than a short one.
      response = Math.max(response, 350, 350 * Math.sqrt(way / 120))
      hold(`${width}px`)
      frame ||= requestAnimationFrame(step)
    }
    addEventListener('DOMContentLoaded', () => {
      if (!$('.site')) return
      aim()
      new MutationObserver(() => aim(true)).observe(document.body, { childList: true }) // site.js puts in another main, and this runs before the browser draws it
      new ResizeObserver(() => aim()).observe(document.body)
    })
    // The next document takes over before its first picture. One that comes back from memory does so too.
    addEventListener('pagehide', () => { try { sessionStorage.setItem('bar', JSON.stringify([width, speed, response])) } catch {} })
    addEventListener('pagereveal', event => {
      let were = null
      try { were = JSON.parse(sessionStorage.getItem('bar')); sessionStorage.removeItem('bar') } catch {}
      if (!were?.[0] || !event.viewTransition || !$('.site')) return
      rest();
      [width, speed, response] = were
      aim(true)
    })
  }
  watchWidth()

  addEventListener('DOMContentLoaded', () => {
    watchLists()
    /* ---------- To another place on the same page ---------- */

    // A section chosen in the table of contents is reached by scrolling, however far it is, so people see which way it lies. Any other place is, if it is near.
    addEventListener('click', event => {
      const link = event.target.closest('a[href*="#"]'), contents = link?.matches('.chapters .part, #sections a')
      if (!link || !$('.read') || !plainly(event) || event.defaultPrevented || !contents && link.closest('dialog, .here') || link.pathname !== location.pathname || reduced()) return
      const goal = document.getElementById(decodeURIComponent(link.hash.slice(1)))
      if (!goal || !contents && Math.abs(goal.getBoundingClientRect().top) >= innerHeight * 1.1) return
      root.style.scrollBehavior = 'smooth'
      clearTimeout(root.scrolling); root.scrolling = setTimeout(() => { root.style.scrollBehavior = '' }, 100) // it has begun by then, and a wheel takes over
    })

    // A link that is pressed and pulled is let go, like every other control. Nobody drags the name of a chapter somewhere.
    addEventListener('dragstart', event => { if (event.target.closest?.('.site a, .list > a, .panel > a, .here, a.main, .icon')) event.preventDefault() })
  })
}

// Interactive examples in the guide
globalThis.players = {}
// Waits as long as the movement around it would take. The rate is asked for at every frame, because people slow it down or hold it while it plays.
const lull = (time, rate, signal) => new Promise((resolve, reject) => {
  let was = performance.now()
  const tick = now => {
    if (signal?.aborted) return reject(signal.reason)
    time -= Math.max(0, now - was) * rate; was = Math.max(was, now)
    time <= 0 ? resolve() : requestAnimationFrame(tick)
  }
  requestAnimationFrame(tick)
})
// The two cases that play in their own screens. Each has one time in milliseconds, so every movement runs forward, backward and at any speed.
{
  const players = globalThis.players ??= {}, calm = matchMedia('(prefers-reduced-motion: reduce)')

  // stops: where a step stands still. begins: when its caption takes over while it plays, first to last. back: from when to when it goes back to the start. draw(time) shows one moment.
  const player = ({ host, ko, signal, frame }, { folder, screens, stops, begins, from = 0, end, back, open, draw }) => {
    const stage = document.createElement('div')
    stage.className = 'case-stage'
    stage.inert = true
    stage.ariaHidden = 'true'
    stage.style.visibility = 'hidden' // until the first moment is drawn
    const loaded = screens.map(([name, address]) => new Promise(done => {
      const device = document.createElement('div'), screen = document.createElement('iframe')
      device.className = 'case-device'
      device.dataset.screen = name
      screen.tabIndex = -1
      screen.addEventListener('load', () => done(screen), { once: true })
      screen.src = `${ko ? '/ko' : ''}/play/${folder}/${address}`
      device.append(screen)
      stage.append(device)
    }))
    const fit = new ResizeObserver(() => stage.style.setProperty('--fit', host.clientWidth / stage.offsetWidth))
    host.append(stage)
    fit.observe(host)
    const gone = new Promise(done => signal?.addEventListener('abort', () => done([]), { once: true })) // a screen that is removed never loads, and nobody may wait for it
    const ready = Promise.race([gone, Promise.all(loaded).then(async frames => { await Promise.all(frames.map(it => it.contentDocument.fonts.ready)); open?.(frames); return frames })])

    let run = 0, now = from, line = ready
    const show = time => { now = time; return line = line.catch(() => {}).then(() => ready).then(async frames => { if (signal?.aborted) return; await draw(Math.max(0, time), frames); stage.style.visibility = '' }) }
    // The clock of the page, so the speed can change and a new action takes over where the last one is
    const move = async (to, rate, mine, each) => {
      const way = Math.sign(to - now)
      let last = await new Promise(requestAnimationFrame)
      while (run === mine && now !== to) {
        const at = await new Promise(requestAnimationFrame), next = now + way * Math.min(50, Math.max(0, at - last)) * rate // a page that was in the background goes on, it does not jump
        last = at
        if (run !== mine) return
        const time = way > 0 ? Math.min(to, next) : Math.max(to, next)
        each?.(time)
        await show(time)
      }
    }
    signal?.addEventListener('abort', () => { run++; fit.disconnect(); stage.remove() }, { once: true })

    return {
      async play(rate = 1) {
        const mine = ++run
        let step = 0
        await show(from)
        if (run !== mine) return
        frame(0)
        const each = time => { while (step < begins.length - 1 && time >= begins[step + 1]) frame(++step) }
        if (!calm.matches) return move(end, rate, mine, each)
        // With reduced motion the steps follow each other as still pictures
        for (let i = 0; i < stops.length; i++) {
          await show(stops[i])
          if (run !== mine) return
          if (i) frame(i)
          await new Promise(done => setTimeout(done, ((begins[i + 1] ?? end) - Math.max(from, begins[i])) / rate))
          if (run !== mine) return
        }
      },
      async seek(i, rate = 0) {
        const mine = ++run
        if (!rate || calm.matches) return show(stops[i])
        await ready
        if (run !== mine) return
        if (!i && back && now > from) { // the page has a way back of its own
          if (now < back[0]) now = back[0]
          await move(back[1], rate, mine)
          if (run === mine) await show(0)
          return
        }
        if (stops[i] > from) now = Math.max(now, from)
        return move(stops[i], rate, mine)
      },
    }
  }

  // The phone draws any moment by itself. The computer is one page with its four states on top of each other, and each follows from what the phone has just done.
  // What two states share travels, and only what differs goes out of focus or comes into it.
  players['case-scan-scene'] = given => {
    const read = 4350, asks = 7400, yes = 9800 // when the phone has the code, when it has the number and when the person at the computer allows it
    const part = (a, b, t) => { const x = Math.max(0, Math.min(1, (t - a) / (b - a))); return x * x * (3 - 2 * x) }
    const see = (it, p) => { it.style.opacity = p; it.style.visibility = p ? '' : 'hidden'; it.style.filter = p < 1 ? `blur(${(1 - p) * 6}px)` : '' }
    let page
    return player(given, {
      folder: 'case-scan',
      screens: [['phone', 'case-scan-scene.screen.html?touch&film'], ['computer', 'case-scan-scene-computer.screen.html?only=code+number+question+done']],
      stops: [200, 430, 1250, 3000, 4000, 5150, 5950, 7870, 8450, 10500],
      begins: [0, 300, 800, 1950, 3450, 4350, 5410, 7400, 8400, 9800],
      from: 200, end: 10500, // it moves as soon as it is played
      open([, { contentDocument: doc }]) {
        for (const step of doc.querySelectorAll('.step')) step.style.gridArea = '1 / 1'
        const all = (state, ...what) => what.map(one => doc.querySelector(`[data-only="${state}"] ${one}`)), top = it => it.getBoundingClientRect().top
        const [title, scan, code, send] = all('code', 'h1', 'p', 'canvas', 'button'), [same, number, point] = all('number', 'h1', 'output', '> p')
        const [question, who, answers] = all('question', 'h1', 'p', '.answers'), [done, still, keep] = all('done', 'h1', 'p', '> p')
        page = { title, scan, code, send, same, number, point, question, who, answers, done, still, keep, up: top(same) - top(title), on: top(still) - top(who) }
      },
      async draw(time, [phone]) {
        const it = page, wipe = part(read + 100, read + 760, time), written = part(read + 600, read + 1060, time), go = part(read + 100, read + 760, time), out = 1 - part(asks, asks + 180, time), gone = 1 - part(yes, yes + 180, time), on = part(yes, yes + 420, time)
        const sweep = (one, from, to) => { one.style.maskImage = from > 0 || to < 1 ? `linear-gradient(to right, transparent ${from * 125 - 25}%, #000 ${from * 125}%, #000 ${to * 125 - 25}%, transparent ${to * 125}%)` : '' }
        await phone.contentWindow.film(null, time)
        it.title.style.transform = `translateY(${go * it.up}px)`
        see(it.title, out); see(it.same, 0)
        see(it.scan, 1 - part(read, read + 180, time)); see(it.send, 1 - part(read, read + 180, time))
        it.code.style.visibility = wipe < 1 ? '' : 'hidden'; sweep(it.code, wipe, 1) // the code goes from left to right as its columns do on the phone, and the number follows
        see(it.number, written && out); sweep(it.number, 0, written)
        see(it.point, part(read + 900, read + 1200, time) * out)
        see(it.question, part(asks + 140, asks + 440, time) * gone); see(it.who, on < 1 ? part(asks + 200, asks + 500, time) : 0); see(it.answers, part(asks + 260, asks + 560, time) * gone)
        it.who.style.transform = `translateY(${on * it.on}px)`
        see(it.done, part(yes + 140, yes + 440, time)); see(it.still, on < 1 ? 0 : 1); see(it.keep, part(yes + 200, yes + 500, time))
      },
    })
  }

  // The page runs its own movement for each press. It is held here and set to the moment wanted.
  players['case-about-scene'] = given => {
    const press = 600, close = press + 2600
    let moves = [], opened = null
    return player(given, {
      folder: 'case-about',
      screens: [['page', 'case-about-scene.screen.html?touch&only=prefer']],
      stops: [0, press + 150, press + 700, press + 1600, close + 200],
      begins: [0, press, press + 220, press + 1500, close],
      from: press, end: press + 1600, back: [close, close + 700], // it moves as soon as it is played, and stays with the text
      open([{ contentWindow: view }]) {
        // With reduced motion only still steps are shown, and they have to match their captions
        const real = view.matchMedia.bind(view)
        view.matchMedia = query => query.includes('reduced-motion') ? { matches: false, addEventListener() {} } : real(query)
      },
      async draw(time, [{ contentDocument: page }]) {
        const about = page.querySelector('#about'), button = page.querySelector('.head button'), opens = time < close
        if (opened !== opens) {
          // A paused movement that is past its end is no longer in the list of the page, but the page still waits for it
          const rest = async () => { for (const it of new Set([...moves, ...page.getAnimations()])) it.finish(); await about.reading }
          await rest()
          if (about.inert !== opens) { button.click(); await rest() } // the other side first, at once
          button.click()
          moves = page.getAnimations()
          for (const it of moves) it.pause()
          opened = opens
        }
        for (const it of moves) it.currentTime = Math.max(0, time - (opens ? press : close))
      },
    })
  }
}

// Four examples of motion as their real screens, figures/move/<name>.screen.html. ?film gives a screen a clock of its own, the one its pictures were taken with. Here the clock runs, so a step is exactly the moment of its picture and half the speed is half of everything.
{
  // times: the moment of every step in ms after the press, as in figures/move/<name>.html. back: what brings the start back.
  const examples = {
    'film-strip': { height: 154, press: '#onions', times: () => [0, 50, 100, 150, 700], only: way => ({ prefer: 'slide', 'avoid-jumps': 'cut' })[way] ?? 'empty', back: ({ doc }) => doc.querySelector('main').classList.remove('open') },
    'deleted-row': { height: 194, press: '#onions .icon', times: way => way === 'prefer' ? [0, 50, 100, 200, 900] : [0, 50, , , 900], back: ({ doc, win, row, below }, way) => { if (!row.isConnected) below.before(row); if (way === 'prefer') win.room(row, true) } },
    'same-or-different': { height: 164, press: '#before', times: () => [0, 80, 900], rest: 450, back: ({ doc }) => doc.querySelector('[name="week"][value="0"]').click() }, // rest: how long its total counts
    'transition-surface': { height: 376, press: '#add', times: () => [0, 80, 900], back: ({ doc }) => doc.querySelector('#done').click() }
  }

  const player = (name, { height, press, times, only = way => way, rest = 0, back }) => ({ host, ko, way, signal, frame }) => {
    const at = times(way), last = at.length - 1, time = i => at[i] ?? time(i - 1) // a step this way does not have is the one before it
    let turn = 0, shown // every action takes a turn, which ends the one before

    const size = new ResizeObserver(() => host.style.setProperty('--fit', Math.min(host.clientWidth / 460, host.clientHeight / (height + 80)))) // 380 and 40 of ground on every side, as in the pictures
    size.observe(host)
    signal.addEventListener('abort', () => { turn++; size.disconnect(); for (const old of host.querySelectorAll('.real')) old.remove() }, { once: true })

    // A new screen at its start, not yet seen.
    const load = async () => {
      const page = document.createElement('iframe')
      Object.assign(page, { className: 'real', inert: true, tabIndex: -1, ariaHidden: 'true', src: `${ko ? '/ko' : ''}/play/move/${name}.screen.html?touch&film&only=${only(way)}` })
      page.style.height = `${height}px`
      await new Promise(done => { page.addEventListener('load', done, { once: true }); signal.addEventListener('abort', done, { once: true }); host.append(page) })
      if (signal.aborted) return page.remove()
      const win = page.contentWindow, doc = page.contentDocument, row = doc.querySelector('#onions')
      if (!win.film) { page.remove(); throw new Error(`${name}: ${page.src} is not there`) }
      await doc.fonts.ready
      // With reduced motion the site asks for every step at once, and a step is still the moment its words describe.
      const real = win.matchMedia.bind(win), whole = rules => { for (const rule of rules) { if (rule.media?.mediaText.includes('reduced-motion')) rule.media.mediaText = 'not all'; else if (rule.cssRules) whole(rule.cssRules) } }
      win.matchMedia = query => query.includes('reduced-motion') ? { matches: false, addEventListener() {} } : real(query)
      for (const sheet of doc.styleSheets) whole(sheet.cssRules)
      return { page, win, doc, row, below: row?.nextElementSibling, pressed: null, ended: false, returning: false }
    }

    let spare = null // the next page from the start, loaded while this one plays
    const fresh = () => { const page = spare ?? load(); spare = null; return page }
    const clock = screen => screen.win.performance.now(), run = (screen, to) => screen.win.film('html', to) // film() also presses, and a press on html does nothing
    const place = screen => screen.ended ? time(last) : screen.pressed === null ? 0 : clock(screen) - screen.pressed
    const still = ({ doc }) => !doc.getAnimations().some(move => move.timeline === doc.timeline)
    const begin = screen => { if (screen.pressed !== null) return; screen.pressed = clock(screen); screen.doc.querySelector(press).click(); run(screen, clock(screen)) }
    const passed = (screen, i) => screen.returning || place(screen) > time(i) || !i && screen.pressed !== null

    // Calls step with the ms since the last frame until it says it is done. False if another action came first.
    const each = (mine, step) => new Promise(done => {
      let was = performance.now()
      const tick = now => { if (mine !== turn) return done(false); const by = Math.max(0, now - was); was = Math.max(was, now); step(by) ? done(true) : requestAnimationFrame(tick) }
      requestAnimationFrame(tick)
    })

    const jump = async (mine, i) => {
      const screen = shown && !passed(shown, i) ? shown : await fresh()
      if (!screen) return false
      if (i && mine === turn) { begin(screen); await run(screen, screen.pressed + time(i)); screen.ended ||= i === last }
      if (mine !== turn) { if (screen !== shown) screen.page.remove(); return false }
      if (screen !== shown) { shown?.page.remove(); shown = screen; screen.page.classList.add('on') }
      return true
    }
    const forward = (mine, screen, i, rate, tell) => {
      begin(screen)
      const goal = screen.pressed + time(i)
      let seen = at.findLastIndex(ms => ms <= place(screen))
      return each(mine, by => {
        run(screen, Math.min(goal, clock(screen) + by * rate))
        const ms = place(screen), done = clock(screen) >= goal || i === last && ms >= time(last - 1) && still(screen) // the end is where nothing moves any more
        if (done && i === last) screen.ended = true
        for (let k = seen + 1; k <= i; k++) if (at[k] !== undefined && (k === last ? done : at[k] <= ms)) { seen = k; tell?.(k) }
        return done
      })
    }
    // Back to the start by the screen's own movement. Its clock only runs forward.
    const backward = (mine, screen, rate) => {
      if (!screen.returning) { screen.returning = true; screen.since = clock(screen); back(screen, way); run(screen, clock(screen)) }
      return each(mine, by => {
        run(screen, clock(screen) + by * rate)
        if (!still(screen) || clock(screen) - screen.since < rest) return false
        Object.assign(screen, { pressed: null, ended: false, returning: false })
        return true
      })
    }

    return {
      async play(rate = 1) {
        const mine = ++turn
        if (!rate) { if (await jump(mine, last)) frame(last); return }
        const ready = shown && !passed(shown, 0)
        if (!ready && !await jump(mine, 0)) return
        frame(0)
        spare ??= load().catch(() => null)
        await forward(mine, shown, last, rate, frame)
      },
      async seek(i, rate = 0) {
        const mine = ++turn
        if (!rate || !shown) return void await jump(mine, i)
        if (passed(shown, i) && !await backward(mine, shown, rate)) return
        if (time(i) > place(shown)) await forward(mine, shown, i, rate)
      }
    }
  }

  globalThis.players ??= {}
  for (const [name, example] of Object.entries(examples)) globalThis.players[name] = player(name, example)
}

// Three fields that are really written in: the search on a phone, the quick search over a window and the field of a conversation.
// The words come from figures/find/recipes.screen.html and figures/talk/conversation.screen.html. The changes are transitions in fields.css, so a new action takes over from where they are.
{
  const icon = (path, name = '') => `<svg class="f-icon ${name}" viewBox="0 0 24 24"><path d="${path}"/></svg>`
  const glass = icon('M10.5 4a6.5 6.5 0 1 1 0 13a6.5 6.5 0 0 1 0-13M15.3 15.3L20 20'), cross = icon('M6 6L18 18M18 6L6 18')
  const div = (name, inside = '') => `<div class="${name}">${inside}</div>`, line = (name, hint) => div(`f-line ${name}`, `<span class="f-hint">${hint}</span><span class="f-text"></span>`)

  // scene(root, ko) builds the screen and gives { texts, draw(text, step, done), ask, waits }. texts is what the field holds at every step, ask what is sent on the way to the last one, waits says that the last one needs an answer first.
  const field = scene => ({ host, ko, signal, frame }) => {
    const root = document.createElement('div')
    root.className = 'fields'
    host.append(root)
    const { texts, draw, ask, waits } = scene(root, ko), last = texts.length - 1
    let text = '', step = 0, done = true, action

    const moves = () => root.getAnimations({ subtree: true }).filter(one => one instanceof CSSTransition)
    const paint = rate => {
      root.querySelector('.f-text').textContent = text
      root.querySelector('.f-hint').hidden = !!text
      draw(text, step, done)
      for (const move of moves()) if (rate) move.playbackRate = rate; else move.finish()
    }
    const wait = (time, rate, { signal }) => { signal.throwIfAborted(); return lull(time, rate, signal) }
    // A letter at a time. A long text is written faster, so nobody waits for it.
    const write = async (goal, rate, mine) => {
      const out = Math.min(30, 900 / text.length), into = Math.min(90, 3600 / goal.length)
      while (!goal.startsWith(text)) { text = text.slice(0, -1); paint(rate); await wait(out, rate, mine) }
      while (text !== goal) { text = goal.slice(0, text.length + 1); paint(rate); await wait(into, rate, mine) }
    }
    const go = async (to, rate, mine, there = () => {}) => {
      if (rate && !(done && step === to)) {
        step = to; done = false
        if (ask && to === last) { await write(ask, rate, mine); await wait(400, rate, mine) }
        else await write(texts[to], rate, mine)
        if (waits && to === last) await wait(900, rate, mine)
      }
      text = texts[to]; step = to; done = true
      paint(rate); there()
      await Promise.all(moves().map(move => move.finished.catch(() => {})))
      mine.signal.throwIfAborted()
    }
    const act = async (rate, what) => {
      action?.abort()
      const mine = action = new AbortController()
      root.classList.toggle('going', rate > 0)
      try { await what(mine) } catch (error) { if (!mine.signal.aborted) throw error } finally { if (action === mine) root.classList.remove('going') }
    }
    signal.addEventListener('abort', () => { action?.abort(); root.remove() }, { once: true })

    return {
      seek: (i, rate = 0) => act(rate, mine => go(i, rate, mine)),
      play: (rate = 1) => act(rate, async mine => {
        go(0, 0, mine).catch(() => {}); frame(0)
        for (let i = 1; i <= last; i++) { if (i > 1) await wait(1200, rate, mine); await go(i, rate, mine, () => frame(i)) }
      }),
    }
  }

  // Every name has one row for good. It moves when its place changes, and comes and goes where it stands.
  const rows = (box, names, tall) => {
    const all = names.map(name => { const row = document.createElement('div'); row.className = 'f-row'; row.textContent = name; box.append(row); return [name, row] })
    return (shown, top, query = '') => {
      const here = all.filter(([name]) => shown.includes(name)), put = ([name, row]) => row.style.setProperty('--y', top + tall * shown.indexOf(name))
      const fresh = here.filter(([, row]) => !row.matches('.on'))
      fresh.forEach(put)
      if (fresh.length) box.offsetWidth // it has its place before it is seen
      for (const [name, row] of all) row.classList.toggle('on', shown.includes(name))
      here.forEach(put)
      for (const [name, row] of here) {
        const from = name.toLowerCase().indexOf(query), to = from + query.length
        row.classList.toggle('found', !!query)
        row.innerHTML = query ? `${name.slice(0, from)}<mark>${name.slice(from, to)}</mark>${name.slice(to)}` : name
      }
    }
  }
  // Names that begin with the letters come first.
  const find = (names, query) => { const at = name => name.toLowerCase().indexOf(query); return names.filter(name => at(name) >= 0).sort((a, b) => !!at(a) - !!at(b)) }
  // In the order of their names, as in the window
  const recipes = ko => ko
    ? [['감자 샐러드', '40분'], ['당근 케이크', '1시간 40분'], ['레몬 케이크', '1시간 10분'], ['레몬 크림', '25분'], ['마늘빵', '45분'], ['양파 수프', '1시간 15분'], ['크레이프', '50분'], ['크림빵', '2시간 30분'], ['토마토 수프', '35분'], ['호두빵', '3시간']]
    : [['Carrot cake', '1 h 40 min'], ['Clementine jam', '50 min'], ['Currant buns', '2 h 30 min'], ['Flatbread', '45 min'], ['Lemon cake', '1 h 10 min'], ['Lemon curd', '25 min'], ['Onion soup', '1 h 15 min'], ['Potato salad', '40 min'], ['Tomato soup', '35 min'], ['Walnut bread', '3 h']]
  const no = (ko, text) => ko ? `“${text}” 레시피가 없습니다` : `No recipe with “${text}”`
  const on = (root, name, yes) => root.querySelector(name).classList.toggle('on', yes)

  const phone = field((root, ko) => {
    const names = recipes(ko).map(([name]) => name), texts = ko ? ['', '레', '레몬', '레몬그래스'] : ['', 'lem', 'lemo', 'lemongrass']
    const recent = ko ? ['당근 케이크', '레몬 케이크', '양파 수프', '마늘빵'] : ['Carrot cake', 'Lemon cake', 'Onion soup', 'Flatbread']
    root.innerHTML = div('f-phone', div('f-results', div('f-title f-recent', ko ? '최근에 연 항목' : 'Recently opened') + div('f-work', `<i class="f-ring"></i>${ko ? '검색 중' : 'Searching'}`)
      + div('f-none', div('f-title', no(ko, texts[3])) + div('f-add', ko ? `“${texts[3]}” 추가` : `Add “${texts[3]}”`)))
      + div('f-search', glass + line('', ko ? '레시피와 재료' : 'Recipes and ingredients')) + div('f-close', cross) + div('f-keys', ko ? '키보드' : 'Keyboard'))
    const list = rows(root.querySelector('.f-results'), names, 52)
    return { texts, waits: true, draw: (text, step, done) => {
      const answered = done && step === 3, shown = text ? find(names, text) : recent
      list(shown, text ? 20.5 : 66.5, text)
      on(root, '.f-recent', !text); on(root, '.f-none', answered)
      root.querySelector('.f-work').style.setProperty('--y', 20.5 + 52 * shown.length)
      on(root, '.f-work', text.length > texts[1].length && !answered) // no recipe is missing before every source has answered
    } }
  })

  const quick = field((root, ko) => {
    const all = recipes(ko), names = all.map(([name]) => name)
    const recent = ko ? ['레몬 케이크', '당근 케이크', '양파 수프', '레몬 크림', '마늘빵', '크림빵'] : ['Lemon cake', 'Carrot cake', 'Onion soup', 'Lemon curd', 'Flatbread', 'Currant buns']
    const [title, needs, method, how] = ko
      ? ['레몬 케이크', ['밀가루', '설탕', '버터', '달걀', '레몬'], '만드는 법', '오븐을 175°C로 예열합니다. 버터와 설탕을 뽀얗게 될 때까지 저은 다음 달걀을 하나씩 넣습니다.']
      : ['Lemon cake', ['Flour', 'Sugar', 'Butter', 'Eggs', 'Lemons'], 'Method', 'Heat the oven to 175 °C. Beat the butter and the sugar until pale, then add the eggs one at a time.']
    root.innerHTML = div('f-window', div('f-behind', div('f-list', all.map(([name, time]) => `<div${name === title ? ' class="f-now"' : ''}><span>${name}</span><span>${time}</span></div>`).join(''))
      + div('f-open', `<b>${title}</b>${needs.map(name => `<div>${name}</div>`).join('')}<b>${method}</b><p>${how}</p>`)))
      + div('f-quick', div('f-chosen on') + div('f-search', glass + line('', ko ? '레시피 이름' : 'Go to a recipe')) + div('f-title f-recent', ko ? '최근에 연 항목' : 'Recently opened') + div('f-none'))
      + div('f-dash')
    const panel = root.querySelector('.f-quick'), list = rows(panel, names, 36)
    return { texts: ko ? ['', '크림', '크림치즈'] : ['', 'cur', 'curling'], draw: text => {
      const shown = text ? find(names, text) : recent, none = !shown.length
      list(shown, text ? 52 : 84, text)
      on(root, '.f-recent', !text); on(root, '.f-none', none); on(root, '.f-chosen', !none)
      if (none) root.querySelector('.f-none').textContent = no(ko, text)
      else root.querySelector('.f-chosen').style.setProperty('--y', text ? 52 : 120)
      panel.style.setProperty('--tall', !text ? 308 : none ? 94 : 60 + 36 * shown.length) // the field stays, only the lower edge moves
    } }
  })

  const talk = field((root, ko) => {
    const [title, first, answer, second, work, hint, one, five] = ko
      ? ['토요일 저녁 식사', '토요일 저녁에 네 명이 앉을 자리가 있을까요?', '네, 오후 7시와 8시 30분에 있습니다. 둘 다 목요일까지 취소할 수 있습니다.', '아이 둘과 가려면 언제가 더 좋을까요?', '메뉴를 읽는 중', '메시지', '창가 자리도 비어 있나요?', '그러면 7시로 부탁해요. 창가 자리가 비어 있으면 거기로 해 주세요. 막내가 앉을 유아용 의자도 필요하고, 준은 견과류를 못 먹어요. 케이크도 가져가도 될까요?']
      : ['Saturday dinner', 'Is a table for four free on Saturday evening?', 'Yes, at 7:00 and at 8:30. You can cancel both until Thursday.', 'Which is better with two children?', 'Reading the menu', 'Message', 'Is the window table free?', 'Then please ask for the 7:00 table, by the window if it is free. We need a high chair for the little one, and Jun does not eat nuts. Can we also bring a cake?']
    root.innerHTML = div('f-talk', div('f-said', div('f-mine', first) + div('f-answer', answer) + div('f-next', div('f-mine', second) + div('f-work', `<i class="f-ring"></i>${work}`)))
      + div('f-top', icon('M15 5L8 12L15 19') + `<b>${title}</b>`)
      + div('f-write', icon('M12 5V19M5 12H19', 'f-plus') + line('f-lines', hint) + div('f-send', icon('M12 20V4M5 11L12 4L19 11', 'f-arrow') + '<i class="f-stop"></i>')))
    const words = root.querySelector('.f-text'), scene = root.querySelector('.f-talk')
    // The answer comes to a question, so that one is written and sent before it.
    return { texts: ['', one, five, ''], ask: second, draw: (text, step, done) => {
      const sent = done && step === 3, lines = text ? Math.max(1, Math.round(words.offsetHeight / parseFloat(getComputedStyle(words).lineHeight)) || 1) : 1
      scene.style.setProperty('--lines', lines)
      scene.style.setProperty('--y', sent ? -168 : -24 * (lines - 1)) // the conversation makes room for the field
      on(root, '.f-next', sent)
      on(root, '.f-send', !!text || sent)
      root.querySelector('.f-send').classList.toggle('stop', sent)
    } }
  })

  globalThis.players ??= {}
  Object.assign(globalThis.players, { 'search-moments': phone, 'desktop-quick-search': quick, 'conversation-field': talk })
}

/* ---------- system-tab-bar and onboarding-from-icon ---------- */

// The two scenes are drawn in the measures of their pictures, 460 wide, from the words, colors and times of the apps in figures/device/app.
{
  // states[i] says how every part lies at step i: { part: { property: value } }. moves[i] says how it gets there from the step before: { ms, ease, wait }, with values of its own for a part. On the way back the same parts move in the opposite order.
  // rest is the time after the movement before Play goes on. alone is the time of the same movement when it is a step by itself, and late tells the step only when the movement is over.
  const device = ({ host, signal, frame }, html, states, moves) => {
    const scene = Object.assign(document.createElement('div'), { className: 'device', innerHTML: html })
    const parts = Object.fromEntries(Object.keys(states[0]).map(name => [name, scene.querySelector(`.d-${name}`)]))
    const size = new ResizeObserver(() => { scene.style.scale = host.clientWidth / 460 })
    let at = 0, run = 0, moving = []
    const halt = () => { for (const one of moving) one.cancel(); moving = [] }
    const put = i => { at = i; for (const name in parts) Object.assign(parts[name].style, states[i][name]) }
    const look = () => Object.entries(parts).map(([name, part]) => { const now = getComputedStyle(part); return Object.fromEntries(Object.keys(states[0][name]).map(key => [key, now[key]])) })
    const move = (i, rate, alone) => {
      const back = i < at, { rest, late, alone: slow, ...all } = moves[back ? at : i] ?? {}
      const times = Object.keys(parts).map(name => { const own = { ms: 0, wait: 0, ease: 'ease-in-out', ...all, ...all[name] }; return alone && slow ? { ...own, ms: Math.max(own.ms, slow) } : own })
      const whole = Math.max(...times.map(({ ms, wait }) => ms + wait)), from = look() // also in the middle of a movement
      halt(); put(i)
      const to = look()
      moving = Object.values(parts).flatMap((part, n) => {
        const { ms, wait, ease } = times[n]
        if (!ms || JSON.stringify(from[n]) === JSON.stringify(to[n])) return []
        return part.animate([from[n], to[n]], { duration: ms / rate, delay: (back ? whole - wait - ms : wait) / rate, easing: ease, fill: 'backwards' })
      })
      return Promise.allSettled(moving.map(one => one.finished))
    }
    const last = states.length - 1
    host.append(scene); size.observe(host); put(0)
    signal.addEventListener('abort', () => { run++; halt(); size.disconnect() }, { once: true })
    return {
      async seek(i, rate = 0) {
        const mine = ++run
        if (!rate) { halt(); put(i); return }
        do await move(at + Math.sign(i - at), rate, true); while (mine === run && at !== i)
      },
      async play(rate = 1) {
        const mine = ++run
        halt()
        if (!rate) { put(last); frame(last); return }
        put(0); frame(0)
        for (let i = 0; i <= last; i++) {
          const { rest = 0, late } = moves[i]
          if (i) {
            if (!late) frame(i)
            await move(i, rate)
            if (mine !== run) return
            if (late) frame(i)
          }
          if (rest && i) await lull(rest, rate) // the first one has been seen before the press
          if (mine !== run) return
        }
      },
    }
  }

  const svg = (box, inner) => `<svg viewBox="0 0 ${box}" fill="currentColor">${inner}</svg>`
  const head = (ko, good, what = '') => `<div class="d-head ${good ? 'good' : 'bad'}">${svg('14 14', `<circle cx="7" cy="7" r="7"/><path d="${good ? 'M4.4 7.3 6.2 9.2 9.6 4.9' : 'M4.7 4.7 9.3 9.3M9.3 4.7 4.7 9.3'}"/>`)}<b>${good ? ko ? '권장' : 'Prefer' : ko ? '피할 예' : 'Avoid'}</b> ${what}</div>`

  /* ---------- A finger on two tab bars ---------- */

  const icons = [
    svg('24 22', '<path fill-rule="evenodd" d="M3 1h5.2c.8 0 1.3.2 1.9.8l1 1H21a3 3 0 0 1 3 3V18a3 3 0 0 1-3 3H3a3 3 0 0 1-3-3V4a3 3 0 0 1 3-3zM2.6 5.6a.7.7 0 0 0 0 1.4h18.8a.7.7 0 0 0 0-1.4z"/>'),
    svg('24 22', '<circle cx="12" cy="11" r="11"/><path class="d-check" d="M7.4 11.8 10.8 15.6 16.8 7"/>'),
    svg('24 22', '<path d="M4.5 0h15A4.5 4.5 0 0 1 24 4.5v9a4.5 4.5 0 0 1-4.5 4.5h-8l-4 3.7c-.7.6-1.7.2-1.7-.7v-3H4.5A4.5 4.5 0 0 1 0 13.5v-9A4.5 4.5 0 0 1 4.5 0z"/>'),
  ]
  globalThis.players['system-tab-bar'] = stage => {
    const { ko, way } = stage, good = way === 'prefer', wide = good ? 260 : 268, step = good ? 81.5 : 87, middle = 29.25
    const tabs = (ko ? ['파일', '검토', '메시지'] : ['Files', 'Reviews', 'Messages']).map((name, n) => `<i>${icons[n]}${name}</i>`).join('')
    const [file, owner, subject, text, from] = ko
      ? ['독자 인터뷰 요약.pdf', '이네스 두아르테, 12월 16일', '국문본', '고마워요. 이제 표에 있는 이름이 자연스럽게 읽혀요.', '서미나, 12월 21일']
      : ['Reader interview summary.pdf', 'Ines Duarte, Dec 16', 'Korean version', 'Thank you. The names in the table read<br>well now.', 'Mina Seo, Dec 21']
    // tab is where the mark lies: 0 Files, 1 Reviews, 2 Messages. The mark shows the tabs below it once more, larger by `grow`, so it enlarges whatever it passes.
    const state = (tab, finger, touch, screen, { bar = 1, w = good ? 89 : 87, h = 51, grow = 1, fill = 1, rim = 0 } = {}) => {
      const x = wide / 2 + (tab - 1) * step
      return {
        bar: { scale: bar }, mark: { translate: `calc(${x}px - 50%) calc(${middle}px - 50%)`, width: `${w}px`, height: `${h}px` }, copy: { translate: `${-grow * x}px ${-grow * middle}px`, scale: grow },
        fill: { opacity: fill }, rim: { opacity: rim }, finger: { translate: `${finger}px`, opacity: touch }, file: { opacity: 1 - screen }, message: { opacity: screen },
      }
    }
    const lifted = { bar: 1.05, w: 106, h: 67, grow: 1.18, fill: 0, rim: 1 }, follow = 'cubic-bezier(.45, 0, .3, 1)', now = { ms: 0 }
    return device(stage, `${head(ko, good, good ? ko ? 'iOS의 탭 바' : 'the bar of iOS' : ko ? '따라 만든 탭 바' : 'a copy')}
      <div class="d-card">
        <div class="d-row d-file"><div>${file}</div><small>${owner}</small></div>
        <div class="d-row d-message"><div>${subject}</div><div class="d-text">${text}</div><small>${from}</small></div>
        <div class="d-bar ${good ? 'ios' : 'made'}"><div class="d-tabs">${tabs}</div><div class="d-mark"><div class="d-glass"><div class="d-fill"></div><div class="d-tabs d-copy">${tabs}</div></div><div class="d-rim"></div></div></div>
        <div class="d-finger"></div>
      </div>`,
    good
      ? [state(0, 108.7, 0, 0), state(0, 108.7, 1, 0, lifted), state(.5, 149.4, 1, 0, lifted), state(2, 271.3, 1, 0, lifted), state(2, 271.3, 0, 1, { bar: 1.025, w: 96, h: 57.5, grow: 1.06, fill: .5, rim: .6 }), state(2, 271.3, 0, 1)]
      : [state(0, 108.7, 0, 0), state(0, 108.7, 1, 0), state(0, 149.4, 1, 0), state(0, 271.3, 1, 0), state(1, 271.3, 0, .5), state(2, 271.3, 0, 1)],
    [
      { rest: 800 },
      { ms: 300, ease: 'cubic-bezier(.2, .8, .2, 1)', finger: { ms: 150 }, rest: 800 },
      { ms: 600, ease: follow, rest: 800 },
      { ms: 900, ease: follow, rest: 600 },
      // The app of the copy moves its shape and fades its screens in .35 s after the finger is gone. The step stands in the middle of that. iOS changes the screen at once.
      good ? { ms: 120, ease: 'ease-out', file: now, message: now } : { ms: 175, ease: 'ease-in', finger: { ms: 100 } },
      good ? { ms: 350, ease: 'cubic-bezier(.2, .6, .2, 1)', late: true } : { ms: 175, ease: 'ease-out', late: true },
    ])
  }

  /* ---------- From the icon into the app ---------- */

  const book = svg('73.6 63.6', '<path d="M1.6 0H24.5C30 0 34 4.5 34 10V39.6A2.85 2.85 0 0 0 39.7 39.6V10C39.7 4.5 43.7 0 49.2 0H72Q73.6 0 73.6 1.6V51Q73.6 52.6 72 52.6H47C42.5 52.6 39.4 56 39.4 60V61A2.55 2.55 0 0 1 34.3 61V60C34.3 56 31 52.6 26.6 52.6H1.6Q0 52.6 0 51V1.6Q0 0 1.6 0Z"/>')
  const signs = svg('64 11', '<rect y="7" width="3" height="4" rx="1"/><rect x="4.2" y="5" width="3" height="6" rx="1"/><rect x="8.4" y="2.6" width="3" height="8.4" rx="1"/><rect x="12.6" width="3" height="11" rx="1"/><path class="d-waves" d="M22.4 4.2a9.4 9.4 0 0 1 13.2 0M24.8 6.7a6 6 0 0 1 8.4 0"/><path d="m29 11-2-2.1a2.9 2.9 0 0 1 4 0z"/><rect x="42" width="20" height="10.6" rx="3.2"/><path d="M62.8 3.5c1.4.4 1.4 3.2 0 3.6z"/>')
  globalThis.players['onboarding-from-icon'] = stage => {
    const { ko, way } = stage, good = way === 'prefer'
    const books = ko ? [['미들마치', '조지 엘리엇'], ['모비 딕', '허먼 멜빌'], ['월든', '헨리 데이비드 소로'], ['나의 안토니아', '윌라 캐더']] : [['Middlemarch', 'George Eliot'], ['Moby-Dick; or, The Whale', 'Herman Melville'], ['Walden', 'Henry David Thoreau'], ['My Ántonia', 'Willa Cather']]
    const page = good
      ? `<div class="d-title">${ko ? '지금 어떤 책을<br>읽고 있나요?' : 'Which book are<br>you reading?'}</div><div class="d-books">${books.map(([name, author], n) => `<div class="d-book-row"><div>${name}</div><small>${author}</small>${n ? '' : svg('13 14', '<path class="d-chosen" d="M1 8.2 4.8 12.6 12 1.4"/>')}</div>`).join('')}<div class="d-other">${ko ? '다른 책' : 'Another book'}</div></div><div class="d-main">${ko ? '미들마치부터 시작하기' : 'Start with Middlemarch'}</div>`
      : `<div class="d-welcome"><div>${ko ? '환영합니다' : 'Welcome'}</div><small>${ko ? '내 책을 모두 한곳에' : 'All your books in one place'}</small></div><div class="d-main">${ko ? '다음' : 'Next'}</div>`
    const icon = { translate: '181.5px 324px', width: '97px', height: '97px', borderRadius: '27px' }, phone = { translate: '79px 72px', width: '302px', height: '656.5px', borderRadius: '46px' }
    // x and y are the middle of the book in the app.
    const state = (app, [x, y, scale], { symbol = 1, dim = 0, bar = 1, white = 0, logo = 0, shown = 0 } = {}) => ({
      app, book: { translate: `${x}px ${y}px`, scale, opacity: symbol }, dim: { opacity: dim }, status: { opacity: bar }, white: { opacity: white }, logo: { opacity: logo }, page: { opacity: shown, translate: `0px ${good ? 9 * (1 - shown) : 0}px` },
    })
    const pressed = state(icon, [49, 52, .694], { dim: .4, bar: 0 }), center = [151, 324, 1], open = { ms: 450, ease: 'cubic-bezier(.3, .1, .1, 1)' }
    return device(stage, `${head(ko, good)}
      <div class="d-home">${ko ? '독서' : 'Reading'}</div>
      <div class="d-app ${good ? 'own' : 'blank'}"><div class="d-book">${book}</div><div class="d-dim"></div><div class="d-white"></div><div class="d-logo">${book}</div><div class="d-page">${page}</div><div class="d-status"><b>12:40</b><i></i>${signs}</div></div>`,
    good
      ? [pressed, state(phone, center), state(phone, [109.5, 240, .796]), state(phone, [33, 77.5, .408], { shown: 1 })]
      : [pressed, state(phone, center, { symbol: 0, white: 1 }), state(phone, center, { symbol: 0, white: 1, logo: 1 }), state(phone, center, { symbol: 0, white: 1, shown: 1 })],
    good
      ? [
        { rest: 800 },
        { ...open, dim: { ms: 200 }, status: { ms: 200, wait: 250 }, rest: 350 }, // the app waits .35 s before the book leaves
        // One spring of .4 s, cut where the picture was taken. The words come when the book has passed them.
        { ms: 78, ease: 'cubic-bezier(.5, 0, .6, .5)', alone: 300 },
        { ms: 500, ease: 'cubic-bezier(.12, .52, .3, 1)', page: { ms: 450, wait: 222, ease: 'cubic-bezier(.3, .1, .2, 1)' }, late: true },
      ]
      : [
        { rest: 800 },
        { ...open, dim: { ms: 200 }, status: { ms: 200, wait: 250 }, book: { ms: 200 }, white: { ms: 200 }, rest: 800 }, // .8 s of white and 1.6 s of the logo, as in the app
        { ms: 350, rest: 1600 },
        { ms: 350 },
      ])
  }
}

/* ---------- Pictures of one movement ---------- */

// A picture that stops in the middle of a movement plays it instead, again and again, with the way back to the start. There is nothing to press. It moves only in sight, a click holds it, and with reduced motion the picture stays.
{
  const smooth = (a, b, t) => { const x = Math.max(0, Math.min(1, (t - a) / (b - a))); return x * x * (3 - 2 * x) }
  // There and back: from 0 to 1 between a and b, and from 1 to 0 between c and d
  const trip = (t, a, b, c, d) => smooth(a, b, t) - smooth(c, d, t)
  const middle = it => { const box = it.getBoundingClientRect(); return [box.x + box.width / 2, box.y + box.height / 2] }

  // start(doc, win) gives what draws one moment, t ms after the beginning: draw(t, touch). touch(x, y, seen) puts the finger. once(name, at) is true a single time in every round.
  const scroll = (find, way, far) => ({ long: 5200, start: (doc, win) => {
    const it = find(doc), end = Math.min(far, way === 'scrollTop' ? it.scrollHeight - win.innerHeight : it.scrollWidth - it.clientWidth)
    doc.documentElement.style.scrollBehavior = 'auto'
    return t => { it[way] = end * trip(t, 500, 2100, 2900, 4500) }
  } })
  const press = { long: 2600, start: (doc, win) => {
    const heads = [...doc.querySelectorAll('thead th')], rows = [...doc.querySelectorAll('[data-three]')], buttons = rows.map(row => row.querySelector('button'))
    for (const row of rows) { const [first, ...others] = row.querySelectorAll('td'); for (const one of others) one.remove(); first.style.gridColumn = '2' }
    for (const head of heads) head.style.transition = 'color .2s'
    return (t, touch, once) => {
      if (once('down', 800)) for (const it of buttons) { it.dispatchEvent(new win.PointerEvent('pointerdown', { bubbles: true })); it.classList.add('held') }
      if (once('up', 1600)) for (const it of buttons) it.classList.remove('held')
      const now = t < 800 || t > 2100 ? 0 : t < 1600 ? 1 : 2
      heads.forEach((head, n) => { head.style.color = n === now ? 'var(--design-text)' : '' })
      for (const [n, it] of buttons.entries()) touch(...middle(it), trip(t, 550, 750, 1600, 1800), n)
    }
  } }
  const about = { long: 5600, start: doc => {
    const button = doc.querySelector('.head button')
    return (t, touch, once) => { if (once('open', 700) || once('close', 3700)) button.click(); touch(...middle(button), trip(t, 400, 600, 760, 960) + trip(t, 3400, 3600, 3760, 3960)) }
  } }
  const curve = { long: 5400, start: doc => {
    const svg = doc.querySelector('svg'), way = svg.querySelector('.way'), later = svg.querySelectorAll('.speed, .mark'), dot = way.cloneNode(), long = way.getTotalLength()
    const first = way.getPointAtLength(0).x, last = way.getPointAtLength(long).x, free = +svg.querySelector('.hand').getAttribute('x') + +svg.querySelector('.hand').getAttribute('width')
    const upTo = x => { let a = 0, b = long; for (let n = 0; n < 18; n++) { const m = (a + b) / 2; way.getPointAtLength(m).x < x ? a = m : b = m } return b }
    dot.setAttribute('style', 'stroke-width: 11'); svg.append(dot)
    return t => {
      const share = Math.max(0, Math.min(1, (t - 500) / 2400)) - smooth(4200, 5000, t), x = first + (last - first) * share, at = upTo(x), { y } = way.getPointAtLength(at) // the time runs evenly, as on the axis
      way.style.strokeDasharray = `${at} ${long * 2}`; dot.setAttribute('d', `M${x} ${y}h.01`)
      for (const it of later) it.style.opacity = smooth(free, free + 14, x)
    }
  } }
  const swipe = { long: 5000, start: doc => {
    const box = doc.querySelector('.swipe'), row = doc.querySelector('#first'), check = row.querySelector('input'), rest = (() => { box.style.setProperty('--pull', '0px'); return middle(row) })(), sign = doc.querySelector('.finish > svg')
    return (t, touch) => {
      const pull = 168 * trip(t, 800, 1700, 1950, 2450)
      box.style.setProperty('--pull', `${pull}px`); doc.querySelector('.finish').style.visibility = pull > 12 ? '' : 'hidden'; sign.style.opacity = smooth(50, 100, pull)
      check.checked = t > 1950 && t < 4300
      touch(rest[0] - 70 + 168 * smooth(800, 1700, t), rest[1], trip(t, 500, 700, 1950, 2150))
    }
  } }

  const all = {
    'layout-no-cut-avoid': ['arrange/layout-no-cut.screen.html?touch&only=avoid', 420, scroll(doc => doc.scrollingElement, 'scrollTop', 400)],
    'layout-no-cut-prefer': ['arrange/layout-no-cut.screen.html?touch&only=prefer', 420, scroll(doc => doc.scrollingElement, 'scrollTop', 400)],
    'onboarding-doing-prefer': ['start/onboarding-doing.screen.html?touch&only=prefer', 470, swipe],
    'text-in-focus-avoid': ['case-about/text-in-focus.screen.html?touch&only=avoid', 560, about],
    'text-in-focus-prefer': ['case-about/text-in-focus.screen.html?touch&only=prefer', 560, about],
    'press-signs-buttons': ['move/press-signs.screen.html?touch&only=buttons', 262, press],
    'press-signs-card': ['move/press-signs.screen.html?touch&only=card', 215, press],
    'press-signs-bare': ['move/press-signs.screen.html?touch&only=bare', 275, press],
    'press-signs-opacity-avoid': ['move/press-signs.screen.html?touch&only=avoid', 118, press],
    'press-signs-opacity-prefer': ['move/press-signs.screen.html?touch&only=prefer', 118, press],
    'curve-and-spring-avoid': ['move/curve-and-spring.screen.html?touch&only=avoid', 318, curve],
    'curve-and-spring-prefer': ['move/curve-and-spring.screen.html?touch&only=prefer', 318, curve],
    'layout-top-bar-avoid': ['arrange/layout-top-bar.screen.html?touch&only=avoid', 330, scroll(doc => doc.scrollingElement, 'scrollTop', 400)],
    'layout-top-bar-prefer': ['arrange/layout-top-bar.screen.html?touch&only=prefer', 330, scroll(doc => doc.scrollingElement, 'scrollTop', 400)],
    ...Object.fromEntries(['avoid', 'prefer', 'best'].map(way => [`layout-pane-edge-${way}`, [`arrange/layout-pane-edge.screen.html?touch&only=${way}`, 386, scroll(doc => doc.querySelector('.scroll'), 'scrollLeft', 400)]])),
  }

  globalThis.loops = ({ pictures, ko, signal }) => {
    if (matchMedia('(prefers-reduced-motion: reduce)').matches) return
    const turns = new Map(), sight = new IntersectionObserver(seen => { for (const { target, isIntersecting } of seen) turns.get(target)(isIntersecting) }, { rootMargin: '10% 0px' })
    signal.addEventListener('abort', () => sight.disconnect())
    for (const picture of pictures) {
      const image = picture.querySelector('img'), one = all[image.getAttribute('src').match(/([^/]+?)(-dark)?\.png/)?.[1]]
      if (!one) continue
      const [address, tall, { long, start }] = one
      let seen = false, held = false, draw = null, t = 0, was = 0, asked = 0, done = new Set(), box = null
      const touches = []
      const touch = (x, y, shown, n = 0) => { const it = touches[n] ??= box.appendChild(Object.assign(document.createElement('i'), { className: 'touch' })); it.style.transform = `translate(${x}px, ${y}px)`; it.style.opacity = shown }
      const once = (name, at) => t >= at && !done.has(name) && !!done.add(name)
      const tick = now => {
        asked = 0
        if (!seen || held || !draw || signal.aborted) return
        t += Math.min(50, Math.max(0, now - was)); was = now
        if (t >= long) { t -= long; done = new Set() }
        draw(t, touch, once)
        asked = requestAnimationFrame(tick)
      }
      const go = () => { if (!asked) { was = performance.now(); asked = requestAnimationFrame(tick) } }
      const load = () => {
        box = Object.assign(document.createElement('div'), { className: 'loop', ariaHidden: 'true' })
        picture.append(box)
        const fit = new ResizeObserver(() => { const k = image.clientWidth / 460; box.style.transform = `translate(${image.offsetLeft + 40 * k}px, ${image.offsetTop + image.clientHeight - (40 + tall) * k}px) scale(${k})` })
        fit.observe(image); signal.addEventListener('abort', () => { fit.disconnect(); box.remove() })
        box.addEventListener('click', () => { held = !held; go() })
        const page = document.createElement('iframe')
        page.width = 380; page.height = tall; page.tabIndex = -1; page.src = `${ko ? '/ko' : ''}/play/${address}`
        page.addEventListener('load', async () => {
          await page.contentDocument.fonts.ready
          if (signal.aborted) return
          draw = start(page.contentDocument, page.contentWindow); draw(0, touch, () => false); box.classList.add('on'); go()
        }, { once: true })
        box.append(page)
      }
      turns.set(picture, on => { seen = on; if (on && !box) load(); if (on) go() })
      sight.observe(picture)
    }
  }
}
