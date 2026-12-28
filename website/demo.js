// Counts visits and downloads, without cookies (Vercel Web Analytics). The app itself never does this.
window.va ||= (...what) => (window.vaq ||= []).push(what);
document.querySelectorAll('a[download]').forEach((a) => a.addEventListener('click', () => window.va('pageview', { path: '/download' })));

// The picture at the top moves only while it is in sight.
new IntersectionObserver(([e]) => e.target.classList.toggle('rest', !e.isIntersecting)).observe(document.querySelector('#live'));

// The demo: a phone in Kagami's window.
{
  const $ = (s, root = document) => root.querySelector(s);
  const $$ = (s, root = document) => [...root.querySelectorAll(s)];
  const stage = $('#stage'), win = $('#win'), bar = $('.bar'), menu = $('#menu'), scr = $('#scr'), toast = $('#toast'), cursor = $('#cursor');

  // ---- What is on the phone ----

  const solid = (d, name = '') => `<svg viewBox="0 0 24 24" class="solid ${name}"><path fill-rule="evenodd" d="${d}"/></svg>`;
  const handset = $('.calling .red').innerHTML;
  const icons = {
    phone: handset,
    messages: $('.ic', toast).innerHTML,
    photos: solid('M4 4h16a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2zm4 3.500a2 2 0 1 0 0 4 2 2 0 0 0 0-4zM4.500 18h15l-5-7-3.500 4.500L9 13z'),
    music: solid('M8 5.500 20 3v13.500a3.300 3.300 0 1 1-2.500-3.200V8.200l-7 1.500v8.800A3.300 3.300 0 1 1 8 15.300z'),
  };
  const photos = [ // name, then the colours of sky, horizon, hills and sun
    ['Evening', '#ff9a6b', '#ffd9a8', '#7d2b3f', '#b8433d', '#fff3d6', '66%'],
    ['Lake', '#8ec9f0', '#e6f4fb', '#2c6e8f', '#4d97b0', '#ffffff', '30%'],
    ['Meadow', '#bfe3f2', '#f7f3d2', '#4c8b4a', '#79b25c', '#ffd45c', '72%'],
    ['Night walk', '#0f1535', '#3b3f77', '#0a0d20', '#1b2047', '#f4f0d8', '58%'],
    ['Desert', '#f8c58a', '#fdeacb', '#c56a37', '#e39152', '#ffffff', '40%'],
    ['First snow', '#c6d3e4', '#f4f6fa', '#8fa3bd', '#ffffff', '#ffe2c4', '68%'],
  ];
  const art = ([, a, b, c, d, e, x], tag = 'span', more = '') => `<${tag} class="art" ${more} style="--a:${a};--b:${b};--c:${c};--d:${d};--e:${e};--x:${x}"></${tag}>`;
  const file = (i) => `${photos[i][0].toLowerCase().replace(' ', '-')}.jpg`;
  scr.innerHTML = `
    <div class="view on" data-name="home"><div class="big-time"></div><div class="day"></div>
      <div class="dock">${Object.entries(icons).map(([name, svg]) => `<button type="button" data-do="${name}" aria-label="${name[0].toUpperCase() + name.slice(1)}"><span class="ic">${svg}</span></button>`).join('')}</div></div>
    <div class="view app" data-name="messages"><h4>Maya</h4><div class="log"><p>Hey! How was the trip?</p><p class="me">So good. I took a lot of photos</p></div>
      <div class="write"><input id="reply" type="text" maxlength="120" placeholder="Type a reply" aria-label="Reply to Maya" autocomplete="off" enterkeyhint="send"><button type="button" data-do="send" aria-label="Send">${solid('M3 20.500 22 12 3 3.500 3 10l12 2-12 2z')}</button></div></div>
    <div class="view app" data-name="photos"><h4>Photos</h4><div class="grid">${photos.map((p, i) => art(p, 'button', `type="button" data-do="photo" data-arg="${i}" aria-label="${p[0]}"`)).join('')}</div></div>
    <div class="view v-photo" data-name="photo"><div data-do="photos"></div><p></p></div>
    <div class="view v-music" data-name="music">${art(photos[0])}<h4>Evening light</h4><span>Kagami demo tune</span><div class="track"><i></i></div><button type="button" class="playb" data-do="play" aria-label="Play or pause">${solid('M7 4v16l14-8z', 'go')}${solid('M5 4h5v16H5zM14 4h5v16h-5z', 'stop')}</button></div>
    <div class="view v-call" data-name="call"><div class="face">M</div><h4>Maya</h4><span class="how"></span>
      <div class="calls"><button type="button" class="red" data-do="hangup" aria-label="Hang up">${handset}</button><button type="button" class="green" data-do="hand" aria-label="Answer on the phone">${handset}</button></div></div>
    <div class="status"><span class="t"></span><i></i><svg viewBox="0 0 19 11" aria-hidden="true"><rect x=".7" y=".7" width="15" height="9.600" rx="2.500" fill="none" stroke="currentColor" stroke-width="1.400"/><rect x="2.500" y="2.500" width="9.500" height="6" rx="1" fill="currentColor"/><rect x="17" y="3.500" width="2" height="4" rx="1" fill="currentColor"/></svg></div>
    <button type="button" class="pill" data-do="home" aria-label="Go to the home screen"></button>
    <div class="files" hidden><h4>Files on your phone</h4><div class="lines"></div><button type="button" class="save" data-do="save">Save to this PC</button><button type="button" data-do="nofiles">Close</button></div>`;
  const files = $('.files'), log = $('.log'), input = $('#reply');

  let view = 'home', audioOn = true, notices = true;
  function go(name) {
    view = name;
    $$('.view', scr).forEach((v) => v.classList.toggle('on', v.dataset.name === name));
    scr.classList.toggle('lit', ['messages', 'photos'].includes(name));
    if (name !== 'music') play(false);
    log.scrollTop = log.scrollHeight;
  }

  // ---- Messages ----

  const answers = ['Perfect, see you at 8!', 'Typing on a real keyboard?', 'Deal!'];
  let replies = 0;
  function bubble(text, who = '') {
    const p = document.createElement('p');
    p.textContent = text;
    p.className = `new ${who}`;
    log.append(p);
    log.scrollTop = log.scrollHeight;
  }
  function send() {
    const text = input.value.trim();
    if (!text) return input.focus({ preventScroll: true });
    input.value = '';
    bubble(text, 'me');
    setTimeout(() => bubble(answers[replies++ % answers.length]), 1000);
  }
  input.addEventListener('keydown', (e) => { if (e.key === 'Enter') send(); });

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
  function play(on) {
    scr.classList.toggle('playing', on);
    clearInterval(ticker);
    ticker = 0;
    if (!on) return;
    if (!audio && window.AudioContext) {
      audio = new AudioContext();
      out = audio.createGain();
      out.connect(audio.destination);
    }
    audio?.resume();
    if (out) out.gain.value = audioOn ? 0.18 : 0;
    ticker = setInterval(() => {
      const freq = tune[beat++ % tune.length];
      if (audio && freq) pluck(freq);
      $('.track').style.setProperty('--at', (beat % 160) / 160);
    }, 300);
  }

  // ---- Calls: '' none, 'ring', 'here' on the PC, or 'phone'. The demo itself never listens. ----

  let call = '', since = 0, muted = false, before = 'home';
  function setCall(now) {
    if (now === call) return;
    if (!call) { before = view; go('call'); }
    if (call === 'ring' || !call) since = Date.now();
    call = now;
    muted = false;
    if (!now && view === 'call') go(before);
    callWords();
  }
  function callWords() {
    const s = Math.floor((Date.now() - since) / 1000), time = `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`;
    bar.dataset.call = call;
    $('.main', bar).hidden = !!call;
    $('.calling', bar).hidden = !call;
    $('.who small').textContent = { ring: 'Incoming call', phone: 'On the phone', here: `${muted ? 'Muted' : 'Talking here'} · ${time}` }[call] || '';
    $('[data-do=mute]').setAttribute('aria-pressed', muted);
    $('.how').textContent = call === 'ring' ? 'Incoming call' : time;
    $('.calls').classList.toggle('answered', call !== 'ring');
  }
  setInterval(() => { if (call && call !== 'ring') callWords(); }, 500);

  // ---- Notifications, and files from the phone ----

  let toastTimer, sayTimer;
  function hideToast() { toast.hidden = true; clearTimeout(toastTimer); }
  function notice() {
    hideToast();
    if (log.lastChild.textContent !== 'Can you bring the photos?') bubble('Can you bring the photos?');
    toast.hidden = false;
    toastTimer = setTimeout(hideToast, 8000);
  }
  toast.addEventListener('click', () => { hideToast(); show(true); showFiles(false); go('messages'); });

  function say(text) { // the app shows short messages in its toolbar, too
    $('.said').textContent = text;
    bar.classList.add('say');
    clearTimeout(sayTimer);
    sayTimer = setTimeout(() => bar.classList.remove('say'), 2200);
  }
  const chosen = new Set();
  function showFiles(on) {
    chosen.clear();
    files.hidden = !on;
    if (!on) return;
    $('.lines').innerHTML = photos.map((p, i) => `<button type="button" data-do="pick" data-arg="${i}" aria-pressed="false">${art(p)}<b>${file(i)}</b><small>${(2.1 + i * 0.3).toFixed(1)} MB</small><i></i></button>`).join('');
    $('.save').disabled = true;
    win.focus({ preventScroll: true }); // so that Esc closes it
  }

  // ---- The window ----

  function openMenu(on) {
    menu.hidden = !on;
    $('[data-do=menu]').setAttribute('aria-expanded', on);
  }
  function show(on) {
    if (!on) { full(false); play(false); }
    win.classList.toggle('closed', !on);
    $('#reopen').hidden = on;
  }
  $('#reopen').addEventListener('click', () => show(true));
  let isFull = false;
  function full(on) {
    if (isFull === on) return;
    isFull = on;
    win.classList.toggle('full', on);
    win.classList.remove('peek');
    document.documentElement.classList.toggle('fullon', on);
    fit();
    if (on) {
      say(matchMedia('(pointer:fine)').matches ? 'Press Esc to leave full screen' : 'Touch the top edge to leave');
      win.requestFullscreen?.().catch(() => {}); // without it, the phone still fills the page
      win.focus({ preventScroll: true });
    } else if (document.fullscreenElement) document.exitFullscreen();
  }
  document.addEventListener('fullscreenchange', () => { if (!document.fullscreenElement) full(false); });
  for (const type of ['pointermove', 'pointerdown']) win.addEventListener(type, (e) => win.classList.toggle('peek', isFull && (e.clientY < 60 || !menu.hidden)));

  const actions = {
    close: () => show(false),
    full: () => full(!isFull),
    menu: () => openMenu(menu.hidden),
    get: () => showFiles(true),
    audio(_, b) { audioOn = !audioOn; b.setAttribute('aria-pressed', audioOn); if (out) out.gain.value = audioOn ? 0.18 : 0; },
    notices(_, b) { notices = !notices; b.setAttribute('aria-pressed', notices); if (notices) notice(); else hideToast(); },
    back: () => go(view === 'photo' ? 'photos' : 'home'),
    photo(i) { $('.v-photo div').innerHTML = art(photos[i]); $('.v-photo p').textContent = photos[i][0]; go('photo'); },
    phone: () => setCall('ring'),
    answer: () => setCall('here'),
    hand: () => setCall('phone'),
    hangup: () => setCall(''),
    mute: () => { muted = !muted; callWords(); },
    send,
    play: () => play(!ticker),
    pick(i, b) {
      if (!chosen.delete(i)) chosen.add(i);
      b.setAttribute('aria-pressed', chosen.has(i));
      $('.save').disabled = !chosen.size;
    },
    save() {
      const text = chosen.size > 1 ? `${chosen.size} files` : file([...chosen][0]);
      showFiles(false);
      say(`Saved ${text} in Downloads`);
    },
    nofiles: () => showFiles(false),
  };
  for (const name of ['home', 'messages', 'photos', 'music']) actions[name] = () => go(name);
  win.addEventListener('click', (e) => {
    const b = e.target.closest('[data-do]');
    if (!b) return;
    const what = b.dataset.do;
    if (!['menu', 'audio', 'notices'].includes(what)) openMenu(false);
    if (!files.contains(b) && what !== 'get') showFiles(false);
    actions[what](+b.dataset.arg, b);
    if (what === 'messages' && !playing && matchMedia('(pointer:fine)').matches) input.focus({ preventScroll: true });
  });
  document.addEventListener('pointerdown', (e) => { if (!e.target.closest('#menu,[data-do=menu]')) openMenu(false); });
  scr.addEventListener('contextmenu', (e) => { e.preventDefault(); actions.back(); });
  document.addEventListener('keydown', (e) => {
    if (e.key !== 'Escape' || !(isFull || win.contains(document.activeElement))) return;
    if (!menu.hidden) openMenu(false);
    else if (!files.hidden) showFiles(false);
    else if (isFull) full(false);
    else actions.back();
  });

  // ---- Scenes: a pointer shows a feature, until someone uses the demo ----

  let playing = 0;
  function stop() {
    playing = 0;
    cursor.setAttribute('hidden', '');
  }
  const wait = (ms) => { const mine = playing; return new Promise((go, no) => setTimeout(() => (mine && mine === playing ? go() : no('stopped')), ms)); };
  const move = (x, y) => { const r = stage.getBoundingClientRect(); cursor.style.transform = `translate(${x - r.left}px,${y - r.top}px)`; };
  async function press(el) {
    const r = el.getBoundingClientRect();
    move(r.left + r.width / 2, r.top + r.height / 2);
    await wait(750);
    cursor.classList.add('tap');
    el.click();
    setTimeout(() => cursor.classList.remove('tap'), 160);
    await wait(250);
  }
  const scenes = {
    async call() {
      setCall('ring');
      await wait(1500);
      await press($('.calling .green'));
      await wait(3000);
      await press($('.calling .red'));
    },
    async notice() {
      notice();
      await wait(1700);
      await press(toast);
      await wait(1500);
    },
    async get() {
      showFiles(true);
      await wait(900);
      await press($$('.lines button')[0]);
      await press($$('.lines button')[2]);
      await press($('.save'));
      await wait(1900);
    },
    async type() {
      go('messages');
      await wait(700);
      for (const c of 'On my way, with the photos!') {
        input.value += c;
        await wait(55);
      }
      await press($('[data-do=send]'));
      await wait(2200);
    },
  };
  async function run(names) {
    stop();
    try {
      for (const name of names) {
        playing = Date.now() + Math.random();
        $$('.scene').forEach((s) => { const b = $('button', s), on = b.dataset.scene === name; s.classList.toggle('on', on); b.setAttribute('aria-expanded', on); });
        show(true);
        openMenu(false);
        hideToast();
        showFiles(false);
        setCall('');
        input.value = '';
        go('home');
        const r = win.getBoundingClientRect();
        move(r.right + 24, r.bottom - 90);
        cursor.removeAttribute('hidden');
        await wait(700);
        await scenes[name]();
        await wait(500);
      }
      stop();
    } catch (e) {
      if (e !== 'stopped') throw e;
    }
  }
  $$('[data-scene]').forEach((b) => b.addEventListener('click', () => {
    const r = stage.getBoundingClientRect();
    if (r.top < 0 || r.bottom > innerHeight) stage.scrollIntoView({ block: r.height > innerHeight ? 'start' : 'center' });
    run([b.dataset.scene]);
  }));
  stage.addEventListener('pointerdown', stop, true);
  document.addEventListener('visibilitychange', () => { if (document.hidden) { stop(); play(false); } });
  $('.scene').classList.add('on');
  // The first time it comes into sight, it plays by itself. Silently, and never for people who asked for less motion.
  if (!matchMedia('(prefers-reduced-motion:reduce)').matches) {
    const seen = new IntersectionObserver(([e]) => {
      if (!e.isIntersecting) return;
      seen.disconnect();
      if (!playing) run(Object.keys(scenes));
    }, { threshold: 0.7 });
    seen.observe(stage);
  }

  // ---- Clock and size ----

  function clock() {
    const now = new Date(), time = now.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', hour12: false });
    $('.t').textContent = $('.big-time').textContent = time;
    $('.day').textContent = now.toLocaleDateString([], { weekday: 'long', day: 'numeric', month: 'long' });
  }
  clock();
  setInterval(clock, 5000);
  function fit() {
    const s = isFull ? Math.min(innerWidth / 270, innerHeight / 580) : Math.max(0.78, Math.min(1, (innerHeight - 130) / 640));
    (isFull ? win : stage).style.setProperty('--s', s.toFixed(3));
    if (!isFull) win.style.removeProperty('--s');
  }
  fit();
  addEventListener('resize', fit);
}
