// Downrange website: the pixel launch scene, template tabs, copy buttons, the menu and the
// clock in the footer. No libraries.
(function () {
  "use strict";
  var reduce = window.matchMedia && window.matchMedia("(prefers-reduced-motion: reduce)").matches;

  // ---------------------------------------------------------------------------------------
  // The launch scene. A small canvas scaled up with crisp pixels: a desert range at dawn, a
  // rocket on its pad that launches every LAUNCH_EVERY seconds, satellites crossing, and a
  // ground station dish following them. The footer's countdown is to the same launches.

  var LAUNCH_EVERY = 26; // seconds between launches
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
    // The floor fades into whatever is below the canvas: data-fade, else the page colour.
    var below = hex(canvas.dataset.fade || "#fbfbfd");
    var pal = night
      ? { top: hex("#0d1440"), mid: hex("#1b2a86"), glow: hex("#3b4fc4"), mesa: hex("#0a1030"), ground: hex("#070b22"), page: below }
      : { top: hex("#2340b8"), mid: hex("#4d68df"), glow: hex("#f4a766"), mesa: hex("#1a2a8a"), ground: hex("#141f6e"), page: below };
    var stars = [], mesas = [], sats = [], smoke = [];
    var rand = rng(night ? 7 : 3);

    function size() {
      var cssW = canvas.clientWidth || 800;
      var scale = cssW < 600 ? 3 : 4;
      W = Math.max(60, Math.round(cssW / scale));
      H = parseInt(canvas.dataset.rows || "88", 10);
      canvas.width = W;
      canvas.height = H;
      img = ctx.createImageData(W, H);
      px = img.data;
      stars = [];
      for (var i = 0; i < W / 3; i++) stars.push([Math.floor(rand() * W), Math.floor(rand() * H * 0.55), rand() * 6.28]);
      // Mesas: a ridge line from a few soft bumps, Spaceport America style.
      mesas = [];
      var base = H * 0.72;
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

    var WHITE = [250, 251, 255], ORANGE = hex("#ff8a3d"), YELLOW = hex("#ffd56b"), RED = hex("#ff4b3e"), STEEL = hex("#9aa6d8"), DARK = hex("#0f1650");

    function draw(now) {
      var t = now / 1000;
      var horizon = Math.round(H * 0.72);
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
        var fade = 1 - s[1] / (H * 0.55);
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
        if (u > 0 && u < 1 && (!nearest || Math.abs(x - W * 0.78) < Math.abs(nearest[0] - W * 0.78))) nearest = [x, y];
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
          var into = Math.max(0, (f - 0.35) / 0.65);
          put(x3, y3, dd < into ? pal.page : pal.ground);
        }
      }
      // Launch pad and tower.
      var padX = Math.round(W * 0.26), padY = horizon + 1;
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
      // Ground station: a dish on a post, turned toward the nearest satellite.
      var gx = Math.round(W * 0.78), gy = horizon + 1;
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
    window.addEventListener("resize", function () {
      clearTimeout(pending);
      pending = setTimeout(function () { size(); draw(performance.now()); }, 120);
    });
  }

  document.querySelectorAll("canvas.scene").forEach(scene);

  // ---------------------------------------------------------------------------------------
  // The footer status bar: UTC, and the countdown to the scene's next launch.
  var clock = document.getElementById("statusclock");
  function pad(n) { return (n < 10 ? "0" : "") + n; }
  function tick() {
    if (!clock) return;
    var d = new Date();
    var left = Math.ceil(tMinus());
    var since = LAUNCH_EVERY - tMinus();
    var count = since < 6 ? "T+00:00:" + pad(Math.floor(since)) : "T-00:00:" + pad(left);
    clock.textContent = "UTC " + pad(d.getUTCHours()) + ":" + pad(d.getUTCMinutes()) + ":" + pad(d.getUTCSeconds()) + "  ·  " + count;
  }
  tick();
  setInterval(tick, 250);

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

  // The menu on narrow screens.
  var menu = document.querySelector(".menu");
  if (menu) {
    menu.addEventListener("click", function () {
      var open = menu.getAttribute("aria-expanded") === "true";
      menu.setAttribute("aria-expanded", open ? "false" : "true");
      document.getElementById("nav").classList.toggle("open", !open);
    });
  }
})();
