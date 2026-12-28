{
const $ = id => document.getElementById(id), still = matchMedia("(prefers-reduced-motion: reduce)").matches;
const clamp = (x, a = 0, b = 1) => Math.min(b, Math.max(a, x)), ease = t => t * t * (3 - 2 * t);
const fit = c => { const d = Math.min(devicePixelRatio || 1, 2), w = c.clientWidth, h = c.clientHeight; c.width = w * d; c.height = h * d; const g = c.getContext("2d"); g.setTransform(d, 0, 0, d, 0, 0); return [g, w, h]; };

// The landscape: 17 servers, 60 restores each.
const land = $("land"); let mx = 0;
const drawLand = () => { const [g, w, h] = fit(land); g.lineWidth = .8;
  for (let r = 0; r < 17; r++) { const z = r / 16, in_ = (1 - z) * w * .13, y0 = h * .42 + z * h * .5; g.beginPath();
    for (let i = 0; i < 60; i++) { const v = (ROUNDS[r * 60 + i][0] - 11.6) / 14.9, x = 6 + in_ + i / 59 * (w - 12 - in_ * 2) + mx * (1 - z) * 10; g[i ? "lineTo" : "moveTo"](x, y0 - v * h * .62); }
    g.lineTo(w - 6 - in_ + mx * (1 - z) * 10, h); g.lineTo(6 + in_, h); g.fillStyle = "#f5f6f3"; g.fill(); g.strokeStyle = `rgba(10,12,11,${.3 + z * .6})`; g.stroke(); } };

// The server leans towards the pointer.
const ship = $("ship");
if (!still) addEventListener("pointermove", e => { if (scrollY > innerHeight) return; mx = e.clientX / innerWidth - .5; const my = e.clientY / innerHeight - .5; ship.style.transform = `translate(${mx * -22}px,${my * -14}px)`; requestAnimationFrame(drawLand); }, { passive: true });

// The film: forty pictures, moved by the scroll.
const film = $("film"), night = $("story"), says = [...document.querySelectorAll(".say div")], pics = []; let N = 40, last = -1, wanted = 0;
const paint = () => { if (still) return; let i = wanted; while (i > 0 && !pics[i]?.naturalWidth) i--; const p = pics[i]; if (!p?.naturalWidth) return; const [g, w, h] = fit(film), s = w < 760 ? h * .62 / p.naturalHeight : Math.max(w / p.naturalWidth, h / p.naturalHeight); const pw = p.naturalWidth * s, ph = p.naturalHeight * s; g.fillStyle = "#050708"; g.fillRect(0, 0, w, h); g.drawImage(p, (w - pw) / 2 + (w < 760 ? 0 : w * .1), (h - ph) / 2 - (w < 760 ? h * .06 : 0), pw, ph); };
const load = () => { for (let i = 0; i < N; i++) { const p = new Image; p.onload = () => { if (i <= wanted) paint(); }; p.src = `assets/f/${String(i).padStart(3, "0")}.webp`; pics.push(p); } };
const near = new IntersectionObserver(e => { if (e[0].isIntersecting) { near.disconnect(); if (!still) load(); } }, { rootMargin: "120% 0px" }); near.observe(night);
// Where the scroll stands, and the second in the log.
const times = [[0, 60], [.2, 100], [.27, 124], [.5, 127], [.86, 166], [1, 166]];
const scroll = () => { if (still) return; const b = night.getBoundingClientRect(), p = clamp(-b.top / (b.height - innerHeight));
  const open = p < .27 ? 0 : p < .52 ? ease((p - .27) / .25) : p < .58 ? 1 : 1 - ease(clamp((p - .58) / .28)); const f = Math.round(open * (N - 1));
  if (f !== last) { last = wanted = f; paint(); }
  let k = 1; while (k < times.length - 1 && p > times[k][0]) k++; const [a, s] = times[k - 1], [c, t] = times[k], sec = Math.round(s + (t - s) * clamp((p - a) / (c - a)));
  $("clock").textContent = `21:0${Math.floor(sec / 60)}:${String(sec % 60).padStart(2, "0")}`; const n = p < .25 ? 0 : p < .5 ? 1 : p < .8 ? 2 : 3; says.forEach((d, i) => { d.classList.toggle("on", i === n); d.inert = i !== n; }); $("bar").style.scale = `${p} 1`;
  if (innerWidth >= 900) for (const s of sheets) { const next = s.nextElementSibling; if (!next) continue; const over = clamp(1 - (next.getBoundingClientRect().top - 88) / innerHeight); s.style.scale = 1 - over * .06; } };
const sheets = document.querySelectorAll(".sheet");
addEventListener("scroll", () => requestAnimationFrame(scroll), { passive: true });

// The wall of 1,020 restores.
const dots = $("dots"), tip = $("tip"), first = tip.innerHTML; let cols, cell, shown = 1020, over = -1;
const drawDots = () => { const w = dots.clientWidth; cols = w > 900 ? 60 : w > 560 ? 40 : 30; cell = w / cols; dots.style.height = Math.ceil(1020 / cols) * cell + "px"; const [g] = fit(dots);
  for (let i = 0; i < 1020; i++) { const x = i % cols * cell, y = Math.floor(i / cols) * cell, v = clamp((ROUNDS[i][0] - 11.6) / 10), age = clamp((shown - i) / 60);
    if (i >= shown) { g.fillStyle = "#dde1dc"; g.fillRect(x + cell * .42, y + cell * .42, cell * .16, cell * .16); continue; }
    const s = cell * (.86 + (i === over ? .14 : 0)) * ease(age || .02); g.fillStyle = i === over ? "#e8401c" : age < 1 ? "#1fe0b0" : `hsl(${128 - v * 10} ${34 + v * 10}% ${66 - v * 48}%)`; g.fillRect(x + (cell - s) / 2, y + (cell - s) / 2, s, s); } };
const point = e => { const b = dots.getBoundingClientRect(), i = Math.floor((e.clientY - b.top) / cell) * cols + Math.floor((e.clientX - b.left) / cell); if (i === over || i < 0 || i > 1019) return; over = i; const [s, p, c, o] = ROUNDS[i]; tip.innerHTML = `<b>Back after ${s} s</b> on ${CPUS[c]}. Paused ${p} s for the backup. ${o.toLocaleString("en")} orders, none missing.`; drawDots(); };
dots.addEventListener("pointermove", point); dots.addEventListener("pointerdown", point); dots.addEventListener("pointerleave", () => { over = -1; tip.innerHTML = first; drawDots(); });
const seen = new IntersectionObserver(e => { if (!e[0].isIntersecting) return; seen.disconnect(); if (still) return; const t0 = performance.now(); const go = t => { shown = Math.round(ease(clamp((t - t0) / 2600)) * 1080); $("count").textContent = Math.min(1020, shown).toLocaleString("en"); drawDots(); if (shown < 1080) requestAnimationFrame(go); }; requestAnimationFrame(go); }, { threshold: .15 });
shown = 1080; seen.observe(dots);
const all = () => { drawLand(); drawDots(); paint(); scroll(); }; addEventListener("resize", all); all();
}
