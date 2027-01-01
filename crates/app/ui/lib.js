// Small helpers every page uses: building elements, updating them in place, and talking to the Rust side.
import { icons } from './icons.js';

const tauri = window.__TAURI__;
export const appWindow = () => tauri.window.getCurrentWindow();
export const on = (event, run) => tauri.event.listen(event, (e) => run(e.payload));

/** Calls a command in commands.rs. */
export async function call(name, args) {
  try {
    return await tauri.core.invoke(name, args);
  } catch (e) {
    reportError(`${name}: ${e}`);
    throw e;
  }
}

/** Keeps an error for ~/.overseer/errors.log. */
export function reportError(message) {
  tauri.core.invoke('page_error', { message: String(message) }).catch(() => {});
}
addEventListener('error', (e) => reportError(`${e.message} (${e.filename}:${e.lineno})`));
addEventListener('unhandledrejection', (e) => reportError(e.reason?.stack ?? e.reason));

// ---------- elements ----------

/** h('div.card', { onclick, title, key }, children…). Empty children are left out; text is never read as HTML. */
export function h(tag, props, ...children) {
  const [name, ...classes] = tag.split('.');
  const el = document.createElement(name || 'div');
  if (classes.length) el.className = classes.join(' ');
  return fill(el, props, children);
}

function fill(el, props, children) {
  for (const [k, v] of Object.entries(props ?? {})) {
    if (v === null || v === undefined || v === false) continue;
    if (k === 'key') el.key = v;
    else if (k === 'class') el.classList.add(...v.split(' ').filter(Boolean));
    else if (typeof v === 'function') {
      el[k] = v;
      (el.handlers ??= []).push(k);
    } else if (k === 'value' || k === 'checked') el[k] = v;
    else el.setAttribute(k, v === true ? '' : v);
  }
  el.append(...children.flat(Infinity).filter((c) => c !== null && c !== undefined && c !== false && c !== ''));
  // the options have to be there before one can be picked
  if (el.tagName === 'SELECT' && props?.value !== undefined) el.value = props.value ?? '';
  return el;
}

const SVG = 'http://www.w3.org/2000/svg';
export function svg(tag, attributes, ...children) {
  const el = document.createElementNS(SVG, tag);
  for (const [k, v] of Object.entries(attributes)) el.setAttribute(k, v);
  el.append(...children);
  return el;
}

export const icon = (name, size = 13) =>
  svg('svg', { viewBox: '0 0 24 24', width: size, height: size, class: 'icon', 'aria-hidden': 'true' }, svg('path', { d: icons[name] ?? icons.Tool }));

const typed = (el) => el.tagName === 'TEXTAREA' || (el.tagName === 'INPUT' && !['checkbox', 'radio'].includes(el.type));

/**
 * Makes `old` look like `next`, keeping elements that stay, so scroll positions, focus and typed text survive.
 * Typed text is only replaced by the page itself, never by a refresh.
 */
export function morph(old, next) {
  if (old.nodeType !== next.nodeType || old.nodeName !== next.nodeName || old.key !== next.key) {
    old.replaceWith(next);
    return next;
  }
  if (old.nodeType !== Node.ELEMENT_NODE) {
    if (old.data !== next.data) old.data = next.data;
    return old;
  }
  for (const { name } of [...old.attributes]) if (!next.hasAttribute(name) && !(name === 'open' && old.tagName === 'DIALOG')) old.removeAttribute(name);
  for (const { name, value } of next.attributes) if (old.getAttribute(name) !== value) old.setAttribute(name, value);
  for (const k of old.handlers ?? []) old[k] = null;
  for (const k of next.handlers ?? []) old[k] = next[k];
  old.handlers = next.handlers;
  if (!typed(old) && !old.hasAttribute('data-own')) morphChildren(old, next);
  if (old.type === 'checkbox' || old.type === 'radio') old.checked = next.checked;
  if (old.tagName === 'SELECT') old.value = next.value;
  return old;
}

function morphChildren(old, next) {
  const keyed = new Map();
  for (const c of old.childNodes) if (c.key !== undefined) keyed.set(c.key, c);
  let at = old.firstChild;
  for (const c of [...next.childNodes]) {
    const known = c.key !== undefined ? keyed.get(c.key) : undefined;
    if (known && known !== at) old.insertBefore(known, at);
    const current = known ?? at;
    if (!current || (!known && (current.key !== undefined || c.key !== undefined))) {
      old.insertBefore(c, at);
      continue;
    }
    at = morph(current, c).nextSibling;
  }
  while (at) {
    const gone = at;
    at = at.nextSibling;
    gone.remove();
  }
}

/** Shows `children` in `el`, changing only what differs. */
export function show(el, ...children) {
  morphChildren(el, h('div', null, ...children));
}

// ---------- pieces used on several pages ----------

export const dot = (tone, pulse) => h('i.dot', { class: `bg-${tone}${pulse ? ' pulse' : ''}`, 'aria-hidden': 'true' });
export const meter = (fraction, tone = 'accent', size = '') =>
  h('div.meter', { class: size }, h('div', { class: `bg-${tone}`, style: `width:${Math.min(1, Math.max(0, fraction)) * 100}%` }));

export const button = (label, onclick, props) => h('button.btn', { type: 'button', onclick, ...props }, label);
export const primary = (label, onclick, props) => button(label, onclick, { ...props, class: 'primary' });
export const danger = (label, onclick, props) => button(label, onclick, { ...props, class: 'danger' });
export const link = (label, onclick, props) => button(label, onclick, { ...props, class: 'link' });

/** A row of choices where one is picked: [[value, label], …]. */
export function segmented(options, value, pick, label, small) {
  return h(
    'div.segmented',
    { role: 'radiogroup', 'aria-label': label, class: small ? 'small' : '', onkeydown: arrows },
    options.map(([v, text]) => {
      const mine = (v ?? null) === (value ?? null);
      return h('button', { type: 'button', role: 'radio', 'aria-checked': String(mine), tabindex: mine ? 0 : -1, onclick: () => mine || pick(v, text) }, text);
    }),
  );
}

/** Arrow keys move between the choices of a group. */
export function arrows(e) {
  const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key];
  if (!step) return;
  const all = [...e.currentTarget.querySelectorAll('[role=radio],[role=tab],[role=option]')];
  const to = all[all.indexOf(document.activeElement) + step];
  if (to) {
    to.focus();
    e.preventDefault();
  }
}

export const bars = (list, tone = () => 'accent') =>
  list.map((b) =>
    h(
      'div.bar',
      { title: b.tip },
      h('div.split', null, h('span.row', null, b.icon && h('span', { class: `fg-${tone(b)}` }, icon(b.icon, 11)), h('span.trim', null, b.label)), h('b', null, b.value)),
      meter(b.fraction, tone(b)),
    ),
  );

/** "asked 12 s ago", kept current by tickAsked(). */
export const asked = (at) => h('span.faint', { 'data-asked': at }, askedText(at));
function askedText(at) {
  const s = Math.max(0, Math.floor((Date.now() - at) / 1000));
  return `asked ${s < 60 ? `${s} s` : `${Math.floor(s / 60)} min`} ago`;
}
export function tickAsked() {
  for (const el of document.querySelectorAll('[data-asked]')) el.textContent = askedText(Number(el.dataset.asked));
}

/** Colours per state: [dot, text]. */
export const TONES = { needs: ['accent', 'need-fg'], working: ['work-dot', 'work-fg'], idle: ['green', 'green'], active: ['done-dot', 'muted'], ended: ['done-dot', 'muted'] };
export const ROLES = { You: 'accent', Claude: 'green', Tool: 'blue' };

export function applyTheme(theme) {
  const dark = theme === 'dark' || (theme !== 'light' && matchMedia('(prefers-color-scheme: dark)').matches);
  document.documentElement.dataset.theme = dark ? 'dark' : 'light';
  return dark;
}

/** Runs `job` soon, never twice at the same time, and at most every `gap` ms. */
export function throttled(job, gap) {
  let busy = false;
  let again = false;
  return async function run() {
    if (busy) {
      again = true;
      return;
    }
    busy = true;
    try {
      await job();
    } catch (e) {
      reportError(e?.stack ?? e);
    }
    setTimeout(() => {
      busy = false;
      if (again) {
        again = false;
        run();
      }
    }, gap);
  };
}
