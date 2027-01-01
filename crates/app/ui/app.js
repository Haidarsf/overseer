// The main window: title bar, sidebar, dialogs and messages, and which page is showing.
import { appWindow, applyTheme, arrows, asked, button, call, dot, h, icon, link, on, primary, reportError, show, throttled, tickAsked, TONES } from './lib.js';
import * as overview from './overview.js';
import * as session from './session.js';
import * as reports from './reports.js';
import * as search from './search.js';
import * as settings from './settings.js';
import * as extensions from './extensions.js';

const $ = (id) => document.getElementById(id);
const pages = { overview, session, reports, search, settings, extensions };
const NAV = [['overview', 'Overview', 'Ctrl+1'], ['session', 'Session', 'Ctrl+2'], ['reports', 'Reports', 'Ctrl+3'], ['search', 'Search', 'Ctrl+4'], ['settings', 'Settings', 'Ctrl+,']];

/** What the window shows. Pages read it and change it through the functions below. */
export const state = {
  page: 'overview',
  /** The latest answer of the `frame` command. */
  frame: null,
  /** The transcript of the selected session. */
  file: null,
  detail: null,
  dark: false,
};

export const visible = () => state.frame.sessions.filter((s) => !state.frame.hideDone || !['active', 'ended'].includes(s.state));
export const selected = () => state.frame.sessions.find((s) => s.file === state.file);
export const promptOf = (s) => state.frame.pending.find((p) => p.id === s?.pending);

// ---------- refreshing ----------

export const refresh = throttled(async () => {
  if (document.hidden) return;
  state.frame = await call('frame');
  const f = state.frame;
  state.dark = applyTheme(f.theme);
  if (!selected()) state.file = (visible()[0] ?? f.sessions[0])?.file ?? null;
  if (!f.pending.length) $('bell').hidden = true;
  drawFrame();
  const shown = state.page;
  await pages[shown].update?.();
  if (shown === state.page) drawPage();
}, 200);

function drawPage() {
  show($('page'), pages[state.page].view());
  drawTitle();
  pages[state.page].drawn?.();
}
/** Draws the page again without asking the Rust side for anything. */
export const redraw = () => state.frame && drawPage();

// ---------- navigation ----------

export async function go(page, options) {
  closePopups();
  const changed = state.page !== page;
  state.page = page;
  await pages[page].open?.(options);
  if (changed) $('page').scrollTop = 0;
  redraw();
  refresh();
}

export async function openSession(file, options = {}) {
  if (state.file !== file) state.detail = null;
  state.file = file;
  await go('session', options);
}

export function openPrompt(p, deny) {
  $('bell').hidden = true;
  if (p.file) openSession(p.file, { deny: deny && p.id });
  else if (deny) answer(p, 'deny');
}

// ---------- actions ----------

/** Runs an action and shows its message, with a button to take it back if `undo` is given. */
export async function act(name, args, undo) {
  const r = await call(name, args);
  if (r?.message) toast(r.ok, r.message, r.ok && undo);
  refresh();
  return r;
}

export function answer(p, how, note) {
  const always = how === 'project' || how === 'everywhere';
  return act('answer', { id: p.id, how, note }, always && { label: 'Remove rule', run: () => act('undo_always', { id: p.id }) });
}

export const setConfig = (key, value) => act('set_config', { key, value });
const toggleDark = () => setConfig('Theme', state.dark ? 'light' : 'dark');
const toggleRedact = () => setConfig('Redact', !state.frame.redact);
const toggleHideDone = () => setConfig('HideDone', !state.frame.hideDone);
const open = (place) => call('open_place', { place });
function checkUpdates() {
  go('settings', { tab: 'updates' });
  call('check_updates');
}

/** Allow once, Deny… and Details, as shown in the overview and the bell. */
export const promptButtons = (p) => [
  primary('Allow once', () => answer(p, 'once')),
  button('Deny…', () => openPrompt(p, true)),
  link('Details', () => openPrompt(p)),
  asked(p.asked),
];

// ---------- messages ----------

let toasts = [];
export function toast(ok, message, undo) {
  const t = { ok, message, undo };
  toasts = [...toasts.slice(-2), t];
  setTimeout(() => dismiss(t), undo ? 8000 : ok ? 5000 : 9000);
  drawToasts();
}
function dismiss(t) {
  toasts = toasts.filter((x) => x !== t);
  drawToasts();
}
function drawToasts() {
  const row = (t) =>
    h(
      'div.toast',
      { key: t },
      dot(t.ok ? 'green' : 'red'),
      h('span.grow', null, t.message),
      t.undo && button(t.undo.label ?? 'Undo', () => (dismiss(t), t.undo.run())),
      h('button.close', { type: 'button', 'aria-label': 'Dismiss', onclick: () => dismiss(t) }, icon('Close', 9)),
    );
  show($('toasts'), toasts.map(row));
}
const LINKS = { updates: { label: 'View', run: () => go('settings', { tab: 'updates' }) } };

// ---------- dialogs ----------

function dialog(id, children) {
  show($(id), children);
  if (!$(id).open) $(id).showModal();
}

/** Asks before doing something; true when the user agrees. */
export function confirm(text, yes) {
  const d = $('confirm');
  return new Promise((done) => {
    const close = (agreed) => {
      d.onclose = null;
      d.close();
      done(agreed);
    };
    d.onclose = () => done(false);
    dialog('confirm', [h('p.ask', null, text), h('footer', null, button('Cancel', () => close(false)), primary(yes, () => close(true), { autofocus: true }))]);
  });
}

const starting = { folder: null, folders: [], options: null, preset: null };
async function openNew() {
  closePopups();
  starting.options = await call('start_options');
  starting.preset = null;
  starting.folder = starting.folder ?? state.frame.start ?? starting.options.folders[0];
  starting.folders = [...new Set([starting.folder, ...starting.options.folders])];
  drawNew();
}
function drawNew() {
  const { options: o, folders } = starting;
  const choice = (name, flags, value) =>
    h(
      'button.choice',
      { type: 'button', role: 'radio', 'aria-checked': String(starting.preset === value), onclick: () => ((starting.preset = value), drawNew()) },
      h('span', null, name),
      h('code.muted.trim', null, flags),
    );
  dialog('new', [
    h(
      'div.body',
      null,
      h('h1', null, 'New session'),
      h('h2', null, 'Folder'),
      h(
        'div.row',
        null,
        h('select.mono.grow', { class: state.frame.redact ? 'private' : '', 'aria-label': 'Folder', value: starting.folder, onchange: (e) => (starting.folder = e.target.value) }, folders.map((f) => h('option', { value: f }, f))),
        button('Browse…', browse),
      ),
      h('h2', null, 'Start with'),
      h('div.choices', { role: 'radiogroup', 'aria-label': 'Start with', onkeydown: arrows }, choice('Your defaults', o.defaults, null), o.presets.map((p) => choice(p.name, p.flags.replace(/^claude /, ''), p.name))),
    ),
    h('footer', null, button('Cancel', () => $('new').close()), primary('Open in terminal', start)),
  ]);
}
async function browse() {
  const f = await call('pick_folder', { title: 'Folder for the new Claude session' });
  if (!f) return;
  starting.folder = f;
  starting.folders = [...new Set([f, ...starting.folders])];
  drawNew();
}
function start() {
  $('new').close();
  act('launch', { folder: starting.folder, presetName: starting.preset });
}

// ---------- command palette ----------

const palette = { query: '', at: 0, items: [] };
function openPalette() {
  closePopups();
  Object.assign(palette, { query: '', at: 0 });
  drawPalette();
  const box = $('palette').querySelector('input');
  box.value = '';
  box.focus();
}
const MODELS = [['fable', 'Fable'], ['opus', 'Opus'], ['sonnet', 'Sonnet'], ['haiku', 'Haiku']];
function paletteItems() {
  const f = state.frame;
  const s = selected();
  const live = f.sessions.some((x) => x.live || x.pending);
  const all = [
    ...f.pending.map((p) => [`Review: ${p.title} ${p.ask}`, 'needs you', () => openPrompt(p)]),
    ['Go to overview', 'view', () => go('overview')],
    ['Go to the selected session', 'view', () => go('session')],
    ['Go to reports', 'view', () => go('reports')],
    ['Go to settings', 'view', () => go('settings')],
    ['New session…', 'session', openNew],
    ...MODELS.map(([id, name]) => [`Use ${name} for new sessions`, 'model', () => settings.useModel(id, name)]),
    ...(s
      ? [
          [`Continue "${s.title}" as a copy on Fable`, 'session', () => act('fork', { file: s.file, model: 'fable' })],
          [`Resume "${s.title}" in a terminal`, 'session', () => session.resume(s)],
        ]
      : []),
    [live ? 'Open the mini window' : 'Open the mini window (nothing running now)', 'window', () => call('toggle_mini')],
    [state.dark ? 'Switch to the light theme' : 'Switch to the dark theme', 'view', toggleDark],
    [f.redact ? 'Show private info' : 'Hide private info', 'privacy', toggleRedact],
    [f.hideDone ? 'Show done sessions' : 'Hide done sessions', 'view', toggleHideDone],
    ['Check for updates', 'overseer', checkUpdates],
    ...f.sessions.slice(0, 30).map((x) => [`Open: ${x.title}`, x.stateText.toLowerCase(), () => openSession(x.file)]),
  ];
  const q = palette.query.trim();
  const low = q.toLowerCase();
  const hits = all.filter(([label, kind]) => !low || `${label} ${kind}`.toLowerCase().includes(low)).slice(0, 40);
  if (q.length >= 2) hits.push([`Search all conversations for "${q}"`, 'search', () => go('search', { query: q })]);
  return hits;
}
function drawPalette() {
  palette.items = paletteItems();
  const run = (i) => {
    $('palette').close();
    palette.items[i]?.[2]();
  };
  const move = (by) => {
    palette.at = Math.min(Math.max(palette.at + by, 0), palette.items.length - 1);
    drawPalette();
    $('palette').querySelector('[aria-selected=true]')?.scrollIntoView({ block: 'nearest' });
  };
  const keys = {
    Enter: () => run(palette.at),
    ArrowDown: () => move(1),
    ArrowUp: () => move(-1),
  };
  dialog('palette', [
    h(
      'div.find',
      null,
      icon('Search'),
      h('input', {
        type: 'text',
        role: 'combobox',
        'aria-expanded': 'true',
        'aria-controls': 'hits',
        'aria-label': 'Search or run a command',
        placeholder: 'Type a command, a session or words to search for…',
        oninput: (e) => (Object.assign(palette, { query: e.target.value, at: 0 }), drawPalette()),
        onkeydown: (e) => keys[e.key] && (e.preventDefault(), keys[e.key]()),
      }),
      button('Esc', () => $('palette').close()),
    ),
    h(
      'div.hits',
      { id: 'hits', role: 'listbox', 'aria-label': 'Commands' },
      palette.items.map(([label, kind], i) =>
        h('div.hit', { role: 'option', 'aria-selected': String(i === palette.at), onclick: () => run(i) }, h('span.trim', null, label), h('span.muted', null, kind)),
      ),
    ),
  ]);
}

const SHORTCUTS =
  'Ctrl+K search and commands · Ctrl+N new session · Ctrl+1–4 views · Ctrl+, settings · Ctrl+M mini window · ' +
  'Ctrl+Shift+D dark theme · Ctrl+Shift+H hide private info · A / D allow or deny a focused permission request · Esc closes';

// ---------- menus ----------

let openMenu = null;
const sep = null;
function menus() {
  const f = state.frame;
  const s = selected();
  const one = (what) => () => act('session_action', { file: s.file, what });
  return {
    File: [
      ['New session…', 'Ctrl+N', openNew],
      ['Settings', 'Ctrl+,', () => go('settings')],
      sep,
      ['Close window (keeps running in the tray)', '', () => call('hide_window')],
      ['Quit Overseer', '', () => call('quit')],
    ],
    View: [
      ['Overview', 'Ctrl+1', () => go('overview')],
      ['Session', 'Ctrl+2', () => go('session')],
      ['Reports', 'Ctrl+3', () => go('reports')],
      ['Search conversations', 'Ctrl+4', () => go('search')],
      sep,
      ['Dark theme', 'Ctrl+Shift+D', toggleDark, { checked: state.dark }],
      ['Hide done sessions', '', toggleHideDone, { checked: f.hideDone }],
      ['Hide private info', 'Ctrl+Shift+H', toggleRedact, { checked: f.redact }],
      sep,
      ['Mini window', 'Ctrl+M', () => call('toggle_mini')],
    ],
    Session: [
      ['Search or run a command…', 'Ctrl+K', openPalette],
      sep,
      ['Resume in terminal', '', () => session.resume(s), { off: !s }],
      ['Open in the Claude desktop app', '', () => one('desktop')(), { off: !s }],
      ['Continue as a copy', '', () => session.forkCopy(s), { off: !s }],
      ['Open project folder', '', () => one('folder')(), { off: !s }],
      ['Read the conversation', '', () => openSession(s.file, { conversation: true }), { off: !s }],
      sep,
      ['Stop gently…', '', () => session.stop(s), { off: !s?.live }],
    ],
    Help: [
      ['Keyboard shortcuts', 'Ctrl+/', () => toast(true, SHORTCUTS)],
      ['What Overseer reads and writes', '', () => go('settings', { tab: 'privacy' })],
      ['Check for updates…', '', checkUpdates],
      ['Overseer on GitHub', '', () => open('gitHub')],
    ],
  };
}
function setMenu(name) {
  openMenu = name;
  drawFrame();
  if (name) document.querySelector('.menu [role^=menuitem]:not([disabled])')?.focus();
}
function menuKeys(e) {
  const names = Object.keys(menus());
  const items = [...document.querySelectorAll('.menu button:not([disabled])')];
  const at = items.indexOf(document.activeElement);
  const to = { ArrowDown: () => items[(at + 1) % items.length].focus(), ArrowUp: () => items.at(at - 1).focus() }[e.key];
  const side = { ArrowRight: 1, ArrowLeft: -1 }[e.key];
  if (!openMenu || !(to || side)) return;
  e.preventDefault();
  if (to) to();
  else setMenu(names.at((names.indexOf(openMenu) + side) % names.length));
}
function menuBar() {
  const list = menus();
  const item = (entry) => {
    if (!entry) return h('hr');
    const [label, keys, run, more = {}] = entry;
    const check = more.checked !== undefined;
    return h(
      'button',
      { type: 'button', role: check ? 'menuitemcheckbox' : 'menuitem', 'aria-checked': check && String(more.checked), disabled: more.off, onclick: () => (setMenu(null), run()) },
      h('span.check', null, more.checked && icon('Check', 11)),
      h('span.grow', null, label),
      h('span.muted', null, keys),
    );
  };
  return h(
    'nav.menubar',
    { role: 'menubar', onkeydown: menuKeys },
    Object.entries(list).map(([name, entries]) =>
      h(
        'div',
        { key: name },
        h('button.top', { type: 'button', role: 'menuitem', 'aria-haspopup': 'true', 'aria-expanded': String(openMenu === name), onclick: () => setMenu(openMenu === name ? null : name), onmouseenter: () => openMenu && openMenu !== name && setMenu(name) }, name),
        openMenu === name && h('div.menu', { role: 'menu', 'aria-label': name }, entries.map(item)),
      ),
    ),
  );
}

// ---------- the frame ----------

function drawFrame() {
  const f = state.frame;
  const caption = (label, run, path, cls = '') => h('button.caption', { type: 'button', 'aria-label': label, tabindex: -1, class: cls, onclick: run }, h('i', { class: path }));
  show(
    $('titlebar'),
    h('div.brand', { 'data-tauri-drag-region': true }, h('img', { src: 'overseer.png', width: 16, height: 16, alt: '' }), 'Overseer'),
    menuBar(),
    h('div.drag', { 'data-tauri-drag-region': true }),
    h(
      'button.top',
      { type: 'button', id: 'bellbutton', title: 'Waiting for you', 'aria-label': `Waiting for you: ${f.needs}`, 'aria-expanded': String(!$('bell').hidden), onclick: toggleBell },
      icon('Bell', 14),
      f.needs > 0 && h('span.badge', null, String(f.needs)),
    ),
    h('div.captions', null, caption('Minimize', () => appWindow().minimize(), 'min'), caption('Maximize', () => appWindow().toggleMaximize(), 'max'), caption('Close', () => appWindow().close(), 'x', 'quit')),
  );

  const nav = f.extensions ? [...NAV, ['extensions', 'Extensions', '']] : NAV;
  show(
    $('nav'),
    nav.map(([id, label, keys]) => h('button.item', { type: 'button', 'aria-current': state.page === id && 'page', onclick: () => go(id) }, label, h('span.muted', null, keys))),
  );
  const list = visible();
  show(
    $('sessions'),
    !list.length && h('p.faint.none', null, f.loading ?? 'No Claude Code sessions yet. Start one in a terminal or with + and it shows up here.'),
    list.map((s) => {
      const [tone, ink] = TONES[s.state];
      return h(
        'button.session',
        { type: 'button', key: s.file, title: s.tip, 'aria-current': s.file === state.file && 'true', onclick: () => openSession(s.file) },
        dot(tone, s.state === 'needs'),
        h('span.trim', null, s.title),
        h('span.faint', null, s.age),
        h('span.sub.trim', null, h('span', { class: `fg-${ink}` }, s.stateText), ` · ${s.project}`),
      );
    }),
  );
  show($('hidedone'), h('label.check', null, h('input', { type: 'checkbox', checked: f.hideDone, onchange: toggleHideDone }), 'Hide done sessions everywhere'));

  const pressed = (on) => ({ 'aria-pressed': String(on) });
  show(
    $('tools'),
    h('button.btn.searchbox', { type: 'button', onclick: openPalette }, icon('Search', 12), h('span.grow', null, 'Search or run a command'), h('span.faint', null, 'Ctrl+K')),
    button([icon('EyeOff'), 'Hide private info'], toggleRedact, { ...pressed(f.redact), title: 'Hide titles, prompts, commands, paths and project names (Ctrl+Shift+H)' }),
    button(icon('Mini'), () => call('toggle_mini'), { title: 'Mini window: always on top, answer from it (Ctrl+M)', 'aria-label': 'Mini window' }),
    button(icon('Moon'), toggleDark, { ...pressed(state.dark), title: 'Dark theme (Ctrl+Shift+D)', 'aria-label': 'Dark theme' }),
  );
  show(
    $('status'),
    h('span.row', null, dot(f.hooksOn ? 'green' : 'done-dot'), f.liveText),
    h('span', null, f.answeringText),
    h('span.trim.grow', null, f.defaultsText),
    f.loading && h('span', null, f.loading),
    h('span', null, f.planText),
  );
  drawTitle();
  drawBell();
}

function drawTitle() {
  const [title, sub] = pages[state.page].title();
  show($('title'), h('h1.trim', null, title), h('span.muted.trim', null, sub));
}

function drawBell() {
  const f = state.frame;
  if ($('bell').hidden) return;
  show(
    $('bell'),
    h('h2', null, 'Waiting for you'),
    f.pending.map((p) =>
      h('div.prompt', { key: p.id }, h('div.row', null, dot('accent', true), h('b.trim', null, p.title), h('span.muted.trim', null, p.ask)), h('code.code.trim', null, p.detail), h('div.row', null, promptButtons(p))),
    ),
    !f.needs && h('p.muted', null, 'Nothing is waiting for you.'),
    f.bellNote && h('p.faint', null, f.bellNote),
  );
}
function toggleBell() {
  $('bell').hidden = !$('bell').hidden;
  drawFrame();
}
function closePopups() {
  for (const id of ['palette', 'new']) if ($(id).open) $(id).close();
  $('bell').hidden = true;
  openMenu = null;
}

// ---------- keys and events ----------

const KEYS = {
  'ctrl+k': openPalette,
  'ctrl+n': openNew,
  'ctrl+1': () => go('overview'),
  'ctrl+2': () => go('session'),
  'ctrl+3': () => go('reports'),
  'ctrl+4': () => go('search'),
  'ctrl+,': () => go('settings'),
  'ctrl+m': () => call('toggle_mini'),
  'ctrl+/': () => toast(true, SHORTCUTS),
  'ctrl+shift+d': toggleDark,
  'ctrl+shift+h': toggleRedact,
};
// keys a web page would act on, and an app shouldn't
const BROWSER_KEYS = ['ctrl+r', 'ctrl+shift+r', 'f5', 'ctrl+p', 'ctrl+f', 'ctrl+g', 'ctrl+j', 'ctrl+u', 'f3', 'f7'];
addEventListener('keydown', (e) => {
  if (!state.frame) return;
  const name = `${e.ctrlKey || e.metaKey ? 'ctrl+' : ''}${e.shiftKey ? 'shift+' : ''}${e.key.toLowerCase()}`;
  const run = KEYS[name];
  if (run && !$('confirm').open) {
    e.preventDefault();
    run();
  } else if (BROWSER_KEYS.includes(name)) e.preventDefault();
  else if (e.key === 'Escape' && !document.querySelector('dialog[open]')) {
    if (openMenu) setMenu(null);
    else if (!$('bell').hidden) toggleBell();
    else pages[state.page].escape?.();
  }
});
addEventListener('contextmenu', (e) => {
  if (!e.target.closest('input, textarea, .select')) e.preventDefault();
});
addEventListener('pointerdown', (e) => {
  if (openMenu && !e.target.closest('.menubar')) setMenu(null);
  if (!$('bell').hidden && !e.target.closest('#bell, #bellbutton')) toggleBell();
  // a click beside a dialog closes it, except a question that needs an answer
  if (e.target.matches('dialog:not(#confirm)')) e.target.close();
});
document.addEventListener('visibilitychange', refresh);
matchMedia('(prefers-color-scheme: dark)').addEventListener('change', refresh);

on('changed', refresh);
on('toast', (t) => toast(t.ok, t.message, LINKS[t.link]));
on('go', (to) => follow(to));
/** Opens what the tray, the mini window or a notification asked for. */
function follow(to) {
  const p = state.frame.pending.find((x) => x.id === to?.prompt);
  if (p) openPrompt(p, to.deny);
  else if (to?.file) openSession(to.file);
}

document.body.classList.add(/Windows/.test(navigator.userAgent) ? 'windows' : /Mac/.test(navigator.userAgent) ? 'mac' : 'linux');
setInterval(tickAsked, 1000);
// "2 min ago" and the like move on even when nothing happens
setInterval(refresh, 15000);

(async () => {
  await refresh();
  if (!state.frame) return reportError('The first page had nothing to show');
  follow(await call('take_go'));
})();
