// Downrange browser console. No framework, no build step, nothing loaded from anywhere else.
// It draws a layout file with the data the daemon streams, and runs the CSV setup flow.
// It can't send anything to a vehicle: the server has no such path.
//
// It runs in two places. Served by the daemon, it talks to the daemon over HTTP. As a static
// site, engine.js is loaded first and everything happens in this tab: no server, no upload.
'use strict';

const engine = window.downrangeEngine || null;

const $ = (s) => document.querySelector(s);
function el(tag, cls, text) {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
}
const COLORS = ['#4ea1ff', '#f0883e', '#3fb950', '#d2a8ff', '#f778ba', '#e3b341', '#56d4dd', '#ff7b72'];
const KEEP = 20000;     // samples kept per channel in this tab
const STALE_MS = 2000;  // same threshold as the desktop workstation

let info = null;        // /api/session
let chans = [];         // per channel: {info, t: [], v: [], rx}
let byName = new Map();
let active = new Map(); // channel id -> {level, value, since_t_us}
let alarmLog = [];
let events = [];
// Link trouble for the run log, worked out from the health counters while this page watches.
let linkLog = [];
let linkPrev = null, linkPending = {}, linkSince = 0;
const LINK_WATCH = [
  ['crc_errors', 'failed CRC'],
  ['decode_errors', 'could not be decoded (unknown packet id or wrong length)'],
  ['wire_errors', 'rejected for a bad header'],
  ['seq_lost', 'never arrived (sequence gap)'],
  ['dec_dropped', 'dropped: the decoder fell behind'],
  ['rec_dropped', 'missing from the recording: the recorder fell behind'],
];
// The built-in sample is a training run. Its suggested limits come ticked, and these three
// are set so they trip during the burn: the oxidiser tank overshoots while pressurising, the
// chamber thermocouple climbs past warn and then alarm late in the burn, and the valve bus
// draws over its warn line while the valves are open. `persist` and `hysteresis` keep sensor
// noise near a line from flickering the alarm on and off, which is half of what they teach.
const SAMPLE_LIMITS = {
  'PT-OX [psi]': { warn_high: 740, alarm_high: 800, persist: 5, hysteresis: 15 },
  'TC chamber (degC)': { warn_high: 850, alarm_high: 900, persist: 3, hysteresis: 5 },
  'I_bus [A]': { warn_high: 3.0, alarm_high: 3.5, persist: 3, hysteresis: 0.05 },
};
let trainingSample = false;
let widgets = [];
let pageIndex = 0;
let source = null;
let ended = false;      // a replay that has reached the end of its recording
let firstBatch = true;  // the history sent on connecting
let backlogAge = 0;     // how old that history already was, ms
let tickTimer = 0;
let playTimer = 0;
let player = null;      // static site only: {playing, speed, last, slider, label, button}
let pendingNote = null;

async function getSession() {
  if (engine) {
    await engine.ready;
    return engine.call('session');
  }
  return (await fetch('/api/session')).json();
}

async function post(path, body, headers) {
  const r = await fetch(path, { method: 'POST', body, headers: Object.assign({ 'X-Downrange': '1' }, headers || {}) });
  const j = await r.json().catch(() => ({ error: 'the server sent something unreadable' }));
  if (!r.ok) throw new Error(j.error || ('HTTP ' + r.status));
  return j;
}

function fmt(v, decimals) {
  if (v === null || v === undefined || Number.isNaN(v)) return '—';
  if (decimals !== undefined && decimals !== null) return v.toFixed(decimals);
  const a = Math.abs(v);
  if (a === 0) return '0';
  if (Number.isInteger(v) && a < 100000) return String(v);
  if (a >= 100000 || a < 0.001) return v.toExponential(3);
  if (a >= 1000) return v.toFixed(0);
  if (a >= 100) return v.toFixed(1);
  if (a >= 1) return v.toFixed(2);
  return v.toPrecision(3);
}
function fmtTime(us) {
  const s = us / 1e6;
  return 'T+' + s.toFixed(1) + ' s';
}
function stateName(ch, v) {
  if (!ch.info.states || v === null || !Number.isInteger(v)) return null;
  const hit = ch.info.states.find((s) => s[0] === v);
  return hit ? hit[1] : null;
}
function latest(ch) {
  const n = ch.v.length;
  return n ? ch.v[n - 1] : null;
}
// 0 fresh, 1 stale, 2 never had data
function age(ch, now) {
  if (!ch.t.length) return 2;
  if (engine) return 0; // a replay in this tab, under the reader's control: never stale
  return ended || now - ch.rx + ch.old > STALE_MS ? 1 : 0;
}
function level(ch) {
  const a = active.get(ch.info.id);
  return a ? a.level : 0;
}
function staleTag(ch, now) {
  const a = age(ch, now);
  if (a === 2) return 'NO DATA';
  if (a === 1) return ended ? 'ENDED' : 'STALE ' + Math.round((now - ch.rx + ch.old) / 1000) + ' s';
  return '';
}

// ---------- widgets ----------

function frame(w, title) {
  const box = el('div', 'w');
  box.style.gridColumn = 'span ' + w._w;
  box.style.gridRow = 'span ' + w._h;
  if (title) box.append(el('h3', null, title));
  return box;
}
function missing(w, name) {
  const box = frame(w, w.title || name || w.kind);
  box.append(el('div', 'placeholder', name ? 'No channel named ' + name + ' in this mission.' : 'This widget names no channel.'));
  return { el: box, update() {} };
}

function numberWidget(w, withBar) {
  const ch = byName.get(w.channel);
  if (!ch) return missing(w, w.channel);
  const box = frame(w, w.title || ch.info.name);
  const big = el('div', 'big');
  const sub = el('div', 'sub');
  box.append(big, sub);
  let fill = null;
  if (withBar) {
    const track = el('div', 'track');
    fill = el('div');
    track.append(fill);
    box.append(track);
  }
  return {
    el: box,
    update(now) {
      const v = latest(ch);
      const name = stateName(ch, v);
      big.textContent = name || fmt(v, w.decimals);
      if (!name && ch.info.unit) big.append(el('small', null, ch.info.unit));
      const tag = staleTag(ch, now);
      if (tag) big.append(el('span', 'tag', tag));
      const lv = level(ch);
      box.className = 'w' + (lv ? ' lv' + lv : '') + (tag ? ' stale' : '');
      big.className = 'big' + (lv ? ' lv' + lv : '');
      if (w.kind === 'stat' && ch.v.length) {
        let lo = Infinity, hi = -Infinity;
        for (const x of ch.v) if (x !== null) { if (x < lo) lo = x; if (x > hi) hi = x; }
        sub.textContent = lo <= hi ? 'min ' + fmt(lo, w.decimals) + '   max ' + fmt(hi, w.decimals) : '';
      } else if (name) {
        sub.textContent = fmt(v, 0);
      }
      if (fill) {
        const lo = w.min ?? 0, hi = w.max ?? 100;
        const f = v === null ? 0 : Math.max(0, Math.min(1, (v - lo) / (hi - lo || 1)));
        fill.style.width = (f * 100).toFixed(1) + '%';
        sub.textContent = fmt(lo) + ' to ' + fmt(hi) + (ch.info.unit ? ' ' + ch.info.unit : '');
      }
    },
  };
}

function gaugeWidget(w) {
  const ch = byName.get(w.channel);
  if (!ch) return missing(w, w.channel);
  const box = frame(w, w.title || ch.info.name);
  const cv = el('canvas');
  box.append(cv);
  return {
    el: box,
    update(now) {
      const g = fit(cv);
      if (!g) return;
      const { ctx, W, H } = g;
      const lo = w.min ?? 0, hi = w.max ?? 100;
      const v = latest(ch);
      const cx = W / 2, cy = H * 0.6, r = Math.max(10, Math.min(W / 2 - 8, H * 0.5));
      const a0 = Math.PI * 0.85, a1 = Math.PI * 2.15;
      const at = (x) => a0 + (a1 - a0) * Math.max(0, Math.min(1, (x - lo) / (hi - lo || 1)));
      ctx.lineWidth = Math.max(6, r * 0.14);
      ctx.lineCap = 'butt';
      ctx.strokeStyle = '#263041';
      ctx.beginPath(); ctx.arc(cx, cy, r, a0, a1); ctx.stroke();
      const lim = ch.info.limit;
      if (lim) {
        const band = (from, to, color) => { if (from < to) { ctx.strokeStyle = color; ctx.beginPath(); ctx.arc(cx, cy, r, at(from), at(to)); ctx.stroke(); } };
        if (lim.warn_high != null) band(lim.warn_high, lim.alarm_high ?? hi, '#6b5a1e');
        if (lim.alarm_high != null) band(lim.alarm_high, hi, '#6e2623');
        if (lim.warn_low != null) band(lim.alarm_low ?? lo, lim.warn_low, '#6b5a1e');
        if (lim.alarm_low != null) band(lo, lim.alarm_low, '#6e2623');
      }
      const stale = age(ch, now) !== 0;
      const lv = level(ch);
      const color = stale ? '#6e7888' : lv === 2 ? '#f85149' : lv === 1 ? '#e3b341' : '#4ea1ff';
      if (v !== null) {
        ctx.strokeStyle = color;
        ctx.beginPath(); ctx.arc(cx, cy, r, a0, at(v)); ctx.stroke();
      }
      ctx.fillStyle = color;
      ctx.textAlign = 'center';
      ctx.font = '600 ' + Math.round(r * 0.36) + 'px ui-monospace, Menlo, monospace';
      ctx.fillText(fmt(v, w.decimals), cx, cy);
      ctx.fillStyle = '#8a97a8';
      ctx.font = Math.round(Math.max(10, r * 0.16)) + 'px system-ui, sans-serif';
      ctx.fillText((ch.info.unit || '') + (stale ? '  ' + staleTag(ch, now) : ''), cx, cy + r * 0.24);
      ctx.textAlign = 'left'; ctx.fillText(fmt(lo), cx - r, cy + r * 0.72);
      ctx.textAlign = 'right'; ctx.fillText(fmt(hi), cx + r, cy + r * 0.72);
      box.className = 'w' + (lv ? ' lv' + lv : '');
    },
  };
}

function lightWidget(w) {
  const ch = byName.get(w.channel);
  if (!ch) return missing(w, w.channel);
  const box = frame(w, w.title || ch.info.name);
  const lamp = el('div', 'lamp');
  const dot = el('i');
  const label = el('span');
  lamp.append(dot, label);
  box.append(lamp);
  return {
    el: box,
    update(now) {
      const v = latest(ch);
      const lv = level(ch);
      const tag = staleTag(ch, now);
      // With a limit: colour by level. Without: lit when not zero.
      const lit = ch.info.limit ? lv === 0 && v !== null : v !== null && v !== 0;
      lamp.className = 'lamp' + (tag ? '' : lv ? ' l' + lv : lit ? ' lit' : '');
      label.textContent = (stateName(ch, v) || fmt(v, w.decimals)) + (tag ? '  ' + tag : '');
      box.className = 'w' + (tag ? ' stale' : '');
    },
  };
}

function tableWidget(w) {
  const box = frame(w, w.title || 'Channels');
  const wrap = el('div', 'scroll');
  const table = el('table');
  const head = el('tr');
  for (const h of ['channel', 'value', 'unit', '']) head.append(el('th', null, h));
  table.append(head);
  const rows = [];
  for (const name of w.channels || []) {
    const ch = byName.get(name);
    const tr = el('tr');
    const cells = [el('td', null, name), el('td', 'v'), el('td', null, ch ? ch.info.unit : ''), el('td')];
    tr.append(...cells);
    table.append(tr);
    if (ch) rows.push({ ch, tr, cells }); else cells[3].textContent = 'not in mission';
  }
  wrap.append(table);
  box.append(wrap);
  return {
    el: box,
    update(now) {
      for (const r of rows) {
        const v = latest(r.ch);
        const lv = level(r.ch);
        const tag = staleTag(r.ch, now);
        r.cells[1].textContent = stateName(r.ch, v) || fmt(v, w.decimals);
        r.cells[1].className = 'v' + (lv ? ' lv' + lv : '');
        r.cells[3].textContent = tag || (lv === 2 ? 'ALARM' : lv === 1 ? 'WARN' : '');
        r.cells[3].className = lv && !tag ? 'lv' + lv : '';
        r.tr.className = tag ? 'stale' : '';
      }
    },
  };
}

function fit(cv) {
  const r = cv.getBoundingClientRect();
  if (r.width < 4 || r.height < 4) return null;
  const dpr = window.devicePixelRatio || 1;
  const W = Math.round(r.width * dpr), H = Math.round(r.height * dpr);
  if (cv.width !== W || cv.height !== H) { cv.width = W; cv.height = H; }
  const ctx = cv.getContext('2d');
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, r.width, r.height);
  return { ctx, W: r.width, H: r.height };
}
function lowerBound(arr, x) {
  let lo = 0, hi = arr.length;
  while (lo < hi) { const m = (lo + hi) >> 1; if (arr[m] < x) lo = m + 1; else hi = m; }
  return lo;
}
function niceStep(span, target) {
  const raw = span / target;
  const p = Math.pow(10, Math.floor(Math.log10(raw)));
  const f = raw / p;
  return (f < 1.5 ? 1 : f < 3.5 ? 2 : f < 7.5 ? 5 : 10) * p;
}

function plotWidget(w) {
  const series = (w.channels || []).map((n) => byName.get(n)).filter(Boolean);
  const box = frame(w, w.title || (w.channels || []).join(', '));
  if (!series.length) {
    box.append(el('div', 'placeholder', 'None of this plot’s channels are in the mission.'));
    return { el: box, update() {} };
  }
  const cv = el('canvas');
  const legend = el('div', 'legend');
  const lv = series.map((ch, i) => {
    const item = el('span');
    const sw = el('i');
    sw.style.background = COLORS[i % COLORS.length];
    const val = el('span');
    item.append(sw, el('span', 'n', ch.info.name + ' '), val);
    legend.append(item);
    return val;
  });
  box.append(cv, legend);
  const win = (w.window_s || 60) * 1e6;
  return {
    el: box,
    update(now) {
      const g = fit(cv);
      if (!g) return;
      const { ctx, W, H } = g;
      let tmax = -Infinity;
      for (const ch of series) if (ch.t.length) tmax = Math.max(tmax, ch.t[ch.t.length - 1]);
      series.forEach((ch, i) => {
        const v = latest(ch);
        const tag = staleTag(ch, now);
        lv[i].textContent = fmt(v, w.decimals) + (ch.info.unit ? ' ' + ch.info.unit : '') + (tag ? '  ' + tag : '');
        lv[i].className = tag ? 'n' : '';
      });
      ctx.font = '11px ui-monospace, Menlo, monospace';
      if (tmax === -Infinity) {
        ctx.fillStyle = '#8a97a8'; ctx.textAlign = 'center';
        ctx.fillText('no data yet', W / 2, H / 2);
        return;
      }
      // Until the window has filled, show what there is at full width.
      let tmin = Infinity;
      for (const ch of series) if (ch.t.length) tmin = Math.min(tmin, ch.t[0]);
      const t0 = Math.max(tmax - win, Math.min(tmin, tmax - 1e6));
      const span = tmax - t0;
      let lo = Infinity, hi = -Infinity;
      const ranges = series.map((ch) => {
        const a = lowerBound(ch.t, t0);
        for (let k = a; k < ch.v.length; k++) { const x = ch.v[k]; if (x !== null) { if (x < lo) lo = x; if (x > hi) hi = x; } }
        return a;
      });
      if (lo > hi) { lo = 0; hi = 1; }
      if (lo === hi) { lo -= 0.5; hi += 0.5; }
      const pad = (hi - lo) * 0.06; lo -= pad; hi += pad;
      const L = 52, R = 6, T = 4, B = 16;
      const pw = W - L - R, ph = H - T - B;
      if (pw < 20 || ph < 20) return;
      const X = (t) => L + (t - t0) / span * pw;
      const Y = (v) => T + (1 - (v - lo) / (hi - lo)) * ph;
      ctx.strokeStyle = '#222b38'; ctx.fillStyle = '#8a97a8'; ctx.lineWidth = 1;
      const ys = niceStep(hi - lo, Math.max(2, Math.floor(ph / 34)));
      ctx.textAlign = 'right';
      for (let y = Math.ceil(lo / ys) * ys; y <= hi; y += ys) {
        const py = Math.round(Y(y)) + 0.5;
        ctx.beginPath(); ctx.moveTo(L, py); ctx.lineTo(W - R, py); ctx.stroke();
        ctx.fillText((Math.abs(y) < ys * 1e-9 ? 0 : y).toFixed(Math.max(0, Math.min(6, -Math.floor(Math.log10(ys) + 1e-9)))), L - 5, py + 4);
      }
      const xs = niceStep(span / 1e6, Math.max(2, Math.floor(pw / 90))) * 1e6;
      ctx.textAlign = 'center';
      for (let t = Math.ceil(t0 / xs) * xs; t <= tmax; t += xs) {
        const px = Math.round(X(t)) + 0.5;
        ctx.beginPath(); ctx.moveTo(px, T); ctx.lineTo(px, T + ph); ctx.stroke();
        ctx.fillText((t / 1e6).toFixed(xs < 1e6 ? 1 : 0) + ' s', px, H - 3);
      }
      ctx.save();
      ctx.beginPath(); ctx.rect(L, T, pw, ph); ctx.clip();
      // Limit lines of a single-channel plot.
      if (series.length === 1 && series[0].info.limit) {
        const lim = series[0].info.limit;
        for (const [k, c] of [['warn_low', '#e3b341'], ['warn_high', '#e3b341'], ['alarm_low', '#f85149'], ['alarm_high', '#f85149']]) {
          if (lim[k] != null && lim[k] > lo && lim[k] < hi) {
            ctx.strokeStyle = c; ctx.setLineDash([5, 4]);
            ctx.beginPath(); ctx.moveTo(L, Y(lim[k])); ctx.lineTo(W - R, Y(lim[k])); ctx.stroke();
          }
        }
        ctx.setLineDash([]);
      }
      ctx.lineWidth = 1.5; ctx.lineJoin = 'round';
      series.forEach((ch, i) => {
        ctx.strokeStyle = COLORS[i % COLORS.length];
        ctx.beginPath();
        let pen = false;
        // More points than pixels: draw each pixel column's low and high so spikes survive.
        const n = ch.t.length - ranges[i];
        if (n > pw * 3) {
          let col = -1, mn = 0, mx = 0, have = false;
          const flush = () => { if (have) { const x = L + col; if (!pen) { ctx.moveTo(x, Y(mn)); pen = true; } else ctx.lineTo(x, Y(mn)); ctx.lineTo(x, Y(mx)); } };
          for (let k = ranges[i]; k < ch.t.length; k++) {
            const v = ch.v[k];
            if (v === null) { flush(); have = false; pen = false; col = -1; continue; }
            const c = Math.floor(X(ch.t[k]) - L);
            if (c !== col) { flush(); col = c; mn = mx = v; have = true; } else { if (v < mn) mn = v; if (v > mx) mx = v; }
          }
          flush();
        } else {
          for (let k = Math.max(0, ranges[i] - 1); k < ch.t.length; k++) {
            const v = ch.v[k];
            if (v === null) { pen = false; continue; }
            if (!pen) { ctx.moveTo(X(ch.t[k]), Y(v)); pen = true; } else ctx.lineTo(X(ch.t[k]), Y(v));
          }
        }
        ctx.stroke();
      });
      ctx.restore();
    },
  };
}

function alarmsWidget(w) {
  const box = frame(w, w.title || 'Alarms');
  const wrap = el('div', 'scroll');
  box.append(wrap);
  let stamp = '';
  return {
    el: box,
    update() {
      const s = active.size + ':' + alarmLog.length + ':' + events.length;
      if (s === stamp) return;
      stamp = s;
      wrap.textContent = '';
      const hasLimits = chans.some((c) => c.info.limit);
      if (!hasLimits && !events.length) {
        wrap.append(el('div', 'empty', 'No limits are set in this mission, so nothing can alarm. Add `limit = { ... }` to a field in the mission file.'));
        return;
      }
      const table = el('table');
      const names = ['', 'WARN', 'ALARM'];
      for (const [id, a] of active) {
        const ch = chans[id];
        const tr = el('tr');
        tr.append(el('td', 'lv' + a.level, names[a.level]), el('td', null, ch.info.name), el('td', 'v', fmt(a.value) + ' ' + (ch.info.unit || '')), el('td', null, 'since ' + fmtTime(a.since_t_us)));
        table.append(tr);
      }
      for (const e of events.slice(-20).reverse()) {
        const tr = el('tr');
        tr.append(el('td', 'lv1', 'EVENT'), el('td', null, e.detector), el('td', null, e.summary || e.claim), el('td', null, fmtTime(e.t_detect_us)));
        table.append(tr);
      }
      if (!active.size && !events.length) wrap.append(el('div', 'empty', 'Nothing is out of limits.'));
      for (const r of alarmLog.slice(-60).reverse()) {
        const ch = chans[r.channel];
        const tr = el('tr');
        tr.append(el('td', null, fmtTime(r.t_us)), el('td', null, ch ? ch.info.name : '#' + r.channel), el('td', r.to ? 'lv' + r.to : '', (names[r.from] || 'ok') + ' → ' + (names[r.to] || 'ok')), el('td', 'v', fmt(r.value)));
        table.append(tr);
      }
      wrap.append(table);
    },
  };
}

// The run as a terminal shows it: alarm changes, detector events and link trouble, oldest at
// the top, newest at the bottom, following new lines unless you have scrolled up.
function logLines() {
  const names = ['OK', 'WARN', 'ALARM'];
  const out = [];
  for (const r of alarmLog) {
    const ch = chans[r.channel];
    const label = ch ? (ch.info.label || ch.info.name) : '#' + r.channel;
    const unit = ch && ch.info.unit ? ' ' + ch.info.unit : '';
    const value = fmt(r.value, ch ? ch.info.decimals : undefined) + unit;
    let text;
    if (r.to && (r.value === null || r.value === undefined || Number.isNaN(r.value))) text = label + ': no valid reading (an empty cell or not a number)';
    else if (!r.to) text = label + ' back in limits, ' + value;
    else if (r.limit !== null && r.limit !== undefined) text = label + ' ' + value + ', ' + (r.value >= r.limit ? 'above ' : 'below ') + names[r.to].toLowerCase() + ' ' + fmt(r.limit);
    else text = label + ' ' + value;
    out.push({ t_us: r.t_us, tag: names[r.to] || 'OK', text });
  }
  for (const e of events) out.push({ t_us: e.t_detect_us, tag: 'EVENT', text: (e.detector ? e.detector + ': ' : '') + (e.summary || e.claim || '') });
  out.push(...linkLog);
  out.sort((a, b) => a.t_us - b.t_us);
  return out;
}
function logWidget(w) {
  const box = frame(w, w.title || 'Run log');
  const bar = el('div', 'termbar');
  const copy = el('button', 'btn small', 'copy');
  const counts = el('span', 'counts');
  bar.append(counts, copy);
  const term = el('div', 'term');
  box.append(bar, term);
  let stamp = '';
  let lines = [];
  copy.addEventListener('click', () => {
    const text = lines.map((l) => fmtTime(l.t_us) + '\t' + l.tag + '\t' + l.text).join('\n') + '\n';
    navigator.clipboard && navigator.clipboard.writeText(text).catch(() => {});
  });
  return {
    el: box,
    update() {
      const s = alarmLog.length + ':' + events.length + ':' + linkLog.length;
      if (s === stamp) return;
      stamp = s;
      lines = logLines();
      const follow = term.scrollTop + term.clientHeight >= term.scrollHeight - 4;
      term.textContent = '';
      if (!lines.length) term.append(el('div', 'empty', chans.some((c) => c.info.limit) ? 'Nothing yet.' : 'No limits are set in this mission, so only link trouble and events will show here.'));
      for (const l of lines.slice(-500)) {
        const row = el('div', 'tl');
        row.append(el('span', 't', fmtTime(l.t_us)), el('span', 'g ' + l.tag.toLowerCase(), l.tag), el('span', 'm', l.text));
        term.append(row);
      }
      const n = (tag) => lines.filter((l) => l.tag === tag).length;
      counts.textContent = [n('ALARM') && n('ALARM') + ' alarm', n('WARN') && n('WARN') + ' warn', n('LOST') && n('LOST') + ' link'].filter(Boolean).join(', ') || 'nothing out of limits';
      counts.className = 'counts' + (n('ALARM') || n('LOST') ? ' lv2' : n('WARN') ? ' lv1' : '');
      if (follow) term.scrollTop = term.scrollHeight;
    },
  };
}

function textWidget(w) {
  const box = frame(w, w.title);
  box.append(el('div', 'textw', w.text || ''));
  return { el: box, update() {} };
}
function placeholder(w) {
  const box = frame(w, w.title || w.kind);
  box.append(el('div', 'placeholder', 'The “' + w.kind + '” widget needs the desktop workstation (downrange-ui). The browser console doesn’t draw it yet.'));
  return { el: box, update() {} };
}
const KINDS = {
  value: (w) => numberWidget(w, false), stat: (w) => numberWidget(w, false), bar: (w) => numberWidget(w, true),
  gauge: gaugeWidget, light: lightWidget, table: tableWidget, plot: plotWidget, alarms: alarmsWidget, log: logWidget, text: textWidget,
};

// ---------- dashboard ----------

function pages() {
  const l = info.session.layout;
  return (l && Array.isArray(l.page)) ? l.page : [];
}
function renderPage() {
  const main = $('#main');
  main.textContent = '';
  widgets = [];
  const ps = pages();
  if (!ps.length) {
    main.append(el('div', 'placeholder', 'This mission has no pages to show.'));
    return;
  }
  pageIndex = Math.min(pageIndex, ps.length - 1);
  const p = ps[pageIndex];
  const want = p.columns || 4;
  // Narrow windows get fewer columns; spans shrink with them and never drop below one.
  const width = main.clientWidth;
  const cols = width < 640 ? 1 : width < 1100 ? Math.min(want, 6) : want;
  const grid = el('div', 'grid');
  grid.style.gridTemplateColumns = 'repeat(' + cols + ', minmax(0, 1fr))';
  grid.style.gridAutoRows = (p.row_height || 120) + 'px';
  for (const w of p.widget || []) {
    const span = w.span || [1, 1];
    w._w = Math.max(Math.min(cols, cols < want ? 2 : 1), Math.min(cols, Math.ceil(span[0] * cols / want)));
    w._h = Math.max(1, span[1]);
    const make = KINDS[w.kind] || placeholder;
    const made = make(w);
    grid.append(made.el);
    widgets.push(made);
  }
  main.append(grid);
  for (const b of $('#tabs').children) {
    if (b.tagName === 'SELECT') {
      const mine = [...b.options].some((o) => o.value === String(pageIndex));
      b.value = mine ? String(pageIndex) : '';
      b.classList.toggle('on', mine);
    } else {
      b.classList.toggle('on', Number(b.dataset.page) === pageIndex);
    }
  }
  tick();
}
function tick() {
  const now = performance.now();
  for (const w of widgets) w.update(now);
}

function showHealth(h) {
  const bar = $('#health');
  bar.textContent = '';
  const item = (label, value, bad) => {
    const s = el('span', bad ? 'bad' : '');
    s.append(label + ' ', el('b', null, String(value)));
    bar.append(s);
  };
  item('frames', h.rx_frames);
  item('samples', h.samples);
  item('lost', h.seq_lost, h.seq_lost > 0);
  item('bad frames', h.wire_errors + h.crc_errors + h.decode_errors, h.wire_errors + h.crc_errors + h.decode_errors > 0);
  item('dropped', h.dec_dropped + h.rec_dropped, h.dec_dropped + h.rec_dropped > 0);
  if (engine) {
    item('warn', h.alarms_warn, h.alarms_warn > 0);
    item('alarm', h.alarms_alarm, h.alarms_alarm > 0);
    item('file time', fmtTime(h.t_vehicle_us));
    item('where', 'this tab only, nothing uploaded');
    return;
  }
  item('recorder', ['off', 'on', 'FAILED'][h.rec_state] || h.rec_state, h.rec_state === 2);
  if (h.rec_state === 1) item('recorded', h.rec_frames);
  item('warn', h.alarms_warn, h.alarms_warn > 0);
  item('alarm', h.alarms_alarm, h.alarms_alarm > 0);
  item('vehicle time', fmtTime(h.t_vehicle_us));
  item('last frame', h.rx_frames ? h.rx_age_ms + ' ms ago' : 'none yet', h.rx_frames > 0 && h.rx_age_ms > STALE_MS);
}

function onData(msg) {
  const now = performance.now();
  // History can be old already. The daemon says how long ago its last frame came in.
  if (firstBatch && msg.h) backlogAge = msg.h.rx_frames ? msg.h.rx_age_ms : 0;
  for (const [id, ts, vs] of msg.s) {
    const ch = chans[id];
    if (!ch) continue;
    for (let i = 0; i < ts.length; i++) { ch.t.push(ts[i]); ch.v.push(vs[i]); }
    if (ch.t.length > KEEP * 1.25) { ch.t.splice(0, ch.t.length - KEEP); ch.v.splice(0, ch.v.length - KEEP); }
    ch.rx = now;
    ch.old = firstBatch ? backlogAge : 0;
  }
  firstBatch = false;
  if (engine) {
    ended = !!msg.ended;
    $('#link').textContent = ended ? 'end of file' : player && !player.playing ? 'paused' : 'replay, in this tab';
    $('#link').className = 'pill ' + (ended || (player && !player.playing) ? 'off' : 'on');
    if (player) {
      if (ended) player.playing = false;
      player.slider.max = String(msg.end_us);
      player.slider.value = String(msg.clock_us);
      player.label.textContent = (msg.clock_us / 1e6).toFixed(1) + ' / ' + (msg.end_us / 1e6).toFixed(1) + ' s';
      player.button.textContent = player.playing ? 'Pause' : ended ? 'Play again' : 'Play';
    }
  } else if (msg.ended && !ended) {
    ended = true;
    $('#link').textContent = 'replay ended';
    $('#link').className = 'pill off';
  }
  if (msg.al) {
    active = new Map(msg.al.active.map((a) => [a.channel, a]));
    alarmLog.push(...msg.al.changes);
    if (alarmLog.length > 2000) alarmLog.splice(0, alarmLog.length - 1000);
  }
  if (msg.ev) events = msg.ev;
  if (msg.h) { watchLink(msg.h); showHealth(msg.h); }
}

// Rises in the error counters, gathered for two seconds into one line each, and silences.
function watchLink(h) {
  const nowMs = performance.now();
  if (linkPrev) {
    for (const [k] of LINK_WATCH) {
      const d = (h[k] || 0) - (linkPrev[k] || 0);
      if (d > 0) { linkPending[k] = (linkPending[k] || 0) + d; if (!linkSince) linkSince = nowMs; }
    }
    const quiet = h.rx_frames > 0 && h.rx_age_ms >= 2000 && h.rx_age_ms < 1e15;
    if (quiet && !linkPrev._quiet) linkLog.push({ t_us: h.t_vehicle_us, tag: 'LINK', text: 'no frames for ' + Math.round(h.rx_age_ms / 1000) + ' s' });
    if (!quiet && linkPrev._quiet) linkLog.push({ t_us: h.t_vehicle_us, tag: 'LINK', text: 'frames again' });
    h._quiet = quiet;
  }
  if (linkSince && nowMs - linkSince >= 2000) {
    for (const [k, what] of LINK_WATCH) {
      const n = linkPending[k];
      if (n) linkLog.push({ t_us: h.t_vehicle_us, tag: 'LOST', text: n + (n === 1 ? ' frame ' : ' frames ') + what });
    }
    linkPending = {}; linkSince = 0;
  }
  if (linkLog.length > 2000) linkLog.splice(0, linkLog.length - 1000);
  linkPrev = h;
}

function clearData() {
  for (const ch of chans) { ch.t = []; ch.v = []; }
  active = new Map();
  alarmLog = [];
}
// Static site: the engine in this tab plays the file. Jumping replays from the start so limits
// end up as they would have been.
function seek(toUs) {
  clearData();
  onData(engine.call('advance', { to_us: Math.round(toUs) }));
  tick();
}
function connect() {
  if (source) source.close();
  clearInterval(playTimer);
  if (engine) {
    player.last = performance.now();
    playTimer = setInterval(() => {
      const now = performance.now();
      const dt = now - player.last;
      player.last = now;
      if (player.playing) onData(engine.call('advance', { dt_us: Math.round(dt * 1000 * player.speed) }));
    }, 100);
    onData(engine.call('advance', { dt_us: 0 }));
    return;
  }
  const link = $('#link');
  source = new EventSource('/api/stream?gen=' + info.generation);
  source.onopen = () => { if (!ended) { link.textContent = info.session.source; link.className = 'pill on'; } };
  source.onmessage = (e) => onData(JSON.parse(e.data));
  source.addEventListener('reload', () => location.reload());
  source.onerror = () => { link.textContent = 'reconnecting'; link.className = 'pill off'; };
}

function actions() {
  const box = $('#actions');
  box.textContent = '';
  if (engine && info.session) {
    const button = el('button', 'btn', 'Pause');
    const slider = el('input');
    slider.type = 'range'; slider.min = '0'; slider.max = String(info.session.end_us || 0); slider.value = '0'; slider.className = 'seek';
    slider.setAttribute('aria-label', 'position in the file');
    const label = el('span', 'clock', '');
    const speed = el('select', 'btn');
    for (const s of [0.25, 1, 4, 16]) { const o = el('option', null, s + '\u00d7'); o.value = String(s); if (s === 1) o.selected = true; speed.append(o); }
    speed.setAttribute('aria-label', 'playback speed');
    player = { playing: true, speed: 1, last: performance.now(), slider, label, button };
    button.addEventListener('click', () => {
      if (ended) { seek(0); player.playing = true; } else player.playing = !player.playing;
      onData(engine.call('advance', { dt_us: 0 }));
    });
    speed.addEventListener('change', () => { player.speed = parseFloat(speed.value); });
    slider.addEventListener('input', () => seek(parseFloat(slider.value)));
    box.append(button, speed, slider, label);
  }
  if (!info.setup) return;
  const add = (label, fn, primary) => {
    const b = el('button', 'btn' + (primary ? ' primary' : ''), label);
    b.addEventListener('click', fn);
    box.append(b);
  };
  const go = (path) => async () => {
    try { await post(path, ''); } catch (e) { note(e.message); }
  };
  if (!engine && info.session && info.project) {
    if (info.project_has_recording && info.session.source === 'live') add('Replay the imported file', go('/api/project/replay'));
    if (info.project_has_recording && info.session.source === 'replay') add('Replay again', go('/api/project/replay'));
    if (info.session.source === 'replay') add('Go live', go('/api/project/live'));
  }
  if (info.session) add('Import a file', () => { if (source) source.close(); setup(); });
}

function note(text) {
  const n = $('#note');
  n.hidden = !text;
  n.textContent = '';
  if (text) n.append(text);
}
// Static site: the project exists only in this tab, so offer its files to keep.
function downloads(text) {
  const box = el('span', null, text + ' Keep the project: ');
  const files = engine.call('files');
  for (const name of Object.keys(files)) {
    const a = el('a', null, name);
    a.href = URL.createObjectURL(new Blob([files[name]], { type: 'text/plain' }));
    a.download = name;
    box.append(a, ' ');
  }
  return box;
}

function dashboard() {
  const s = info.session;
  $('#mission').textContent = s.mission;
  active = new Map(); alarmLog = []; events = []; ended = false; firstBatch = true; pageIndex = 0;
  linkLog = []; linkPrev = null; linkPending = {}; linkSince = 0;
  chans = s.channels.map((c) => ({ info: c, t: [], v: [], rx: 0, old: 0 }));
  byName = new Map(chans.map((c) => [c.info.name, c]));
  const brand = s.layout && s.layout.brand && s.layout.brand.name;
  if (brand) { $('#brand').textContent = brand; document.title = brand; }
  const tabs = $('#tabs');
  tabs.textContent = '';
  const wanted = decodeURIComponent(location.hash.slice(1));
  // Pages with the same `menu` share one drop-down, where the first of them would be.
  const go = (i) => { pageIndex = i; history.replaceState(null, '', '#' + encodeURIComponent(pages()[i].name || '')); renderPage(); };
  const menus = new Map();
  pages().forEach((p, i) => {
    if (p.name === wanted) pageIndex = i;
    if (p.menu) {
      let sel = menus.get(p.menu);
      if (!sel) {
        sel = el('select', 'tabmenu');
        sel.dataset.menu = p.menu;
        const head = el('option', null, p.menu + ' ▾');
        head.value = '';
        sel.append(head);
        sel.addEventListener('change', () => { if (sel.value !== '') go(Number(sel.value)); });
        menus.set(p.menu, sel);
        tabs.append(sel);
      }
      const o = el('option', null, p.name || 'Page ' + (i + 1));
      o.value = String(i);
      sel.append(o);
      return;
    }
    const b = el('button', null, p.name || 'Page ' + (i + 1));
    b.dataset.page = String(i);
    b.addEventListener('click', () => go(i));
    tabs.append(b);
  });
  let extra = '';
  try { extra = sessionStorage.getItem('downrange.note') || ''; sessionStorage.removeItem('downrange.note'); } catch (_) { /* storage can be off */ }
  const live = s.source === 'live' ? 'Listening on UDP ' + s.udp + '. ' : '';
  note(pendingNote || extra || (s.layout_note.startsWith('layout file') ? '' : live + s.layout_note));
  pendingNote = null;
  actions();
  renderPage();
  connect();
  clearInterval(tickTimer);
  tickTimer = setInterval(tick, 100);
}
let resizeTimer = 0;
window.addEventListener('resize', () => {
  clearTimeout(resizeTimer);
  resizeTimer = setTimeout(() => { if (info && info.session && widgets.length) renderPage(); }, 120);
});

// ---------- setup: CSV -> proposal -> pages -> dashboard ----------

function setup(message) {
  clearInterval(playTimer);
  clearInterval(tickTimer);
  $('#tabs').textContent = '';
  $('#health').textContent = '';
  $('#mission').textContent = 'setup';
  $('#link').textContent = 'no data source'; $('#link').className = 'pill off';
  $('#actions').textContent = '';
  note('');
  widgets = [];
  const main = $('#main');
  main.textContent = '';
  const page = el('div', 'setup');
  page.append(el('h1', null, 'Set up from a file you already have'));
  page.append(el('p', null, 'Choose a CSV log of a past test (one row per sample, one column per channel), or a CSV table that lists your fields (name, type, unit). Downrange proposes a mission file and dashboard pages. You check the guesses before anything is written. The file stays on this computer.'));
  const drop = el('div', 'drop');
  drop.append(el('b', null, 'Drop a .csv file here, or click to choose one'), el('span', null, 'Comma, semicolon or tab. A header row helps: put units in the names, like pressure_psi or Temp [degC].'));
  const input = el('input');
  input.type = 'file'; input.accept = '.csv,.tsv,.txt,text/csv'; input.hidden = true;
  const err = el('div', 'err', message || '');
  page.append(drop, input, err);
  if (info.projects) page.append(el('p', null, 'Projects are written under ' + info.projects + '.'));
  if (engine) {
    const row = el('div', 'row');
    const sample = el('button', 'btn', 'No file to hand? Try a made-up hot-fire log');
    sample.addEventListener('click', async () => {
      try {
        const text = await (await fetch('sample.csv')).text();
        take(new File([text], 'sample-hotfire.csv'), true);
      } catch (e) { err.textContent = 'Could not load the sample: ' + e.message; }
    });
    row.append(sample);
    page.append(row);
    page.append(el('h2', null, 'What this page is'));
    page.append(el('p', null, 'It runs entirely in your browser. The file you choose is read in this tab and is not uploaded anywhere: there is no server behind this page to upload it to. Close the tab and it is gone, so download the project files if you want to keep them.'));
    page.append(el('p', null, 'It does the import, the dashboards, limits and replay with pause and seek. It does not take live data, record, run derived channels, analysis or model checks, or draw maps, 3-D, cameras and diagrams. Those need desktop Downrange, which reads the project files this page gives you.'));
  }
  main.append(page);
  const take = async (file, sample) => {
    if (!file) return;
    trainingSample = !!sample;
    err.textContent = 'Reading ' + file.name + ' …';
    try {
      const text = await file.text();
      const a = engine
        ? engine.call('analyze', { file: file.name, text })
        : await post('/api/import/analyze', text, { 'X-File-Name': encodeURIComponent(file.name), 'Content-Type': 'text/plain' });
      a.file = file.name;
      review(a);
    } catch (e) { err.textContent = 'Could not read that file: ' + e.message; }
  };
  drop.addEventListener('click', () => input.click());
  input.addEventListener('change', () => take(input.files[0]));
  drop.addEventListener('dragover', (e) => { e.preventDefault(); drop.classList.add('over'); });
  drop.addEventListener('dragleave', () => drop.classList.remove('over'));
  drop.addEventListener('drop', (e) => { e.preventDefault(); drop.classList.remove('over'); take(e.dataTransfer.files[0]); });
}

function review(a) {
  const p = a.proposal;
  if (trainingSample && !p._trained) {
    p._trained = true;
    for (const c of p.columns) {
      if (!c.used) continue;
      if (SAMPLE_LIMITS[c.header]) c.suggested_limit = SAMPLE_LIMITS[c.header];
      if (c.suggested_limit && !c.limit) { c.limit = c.suggested_limit; c._ticked = true; }
    }
  }
  const main = $('#main');
  main.textContent = '';
  const page = el('div', 'setup');
  const isLog = p.source === 'data_log';
  page.append(el('h1', null, 'Check what Downrange made of ' + a.file));
  const used = p.columns.filter((c) => c.used).length;
  let summary = isLog
    ? 'A data log: ' + p.rows + ' rows, ' + used + ' usable columns out of ' + p.columns.length + ', about ' + p.rate_hz + ' samples a second. '
    : 'A definition table: ' + used + ' usable fields out of ' + p.columns.length + '. ';
  if (isLog) summary += p.time.index === null ? 'No time column. ' : 'Time is the column “' + a.headers[p.time.index] + '” in ' + p.time.unit + ' (' + p.time.reason + '; confidence ' + p.time.confidence + '). ';
  page.append(el('p', null, summary));
  if (p.notes.length) {
    const ul = el('ul', 'notes');
    for (const n of p.notes) ul.append(el('li', null, n));
    page.append(ul);
  }
  const nameRow = el('div', 'row');
  const nameIn = el('input');
  nameIn.type = 'text'; nameIn.value = p.name;
  nameIn.className = 'btn';
  nameRow.append('Mission name ', nameIn);
  if (isLog) {
    const rateIn = el('input');
    rateIn.type = 'number'; rateIn.value = p.rate_hz; rateIn.min = '0.001'; rateIn.step = 'any'; rateIn.className = 'btn';
    rateIn.addEventListener('change', () => { const v = parseFloat(rateIn.value); if (v > 0) p.rate_hz = v; });
    nameRow.append(' Sample rate (Hz) ', rateIn);
  }
  page.append(nameRow);

  page.append(el('h2', null, isLog ? 'Columns' : 'Fields'));
  page.append(el('p', null, 'Untick anything you don’t want. Fix names and units here, or later in mission.toml. Limits are only suggestions from this one file: tick one to switch it on, and set real values before you rely on it.'));
  if (trainingSample) page.append(el('p', 'trainnote', 'This is the made-up sample, set up as a training run: every suggested limit is already ticked, and three are set so they trip during the burn. PT-OX overshoots its warn line while pressurising, the chamber thermocouple passes warn and then alarm late in the burn, and the valve bus current sits over its warn line while the valves are open. Each also has persist and hysteresis set, so noise near a line doesn’t flicker the alarm. Watch the Alarms page and its run log as it plays. On your own file nothing is ticked until you tick it.'));
  const wrap = el('div', 'scroll');
  const table = el('table', 'cols');
  const head = el('tr');
  for (const h of ['use', 'in the file', 'name', 'unit', 'type', 'looks like', 'sure?', 'why', 'limits']) head.append(el('th', null, h));
  table.append(head);
  for (const c of p.columns) {
    const tr = el('tr');
    const use = el('input'); use.type = 'checkbox'; use.checked = c.used;
    const usable = c.used;
    use.disabled = !usable;
    use.addEventListener('change', () => { c.used = use.checked; refreshTemplates(); });
    const name = el('input'); name.type = 'text'; name.value = c.name; name.disabled = !usable;
    name.addEventListener('change', () => { c.name = name.value; });
    const unit = el('input'); unit.type = 'text'; unit.className = 'u'; unit.value = c.unit; unit.disabled = !usable;
    unit.addEventListener('change', () => { c.unit = unit.value.trim(); });
    const conf = el('span', 'conf ' + c.confidence, c.confidence);
    const lim = el('td');
    if (c.limit && !c._ticked) {
      lim.textContent = 'from the table';
    } else if (c.suggested_limit) {
      const s = c.suggested_limit;
      const box = el('input'); box.type = 'checkbox';
      box.checked = !!c.limit;
      box.addEventListener('change', () => { c.limit = box.checked ? s : null; refreshTemplates(); });
      const lab = el('label');
      const parts = [];
      if (s.alarm_low != null) parts.push('below ' + fmt(s.alarm_low));
      if (s.alarm_high != null) parts.push('above ' + fmt(s.alarm_high));
      let text = ' alarm ' + parts.join(' or ');
      if (trainingSample && SAMPLE_LIMITS[c.header]) {
        const warn = s.warn_high != null ? 'above ' + fmt(s.warn_high) : 'below ' + fmt(s.warn_low);
        text = ' warn ' + warn + ', alarm' + text.slice(6) + '. Training: set to trip';
      }
      lab.append(box, text);
      lim.append(lab);
    }
    const cells = [el('td'), el('td', null, c.header), el('td'), el('td'), el('td', null, usable ? c.ty : ''), el('td', null, usable ? c.role.replace('_', ' ') : 'left out'), el('td'), el('td', 'why', c.reason), lim];
    cells[0].append(use); cells[6].append(conf);
    if (usable) { cells[2].append(name); cells[3].append(unit); }
    tr.append(...cells);
    table.append(tr);
  }
  wrap.append(table);
  page.append(wrap);

  page.append(el('h2', null, 'Pages'));
  page.append(el('p', null, 'Each page is built only from channels that exist. Pick any; you can edit the layout file afterwards.'));
  const cards = el('div', 'cards');
  page.append(cards);
  const chosen = new Set(a.templates.filter((t) => t.default).map((t) => t.id));
  function drawTemplates(list) {
    cards.textContent = '';
    for (const t of list) {
      const card = el('label', 'card' + (t.offered ? '' : ' off') + (chosen.has(t.id) && t.offered ? ' sel' : ''));
      const box = el('input'); box.type = 'checkbox'; box.disabled = !t.offered; box.checked = t.offered && chosen.has(t.id);
      box.addEventListener('change', () => { if (box.checked) chosen.add(t.id); else chosen.delete(t.id); card.classList.toggle('sel', box.checked); });
      const title = el('b');
      title.append(box, ' ' + t.title);
      card.append(title, el('span', null, t.what), el('em', null, t.reason));
      cards.append(card);
    }
  }
  drawTemplates(a.templates);
  // The offers depend on which columns are used. The server made them for the first proposal;
  // after edits they are only greyed out here if every channel they could use is unticked.
  function refreshTemplates() {
    const any = p.columns.some((c) => c.used);
    drawTemplates(a.templates.map((t) => Object.assign({}, t, { offered: t.offered && any })));
  }

  const row = el('div', 'row');
  const go = el('button', 'btn primary', 'Create the project and open the dashboard');
  const back = el('button', 'btn', 'Choose a different file');
  const err = el('div', 'err');
  row.append(go, back);
  page.append(row, err);
  back.addEventListener('click', () => setup());
  go.addEventListener('click', async () => {
    go.disabled = true;
    err.textContent = '';
    p.name = nameIn.value;
    try {
      const body = { proposal: p, pages: [...chosen] };
      const r = engine ? engine.call('apply', body) : await post('/api/import/apply', JSON.stringify(body), { 'Content-Type': 'application/json' });
      const w = r.written;
      if (engine) {
        let text = 'Loaded in this tab (' + w.frames + ' rows). Nothing was uploaded.';
        if (w.rows_without_time) text += ' ' + w.rows_without_time + ' rows had no readable time and were left out.';
        if (w.cells_unreadable) text += ' ' + w.cells_unreadable + ' cells could not be read.';
        pendingNote = downloads(text);
        info = await getSession();
        dashboard();
        return;
      }
      let text = 'Project written to ' + w.dir + '. ';
      if (w.recording) text += 'Replaying your file (' + w.frames + ' frames). ';
      if (w.rows_without_time) text += w.rows_without_time + ' rows had no readable time and were left out. ';
      if (w.cells_unreadable) text += w.cells_unreadable + ' cells could not be read. ';
      text += 'For live data, press Go live, then run: ' + w.feed_command;
      try { sessionStorage.setItem('downrange.note', text); } catch (_) { /* storage can be off */ }
      location.reload();
    } catch (e) {
      err.textContent = e.message;
      go.disabled = false;
    }
  });
  main.append(page);
  main.scrollTop = 0;
}

async function boot() {
  try {
    info = await getSession();
  } catch (e) {
    if (engine) {
      $('#main').append(el('div', 'placeholder', 'This page could not start (' + e.message + '). It needs a browser with WebAssembly.'));
      return;
    }
    $('#main').append(el('div', 'placeholder', 'The daemon is not answering. Is it still running?'));
    setTimeout(() => location.reload(), 2000);
    return;
  }
  if (info.session) dashboard();
  else if (info.setup) setup();
  else {
    $('#main').append(el('div', 'placeholder', 'Nothing to show yet.'));
    setTimeout(() => location.reload(), 2000);
  }
}
boot();
