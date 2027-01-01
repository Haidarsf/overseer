// Panels from ~/.overseer/extensions. Each is a page in a sandboxed frame: no files, no network, none of Overseer's commands.
import { state, toast } from './app.js';
import { call, h } from './lib.js';

let names = [];
const frames = new Map();
export const title = () => ['Extensions', ''];
export async function update() {
  names = await call('list_extensions');
  for (const name of names) tell(name);
}

const address = (name) => {
  const root = document.body.classList.contains('windows') ? 'http://overseer-ext.localhost/' : 'overseer-ext://localhost/';
  return `${root}${encodeURIComponent(name)}/index.html`;
};

/** Sends the session list, with private info already hidden if that is on. Nothing else ever goes to an extension. */
function tell(name) {
  const sessions = state.frame.sessions.map((s) => ({ title: s.title, project: s.project, state: s.state, live: s.live, note: s.note, context: s.context, tokens: s.tokens }));
  const message = { type: 'sessions', theme: state.dark ? 'dark' : 'light', sessions };
  // a sandboxed page has no origin of its own to name here
  frames.get(name)?.contentWindow?.postMessage(message, '*');
}
addEventListener('message', (e) => {
  for (const [name, frame] of frames) {
    if (e.source !== frame.contentWindow || typeof e.data?.toast !== 'string') continue;
    toast(e.data.ok !== false, `${name}: ${e.data.toast.slice(0, 300)}`);
  }
});

export function view() {
  const panel = (name) => {
    const frame = h('iframe', { sandbox: 'allow-scripts', src: address(name), title: name, onload: (e) => (frames.set(name, e.target), tell(name)) });
    return h('section.card', { key: name }, h('h2', null, name), frame);
  };
  return h('div.scroll.stack', { key: 'extensions' }, names.map(panel), !names.length && h('p.muted', null, 'No extensions in ~/.overseer/extensions.'));
}
