// Downrange website: the pixel launch scene, template tabs, copy buttons, the menu and the
// clock in the footer. No libraries.
(function () {
  "use strict";
  var reduce = window.matchMedia && window.matchMedia("(prefers-reduced-motion: reduce)").matches;

  // ---------------------------------------------------------------------------------------
  // The launch scene. A small canvas scaled up with crisp pixels: a desert range at dawn, a
  // rocket on its pad that launches every LAUNCH_EVERY seconds, an engine on a test stand, a
  // survey drone, a CanSat coming down under its parachute, a race car lapping the track in
  // front, satellites crossing, and a ground station dish following them. The footer's
  // countdown is to the same launches.

  var LAUNCH_EVERY = 26; // seconds between launches
  var HOTFIRE_EVERY = 34; // seconds between test-stand firings
  var CANSAT_EVERY = 40; // seconds between CanSat drops
  var CAR_EVERY = 11; // seconds for the race car to cross the scene
  var epoch = Date.now() / 1000 - 15; // the first launch comes 11 s after the page opens
  function tMinus() {
    var t = (Date.now() / 1000 - epoch) % LAUNCH_EVERY;
    return LAUNCH_EVERY - t;
  }
  window.downrangeTMinus = tMinus;

  var BAYER = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];
  function hex(c) { return [parseInt(c.slice(1, 3), 16), parseInt(c.slice(3, 5), 16), parseInt(c.slice(5, 7), 16)]; }
  function mix(a, b, k) { return [a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k, a[2] + (b[2] - a[2]) * k]; }

  function rng(seed) {
    var s = seed >>> 0;
    return function () { s = (s * 1664525 + 1013904223) >>> 0; return s / 4294967296; };
  }

  function scene(canvas) {
    var night = canvas.dataset.variant === "night";
    var ctx = canvas.getContext("2d");
    var W = 0, H = 0, img, px;
    // The floor fades into what is below the canvas (data-fade), or stays solid ("none").
    var noFade = canvas.dataset.fade === "none";
    var below = hex(noFade ? "#000000" : canvas.dataset.fade || "#fbfbfd");
    // Dawn: violet sky over a warm horizon. Night: the same site an hour before.
    var pal = night
      ? { top: hex("#0a0822"), mid: hex("#1d1650"), glow: hex("#3a2c86"), mesa: hex("#0e0b2a"), ground: hex("#0a0820"), page: below }
      : { top: hex("#17123f"), mid: hex("#4a2d86"), glow: hex("#f0845c"), mesa: hex("#22195a"), ground: hex("#17123f"), page: below };
    var stars = [], mesas = [], sats = [], smoke = [], HOR = 0, SPOT = {};
    var rand = rng(night ? 7 : 3);

    function size() {
      var cssW = canvas.clientWidth || 800;
      var scale = cssW < 600 ? 3 : 4;
      W = Math.max(60, Math.round(cssW / scale));
      // data-fill: the canvas is the whole background of its section, and data-ground (CSS
      // pixels) is how much of it is ground. Otherwise it is data-rows tall, 72% sky.
      H = canvas.dataset.fill ? Math.max(60, Math.round(canvas.clientHeight / scale)) : parseInt(canvas.dataset.rows || "88", 10);
      HOR = canvas.dataset.ground ? H - Math.round(parseInt(canvas.dataset.ground, 10) / scale) : Math.round(H * 0.72);
      SPOT = canvas.dataset.fill ? { pad: 0.6, stand: 0.36, drone: 0.47, dish: 0.86, cansat: 0.72 } : { pad: 0.26, stand: 0.47, drone: 0.62, dish: 0.78, cansat: 0.9 };
      canvas.width = W;
      canvas.height = H;
      img = ctx.createImageData(W, H);
      px = img.data;
      stars = [];
      for (var i = 0; i < W * H / 420; i++) stars.push([Math.floor(rand() * W), Math.floor(rand() * HOR * 0.75), rand() * 6.28]);
      // Mesas: a ridge line from a few soft bumps, Spaceport America style.
      mesas = [];
      var base = HOR;
      for (var x = 0; x < W; x++) {
        var h = 6 + 5 * Math.sin(x * 0.045 + 1.3) + 3 * Math.sin(x * 0.13) + (Math.abs(((x * 0.021) % 2) - 1) < 0.35 ? 6 : 0);
        mesas.push(Math.round(base - h));
      }
      sats = [
        { y: H * 0.16, speed: 0.022, phase: 0.1, tilt: 0.06 },
        { y: H * 0.30, speed: 0.014, phase: 0.62, tilt: -0.04 },
        { y: H * 0.09, speed: 0.009, phase: 0.35, tilt: 0.02 },
      ];
    }

    function put(x, y, c, a) {
      x = Math.round(x); y = Math.round(y);
      if (x < 0 || y < 0 || x >= W || y >= H) return;
      var i = (y * W + x) * 4;
      a = a === undefined ? 1 : a;
      px[i] = px[i] * (1 - a) + c[0] * a;
      px[i + 1] = px[i + 1] * (1 - a) + c[1] * a;
      px[i + 2] = px[i + 2] * (1 - a) + c[2] * a;
      px[i + 3] = 255;
    }
    function rect(x, y, w, h, c, a) { for (var j = 0; j < h; j++) for (var i = 0; i < w; i++) put(x + i, y + j, c, a); }

    var WHITE = [251, 250, 255], GREEN = hex("#5ee39a"), ORANGE = hex("#ff7a2f"), YELLOW = hex("#ffd56b"), RED = hex("#ff4b3e"), STEEL = hex("#a99fd8"), DARK = hex("#100c30");

    // A plane towing a banner across the top of the sky, as they do over beaches. The banner
    // is an <a> laid over the drawing (data-tow names it), so it can be clicked, focused and
    // read out. Pointing at it or focusing it holds the plane still.
    var tow = canvas.dataset.tow ? document.getElementById(canvas.dataset.tow) : null;
    var TOW_TEXT = "PROUDLY MADE BY AN OLINER", TOW_GAP = 9; // seconds between passes
    // Canvas pixels a second: a phone's narrow sky gets a slower plane, so the banner stays up longer.
    function towSpeed() { return Math.max(8, Math.min(14, W / 26)); }
    // A 5-row pixel font, just the letters the banner needs.
    var GLYPH = {
      P: ["###", "#.#", "###", "#..", "#.."], R: ["###", "#.#", "##.", "#.#", "#.#"],
      O: ["###", "#.#", "#.#", "#.#", "###"], U: ["#.#", "#.#", "#.#", "#.#", "###"],
      D: ["##.", "#.#", "#.#", "#.#", "##."], L: ["#..", "#..", "#..", "#..", "###"],
      Y: ["#.#", "#.#", ".#.", ".#.", ".#."], A: [".#.", "#.#", "###", "#.#", "#.#"],
      M: ["#...#", "##.##", "#.#.#", "#...#", "#...#"], N: ["#..#", "##.#", "#.##", "#..#", "#..#"],
      E: ["###", "#..", "##.", "#..", "###"], B: ["##.", "#.#", "##.", "#.#", "##."],
      I: ["#", "#", "#", "#", "#"], " ": ["..", "..", "..", "..", ".."],
    };
    // The banner, column by column: which letter it belongs to (letters ripple whole, so they
    // stay readable) and its painted pixels, [row, colour], with null for the lettering ink.
    var towCols = [];
    TOW_TEXT.split("").forEach(function (ch, n) {
      var g = GLYPH[ch];
      if (n) towCols.push({ g: n, px: [] });
      for (var gx = 0; gx < g[0].length; gx++) {
        var col = { g: n, px: [] };
        for (var gy = 0; gy < 5; gy++) if (g[gy][gx] === "#") col.px.push([gy + 2, null]);
        towCols.push(col);
      }
    });
    // Then Olin College's oval in pixels: its two blues shading opposite ways across the two
    // halves, cut by the white slash.
    var OLIN_LIGHT = hex("#0675b0"), OLIN_DARK = hex("#07377f");
    var logoG = TOW_TEXT.length;
    towCols.push({ g: logoG, px: [] }, { g: logoG, px: [] });
    for (var lx = 0; lx < 13; lx++) {
      var lcol = { g: logoG, px: [] };
      for (var ly = 0; ly < 7; ly++) {
        var ex = (lx - 6) / 6.6, ey = (ly - 3) / 3.6;
        if (ex * ex + ey * ey > 1) continue;
        if (Math.abs(lx - (6.3 + (3 - ly) * 0.85)) < 0.85) continue; // the slash: the cloth shows through
        var down = ly / 6; // light to dark going down on the left, the other way on the right
        lcol.px.push([ly + 1, mix(OLIN_LIGHT, OLIN_DARK, lx < 6.3 + (3 - ly) * 0.85 ? down : 1 - down)]);
      }
      towCols.push(lcol);
    }
    var BANNER_W = towCols.length + 6, BANNER_H = 9, ROPE = 9, PLANE = 14;
    var TOW_LEN = BANNER_W + ROPE + PLANE; // banner's trailing edge to the propeller
    var flown = 0, towLast = 0, held = false, towBox = null;
    // The first pass starts with the whole banner in view, so it's there when the page opens.
    var towStart = 3 + TOW_LEN;
    function towY() {
      // Halfway between the top of the scene and the headline, where the sky is open.
      var h1 = canvas.parentNode.querySelector("h1");
      var scale = canvas.clientWidth / W;
      var room = h1 ? (h1.getBoundingClientRect().top - canvas.getBoundingClientRect().top) / scale : H * 0.2;
      return Math.max(6, Math.round(room / 2 - BANNER_H / 2));
    }
    if (tow) {
      var hold = function (on) { return function () { held = on; }; };
      tow.addEventListener("mouseenter", hold(true));
      tow.addEventListener("mouseleave", hold(false));
      tow.addEventListener("focus", function () {
        held = true;
        // Bring the banner into view if it's between passes, so the focus ring has something under it.
        var lead = towStart + flown * towSpeed(), cycle = W + TOW_LEN + TOW_GAP * towSpeed();
        var x = ((lead % cycle) + cycle) % cycle;
        if (x < TOW_LEN + 2 || x > W) flown += (towStart - x) / towSpeed();
        draw(performance.now());
      });
      tow.addEventListener("blur", hold(false));
    }
    function drawTow(now, t) {
      if (!reduce && !held && towLast) flown += Math.min(0.25, (now - towLast) / 1000);
      towLast = now;
      var cycle = W + TOW_LEN + TOW_GAP * towSpeed();
      var nose = (((towStart + flown * towSpeed()) % cycle) + cycle) % cycle; // the propeller's x
      var y0 = towY(), mid = y0 + 4;
      var bx = Math.round(nose - TOW_LEN); // banner's trailing edge
      // Banner: cream cloth that ripples more toward its free end, the words in the sky's ink.
      var ink = held ? ORANGE : pal.top;
      for (var c = 0; c < BANNER_W; c++) {
        var col = towCols[Math.min(towCols.length - 1, Math.max(0, c - 3))];
        var free = (BANNER_W - c) / BANNER_W; // 1 at the trailing edge, 0 at the pole
        // Whole letters bob a pixel, more toward the free end, so the words never shear apart.
        var wave = reduce ? 0 : Math.round(Math.sin(col.g * 0.4 - t * 3) * Math.min(1, free * 1.5));
        var x = bx + c, top = y0 + wave;
        rect(x, top, 1, BANNER_H, WHITE);
        if (c >= 3 && c - 3 < towCols.length) col.px.forEach(function (p) { put(x, top + p[0], p[1] || ink); });
      }
      // The pole at the front of the banner, and two lines to the plane's tail.
      var pole = bx + BANNER_W;
      rect(pole, y0 - 1, 1, BANNER_H + 2, STEEL);
      for (var k = 1; k < ROPE; k++) {
        put(pole + k, y0 + Math.round(k * 3.5 / ROPE), STEEL, 0.8);
        put(pole + k, y0 + BANNER_H - 1 - Math.round(k * 3.5 / ROPE), STEEL, 0.8);
      }
      // The plane: tail fin, fuselage, canopy, wing, orange nose, a spinning propeller.
      var px0 = Math.round(nose - PLANE);
      rect(px0, mid - 3, 2, 3, STEEL); // fin
      rect(px0, mid - 1, 12, 2, WHITE); // fuselage
      rect(px0 + 7, mid - 2, 3, 1, hex("#9ad7ff")); // canopy
      rect(px0 + 4, mid + 1, 6, 1, STEEL); // wing
      rect(px0 + 12, mid - 1, 1, 2, ORANGE); // nose
      if (reduce || Math.floor(t * 16) % 2) rect(px0 + 13, mid - 3, 1, 6, WHITE, 0.75); else put(px0 + 13, mid, WHITE);
      if (Math.floor(t * 2) % 2) put(px0 + 4, mid + 1, RED);
      // Where the banner is, in CSS pixels, for the link laid over it.
      if (tow) {
        var sc = canvas.clientWidth / W;
        var box = [Math.round(bx * sc), Math.round((y0 - 1) * sc), Math.round((BANNER_W + ROPE + PLANE) * sc), Math.round((BANNER_H + 2) * sc)];
        if (!towBox || box.join() !== towBox) {
          towBox = box.join();
          tow.style.left = box[0] + "px"; tow.style.top = box[1] + "px";
          tow.style.width = box[2] + "px"; tow.style.height = box[3] + "px";
        }
      }
    }

    function draw(now) {
      var t = now / 1000;
      var horizon = HOR;
      // Sky, dithered between bands so it reads as pixels and not as a smooth gradient.
      for (var y = 0; y < H; y++) {
        var k = y / horizon;
        var c = k < 0.55 ? mix(pal.top, pal.mid, k / 0.55) : mix(pal.mid, pal.glow, Math.min(1, (k - 0.55) / 0.45));
        var c2 = k < 0.55 ? mix(pal.top, pal.mid, Math.min(1, (k + 0.08) / 0.55)) : mix(pal.mid, pal.glow, Math.min(1, (k - 0.47) / 0.45));
        for (var x = 0; x < W; x++) {
          var d = BAYER[(y & 3) * 4 + (x & 3)] / 16;
          var cc = d < ((y * 7) % 8) / 8 ? c : c2;
          var i = (y * W + x) * 4;
          px[i] = cc[0]; px[i + 1] = cc[1]; px[i + 2] = cc[2]; px[i + 3] = 255;
        }
      }
      // Stars, fading toward the glow.
      stars.forEach(function (s) {
        var tw = 0.5 + 0.5 * Math.sin(t * 1.7 + s[2]);
        var fade = 1 - s[1] / (HOR * 0.75);
        if (tw * fade > 0.35) put(s[0], s[1], WHITE, Math.min(1, tw * fade + (night ? 0.3 : 0)));
      });
      // Satellites: a body and two panels, a blinking light.
      var nearest = null;
      sats.forEach(function (s, n) {
        var u = ((t * s.speed + s.phase) % 1.2) - 0.1;
        var x = u * W, y = s.y + (u - 0.5) * W * s.tilt;
        rect(x - 4, y, 3, 1, STEEL); rect(x + 2, y, 3, 1, STEEL);
        rect(x - 1, y - 1, 2, 2, WHITE);
        if (Math.floor(t * 2 + n) % 3 === 0) put(x, y + 1, RED);
        if (u > 0 && u < 1 && (!nearest || Math.abs(x - W * SPOT.dish) < Math.abs(nearest[0] - W * SPOT.dish))) nearest = [x, y];
      });
      // Mesas and the desert floor.
      for (var x2 = 0; x2 < W; x2++) {
        for (var y2 = mesas[x2]; y2 < horizon + 2; y2++) put(x2, y2, pal.mesa);
      }
      for (var y3 = horizon + 2; y3 < H; y3++) {
        var f = (y3 - horizon) / (H - horizon);
        for (var x3 = 0; x3 < W; x3++) {
          var dd = BAYER[(y3 & 3) * 4 + (x3 & 3)] / 16;
          // The floor fades into the page below in an ordered dither, like the sea on a beach.
          var into = noFade ? -1 : Math.max(0, (f - 0.35) / 0.65);
          // Without a fade the floor is lit near the horizon and darkens toward you, with a
          // few stones in it.
          var lit = noFade ? Math.max(0, 0.55 - f) : 0;
          var c3 = dd < into ? pal.page : dd < lit ? pal.mesa : pal.ground;
          if (noFade && ((x3 * 73 + y3 * 151) % 97 === 0)) c3 = mix(pal.mesa, pal.glow, 0.25);
          put(x3, y3, c3);
        }
      }
      // Launch pad and tower.
      var padX = Math.round(W * SPOT.pad), padY = horizon + 1;
      rect(padX - 6, padY, 14, 2, DARK);
      rect(padX - 5, padY - 22, 2, 22, STEEL);
      for (var r = 0; r < 22; r += 4) rect(padX - 5, padY - 22 + r, 4, 1, STEEL);
      // The rocket: on the pad until T-0, then up, pitching downrange.
      var since = LAUNCH_EVERY - tMinus(); // seconds since the last launch
      var flight = since < 14 ? since : -1;
      var rx = padX + 1, ry = padY - 2;
      if (flight >= 0) {
        var a = 7.5; // pixels per s^2
        var up = 0.5 * a * flight * flight;
        ry = padY - 2 - up;
        rx = padX + 1 + 0.012 * up * up / H;
        // Exhaust: a flickering flame, then a trail of smoke left in the air.
        if (ry > -20) {
          for (var p = 0; p < 6; p++) {
            var fy = ry + 2 + p, fx = rx + (Math.random() - 0.5) * (1 + p * 0.5);
            put(fx, fy, p < 2 ? WHITE : p < 4 ? YELLOW : ORANGE, 1 - p * 0.12);
          }
          if (!reduce && Math.random() < 0.9) smoke.push({ x: rx + (Math.random() - 0.5) * 2, y: ry + 7, r: 1, life: 0, vx: (Math.random() - 0.5) * 0.4 });
        }
        if (flight < 2.2) {
          for (var b = 0; b < 3; b++) smoke.push({ x: padX + (Math.random() - 0.5) * 6, y: padY - 1, r: 1.5, life: 0, vx: (Math.random() - 0.5) * 2.2 });
        }
      }
      // Smoke puffs grow, drift and fade.
      smoke = smoke.filter(function (s) { return s.life < 9; });
      smoke.forEach(function (s) {
        s.life += 1 / 20; s.r += 0.05; s.x += s.vx * 0.05 + 0.03; s.y -= 0.01;
        var al = Math.max(0, 0.75 - s.life / 12);
        for (var j = -Math.ceil(s.r); j <= s.r; j++) for (var i2 = -Math.ceil(s.r); i2 <= s.r; i2++) {
          if (i2 * i2 + j * j <= s.r * s.r && BAYER[((Math.round(s.y) + j) & 3) * 4 + ((Math.round(s.x) + i2) & 3)] / 16 < al) put(s.x + i2, s.y + j, WHITE, 0.85);
        }
      });
      if (ry > -12) {
        rect(rx - 1, ry - 10, 3, 10, WHITE);
        put(rx, ry - 11, ORANGE); // nose
        put(rx - 2, ry - 1, DARK); put(rx + 2, ry - 1, DARK); // fins
        put(rx, ry - 6, DARK);
      }
      // Engine test stand: two tanks and a horizontal engine on a concrete block. It fires for
      // seven seconds out of every HOTFIRE_EVERY, flame to the right, then vents a steam cloud.
      var sx = Math.round(W * SPOT.stand), sy = horizon + 1;
      rect(sx - 4, sy - 3, 13, 3, DARK); // the block
      rect(sx - 3, sy - 11, 3, 8, STEEL); rect(sx + 1, sy - 9, 3, 6, STEEL); // tanks
      put(sx - 2, sy - 12, STEEL); put(sx + 2, sy - 10, STEEL);
      rect(sx - 2, sy - 4, 7, 1, STEEL); // feed line
      rect(sx + 5, sy - 6, 3, 3, WHITE); // engine, chamber
      put(sx + 8, sy - 7, STEEL); put(sx + 8, sy - 6, STEEL); put(sx + 8, sy - 5, STEEL); put(sx + 8, sy - 4, STEEL); // bell
      var fire = (t + 9) % HOTFIRE_EVERY;
      if (!reduce && fire < 7) {
        // Ignition, a steady flame with shock diamonds, shutdown. The plume leaves steam behind.
        var len = fire < 0.5 ? fire * 34 : fire > 6.3 ? (7 - fire) * 24 : 17;
        for (var fl = 0; fl < len; fl++) {
          var fc = fl < 2 ? WHITE : fl < 6 ? YELLOW : ORANGE;
          var diamond = fl > 2 && fl % 4 === 1;
          var half = fl < 3 ? 1 : fl < 10 ? 1 + (diamond ? 1 : 0) : (Math.random() < 0.5 ? 1 : 0);
          for (var hh = -half; hh <= half - 1; hh++) put(sx + 9 + fl, sy - 5 + hh + (fl > 10 && Math.random() < 0.3 ? 1 : 0), diamond ? WHITE : fc, 1 - fl / 22);
        }
        if (Math.random() < 0.35) smoke.push({ x: sx + 11 + len, y: sy - 6 + Math.random() * 2, r: 1, life: 3, vx: 1.4 + Math.random() });
      }
      // A survey drone working back and forth over the range, rotors flickering.
      var dx = Math.round(W * SPOT.drone + W * 0.06 * Math.sin(t * 0.23)), dy = Math.round(horizon - 18 + 3 * Math.sin(t * 0.51));
      rect(dx - 3, dy, 7, 1, STEEL); // arms
      rect(dx - 1, dy - 1, 3, 2, WHITE); // body
      put(dx - 3, dy - 1, STEEL); put(dx + 3, dy - 1, STEEL); // rotor posts
      if (Math.floor(t * 14) % 2) { rect(dx - 4, dy - 2, 3, 1, WHITE, 0.9); rect(dx + 2, dy - 2, 3, 1, WHITE, 0.9); }
      else { put(dx - 3, dy - 2, WHITE); put(dx + 3, dy - 2, WHITE); }
      put(dx - 2, dy + 1, STEEL); put(dx + 2, dy + 1, STEEL); // skids
      put(dx, dy + 1, DARK); // camera
      if (Math.floor(t * 2.5) % 2 === 0) { put(dx - 4, dy, RED); put(dx + 4, dy, GREEN); }
      // A CanSat under its orange parachute, drifting down every CANSAT_EVERY seconds.
      var cs = (t + 6) % CANSAT_EVERY;
      if (cs < 24) {
        var cx = Math.round(W * SPOT.cansat + cs * 0.35), cy = Math.round(4 + (horizon - 8) * cs / 24);
        rect(cx - 3, cy - 3, 7, 1, ORANGE); rect(cx - 2, cy - 4, 5, 1, ORANGE); // canopy
        put(cx - 3, cy - 2, STEEL); put(cx + 3, cy - 2, STEEL); put(cx - 2, cy - 1, STEEL); put(cx + 2, cy - 1, STEEL); // lines
        rect(cx - 1, cy, 3, 3, WHITE); put(cx, cy + 1, DARK); // the can
      }
      // A race car lapping the track in front of the range: open wheels, a driver, a rear wing,
      // and dust behind it. Drawn on the ground below the horizon, so it passes in front.
      var ty = horizon + 7;
      if (ty + 3 < H) {
        for (var tx = 0; tx < W; tx++) if ((tx & 3) !== 0) put(tx, ty + 4, mix(pal.mesa, pal.glow, 0.3), 0.6); // the track's edge
        var lap = (t % CAR_EVERY) / CAR_EVERY;
        var cxr = Math.round(lap * (W + 40)) - 20;
        if (!reduce) for (var du = 0; du < 8; du++) put(cxr - 3 - du * 2 - Math.random() * 2, ty + 2 - Math.random() * 2, mix(pal.mesa, pal.glow, 0.4), 0.6 - du * 0.07);
        rect(cxr - 1, ty, 10, 2, RED); // body
        rect(cxr + 9, ty + 1, 2, 1, RED); // nose
        put(cxr + 4, ty - 1, WHITE); // helmet
        rect(cxr - 2, ty - 2, 1, 3, DARK); rect(cxr - 3, ty - 2, 3, 1, DARK); // rear wing
        rect(cxr, ty + 2, 2, 2, DARK); rect(cxr + 7, ty + 2, 2, 2, DARK); // wheels
      }
      // Ground station: a dish on a post, turned toward the nearest satellite.
      var gx = Math.round(W * SPOT.dish), gy = horizon + 1;
      rect(gx, gy - 5, 1, 5, STEEL);
      rect(gx - 3, gy, 7, 1, DARK);
      var ang = nearest ? Math.atan2(gy - 6 - nearest[1], nearest[0] - gx) : Math.PI / 3;
      for (var q = -3; q <= 3; q++) {
        var nx = Math.cos(ang + Math.PI / 2), ny = -Math.sin(ang + Math.PI / 2);
        put(gx + nx * q, gy - 6 + ny * q + Math.abs(q) * 0.0, WHITE);
      }
      put(gx + Math.cos(ang) * 3, gy - 6 - Math.sin(ang) * 3, STEEL);
      // A small building beside the dish.
      rect(gx + 6, gy - 4, 8, 4, DARK);
      put(gx + 8, gy - 3, YELLOW); put(gx + 11, gy - 3, YELLOW);
      if (canvas.dataset.tow) drawTow(now, t);
      ctx.putImageData(img, 0, 0);
    }

    size();
    var last = 0;
    function frame(now) {
      if (now - last > 48) { draw(now); last = now; }
      if (!reduce) requestAnimationFrame(frame);
    }
    if (reduce) {
      epoch = Date.now() / 1000 - LAUNCH_EVERY + 4; // a still frame with the rocket on its pad
      draw(performance.now());
    } else {
      requestAnimationFrame(frame);
    }
    var pending;
    function refit() {
      clearTimeout(pending);
      pending = setTimeout(function () { size(); draw(performance.now()); }, 120);
    }
    window.addEventListener("resize", refit);
    if (canvas.dataset.fill && window.ResizeObserver) new ResizeObserver(refit).observe(canvas);
  }

  document.querySelectorAll("canvas.scene").forEach(scene);

  // ---------------------------------------------------------------------------------------
  // The mission card and the footer strip: UTC, and the scene's rocket read like telemetry.
  // Altitude and velocity are a made-up small rocket: a 4.9 s burn, then coasting.
  function pad(n) { return (n < 10 ? "0" : "") + n; }
  function hms(s) { s = Math.max(0, Math.floor(s)); return pad(Math.floor(s / 3600)) + ":" + pad(Math.floor(s / 60) % 60) + ":" + pad(s % 60); }
  function rocketState(since) {
    if (since >= 14) return { step: "safed, next on the pad", alt: 0, vel: 0 };
    var burn = 4.9, a = 56, alt, vel, step;
    if (since < burn) { alt = 0.5 * a * since * since; vel = a * since; step = since < 0.6 ? "liftoff" : "boost"; }
    else { var c = since - burn, v0 = a * burn; vel = v0 - 13 * c; alt = 0.5 * a * burn * burn + v0 * c - 6.5 * c * c; step = "coast"; }
    return { step: step, alt: alt, vel: vel };
  }
  var el = function (id) { return document.getElementById(id); };
  function tick() {
    var d = new Date();
    var utc = pad(d.getUTCHours()) + ":" + pad(d.getUTCMinutes()) + ":" + pad(d.getUTCSeconds());
    var left = tMinus(), since = LAUNCH_EVERY - left;
    var flying = since < 14;
    var met = flying ? "T+" + hms(since) : "T-" + hms(Math.ceil(left));
    if (el("strip-utc")) { el("strip-utc").textContent = utc; el("strip-next").textContent = "T-" + hms(Math.ceil(left)); }
    if (el("mc-utc")) {
      var r = flying ? rocketState(since) : { step: left < 10 ? "terminal count" : "on the pad", alt: 0, vel: 0 };
      el("mc-utc").textContent = utc;
      el("mc-met").textContent = met;
      el("mc-step").textContent = r.step;
      el("mc-alt").textContent = Math.round(r.alt).toLocaleString("en-US") + " m";
      el("mc-vel").textContent = Math.round(r.vel) + " m/s";
    }
  }
  tick();
  setInterval(tick, 200);

  // The visitor's computer, as far as the browser says: "win", "linux", "mac-arm", "mac-intel",
  // "mac" (a Mac, chip not known), "mobile" (a phone or tablet, which gets the browser version)
  // or null. Safari and Firefox don't say which chip a Mac has; Chrome and Edge do, through
  // userAgentData, which answers later, so `then` may run twice.
  function detect(then) {
    var ua = navigator.userAgent, touchMac = /Macintosh/.test(ua) && navigator.maxTouchPoints > 1;
    if (/iPhone|iPad|iPod|Android/.test(ua) || touchMac) return then("mobile");
    if (/CrOS/.test(ua)) return then("mobile");
    if (/Win/.test(ua)) return then("win");
    if (/Linux/.test(ua)) return then("linux");
    if (!/Mac/.test(ua)) return then(null);
    then("mac");
    var uad = navigator.userAgentData;
    if (uad && uad.getHighEntropyValues) {
      uad.getHighEntropyValues(["architecture"]).then(function (v) {
        if (v.architecture === "arm") then("mac-arm");
        else if (v.architecture === "x86") then("mac-intel");
      }, function () {});
    }
  }

  // The home page button: straight to the file for this computer, when that is clear. A Mac
  // whose chip the browser won't say gets the Apple silicon build, which is what Apple has
  // sold since 2020, and a line under the button for Intel.
  var get = el("get-main");
  if (get) {
    var d = get.dataset, label = get.firstChild, page = get.getAttribute("href");
    var note = document.createElement("span");
    note.className = "which";
    get.parentNode.insertBefore(note, get.nextSibling);
    detect(function (os) {
      // It can be called twice (see detect), so start from the page's own button each time.
      note.textContent = "";
      get.href = page;
      label.textContent = "Download";
      var to = null, name = null;
      if (os === "win") { to = d.win; name = "Windows"; }
      else if (os === "linux") { to = d.linux; name = "Linux"; }
      else if (os === "mac-arm") { to = d.mac; name = "Mac"; }
      else if (os === "mac-intel") {
        to = d.macIntel; name = "Intel Mac";
        if (!to) note.textContent = "The Intel Mac build comes with the next release.";
      }
      else if (os === "mac") {
        to = d.mac; name = "Mac";
        note.innerHTML = 'For Macs with Apple silicon. <a href="' + page + '">Intel Mac?</a>';
      } else if (os === "mobile") {
        get.href = d.web;
        label.textContent = "Open it in your browser";
        note.textContent = "The download is for Windows, macOS and Linux.";
        // The version and the "Try it in your browser" link say nothing more here.
        var small = get.querySelector("small"), again = document.querySelector('.get .alt a[href$="app/"]');
        if (small) small.hidden = true;
        if (again) again.hidden = true;
        return;
      }
      if (to) {
        get.href = to;
        label.textContent = "Download for " + name;
      }
    });
  }

  // The download page: mark the visitor's computer.
  if (document.querySelector(".platform[data-os]")) {
    detect(function (os) {
      var mark = { win: ["windows"], linux: ["linux"], "mac-arm": ["mac-arm"], "mac-intel": ["mac-intel"], mac: [] }[os] || [];
      document.querySelectorAll(".platform[data-os]").forEach(function (p) {
        var mine = mark.indexOf(p.dataset.os) >= 0;
        p.classList.toggle("mine", mine);
        p.querySelectorAll("[data-mine]").forEach(function (m) { m.hidden = !mine; });
      });
    });
  }

  // ---------------------------------------------------------------------------------------
  // Tabs: arrow keys move between them, as the ARIA pattern expects.
  document.querySelectorAll("[role=tablist]").forEach(function (list) {
    var tabs = Array.prototype.slice.call(list.querySelectorAll("[role=tab]"));
    function show(tab) {
      tabs.forEach(function (t) {
        var on = t === tab;
        t.setAttribute("aria-selected", on ? "true" : "false");
        t.tabIndex = on ? 0 : -1;
        var panel = document.getElementById(t.getAttribute("aria-controls"));
        if (panel) panel.hidden = !on;
      });
      liveCheck();
    }
    tabs.forEach(function (t, i) {
      t.addEventListener("click", function () { show(t); });
      t.addEventListener("keydown", function (e) {
        var j = { ArrowDown: i + 1, ArrowRight: i + 1, ArrowUp: i - 1, ArrowLeft: i - 1, Home: 0, End: tabs.length - 1 }[e.key];
        if (j === undefined) return;
        e.preventDefault();
        var next = tabs[(j + tabs.length) % tabs.length];
        show(next);
        next.focus();
      });
    });
  });

  // ---------------------------------------------------------------------------------------
  // Live consoles. A screenshot with data-live can run the real console in its place: the
  // browser version, in a frame, laid out at the screenshot's size and caught up to the
  // interesting part of the run. One runs at a time, and it stops when it scrolls out of
  // view or its tab is hidden, so a page of them doesn't load the computer. On a phone the
  // button opens the console in its own tab instead.
  var running = null;
  function liveStop(fig) {
    var f = fig.querySelector("iframe");
    if (f) f.remove();
    fig.querySelector("img").hidden = false;
    fig.classList.remove("on");
    var b = fig.querySelector(".livebar");
    b.querySelector(".state").textContent = b.dataset.idle;
    b.querySelector(".run").textContent = "Run it here";
    if (running === fig) running = null;
  }
  function liveStart(fig) {
    if (window.innerWidth < 760) { window.open(fig.dataset.full, "_blank", "noopener"); return; }
    if (running && running !== fig) liveStop(running);
    var img = fig.querySelector("img");
    var f = document.createElement("iframe");
    f.src = fig.dataset.live;
    f.title = "The " + (fig.dataset.name || "template") + " console, running in this page";
    f.style.aspectRatio = (img.getAttribute("width") || 1600) + " / " + (img.getAttribute("height") || 942);
    img.hidden = true;
    img.after(f);
    fig.classList.add("on");
    var b = fig.querySelector(".livebar");
    b.querySelector(".state").textContent = "Running in this page. Click a tab or a widget, press Space to hold.";
    b.querySelector(".run").textContent = "Stop";
    running = fig;
  }
  function liveCheck() {
    if (running && (running.closest("[hidden]") || running.offsetParent === null)) liveStop(running);
  }
  var seen = window.IntersectionObserver && new IntersectionObserver(function (entries) {
    entries.forEach(function (e) { if (!e.isIntersecting && e.target === running) liveStop(e.target); });
  });
  document.querySelectorAll("figure.screen[data-live]").forEach(function (fig) {
    var bar = document.createElement("div");
    bar.className = "livebar";
    bar.dataset.idle = "A screenshot. The real console runs here, simulator included: about 3 MB, nothing installed.";
    bar.innerHTML = '<button type="button" class="run">Run it here</button><span class="state"></span><a class="full" target="_blank" rel="noopener">Open full size</a>';
    bar.querySelector(".state").textContent = bar.dataset.idle;
    bar.querySelector(".full").href = fig.dataset.full;
    var img = fig.querySelector("img");
    img.after(bar);
    bar.querySelector(".run").addEventListener("click", function () { running === fig ? liveStop(fig) : liveStart(fig); });
    img.addEventListener("click", function () { liveStart(fig); });
    if (seen) seen.observe(fig);
  });

  // Copy buttons on commands.
  document.querySelectorAll("[data-copy]").forEach(function (b) {
    b.addEventListener("click", function () {
      var text = document.getElementById(b.dataset.copy).innerText.replace(/^\$ /gm, "");
      (navigator.clipboard ? navigator.clipboard.writeText(text) : Promise.reject()).then(
        function () { b.textContent = "copied"; setTimeout(function () { b.textContent = "copy"; }, 1500); },
        function () { b.textContent = "select and copy"; }
      );
    });
  });

  // The star count on the GitHub button. The page is built with the count at the time; this
  // brings it up to date. One request to GitHub's public API per visitor an hour, no cookies.
  // If GitHub doesn't answer (offline, or its limit of 60 an hour per address), the built
  // number stays.
  var stars = document.querySelector(".gh .stars");
  if (stars && window.fetch) {
    var key = "downrange-stars", short = function (n) {
      return n < 1000 ? String(n) : (n / 1000).toFixed(1).replace(/\.0$/, "") + "k";
    };
    var show = function (n) { stars.querySelector(".n").textContent = short(n); stars.hidden = false; };
    var kept = null;
    try { kept = JSON.parse(localStorage.getItem(key) || "null"); } catch (e) {}
    if (kept && Date.now() - kept.t < 3600e3) {
      show(kept.n);
    } else {
      fetch("https://api.github.com/repos/" + stars.dataset.repo, { headers: { Accept: "application/vnd.github+json" } })
        .then(function (r) { return r.ok ? r.json() : Promise.reject(); })
        .then(function (d) {
          if (typeof d.stargazers_count !== "number") return;
          show(d.stargazers_count);
          try { localStorage.setItem(key, JSON.stringify({ n: d.stargazers_count, t: Date.now() })); } catch (e) {}
        })
        .catch(function () {});
    }
  }

  // The menu on narrow screens.  // The menu on narrow screens.
  var menu = document.querySelector(".menu");
  if (menu) {
    menu.addEventListener("click", function () {
      var open = menu.getAttribute("aria-expanded") === "true";
      menu.setAttribute("aria-expanded", open ? "false" : "true");
      document.getElementById("nav").classList.toggle("open", !open);
    });
  }
})();
