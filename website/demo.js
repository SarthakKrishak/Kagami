// Counts visits and downloads, without cookies (Vercel Web Analytics). The app itself never does this.
window.va ||= (...what) => (window.vaq ||= []).push(what);
document.querySelectorAll('a[download]').forEach((a) => a.addEventListener('click', () => window.va('pageview', { path: '/download' })));

// The clickable demo: two phones that always show the same thing.
{
  const $ = (s, root = document) => root.querySelector(s);
  const $$ = (s, root = document) => [...root.querySelectorAll(s)];

  // ---- Pictures ----

  const scene = (sky, sun, hill, sea, x = 60) => `<svg viewBox="0 0 120 90" preserveAspectRatio="xMidYMid slice" aria-hidden="true">
    <path fill="${sky}" d="M0 0h120v90H0z"/><circle cx="${x}" cy="38" r="17" fill="${sun}"/>
    <path fill="${hill}" d="M0 54 26 36l16 10 22-22 26 24 12-7 18 13v8H0z"/><path fill="${sea}" d="M0 58h120v32H0z"/>
    <path fill="${sun}" d="M${x - 16} 62h32v3h-32zM${x - 11} 69h22v2.600h-22zM${x - 6} 76h12v2.200h-12z"/></svg>`;
  const lake = scene('#bfeadd', '#ff4b2b', '#12666a', '#5fb9ac', 78);
  const photos = [
    ['Harbour', scene('#ffd9cf', '#fff', '#b52a11', '#ff7a5f', 40)],
    ['Night walk', scene('#06282b', '#f6fcf7', '#12666a', '#0b3d40', 84)],
    ['Dunes', scene('#fff1ea', '#ffb347', '#d9803c', '#ffd89c', 34)],
    ['Early train', scene('#8fd6c8', '#fff', '#0b3d40', '#12666a', 60)],
    ['Island', scene('#ff7a5f', '#fff1ea', '#8f1d0b', '#c22f14', 72)],
    ['Winter', scene('#e6f1f0', '#ff4b2b', '#9fb9b7', '#c9dedb', 50)],
  ];
  const wall = `<svg viewBox="0 0 270 580" preserveAspectRatio="xMidYMid slice" aria-hidden="true"><path fill="#ff4b2b" d="M0 0h270v400H0z"/><circle cx="135" cy="330" r="86" fill="#fff1ea"/>
    <path fill="#c22f14" d="M0 400v-40l44-26 40 20 60-66 14 8 16-10 54 60 42-14v68z"/><path fill="#8f1d0b" d="M0 400v-14c60-14 90 4 140-2s90-12 130-2v18z"/>
    <path fill="#e23a1b" d="M0 400h270v180H0z"/><path fill="#c22f14" opacity=".6" d="M0 400v28l44 18 40-14 60 46 30-2 54-42 42 10v-44z"/>
    <g fill="#fff1ea" opacity=".85"><rect x="56" y="410" width="158" height="8" rx="4"/><rect x="72" y="428" width="126" height="7" rx="3.500"/><rect x="92" y="445" width="86" height="6" rx="3"/><rect x="112" y="461" width="46" height="5" rx="2.500"/></g></svg>`;
  const icon = {
    messages: '<svg viewBox="0 0 24 24"><path d="M5 4h14a3 3 0 0 1 3 3v8a3 3 0 0 1-3 3h-7l-5 4v-4H5a3 3 0 0 1-3-3V7a3 3 0 0 1 3-3z"/></svg>',
    photos: '<svg viewBox="0 0 24 24"><path d="M4 4h16a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2zm4 3.500a2 2 0 1 0 0 4 2 2 0 0 0 0-4zM4.500 18h15l-5-7-3.500 4.500L9 13z" fill-rule="evenodd"/></svg>',
    music: '<svg viewBox="0 0 24 24"><path d="M8 5.500 20 3v13.500a3.300 3.300 0 1 1-2.500-3.200V8.200l-7 1.500v8.800A3.300 3.300 0 1 1 8 15.300z"/></svg>',
    sketch: '<svg viewBox="0 0 24 24"><path d="m15.500 3.500 5 5L8.500 20.500 2.500 21.500l1-6zM14 7.500 6 15.500l2.500 2.500 8-8z" fill-rule="evenodd"/></svg>',
  };
  const receiver = '<svg viewBox="0 0 24 24" class="solid"><path d="M6.600 10.800a15 15 0 0 0 6.600 6.600l2.200-2.200a1 1 0 0 1 1-.25 11.400 11.400 0 0 0 3.600.6 1 1 0 0 1 1 1V20a1 1 0 0 1-1 1A17 17 0 0 1 3 4a1 1 0 0 1 1-1h3.500a1 1 0 0 1 1 1 11.400 11.400 0 0 0 .6 3.600 1 1 0 0 1-.25 1z"/></svg>';
  const names = { messages: 'Messages', photos: 'Photos', music: 'Music', sketch: 'Sketch' };
  const pens = ['#ff4b2b', '#12666a', '#ffb347', '#06282b'];

  // ---- Both screens ----

  const app = (name) => `<button type="button" data-do="${name}"><span class="ic${name === 'messages' ? ' badge' : ''}">${icon[name]}</span>${names[name]}</button>`;
  const html = `
    <div class="wall">${wall}</div>
    <div class="view v-home on" data-name="home">
      <div class="big-time"></div><div class="day"></div>
      <button type="button" class="notif" data-do="messages"><span class="ic">${icon.messages}</span><b>Maya</b><span>Are you still coming tonight?</span></button>
      <div class="dock">${Object.keys(names).map(app).join('')}</div>
    </div>
    <div class="view app" data-name="messages"><h4>Maya</h4>
      <div class="log"><p>Hey! How was the trip?</p><p class="me">So good. Sending photos later</p><p>Are you still coming tonight?</p></div>
      <div class="write"><input type="text" maxlength="120" placeholder="Type a reply" aria-label="Reply to Maya" autocomplete="off" enterkeyhint="send"><button type="button" data-do="send" aria-label="Send"><svg viewBox="0 0 24 24"><path d="M3 20.500 22 12 3 3.500 3 10l12 2-12 2z"/></svg></button></div>
    </div>
    <div class="view app" data-name="photos"><h4>Photos</h4><div class="grid"></div></div>
    <div class="view v-photo" data-name="photo"><div class="photo" data-do="back"></div><p></p></div>
    <div class="view v-music" data-name="music"><div class="cover">${scene('#d3f1e6', '#ff4b2b', '#12666a', '#8fd6c8', 60)}</div><h4>Mirror Lake</h4><span>Kagami demo tune</span>
      <div class="track"><i></i></div>
      <button type="button" class="playb" data-do="play" aria-label="Play or pause"><svg class="go" viewBox="0 0 24 24"><path d="M7 4v16l14-8z"/></svg><svg class="stop" viewBox="0 0 24 24"><path d="M5 4h5v16H5zM14 4h5v16h-5z"/></svg></button>
    </div>
    <div class="view app v-sketch" data-name="sketch"><div class="head"><h4>Sketch</h4><button type="button" data-do="clear">Clear</button></div>
      <canvas width="476" height="780"></canvas>
      <div class="pens">${pens.map((c, i) => `<button type="button" data-do="pen" data-arg="${i}" style="--c:${c}" class="${i ? '' : 'on'}" aria-label="Pen colour ${i + 1}"></button>`).join('')}</div>
    </div>
    <div class="view v-recents" data-name="recents"></div>
    <div class="view v-call" data-name="call"><div class="face">M</div><h4>Maya</h4><span class="how"></span>
      <div class="calls"><button type="button" class="red" data-do="hangup" aria-label="Hang up">${receiver}</button><button type="button" class="green" data-do="pickup" aria-label="Answer on the phone">${receiver}</button></div>
    </div>
    <div class="status"><span class="t"></span><i></i><svg viewBox="0 0 19 11" aria-hidden="true"><rect x=".7" y=".7" width="15" height="9.600" rx="2.500" fill="none" stroke="currentColor" stroke-width="1.400"/><rect x="2.500" y="2.500" width="9.500" height="6" rx="1" fill="currentColor"/><rect x="17" y="3.500" width="2" height="4" rx="1" fill="currentColor"/></svg></div>
    <button type="button" class="pill" data-do="home" aria-label="Go to the home screen"></button>
    <div class="volume"><i></i></div><div class="dot"></div>
    <button type="button" class="sleep" data-do="wake"></button>`;

  const demo = $('#demo'), win = $('#win'), real = $('#real'), bar = $('.bar'), menu = $('#menu'), lakeFile = $('#lake'), shotFile = $('#shot');
  const live = $('[data-live]'), desk = $('.scr', real), screens = [live, desk];
  const each = (fn) => screens.forEach(fn);
  each((s) => { s.innerHTML = html; });
  $$('button,input', desk).forEach((b) => { b.tabIndex = -1; }); // the window has the same controls for keyboard users
  // The list of files is Kagami's own: it covers the picture in the window, and the real phone doesn't change.
  live.insertAdjacentHTML('beforeend', '<div class="files" hidden><h4>Files on your phone</h4><div class="rows"></div><button type="button" class="save" data-do="save">Save to this PC</button><button type="button" data-do="nofiles">Close</button></div>');
  const files = $('.files', live), toast = $('#toast');
  $('.sleep', live).textContent = 'Screen off. Click to wake it';
  $('.sleep', desk).textContent = '';

  const state = { view: 'home', opened: [], playing: false, audio: true, vol: 6, at: 0, pen: 0, dark: false, replies: 0, turned: false, full: false, notices: true, call: '', since: 0, muted: false };
  const upright = () => ['sketch', 'call'].includes(state.view); // these stay upright, as some real apps do
  const wide = () => state.turned && !upright();
  const size = () => (wide() ? [580, 270] : [270, 580]);
  const lightViews = ['messages', 'photos', 'sketch'];

  function go(view) {
    if (view !== 'recents' && names[view]) state.opened = [view, ...state.opened.filter((v) => v !== view)];
    if (view === 'recents') {
      const cards = state.opened.map((v) => `<button type="button" data-do="${v}"><span class="ic">${icon[v]}</span>${names[v]}</button>`).join('');
      each((s) => { $('.v-recents', s).innerHTML = cards || '<p>No recent apps yet</p>'; });
      $$('.v-recents button', desk).forEach((b) => { b.tabIndex = -1; });
    }
    if (view === 'messages') each((s) => { $('.badge', s)?.classList.remove('badge'); $('.notif', s)?.remove(); });
    const was = wide();
    state.view = view;
    if (wide() !== was) fit();
    each((s) => {
      $$('.view', s).forEach((v) => v.classList.toggle('on', v.dataset.name === view));
      s.classList.toggle('dark-ink', lightViews.includes(view));
      const log = $('.log', s);
      log.scrollTop = log.scrollHeight;
    });
  }

  function grid() {
    each((s) => { $('.grid', s).innerHTML = photos.map(([name, art, fresh], i) => `<button type="button" data-do="photo" data-arg="${i}" class="${fresh ? 'new' : ''}" aria-label="${name}">${art}</button>`).join(''); });
    $$('.grid button', desk).forEach((b) => { b.tabIndex = -1; });
  }
  grid();
  $$('[data-art]').forEach((e) => { e.innerHTML = photos[e.dataset.art][1]; });

  // ---- Messages ----

  function bubble(text, mine) {
    each((s) => {
      const log = $('.log', s), p = document.createElement('p');
      p.textContent = text;
      p.className = mine ? 'me new' : 'new';
      log.append(p);
      log.scrollTop = log.scrollHeight;
    });
  }
  const answers = ['Perfect, see you at 8!', 'Haha, typing on a real keyboard already?', 'Bring the photos too', 'Deal!'];
  function send() {
    const text = $('input', live).value.trim();
    if (!text) { $('input', live).focus({ preventScroll: true }); return; }
    each((s) => { $('input', s).value = ''; });
    bubble(text, true);
    done('reply');
    const answer = answers[state.replies++ % answers.length];
    setTimeout(() => bubble(answer, false), 1100);
  }

  // ---- Music: a short plucked loop, made in the browser ----

  const tune = [293.66, 0, 440, 392, 0, 311.13, 293.66, 0, 392, 440, 523.25, 0, 587.33, 523.25, 440, 0];
  let audio, out, ticker, beat = 0;
  function pluck(freq) {
    for (const [ratio, level, length] of [[1, 0.5, 1.3], [2, 0.14, 0.7]]) {
      const osc = audio.createOscillator(), amp = audio.createGain(), t = audio.currentTime;
      osc.type = 'triangle';
      osc.frequency.value = freq * ratio;
      amp.gain.setValueAtTime(0.0001, t);
      amp.gain.exponentialRampToValueAtTime(level, t + 0.012);
      amp.gain.exponentialRampToValueAtTime(0.0001, t + length);
      osc.connect(amp).connect(out);
      osc.start(t);
      osc.stop(t + length);
    }
  }
  const loudness = () => { if (out) out.gain.value = state.audio ? (state.vol / 10) ** 2 * 0.5 : 0; };
  function play(on) {
    state.playing = on;
    each((s) => s.classList.toggle('playing', on));
    clearInterval(ticker);
    if (!on) return;
    const Audio = window.AudioContext || window.webkitAudioContext;
    if (Audio && !audio) {
      audio = new Audio();
      out = audio.createGain();
      out.connect(audio.destination);
    }
    audio?.resume();
    loudness();
    ticker = setInterval(() => {
      const freq = tune[beat++ % tune.length];
      if (audio && freq) pluck(freq);
      state.at = (state.at + 0.006) % 1;
      each((s) => $('.track', s).style.setProperty('--at', state.at));
    }, 300);
    done('play');
  }
  document.addEventListener('visibilitychange', () => { if (document.hidden && state.playing) play(false); });

  let volTimer;
  function volume(step) {
    state.vol = Math.max(0, Math.min(10, state.vol + step));
    loudness();
    each((s) => { const v = $('.volume', s); v.style.setProperty('--vol', state.vol / 10); v.classList.add('on'); });
    clearTimeout(volTimer);
    volTimer = setTimeout(() => each((s) => $('.volume', s).classList.remove('on')), 1200);
  }

  // ---- Calls: '' none, 'ring', 'here' with the PC's microphone, or 'phone'. The demo itself never listens. ----

  let ringing, before = 'home';
  function call(now) {
    if (now === state.call) return;
    if (!state.call) { before = state.view; play(false); go('call'); }
    if (now === 'ring') ringing = setTimeout(() => call(''), 30000);
    else clearTimeout(ringing);
    if (now === 'here' || now === 'phone') { if (state.call === 'ring') state.since = Date.now(); done('call'); }
    state.call = now;
    state.muted = false;
    if (now === 'here') tell('On the PC', "You're talking through the PC. Mute, hand the call to the phone, or hang up.");
    if (now === 'phone') tell('On the phone', 'The call is on the phone. Click “Talk here” to move it to the PC.');
    if (!now && state.view === 'call') go(before);
    callWords();
  }
  function callWords() {
    const { call: now, muted } = state, s = Math.floor((Date.now() - state.since) / 1000), time = `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`;
    bar.dataset.call = now;
    $('.bar-main').hidden = !!now;
    $('.bar-call').hidden = !now;
    real.classList.toggle('ringing', now === 'ring');
    $('.who small').innerHTML = { ring: 'Incoming call', phone: 'On the phone', here: `${muted ? 'Muted' : 'Talking here'}<span> · ${time}</span>` }[now] || '';
    $('[data-win=mute]').setAttribute('aria-pressed', muted);
    each((p) => { $('.how', p).textContent = now === 'ring' ? 'Incoming call' : time; $('.calls', p).classList.toggle('answered', now !== 'ring'); });
  }
  setInterval(() => { if (state.call && state.call !== 'ring') callWords(); }, 500);

  // ---- Notifications on the PC ----

  let toastTimer;
  function notice() {
    if (!state.notices) return say('Notifications are switched off');
    bubble('Can you bring the lake photo?', false);
    toast.hidden = false;
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => { toast.hidden = true; }, 7000);
    done('notice');
  }
  toast.addEventListener('click', () => {
    toast.hidden = true;
    clearTimeout(toastTimer);
    if (win.classList.contains('closed')) show(true);
    go('messages');
  });

  // ---- Getting files from the phone ----

  const chosen = new Set();
  const fileName = (i) => photos[i][0].toLowerCase().replace(/ /g, '-').replace(/(\.jpg)?$/, '.jpg');
  function listFiles() {
    $('.rows', files).innerHTML = photos.map(([, art], i) => `<button type="button" data-do="pick" data-arg="${i}" aria-pressed="${chosen.has(i)}"><span>${art}</span><b>${fileName(i)}</b><small>${(2.1 + i * 0.3).toFixed(1)} MB</small><i></i></button>`).join('');
    $('.save', files).disabled = !chosen.size;
  }
  function showFiles(on) {
    chosen.clear();
    files.hidden = !on;
    if (!on) return;
    listFiles();
    win.focus({ preventScroll: true }); // so that Esc closes it
  }
  function saveFiles() {
    const first = Math.min(...chosen);
    $('.thumb', shotFile).innerHTML = photos[first][1];
    $('.name', shotFile).textContent = chosen.size > 1 ? `${chosen.size} files` : fileName(first);
    shotFile.className = 'file new';
    shotFile.hidden = false;
    say(`Saved ${chosen.size > 1 ? `${chosen.size} files` : fileName(first)} in Downloads`);
    showFiles(false);
    done('get');
  }

  // ---- Sketch ----

  const inks = screens.map((s) => $('canvas', s).getContext('2d'));
  let last = null;
  function draw(point) { // 0..1 across the canvas
    for (const g of inks) {
      const { width: w, height: h } = g.canvas, from = last || point;
      g.strokeStyle = pens[state.pen];
      g.lineWidth = 11;
      g.lineCap = 'round';
      g.beginPath();
      g.moveTo(from[0] * w, from[1] * h);
      g.lineTo(point[0] * w, point[1] * h + 0.01);
      g.stroke();
    }
    last = point;
  }

  // ---- The window's own buttons ----

  let sayTimer;
  function say(text) { // the app shows short messages in its title bar, too
    $('.bar-note').textContent = text;
    bar.classList.add('say');
    clearTimeout(sayTimer);
    sayTimer = setTimeout(() => bar.classList.remove('say'), state.full ? 2600 : 1900);
  }
  function openMenu(on) {
    menu.hidden = !on;
    $('[data-win=menu]').setAttribute('aria-expanded', on);
  }
  function rotate() {
    if (upright()) return say('This app stays upright');
    state.turned = !state.turned;
    fit();
    done('turn');
  }
  function full(on) {
    if (state.full === on) return;
    if (on) { // keeps the page behind as it is
      const r = demo.getBoundingClientRect();
      Object.assign(demo.style, { width: `${r.width}px`, minHeight: `${r.height}px` });
    }
    state.full = on;
    win.classList.toggle('full', on);
    win.classList.remove('peek');
    document.documentElement.classList.toggle('fullon', on);
    $('[data-win=full]').setAttribute('aria-label', on ? 'Leave full screen' : 'Full screen');
    $('#fullname').textContent = on ? 'Window' : 'Full screen';
    fit();
    if (on) {
      say(matchMedia('(pointer:fine)').matches ? 'Press Esc to leave full screen' : 'Touch the top edge to leave');
      win.requestFullscreen?.().catch(() => {}); // without it, the phone still fills the page
      win.focus({ preventScroll: true });
      done('full');
    } else {
      bar.classList.remove('say');
      if (document.fullscreenElement) document.exitFullscreen();
    }
  }
  document.addEventListener('fullscreenchange', () => { if (!document.fullscreenElement) full(false); });
  for (const type of ['pointermove', 'pointerdown']) win.addEventListener(type, (e) => win.classList.toggle('peek', state.full && (e.clientY < 60 || !menu.hidden)));
  function show(on) {
    full(false);
    win.classList.toggle('closed', !on);
    $('#reopen').hidden = on;
    openMenu(false);
    if (!on) play(false);
    (on ? $('[data-win=min]') : $('#reopen')).focus({ preventScroll: true });
  }
  function dark(on) {
    state.dark = on;
    desk.classList.toggle('unlit', on);
    $('[data-win=dark]').setAttribute('aria-pressed', on);
    $('#realcap').textContent = on ? 'Screen off, still working' : 'Your phone on the desk';
    if (on) done('dark');
  }
  const windowActions = {
    full: () => { openMenu(false); full(!state.full); },
    rotate: () => { openMenu(false); rotate(); },
    get: () => { openMenu(false); showFiles(true); },
    talk: () => call('here'),
    hand: () => call('phone'),
    mute: () => { state.muted = !state.muted; callWords(); },
    notices() {
      state.notices = !state.notices;
      $('[data-win=notices]').setAttribute('aria-pressed', state.notices);
    },
    send: () => { openMenu(false); if (state.full) receive(); else fly(); },
    close: () => show(false),
    min: () => show(false),
    menu: () => openMenu(menu.hidden),
    dark: () => dark(!state.dark),
    audio() {
      state.audio = !state.audio;
      $('[data-win=audio]').setAttribute('aria-pressed', state.audio);
      loudness();
    },
    shot() {
      openMenu(false);
      win.classList.remove('flash');
      void win.offsetWidth;
      win.classList.add('flash');
      $('.thumb', shotFile).innerHTML = wall;
      $('.name', shotFile).textContent = 'Screenshot';
      shotFile.className = 'file tall';
      shotFile.hidden = false;
      say('Screenshot saved to Pictures');
    },
  };

  // ---- What each button on the phones does ----

  const actions = {
    back: () => go(state.view === 'photo' ? 'photos' : 'home'),
    home: () => go('home'),
    recents: () => go(state.view === 'recents' ? 'home' : 'recents'),
    photo(i) {
      each((s) => { $('.photo', s).innerHTML = photos[i][1]; $('.v-photo p', s).textContent = photos[i][0]; });
      go('photo');
    },
    send,
    play: () => play(!state.playing),
    pen(i) {
      state.pen = +i;
      each((s) => $$('.pens button', s).forEach((b, n) => b.classList.toggle('on', n === state.pen)));
    },
    pickup: () => call('phone'),
    answer: () => call('here'),
    hangup: () => call(''),
    pick(i) {
      if (!chosen.delete(+i)) chosen.add(+i);
      $$('.rows button', files)[i].setAttribute('aria-pressed', chosen.has(+i));
      $('.save', files).disabled = !chosen.size;
    },
    save: saveFiles,
    nofiles: () => showFiles(false),
    clear: () => inks.forEach((g) => g.clearRect(0, 0, g.canvas.width, g.canvas.height)),
    'vol+': () => volume(1),
    'vol-': () => volume(-1),
    power: () => each((s) => s.classList.toggle('asleep')),
    wake() {
      each((s) => s.classList.remove('asleep'));
      if (state.dark) dark(false);
    },
  };
  for (const name of Object.keys(names)) actions[name] = () => go(name);

  demo.addEventListener('click', (e) => {
    const b = e.target.closest('[data-do],[data-win]');
    if (!b) return;
    if (b.dataset.win) return windowActions[b.dataset.win]();
    openMenu(false);
    if (!files.contains(b)) showFiles(false);
    actions[b.dataset.do](b.dataset.arg);
    if (b.dataset.do === 'messages') focusReply(b);
  });
  function focusReply(from) { // not on touch screens, where it would raise the keyboard
    if (matchMedia('(pointer:fine)').matches && !real.contains(from)) $('input', live).focus({ preventScroll: true });
  }
  $('#reopen').addEventListener('click', () => show(true));
  document.addEventListener('pointerdown', (e) => { if (!e.target.closest('#menu,[data-win=menu]')) openMenu(false); });

  each((s) => {
    const other = s === live ? desk : live;
    const input = $('input', s);
    input.addEventListener('input', () => { $('input', other).value = input.value; });
    input.addEventListener('keydown', (e) => { if (e.key === 'Enter') send(); });
    for (const area of ['.log', '.grid']) {
      $(area, s).addEventListener('scroll', (e) => {
        const twin = $(area, other);
        if (Math.abs(twin.scrollTop - e.target.scrollTop) > 1) twin.scrollTop = e.target.scrollTop;
      }, { passive: true });
    }
    // Touches show up in the same place on both phones.
    const at = (e) => { const r = s.getBoundingClientRect(); const [w, h] = size(); return [(e.clientX - r.left) / r.width * w, (e.clientY - r.top) / r.height * h]; };
    const dot = (e) => { const [x, y] = at(e); each((t) => { const d = $('.dot', t); d.style.left = `${x}px`; d.style.top = `${y}px`; d.classList.add('on'); }); };
    const canvas = $('canvas', s);
    const onCanvas = (e) => { const r = canvas.getBoundingClientRect(); return [(e.clientX - r.left) / r.width, (e.clientY - r.top) / r.height]; };
    let down = false, drawing = false;
    s.addEventListener('pointerdown', (e) => {
      if (e.button || files.contains(e.target)) return;
      down = true;
      dot(e);
      if (e.target === canvas) {
        drawing = true;
        last = null;
        canvas.setPointerCapture(e.pointerId);
        draw(onCanvas(e));
      }
    });
    s.addEventListener('pointermove', (e) => {
      if (!down) return;
      dot(e);
      if (drawing) { draw(onCanvas(e)); done('sketch'); }
    });
    const lift = () => { down = drawing = false; each((t) => $('.dot', t).classList.remove('on')); };
    addEventListener('pointerup', lift);
    addEventListener('pointercancel', lift);
  });
  live.addEventListener('contextmenu', (e) => { e.preventDefault(); actions.back(); });
  document.addEventListener('keydown', (e) => {
    const here = state.full || win.contains(document.activeElement);
    if (!here) return;
    if (e.key === 'F11') { e.preventDefault(); full(!state.full); }
    if (e.key === 'F10') { e.preventDefault(); openMenu(menu.hidden); }
    if (e.key !== 'Escape') return;
    if (!menu.hidden) openMenu(false);
    else if (!files.hidden) showFiles(false);
    else if (state.full) full(false);
    else actions.back();
  });

  // ---- Dropping the photo in ----

  function receive() {
    if (!photos[0][2]) photos.unshift(['lake.jpg', lake, true]);
    grid();
    each((s) => { $('.grid', s).scrollTop = 0; s.classList.remove('asleep'); });
    go('photos');
    say('Sent lake.jpg to Downloads');
    done('drop');
  }
  $('.thumb', lakeFile).innerHTML = lake;
  function fly() {
    if (win.classList.contains('closed')) show(true);
    const a = lakeFile.getBoundingClientRect(), b = win.getBoundingClientRect();
    lakeFile.classList.add('fly', 'drag');
    lakeFile.style.transform = `translate(${b.left + b.width / 2 - a.left - a.width / 2}px,${b.top + b.height / 2 - a.top - a.height / 2}px)`;
    setTimeout(() => { receive(); settle(); }, 520);
  }
  function settle() {
    lakeFile.classList.remove('fly', 'drag');
    lakeFile.style.transform = '';
    win.classList.remove('over');
  }
  let grab = null;
  lakeFile.addEventListener('pointerdown', (e) => { if (!e.button) { grab = [e.clientX, e.clientY, false]; lakeFile.setPointerCapture(e.pointerId); } });
  lakeFile.addEventListener('pointermove', (e) => {
    if (!grab) return;
    const dx = e.clientX - grab[0], dy = e.clientY - grab[1];
    if (!grab[2] && Math.hypot(dx, dy) < 5) return;
    grab[2] = true;
    lakeFile.classList.add('drag');
    lakeFile.style.transform = `translate(${dx}px,${dy}px)`;
    const r = win.getBoundingClientRect();
    grab[3] = !win.classList.contains('closed') && e.clientX > r.left && e.clientX < r.right && e.clientY > r.top && e.clientY < r.bottom;
    win.classList.toggle('over', grab[3]);
  });
  lakeFile.addEventListener('pointerup', () => {
    if (grab?.[2]) {
      if (grab[3]) receive();
      settle();
      lakeFile.dataset.moved = '1'; // the click that follows a drag is not a click
      setTimeout(() => delete lakeFile.dataset.moved);
    }
    grab = null;
  });
  lakeFile.addEventListener('pointercancel', () => { grab = null; settle(); });
  lakeFile.addEventListener('click', () => { if (!lakeFile.dataset.moved) fly(); });
  shotFile.addEventListener('click', () => say(shotFile.classList.contains('tall') ? 'In Pictures › Kagami' : 'In Downloads'));

  // ---- Things to try ----

  const hints = {
    reply: ['Real keyboard', 'Type an answer to Maya and press Enter.'],
    call: ['Your phone is ringing', 'Click the green button above the window to answer on the PC.'],
    drop: ['Files to the phone', 'The photo lands in the phone\'s Downloads. You can also drag it there yourself.'],
    get: ['Files from the phone', 'Click the photos you want, then “Save to this PC”.'],
    notice: ['Notifications', 'A message for your phone shows up on the PC. Click it to open the app.'],
    play: ['Sound', "The phone's sound plays on your PC. The keys at the edge of the phone change the volume."],
    sketch: ['Your mouse is a finger', 'Draw on either phone.'],
    turn: ['Sideways', 'One click, even if auto-rotate is off on the phone.'],
    full: ['Full screen', 'Press Esc to leave.'],
    dark: ['Private', 'The real phone is dark and still works in the window.'],
  };
  function tell(title, text) {
    $('#trytitle').textContent = title;
    $('#hint').textContent = text;
  }
  const left = new Set($$('[data-try]').map((b) => b.dataset.try));
  function done(what) {
    if (tour || !left.delete(what)) return;
    $(`[data-try=${what}]`).classList.add('done');
  }
  const tries = {
    call: () => state.call || call('ring'),
    notice,
    get: () => showFiles(true),
    reply(b) { go('messages'); focusReply(b); },
    drop: fly,
    play() { go('music'); play(true); },
    sketch: () => go('sketch'),
    dark: () => dark(!state.dark),
    turn() { if (!state.turned && !['photo', 'photos', 'music'].includes(state.view)) actions.photo(0); rotate(); },
    full: () => full(true),
  };
  function ready() {
    if (win.classList.contains('closed')) show(true);
    each((s) => s.classList.remove('asleep'));
    showFiles(false);
  }
  /** Brings the demo into sight, with the line that explains it if there is room. */
  function look() {
    const top = demo.getBoundingClientRect().top - 8, end = $('.try p').getBoundingClientRect().bottom + 16;
    if (top >= 0 && end <= innerHeight) return;
    scrollTo({ top: scrollY + (end - top <= innerHeight ? end - innerHeight : top) });
  }
  function attempt(what, from) {
    stopTour();
    ready();
    look();
    if (what !== 'call') call('');
    tell(...hints[what]);
    tries[what](from);
  }
  $$('[data-try]').forEach((b) => b.addEventListener('click', () => attempt(b.dataset.try, b)));
  $$('[data-show]').forEach((b) => b.addEventListener('click', () => { look(); setTimeout(() => attempt(b.dataset.show, b), 700); }));

  // ---- The tour: a pointer that uses the demo by itself, until someone else does ----

  const cursor = $('#cursor');
  let tour = 0;
  const tourButtons = (text) => $$('[data-tour]').forEach((b) => { b.classList.toggle('on', !!tour); $('span', b).textContent = text; });
  function stopTour() {
    if (!tour) return;
    tour = 0;
    cursor.setAttribute('hidden', '');
    tourButtons('Watch it work');
  }
  async function startTour() {
    const mine = tour = Date.now();
    const pause = (ms) => new Promise((go, stop) => setTimeout(() => (mine === tour ? go() : stop('stopped')), ms));
    const move = (x, y) => { const r = demo.getBoundingClientRect(); cursor.style.transform = `translate(${x - r.left}px,${y - r.top}px)`; };
    const press = async (el) => {
      const r = el.getBoundingClientRect();
      move(r.left + r.width / 2, r.top + r.height / 2);
      await pause(750);
      cursor.classList.add('tap');
      el.click();
      setTimeout(() => cursor.classList.remove('tap'), 160);
      await pause(250);
    };
    const step = (what, text) => { ready(); tell(hints[what][0], text); };
    tourButtons('Stop');
    ready();
    look();
    call('');
    if (state.dark) dark(false);
    if (state.turned) rotate();
    go('home');
    const w = win.getBoundingClientRect();
    move(w.left + w.width * 0.7, w.bottom - 60);
    cursor.removeAttribute('hidden');
    try {
      await pause(700);
      step('call', 'Someone is calling. Answer on the PC, and leave the phone where it is.');
      call('ring');
      await pause(1700);
      await press($('.bar [data-do=answer]'));
      tell('On the PC', "Talk through the PC's microphone and speakers.");
      await pause(2300);
      await press($('.bar [data-do=hangup]'));
      await pause(500);
      step('notice', "New messages appear in the corner of your PC's screen. One click opens them.");
      state.notices = true;
      $('[data-win=notices]').setAttribute('aria-pressed', true);
      notice();
      await pause(1700);
      await press(toast);
      step('reply', 'Answer with your keyboard, at full speed.');
      await pause(500);
      for (const c of 'On my way, with the photo!') {
        each((s) => { $('input', s).value += c; });
        await pause(45);
      }
      await press($('[data-do=send]', live));
      await pause(1700);
      step('get', "Pick photos from the phone, and they're in your PC's Downloads.");
      showFiles(true);
      await pause(900);
      await press($$('.rows button', files)[0]);
      await press($$('.rows button', files)[2]);
      await press($('.save', files));
      await pause(1500);
      step('drop', 'The other way works too: drop a file on the window.');
      const a = lakeFile.getBoundingClientRect();
      move(a.left + a.width / 2, a.top + a.height / 2);
      await pause(800);
      const b = win.getBoundingClientRect();
      move(b.left + b.width / 2, b.top + b.height / 2);
      fly();
      await pause(2000);
      step('turn', hints.turn[1]);
      await press($$('.grid button', live)[0]);
      await press($('.bar-main [data-win=menu]'));
      await press($('.tiles [data-win=rotate]'));
      await pause(1900);
      rotate();
      go('home');
      await pause(500);
      step('dark', 'Keep the real phone dark. It still works in the window.');
      dark(true);
      await pause(2400);
      dark(false);
      tell("That's Kagami", 'Now try it yourself: click either phone, or pick something here.');
    } catch (e) {
      if (e !== 'stopped') throw e;
      return;
    }
    stopTour();
  }
  $$('[data-tour]').forEach((b) => b.addEventListener('click', () => { if (tour) stopTour(); else startTour(); }));
  demo.addEventListener('pointerdown', stopTour, true);
  document.addEventListener('keydown', (e) => { if (e.key === 'Escape') stopTour(); });
  document.addEventListener('visibilitychange', () => { if (document.hidden) stopTour(); });

  // ---- Clock and size ----

  function clock() {
    const now = new Date();
    const time = now.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', hour12: false });
    const day = now.toLocaleDateString([], { weekday: 'long', day: 'numeric', month: 'long' });
    each((s) => { $('.t', s).textContent = time; $('.big-time', s).textContent = time; $('.day', s).textContent = day; });
  }
  clock();
  setInterval(clock, 5000);

  function fit() {
    const [w, h] = size();
    if (state.full) {
      demo.classList.toggle('wide', wide());
      win.style.setProperty('--s', Math.min(innerWidth / w, innerHeight / h).toFixed(4));
      return;
    }
    win.style.removeProperty('--s');
    demo.classList.remove('wide');
    Object.assign(demo.style, { width: '', minHeight: '' });
    const page = document.documentElement.clientWidth, set = (s, p) => { demo.style.setProperty('--s', s.toFixed(3)); demo.style.setProperty('--p', p.toFixed(3)); };
    if (page <= 620) {
      const s = Math.min(0.95, (demo.clientWidth - 14 - 104) / 290);
      set(s, Math.min(0.4, 90 / 270));
    } else {
      const s = Math.max(0.78, Math.min(1, (innerHeight - 300) / 600));
      set(s, s * 0.72);
    }
    if (!wide()) return;
    // Sideways, both phones share the space they have when upright, so the page doesn't move.
    const { width, height } = demo.getBoundingClientRect(), side = page <= 620 ? 0 : 116;
    demo.classList.add('wide');
    Object.assign(demo.style, { width: `${width}px`, minHeight: `${height}px` });
    const s = Math.min((width - side) / 604, (height - 166) / 484);
    set(s, Math.min(s * 0.72, (width - 132) / 580));
  }
  fit();
  addEventListener('resize', fit);
}
