// One session: its prompt, what it is doing, the log or the conversation, and details on the right.
import { act, answer, confirm, promptOf, redraw, selected, state } from './app.js';
import { asked, bars, button, call, danger, dot, h, icon, link, meter, primary, ROLES, TONES } from './lib.js';

const FORKS = [['fable', 'Fable'], ['opus', 'Opus'], ['sonnet', 'Sonnet'], ['haiku', 'Haiku']];
const local = { conversation: null, deny: null, scope: 'project', fork: 'fable', focused: null };

export function title() {
  const s = selected();
  return s ? [s.title, `${state.detail?.stateText ?? s.stateText}${state.detail ? ` · ${state.detail.model}` : ''}`] : ['Session', ''];
}

export async function open({ deny, conversation } = {}) {
  local.deny = deny ?? null;
  local.conversation = null;
  local.focused = null;
  if (conversation) await readConversation();
}

export async function update() {
  const file = state.file;
  const detail = file && (await call('session', { file }));
  if (file === state.file) state.detail = detail;
}

export function escape() {
  if (local.deny) {
    local.deny = null;
    redraw();
  }
}

/** A new prompt gets the focus, so A and D work straight away. */
export function drawn() {
  const p = promptOf(selected());
  const want = p && `${p.id}${local.deny === p.id}`;
  if (want === local.focused) return;
  local.focused = want;
  if (!p || document.querySelector('dialog[open]')) return;
  document.querySelector(local.deny === p.id ? '#denynote' : '#permission')?.focus();
}

// ---------- actions ----------

const one = (file, what) => act('session_action', { file, what });

export async function resume(s) {
  if (s.live && !(await confirm('This session is still open somewhere else. Resume it in a terminal anyway?', 'Resume'))) return;
  one(s.file, 'resume');
}
export const forkCopy = (s) => act('fork', { file: s.file, model: local.fork });
export async function stop(s) {
  const d = state.detail?.file === s.file ? state.detail : await call('session', { file: s.file });
  if (!d?.canStop) return;
  const text = `Stop "${d.title}"?\n\nOverseer asks Claude Code (pid ${d.pid}) to stop and only force-closes it if it doesn't respond. The conversation stays on disk and can be resumed.`;
  if (await confirm(text, 'Stop session')) one(s.file, 'stop');
}
async function readConversation() {
  const file = state.file;
  const items = await call('read_conversation', { file });
  if (file === state.file) local.conversation = items;
  redraw();
}

// ---------- the page ----------

export function view() {
  const s = selected();
  const d = state.detail;
  if (!s) return h('p.muted.none', { key: 'none' }, 'No Claude Code sessions found yet. Start one and it shows up here.');
  const prompt = promptOf(s);
  return h(
    'div.columns',
    { key: `session ${s.file}` },
    h('div.scroll.stack', null, prompt ? permission(prompt) : d && now(d), d && (local.conversation ? conversation() : log(d))),
    h('aside.panel.scroll', null, d && inspector(s, d)),
  );
}

function permission(p) {
  const denying = local.deny === p.id;
  const setDeny = (on) => {
    local.deny = on ? p.id : null;
    redraw();
  };
  const deny = () => {
    const note = document.getElementById('denynote')?.value;
    local.deny = null;
    answer(p, 'deny', note);
  };
  const keys = (e) => {
    if (denying || e.ctrlKey || e.altKey || e.metaKey || e.target.matches('input, select')) return;
    if (e.key === 'a' || e.key === 'A') answer(p, 'once');
    else if (e.key === 'd' || e.key === 'D') {
      e.preventDefault(); // or the letter lands in the note
      setDeny(true);
    }
  };
  return h(
    'section.need',
    { key: p.id, id: 'permission', tabindex: -1, 'aria-label': 'Permission request', onkeydown: keys },
    h('div.split', null, h('div.row', null, dot('accent', true), h('b', null, `Claude ${p.ask}`)), asked(p.asked)),
    h('code.code.select', null, p.detail),
    p.reason && h('p.fg-fg2', null, `Reason given: ${p.reason}`),
    denying
      ? [
          h('h2', null, 'Tell Claude what to do instead (optional)'),
          h('input', { type: 'text', id: 'denynote', placeholder: 'e.g. run only the settings tests', 'aria-label': 'Tell Claude what to do instead', onkeydown: (e) => e.key === 'Enter' && deny() }),
          h('div.row', null, primary('Deny and send', deny), button('Back', () => setDeny(false))),
        ]
      : h(
          'div.row.wrap',
          null,
          primary(['Allow once', h('kbd', null, 'A')], () => answer(p, 'once')),
          button(['Always allow', h('code.trim.rule', null, p.rule)], () => answer(p, local.scope), { title: 'Claude Code adds this rule to the settings file you pick' }),
          h(
            'label.row',
            null,
            'saved to',
            h('select', { value: local.scope, 'aria-label': 'Where to save the rule', onchange: (e) => (local.scope = e.target.value) }, h('option', { value: 'project' }, 'this project only'), h('option', { value: 'everywhere' }, 'all my projects')),
          ),
          button(['Deny…', h('kbd', null, 'D')], () => setDeny(true)),
        ),
    h(
      'p.faint',
      null,
      "This prompt reached Overseer through its permission hook. If you don't answer here in time, Claude Code asks in the terminal as usual. This project = .claude/settings.local.json; all projects = ~/.claude/settings.json.",
    ),
  );
}

function now(d) {
  const [tone, ink] = d.stopping ? ['accent', 'need-fg'] : TONES[d.state];
  return h('section.pane.now', { key: 'now' }, h('div.row', null, dot(tone), h('b', { class: `fg-${ink}` }, d.stateText)), h('div', null, h('b.trim', null, d.head), h('p.fg-fg2.clamp', null, d.detail), h('p.faint', null, d.source)));
}

const LOG_TONES = { tool: 'blue', you: 'accent', claude: 'green', error: 'red' };
function log(d) {
  const key = (name, tone) => h('span.row', null, dot(tone), name);
  return h(
    'section.pane',
    { key: 'log' },
    h('header.split', null, h('h2', null, 'Log · newest first'), h('div.row.legend', null, key('tool', 'blue'), key('you', 'accent'), key('Claude', 'green'), key('error', 'red'), link('Read the conversation', readConversation))),
    d.log.map((e) => [
      e.day && h('h3', null, e.day),
      h('div.event', null, h('span.mono.muted', null, e.time), h('span', { class: `fg-${LOG_TONES[e.kind]}` }, icon(e.icon, 11)), h('b', null, e.name), h('span.trim.fg-fg2', { class: e.mono ? 'mono' : '', title: e.detail }, e.detail)),
    ]),
  );
}

function conversation() {
  const back = () => {
    local.conversation = null;
    redraw();
  };
  return h(
    'section.pane',
    { key: 'conversation' },
    h('header.split', null, h('h2', null, 'Conversation'), link('Back to the log', back)),
    local.conversation.map((c) => h('article', { class: `edge-${ROLES[c.role]}` }, h('div.row', null, h('b', null, c.who), h('span.mono.muted', null, c.time)), h('div.select.said', null, c.text))),
  );
}

function inspector(s, d) {
  const row = (name, value, tip) => [h('dt', null, name), h('dd.trim', { title: tip }, value)];
  return [
    h(
      'section',
      null,
      h('h2', null, 'Details'),
      h(
        'dl',
        null,
        row('Project', d.project, d.cwd),
        row('Model', d.model, d.modelId),
        row('Started', d.started),
        row('Ran for', d.elapsed),
        row('Tokens', d.tokens, d.cost),
        row('Tool calls · errors', [`${d.toolCalls} · `, h('span', { class: d.errors ? 'fg-red' : 'fg-faint' }, String(d.errors))]),
      ),
      h('div.split', null, h('span.muted', null, d.contextText), h('span.fg-fg2', null, d.contextLeft)),
      meter(d.context, d.contextTone, 'tall'),
      h('p.faint', null, d.contextSource),
    ),
    h(
      'section.actions',
      null,
      h('h2', null, 'Actions'),
      button('Resume in terminal', () => resume(d)),
      button('Open in Claude desktop app', () => one(s.file, 'desktop')),
      h(
        'div.row',
        null,
        h('select.grow', { value: local.fork, 'aria-label': 'Model for the copy', onchange: (e) => (local.fork = e.target.value) }, FORKS.map(([v, t]) => h('option', { value: v }, t))),
        button('Continue as copy', () => forkCopy(s), { title: 'Opens a terminal with a copy of this conversation (--fork-session) on the model you pick. The original is untouched.' }),
      ),
      h('div.row', null, button('Open folder', () => one(s.file, 'folder'), { class: 'grow' }), button('Show transcript', () => one(s.file, 'transcript'), { class: 'grow' })),
      d.canStop && danger('Stop gently…', () => stop(s)),
      d.stopping && h('p.fg-need-fg.center', null, 'Stopping after the current step…'),
    ),
    d.filesChanged > 0 &&
      h(
        'section',
        null,
        h('h2', null, `Files changed · ${d.filesChanged}`),
        d.files.map((f) => h('button.file', { type: 'button', title: f.path, onclick: () => call('show_changed_file', { file: s.file, index: f.index }) }, h('span.mono.trim', null, f.name), h('span.mono.fg-blue', null, f.count))),
      ),
    d.subagents.length > 0 && h('section', null, h('h2', null, 'Subagents'), d.subagents.map((a) => h('div.subagent', { title: a.title }, h('div.trim', null, a.title), h('div.faint', null, a.meta)))),
    h('section', null, h('h2', null, 'Tools used'), bars(d.tools, () => 'blue'), !d.tools.length && h('p.faint', null, 'No tool calls yet.')),
    d.mcp.length > 0 && h('section', null, h('h2', null, 'MCP servers and connectors'), bars(d.mcp, () => 'teal')),
    h('section', null, h('h2', null, 'Skills used'), h('div.row.wrap', null, d.skills.map((t) => h('span.chip', null, t))), !d.skills.length && h('p.faint', null, 'None in this session.'), h('p.faint', null, d.skillsAvailable)),
  ];
}
