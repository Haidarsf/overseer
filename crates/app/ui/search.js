// Search in every conversation on this computer.
import { openSession, redraw } from './app.js';
import { call, h, ROLES } from './lib.js';

const local = { query: '', busy: false, status: 'Search every conversation on this machine: prompts, replies and tool calls.', results: [], timer: 0 };
export const title = () => ['Search conversations', ''];

export function open({ query } = {}) {
  if (query === undefined) return;
  const box = document.getElementById('query');
  if (box) box.value = query;
  local.query = query;
  run();
}
/** The cursor goes to the field when the page opens. */
export function drawn() {
  const box = document.getElementById('query');
  if (box.dataset.seen) return;
  box.dataset.seen = true;
  box.focus();
}

async function run() {
  clearTimeout(local.timer);
  const q = local.query.trim();
  if (q.length < 2) {
    Object.assign(local, { busy: false, results: [], status: 'Type at least two characters.' });
    return redraw();
  }
  Object.assign(local, { busy: true, results: [], status: 'Searching…' });
  redraw();
  const r = await call('search', { query: q });
  if (r && q === local.query.trim()) {
    Object.assign(local, { busy: false, ...r });
    redraw();
  }
}
function type(e) {
  local.query = e.target.value;
  clearTimeout(local.timer);
  local.timer = setTimeout(run, 450);
}

export function view() {
  return h(
    'div.searchpage',
    { key: 'search' },
    h('input', { type: 'text', id: 'query', 'data-seen': document.getElementById('query')?.dataset.seen, value: local.query, placeholder: 'Search prompts, replies and tool calls…', 'aria-label': 'Search conversations', oninput: type }),
    h('div.row', { role: 'status' }, local.busy && h('i.busy'), h('span.muted', null, local.status)),
    h(
      'div.scroll',
      null,
      local.results.map((r) =>
        h(
          'button.result',
          { type: 'button', onclick: () => openSession(r.file, { conversation: true }) },
          h('div.split', null, h('span.row', null, h('b', { class: `fg-${ROLES[r.role]}` }, r.role), h('b.trim', null, r.title)), h('span.faint', null, r.when)),
          h('div.muted', null, r.snippet),
        ),
      ),
    ),
  );
}
