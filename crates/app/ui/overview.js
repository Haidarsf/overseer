// Every session with its prompt, the last 24 hours, and plan usage.
import { openSession, promptButtons, promptOf, setConfig, state, visible } from './app.js';
import { bars, call, dot, h, meter, segmented, svg, TONES } from './lib.js';

let data = null;
export const title = () => ['Overview', state.frame.sub];
export async function update() {
  data = await call('overview');
}

export function view() {
  return h('div.columns', { key: 'overview' }, h('div.scroll', null, table(), data && activity(data)), h('aside.panel.scroll', null, data && usage(data.usage)));
}

function table() {
  const list = visible();
  return h(
    'div.table',
    null,
    h('div.head', null, ['Status', 'Session', 'Doing now', 'Context', 'Tokens'].map((t) => h('span', null, t))),
    !list.length && h('p.muted.none', null, state.frame.loading ?? 'No sessions to show. Start Claude Code in a terminal, or press Ctrl+N.'),
    list.map((s) => {
      const [tone, ink] = TONES[s.state];
      const prompt = promptOf(s);
      return h(
        'div.line',
        { key: s.file, class: s.state === 'needs' ? 'need-bg' : '' },
        h(
          'button.cells',
          { type: 'button', title: s.tip, onclick: () => openSession(s.file) },
          h('span.row', null, dot(tone, s.state === 'needs'), h('b', { class: `fg-${ink}` }, s.stateText)),
          h('span.trim', null, s.title, h('span.project', null, s.project)),
          h('span.trim.fg-fg2', null, s.note),
          h('span.row', null, meter(s.context, 'fg2', 'grow'), h('span.mono.percent', null, s.contextText)),
          h('span.mono.right', null, s.tokens),
        ),
        prompt && h('div.answer', null, h('code.code.trim', null, prompt.detail), promptButtons(prompt)),
      );
    }),
  );
}

function activity(d) {
  return h(
    'section.activity',
    null,
    h('div.split', null, h('h2', null, 'Activity · last 24 hours'), h('span.row.fg-fg2', null, h('i.square.bg-work-dot'), 'new tokens per hour')),
    h('div.chart', { role: 'img', 'aria-label': d.today }, d.hours.map((c) => h('div.column', { title: c.tip }, h('i', { class: c.fraction ? 'bg-work-dot' : 'bg-track', style: `height:${Math.max(2, c.fraction * 84)}px` })))),
    h('div.chart.labels', { 'aria-hidden': 'true' }, d.hours.map((c) => h('span', null, c.label))),
    h('p.fg-fg2', null, d.today),
    h(
      'div.three',
      null,
      h('div', null, h('h2', null, 'Models · 7 days, by model calls'), bars(d.models, () => 'accent')),
      h('div', null, h('h2', null, 'Tools · 7 days'), bars(d.tools, () => 'work-dot')),
      h('div', null, h('h2', null, 'Skills used · 7 days'), bars(d.skills, () => 'green'), !d.skills.length && h('p.faint', null, 'No skills used this week.')),
    ),
  );
}

function ring(fraction, tone) {
  const r = 84;
  const around = 2 * Math.PI * r;
  const circle = (more) => svg('circle', { cx: 90, cy: 90, r, fill: 'none', 'stroke-width': 12, ...more });
  const part = Math.min(1, Math.max(0, fraction)) * around;
  return svg(
    'svg',
    { viewBox: '0 0 180 180', width: 180, height: 180, 'aria-hidden': 'true' },
    circle({ stroke: 'var(--track)' }),
    circle({ stroke: `var(--${tone})`, 'stroke-dasharray': `${part} ${around}`, 'stroke-linecap': 'round', transform: 'rotate(-90 90 90)', visibility: part > 0 ? 'visible' : 'hidden' }),
  );
}

function usage(u) {
  const { dial } = u;
  return [
    h('section.split', null, h('h2', null, 'Plan usage'), segmented([['5h', '5 hours'], ['week', 'Week']], u.window, (w) => setConfig('UsageWindow', w), 'Usage window', true)),
    h('div.dial', null, h('div.ring', null, ring(dial.fraction, dial.tone), h('div', null, h('div.serif', null, dial.percent), h('div.muted', null, dial.label))), h('p.fg-fg2', null, dial.reset)),
    h(
      'div.usedby',
      null,
      h('h2.fg-fg2', null, u.usedByTitle),
      u.usedBy.map((x) => h('div.bar', null, h('div.split', null, h('span.trim', null, x.name), h('span.mono', null, x.share)), meter(x.fraction, dial.tone))),
      h('p.faint', null, dial.note),
    ),
  ];
}
