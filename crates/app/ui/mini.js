// The mini window: plan usage, and every running session with its prompt.
import { applyTheme, button, call, dot, h, on, primary, show, throttled, TONES } from './lib.js';

const root = document.getElementById('mini');

const refresh = throttled(async () => {
  const [f, u] = await Promise.all([call('frame'), call('usage')]);
  applyTheme(f.theme);
  const live = f.sessions.filter((s) => s.live || s.pending);
  show(
    root,
    h('div.row', null, h('span.serif', null, u.dial.percent), h('div', null, h('div.muted', null, u.dial.label), h('div.faint.trim', null, u.dial.reset))),
    !live.length && h('p.muted', null, "Nothing running. You'll get a notification when a session needs you."),
    live.map((s) => {
      const [tone, ink] = TONES[s.state];
      return h(
        'section.pane',
        { key: s.file, class: s.state === 'needs' ? 'need-bg' : '' },
        h(
          'button.plain',
          { type: 'button', title: 'Open in the main window', onclick: () => call('show_main', { go: { file: s.file } }) },
          h('div.row', null, dot(tone, s.state === 'needs'), h('span.trim.grow', null, s.title), h('span', { class: `fg-${ink}` }, s.stateText)),
          h('div.note.trim', null, s.note),
        ),
        s.pending &&
          h('div.row.answer', null, primary('Allow once', () => call('answer', { id: s.pending, how: 'once' })), button('Deny…', () => call('show_main', { go: { prompt: s.pending, deny: true } }))),
      );
    }),
  );
}, 200);

new ResizeObserver(() => call('fit_mini', { height: root.scrollHeight })).observe(root);
addEventListener('keydown', (e) => e.key === 'Escape' && call('toggle_mini'));
addEventListener('contextmenu', (e) => e.preventDefault());
on('changed', refresh);
setInterval(refresh, 15000);
refresh();
