// Tokens and API-equivalent cost over time.
import { act, redraw } from './app.js';
import { button, call, h, icon, meter, segmented } from './lib.js';

const RANGES = [[7, '7 days'], [30, '30 days'], [90, '90 days'], [0, 'All time']];
const GROUPS = [['day', 'By day'], ['project', 'By project'], ['model', 'By model'], ['session', 'By session']];
const pick = { days: 30, group: 'day' };
let data = null;

export const title = () => ['Reports', 'tokens and API-equivalent cost'];
export async function update() {
  const asked = { ...pick };
  const d = await call('report', asked);
  if (asked.days === pick.days && asked.group === pick.group) data = d;
}
async function choose(change) {
  Object.assign(pick, change);
  await update();
  redraw();
}

export function view() {
  const total = (name, value, note, tone) => h('div.card', null, h('h2', null, name), h('div.serif', { class: tone }, value), note && h('div.muted', null, note));
  return h(
    'div.scroll.stack',
    { key: 'reports' },
    h('p.muted', null, "Cost is the API-equivalent price from your editable price table. Subscription plans aren't billed per token."),
    h(
      'div.row.wrap',
      null,
      segmented(RANGES, pick.days, (days) => choose({ days }), 'Time range'),
      segmented(GROUPS, pick.group, (group) => choose({ group }), 'Group by'),
      button([icon('Download', 12), 'Export CSV'], () => act('export_csv', { ...pick })),
      button('Edit prices', () => call('open_place', { place: 'prices' })),
      button('Reload prices', () => act('reload_prices')),
    ),
    data && [
      data.note && h('p.muted', null, data.note),
      h('div.three', null, total('Tokens', data.tokens, 'excl. cache reads'), total('Model calls', data.calls), total('API-equivalent cost', data.cost, null, 'fg-accent2')),
      h(
        'table.card',
        null,
        h('thead', null, h('tr', null, [data.header, 'Calls', 'Tokens', 'Output', 'Cache reads', 'Cost'].map((t) => h('th', null, t)))),
        h(
          'tbody',
          null,
          data.rows.map((r) => [
            h('tr', null, h('td.trim', { title: r.key }, r.key), h('td', null, r.calls), h('td', null, h('b', null, r.tokens)), h('td', null, r.output), h('td.muted', null, r.cacheReads), h('td.fg-accent2', null, r.cost)),
            h('tr.meters', { 'aria-hidden': 'true' }, h('td', { colspan: 6 }, meter(r.fraction))),
          ]),
        ),
      ),
    ],
  );
}
