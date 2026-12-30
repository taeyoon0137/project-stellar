// The guide can replace main without reloading the document.
{
const root = document.documentElement;
const calm = matchMedia("(prefers-reduced-motion: reduce)");
const random = (min, max) => min + Math.random() * (max - min);
let first = root.classList.contains("arriving"), shown, life;

function look() {
  const home = document.querySelector("main.home:has(#mark)");
  if (home === shown) return;
  life?.abort();
  shown = home;
  if (!home) return;
  try { for (const key of ["search", "chapters"]) sessionStorage.removeItem(key); } catch {}
  life = new AbortController();
  skyScene(home, life.signal, first);
}

document.addEventListener("DOMContentLoaded", () => {
  look();
  first = false;
  new MutationObserver(look).observe(document.body, { childList: true });
});

// Opposite tips share a length. All coordinates are relative to the fixed centre.
function outline(node) {
  const original = node.getAttribute("points");
  const points = Array.from(node.points, ({ x, y }) => [x, y]);
  return (core = 1, ...rays) => {
    if (!rays.length) return node.setAttribute("points", original);
    node.setAttribute("points", points.map(([x, y], i) => {
      const length = i % 2 ? core : rays[i / 2 % rays.length];
      return `${x * length},${y * length}`;
    }).join(" "));
  };
}

function ease(t) {
  t = Math.max(0, Math.min(1, t));
  return t * t * (3 - 2 * t);
}

function skyScene(home, signal, arrive) {
  const sky = home.querySelector("#stars");
  const field = sky.querySelector("g");
  const mark = outline(home.querySelector("#mark polygon"));
  const title = home.querySelector("h1");
  const stars = [];
  let width, height, top, span, timer, frame, previous, trail, nextTrail;

  function play(duration, draw) {
    const start = performance.now();
    function step(now) {
      const t = Math.max(0, Math.min(1, (now - start) / duration));
      draw(t);
      if (t < 1) frame = requestAnimationFrame(step);
    }
    step(start);
  }

  function arrange() {
    ({ width, height } = sky.getBoundingClientRect());
    const w = sky.clientWidth;
    top = document.querySelector(".site").offsetHeight + 12;
    span = sky.clientHeight - top - document.querySelector(".foot").offsetHeight - 12;
    field.replaceChildren();
    stars.length = 0;
    if (span < 120 || w < 240) return;

    function star(x, y, size, shape) {
      const node = sky.querySelector("#star-" + shape).cloneNode();
      node.removeAttribute("id");
      node.setAttribute("transform", `translate(${Math.round(x * w)} ${Math.round(top + y * span)}) scale(${size / 200})`);
      field.append(node);
      stars.push(outline(node));
    }
    star(.066, .209, 16, "diagonal");
    star(.831, .068, 12, "plus");
    star(.204, .951, 14, "plus");
    star(.939, .712, 17, "diagonal");
    if (w >= 640 && span >= 300) {
      star(.123, .138, 10, "plus");
      star(.317, .041, 13, "diagonal");
      star(.041, .808, 12, "diagonal");
      star(.853, .903, 11, "plus");
    }
  }

  function open() {
    const delays = stars.map(() => random(.32, .72));
    read(title, 220, 230);
    play(1450, t => {
      const core = ease(t / .43);
      const vertical = ease(t / .32);
      const horizontal = Math.max(core * .24, ease((t - .045) / .36));
      const diagonal = Math.max(core * .24, ease((t - .14) / .4));
      mark(core, vertical, diagonal, horizontal, diagonal);
      stars.forEach((star, i) => {
        const u = (t - delays[i]) / .28;
        star(ease(u), ease(u * 1.4), ease(u));
      });
      if (t === 1) settle();
    });
  }

  function twinkle() {
    const choices = stars.filter(star => star !== previous);
    const star = choices[Math.floor(Math.random() * choices.length)];
    previous = star;
    const strength = random(.26, .48);
    const peak = random(.18, .36);
    const reverse = Math.random() < .5;
    // A quick glint on one axis, followed by a smaller, slower one across it.
    const glint = t => t < peak ? ease(t / peak) : ease((1 - t) / (1 - peak));
    play(random(1000, 1650), t => {
      const a = 1 + strength * glint(t);
      const b = 1 + strength * .45 * glint((t - .15) / .85);
      if (t === 1) star();
      else star(1, reverse ? b : a, reverse ? a : b);
    });
  }

  function shoot() {
    const w = sky.clientWidth;
    const distance = Math.min(w * .29, span * .28, 200);
    const x = w * (Math.random() < .5 ? random(.26, .34) : random(.82, .97));
    const y = top + span * (Math.random() < .5 ? random(.02, .11) : random(.68, .76));
    trail = document.createElementNS(sky.namespaceURI, "path");
    trail.setAttribute("transform", `translate(${x} ${y}) rotate(135)`);
    trail.setAttribute("fill", "white");
    field.append(trail);
    play(random(900, 1250), t => {
      const mid = distance * t;
      const half = distance * .17 * Math.sin(Math.PI * t) ** 2;
      trail.setAttribute("d", `M${mid - half} 0 L${mid + half} -.8 v1.6 Z`);
      if (t === 1) trail.remove();
    });
  }

  function settle() {
    cancelAnimationFrame(frame);
    trail?.remove();
    mark();
    if (title.reading) for (const move of title.getAnimations({ subtree: true })) move.cancel();
    for (const star of stars) star();
  }

  function tick() {
    if (stars.length && performance.now() >= nextTrail) {
      shoot();
      nextTrail = performance.now() + random(13000, 31000);
    } else if (stars.length) twinkle();
    timer = setTimeout(tick, random(2350, 5100));
  }

  function refresh() {
    clearTimeout(timer);
    settle();
    if (document.hidden || home.inert) return;
    if (!calm.matches) {
      if (arrive) open();
      nextTrail = performance.now() + random(4800, 8000);
      timer = setTimeout(tick, random(2200, 3400));
    }
    arrive = false;
  }

  arrange();
  refresh();
  const resize = new ResizeObserver(() => {
    const box = sky.getBoundingClientRect();
    if (box.width === width && box.height === height) return;
    arrange();
    refresh();
  });
  resize.observe(sky);
  const about = new MutationObserver(refresh);
  about.observe(home, { attributes: true, attributeFilter: ["inert"] });
  calm.addEventListener("change", refresh, { signal });
  document.addEventListener("visibilitychange", refresh, { signal });
  signal.addEventListener("abort", () => {
    resize.disconnect();
    about.disconnect();
    clearTimeout(timer);
    settle();
  });
}
}
