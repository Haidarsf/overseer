// Settings: Claude Code's own settings, what Overseer adds to them, and Overseer's preferences.
import { act, confirm, go, redraw, refresh, setConfig, state, toast } from './app.js';
import { arrows, button, call, danger, h, icon, link, meter, primary, segmented } from './lib.js';

const TABS = [
  ['model', 'Model and effort'], ['permissions', 'Permissions'], ['live', 'Live data'], ['skills', 'Skills'], ['plugins', 'Plugins'], ['mcp', 'MCP servers'], ['presets', 'Presets'],
  ['window', 'Notifications and window'], ['privacy', 'Privacy and backups'], ['rules', 'Rules, hooks and files'], ['updates', 'Updates'],
];
const MODELS = [
  [null, 'Plan default', 'whatever your plan picks'], ['fable', 'Fable', 'most capable'], ['opus', 'Opus', 'deep, long work'],
  ['sonnet', 'Sonnet', 'everyday all-rounder'], ['haiku', 'Haiku', 'quick and light'], ['opusplan', 'Opus plan mode', 'Opus plans, Sonnet does the work'],
];
const EFFORTS = [[null, 'Model default'], ['low', 'Low'], ['medium', 'Medium'], ['high', 'High'], ['xhigh', 'Extra high']];
const MODES = [
  [null, 'Ask first', 'Claude asks before each action that needs permission'],
  ['acceptEdits', 'Accept edits', 'File edits go ahead; commands still ask'],
  ['plan', 'Plan', 'Claude plans and changes nothing'],
  ['auto', 'Auto', "Claude Code's safety classifier decides what runs without asking"],
  ['dontAsk', "Don't ask", "Only tools you've already allowed run; everything else is refused"],
];
const STYLES = [[null, 'Default'], ['Explanatory', 'Explanatory'], ['Learning', 'Learning']];
const WAITS = [[30, '30 s'], [60, '1 min'], [120, '2 min'], [300, '5 min']];
const THEMES = [['system', 'Match the system'], ['light', 'Light'], ['dark', 'Dark']];
const SKILL_STATES = [['on', 'On'], ['name-only', 'Name only'], ['user-invocable-only', 'Only via /command'], ['off', 'Off']];
const TRANSPORTS = [['stdio', 'Command (stdio)'], ['http', 'HTTP'], ['sse', 'SSE']];
const SCOPES = [['user', 'All projects (user)'], ['local', 'This machine, one project (local)'], ['project', 'Shared with the repo (project)']];

const local = { tab: 'model', plugins: null, pluginsLoading: false, filter: '', mcp: [], mcpLoading: false, transport: 'stdio', scope: 'user', folder: null, folders: [], memory: null, memoryText: '', memoryDirty: false };
/** The latest answer of the `settings_page` command. */
let data = null;

export const title = () => ['Settings', ''];
export async function update() {
  data = await call('settings_page');
  local.folder ??= data.start.folders[0];
  if (!data.memoryFiles.some((m) => m.file === local.memory)) await loadMemory(data.memoryFiles[0].file);
}
export function open({ tab } = {}) {
  if (tab) local.tab = tab;
}

// ---------- changing things ----------

/** Sets a default of Claude Code, with a button that puts the old value back. */
async function setDefault(what, value, label, old, id = null) {
  const undo = async () => {
    const back = await call('set_default', { what, value: old ?? null, id, label: '' });
    toast(back.ok, back.ok ? 'Changed back.' : back.message);
    refresh();
  };
  return act('set_default', { what, value, id, label }, { run: undo });
}
/** From the command palette. */
export async function useModel(id, name) {
  const now = await call('settings_page');
  if (now.model?.toLowerCase() === id) return toast(true, `${name} is already the default for new sessions.`);
  setDefault('model', id, name, now.model);
}
const value = (id) => document.getElementById(id).value.trim();
const clear = (...ids) => ids.forEach((id) => (document.getElementById(id).value = ''));
async function create(what, id) {
  if ((await act('create', { what, name: value(id) })).ok) clear(id);
}
async function ask(text, yes, name, args) {
  if (await confirm(text, yes)) return act(name, args);
}
const place = (name) => call('open_place', { place: name });

async function setStatusLine(on) {
  const replace = on && data.otherStatusLine;
  if (replace && !(await confirm(`You already have a status line:\n${replace}\n\nReplace it with Overseer's? (It shows model, context %, 5-hour and weekly use.)`, 'Replace'))) return redraw();
  act('set_live', { what: 'statusLine', on, replace: Boolean(replace) });
}

async function loadPlugins() {
  local.pluginsLoading = true;
  redraw();
  local.plugins = await call('plugins').finally(() => (local.pluginsLoading = false));
  redraw();
}
async function plugin(verb, p, question) {
  if (question && !(await confirm(question, verb === 'install' ? 'Install' : 'Uninstall'))) return;
  toast(true, `${{ install: 'Installing', uninstall: 'Uninstalling', enable: 'Enabling', disable: 'Disabling' }[verb]} ${p.name}…`);
  await act('plugin', { verb, id: p.id });
  loadPlugins();
}

async function checkMcp() {
  Object.assign(local, { mcp: [], mcpLoading: true });
  redraw();
  local.mcp = await call('mcp_list').finally(() => (local.mcpLoading = false));
  redraw();
}
async function addMcp() {
  const [name, target, args] = ['mcpname', 'mcptarget', 'mcpargs'].map(value);
  if (!name || !target) return toast(false, 'Give the server a name and a command or URL.');
  const question = `Add MCP server '${name}'?\n${local.transport}: ${target} ${args}\n\nMCP servers can run code and reach the network. Only add ones you trust.`;
  const r = await ask(question, 'Add', 'mcp_add', { name, transport: local.transport, scope: local.scope, target, args });
  if (!r?.ok) return;
  clear('mcpname', 'mcptarget', 'mcpargs');
  checkMcp();
}

async function browse() {
  const f = await call('pick_folder', { title: 'Folder for the new Claude session' });
  if (!f) return;
  local.folder = f;
  local.folders = [f];
  redraw();
}

async function loadMemory(file) {
  Object.assign(local, { memory: file, memoryText: (await call('memory_text', { file })) ?? '', memoryDirty: false });
  const box = document.getElementById('memory');
  if (box) box.value = local.memoryText;
}
async function saveMemory() {
  const r = await act('save_memory', { file: local.memory, text: local.memoryText });
  if (r.ok) local.memoryDirty = false;
  redraw();
}

// ---------- pieces ----------

const note = (...text) => h('div.notebox', null, text);
const faint = (text) => h('p.faint', null, text);
const h2 = (text) => h('h2', null, text);
const head = (text, extra) => h('div.split', null, h('h1', null, text), extra);

function choices(options, value, pick, label) {
  return h(
    'div.choices',
    { role: 'radiogroup', 'aria-label': label, onkeydown: arrows },
    options.map(([v, name, about]) => {
      const mine = v === (value?.toLowerCase?.() === v ? v : (value ?? null));
      return h('button.choice', { type: 'button', role: 'radio', 'aria-checked': String(mine), onclick: () => mine || pick(v, name) }, h('i.radio'), h('span', null, name), h('span.muted', null, about));
    }),
  );
}
function toggle(name, about, on, change, ...more) {
  return h('div.setting', null, h('div.grow', null, h('b', null, name), faint(about), more), h('input.switch', { type: 'checkbox', role: 'switch', 'aria-label': name, checked: on, onchange: (e) => change(e.target.checked) }));
}
const check = (label, key) => h('label.check', null, h('input', { type: 'checkbox', checked: data.config[key], onchange: (e) => setConfig(key, e.target.checked) }), label);
const input = (id, placeholder, label, props) => h('input.grow', { type: 'text', id, placeholder, 'aria-label': label, ...props });
function number(label, key, min, max, step) {
  const change = (e) => {
    const n = Math.round(Number(e.target.value));
    if (Number.isFinite(n)) setConfig(key, Math.min(max, Math.max(min, n)));
  };
  return h('label.split', null, label, h('input.number', { type: 'number', min, max, step, value: data.config[key], onchange: change }));
}
const onEnter = (run) => ({ onkeydown: (e) => e.key === 'Enter' && run() });

// ---------- sections ----------

const sections = {
  model() {
    const known = MODELS.some(([v]) => v === (data.model?.toLowerCase() ?? null));
    const custom = () => value('custommodel') && setDefault('model', value('custommodel'), value('custommodel'), data.model);
    return [
      head('Model and effort'),
      note(h('p', null, 'Saved to ~/.claude/settings.json and used by new sessions in every project, unless a project sets its own. Running sessions keep what they started with.'), data.overrides && h('b', null, data.overrides)),
      h2('Default model for new sessions'),
      choices(MODELS, data.model, (v, name) => setDefault('model', v, name, data.model), 'Default model'),
      h('div.row', null, input('custommodel', 'or type a model id, e.g. claude-opus-5-5', 'Custom model id', { value: known ? '' : data.model, ...onEnter(custom) }), button('Use this model', custom)),
      !known && faint(`Currently set to a custom model: ${data.model}`),
      h2('Effort, per model'),
      faint('Each model keeps its own effort. Higher effort thinks longer and uses more of your plan.'),
      data.efforts.map((e) => h('div.picker', null, h('span', null, e.label), segmented(EFFORTS, e.value, (v, name) => setDefault('effort', v, name, e.value, e.id), e.label))),
      h2('Output style'),
      segmented(STYLES, data.outputStyle, (v, name) => setDefault('outputStyle', v, name, data.outputStyle), 'Output style'),
      toggle('Extended thinking', 'Let Claude think before answering. Some models always think.', data.thinking, (on) => act('set_default', { what: 'thinking', value: on ? null : 'off', id: null, label: '' })),
      toggle('Spinner tips', 'Show tips in the terminal while Claude works.', data.spinnerTips, (on) => act('set_default', { what: 'spinnerTips', value: on ? null : 'off', id: null, label: '' })),
    ];
  },

  permissions: () => [
    head('Permissions'),
    h2('Default permission mode for new sessions'),
    choices(MODES, data.mode, (v, name) => setDefault('mode', v, name, data.mode), 'Default permission mode'),
    data.mode === 'bypassPermissions' && h('p.fg-red', null, 'Your default is currently bypassPermissions (every check skipped). Pick a mode above to turn that off.'),
    note('Applies to new sessions only; running sessions keep their mode (change it inside the session with Shift+Tab). Overseer never offers the mode that skips every check.'),
    h2('Rules'),
    faint('Commands and files Claude may always use, must always ask about, or may never touch.'),
    h('div', null, button('Edit allow, ask and deny rules', () => go('settings', { tab: 'rules' }))),
  ],

  live: () => [
    head('Live data'),
    faint("Without these, Overseer still works by reading session logs; it's just a few seconds behind and can't show your plan limits."),
    toggle(
      'Live events',
      'Shows the exact tool running, permission prompts and finishes the moment they happen. These hooks run in the background, print nothing and never change what Claude does. Applies to new sessions.',
      data.hooks,
      (on) => act('set_live', { what: 'hooks', on, replace: false }),
    ),
    toggle(
      'Answer permission prompts here',
      "While Overseer is open, permission prompts from new sessions come here first: allow, always allow, or deny with a note from the overview, the bell or the mini window. If you don't answer in time, Claude Code asks in the terminal as usual. When Overseer isn't running, nothing changes.",
      data.permission,
      (on) => act('set_live', { what: 'permission', on, replace: false }),
      data.permission && h('div.picker', null, h('span', null, 'Wait for an answer here'), segmented(WAITS, data.config.PermissionWaitSeconds, (seconds, label) => act('set_wait', { seconds, label }), 'Wait for an answer here')),
    ),
    toggle(
      'Status line',
      "Shows model, context and plan use under terminal sessions, and gives Overseer exact context use and your real 5-hour and weekly limits. Only Claude Code in a terminal (the claude command) runs it; the Claude desktop app and IDE extensions don't.",
      data.statusLine,
      setStatusLine,
      data.otherStatusLine && h('p.faint.fg-need-fg', null, `You already have a status line: ${data.otherStatusLine}`),
    ),
    faint('All three are standard Claude Code features written to ~/.claude/settings.json. Turning one off removes only what Overseer added.'),
  ],

  skills: () => [
    head('Skills'),
    h(
      'dl.meanings',
      null,
      [
        ['On', 'Claude sees the skill and uses it when it fits.'],
        ['Name only', 'Claude sees just the name, not the description, so it uses it less often.'],
        ['Only via /command', 'Claude never picks it; you run it by typing /name.'],
        ['Off', 'Hidden from Claude.'],
      ].map(([t, d]) => [h('dt', null, t), h('dd', null, d)]),
    ),
    h(
      'div.pane.list',
      null,
      data.skills.map((s) =>
        h(
          'div',
          { key: s.name },
          h('div.grow', null, h('div.row', null, h('b', null, s.name), h('span.faint', null, s.source)), h('p.faint.trim', { title: s.description }, s.description)),
          h('select', { 'aria-label': s.name, value: s.state, onchange: (e) => act('set_skill', { name: s.name, state: e.target.value }) }, SKILL_STATES.map(([v, t]) => h('option', { value: v }, t))),
        ),
      ),
    ),
    faint('Applies to new sessions. Skills that come from plugins follow their plugin.'),
    h('div.row', null, input('newskill', 'new-skill-name', 'New skill name', onEnter(() => create('skill', 'newskill'))), button('Create', () => create('skill', 'newskill'))),
    h('div.row', null, button('Install from folder…', () => act('install_skill')), button('Open skills folder', () => place('skills'))),
  ],

  plugins() {
    if (!local.plugins && !local.pluginsLoading) setTimeout(loadPlugins);
    const all = local.plugins ?? [];
    const installed = all.filter((p) => p.installed);
    const q = local.filter.trim().toLowerCase();
    const market = all.filter((p) => !p.installed && `${p.name} ${p.description}`.toLowerCase().includes(q));
    const most = q ? 30 : 8;
    const filter = (e) => {
      local.filter = e.target.value;
      redraw();
    };
    return [
      head('Plugins', button('Reload', loadPlugins)),
      local.pluginsLoading && h('p.muted', null, 'Loading plugins…'),
      h2('Installed'),
      installed.length > 0 &&
        h(
          'div.pane.list',
          null,
          installed.map((p) =>
            h(
              'div',
              { key: p.id },
              h('div.grow', null, h('b', null, p.title), faint(p.meta)),
              h('input.switch', { type: 'checkbox', role: 'switch', 'aria-label': p.name, checked: p.enabled, onchange: (e) => plugin(e.target.checked ? 'enable' : 'disable', p) }),
              p.removable && danger('Uninstall', () => plugin('uninstall', p, `Uninstall ${p.id}?`)),
            ),
          ),
        ),
      local.plugins && !installed.length && faint('None yet.'),
      h2('Marketplace'),
      input('market', 'Search the marketplace…', 'Search plugins', { value: local.filter, oninput: filter }),
      market.slice(0, most).map((p) =>
        h('div.setting', { key: p.id }, h('div.grow', null, h('b', null, p.name), h('p.muted.clamp', { title: p.description }, p.description)), button('Install', () => plugin('install', p, `Install ${p.id}?\n\nPlugins can run code on your computer. Only install ones you trust.`))),
      ),
      local.plugins && faint(!market.length ? 'No matches.' : market.length > most ? `${market.length - most} more. Type to search.` : ''),
    ];
  },

  mcp: () => [
    head('MCP servers'),
    h('div.row', null, button('Check MCP servers', checkMcp, { disabled: local.mcpLoading }), local.mcpLoading && h('i.busy')),
    local.mcp.map((l) =>
      h(
        'div.split',
        null,
        h('span.mono', { class: `fg-${l.tone}` }, l.text),
        l.name && danger('Remove', async () => (await ask(`Remove the MCP server '${l.name}' from Claude Code's config?`, 'Remove', 'mcp_remove', { name: l.name })) && checkMcp()),
      ),
    ),
    h2('Add a server'),
    input('mcpname', 'name, e.g. github', 'MCP server name'),
    h('div.picker', null, h('span', null, 'Type'), segmented(TRANSPORTS, local.transport, (v) => ((local.transport = v), redraw()), 'Type')),
    input('mcptarget', 'command (e.g. npx) or URL', 'Command or URL'),
    input('mcpargs', 'arguments, separated by spaces (commands only)', 'Arguments'),
    h('div.picker', null, h('span', null, 'Scope'), segmented(SCOPES, local.scope, (v) => ((local.scope = v), redraw()), 'Scope')),
    h('div', null, button('Add server', addMcp)),
  ],

  presets() {
    const folders = [...new Set([...local.folders, ...data.start.folders])];
    const row = (p, yours) =>
      h(
        'div',
        { key: p.name },
        h('div.grow', null, h('b', null, p.name), faint(p.description ?? ''), h('code.muted', null, p.flags)),
        !yours && button('Make default', () => act('apply_preset', { name: p.name })),
        primary('Start', () => act('launch', { folder: local.folder, presetName: yours ? null : p.name })),
      );
    return [
      head('Presets', button('Edit presets file', () => place('presets'))),
      h(
        'div.row',
        null,
        'Start in',
        h('select.mono.grow', { class: state.frame.redact ? 'private' : '', 'aria-label': 'Folder to start in', value: local.folder, onchange: (e) => (local.folder = e.target.value) }, folders.map((f) => h('option', { value: f }, f))),
        button('Browse…', browse),
      ),
      h('div.pane.list', null, row({ name: 'Your defaults', description: 'The model, effort and permission mode set in this window', flags: 'claude' }, true), data.start.presets.map((p) => row(p))),
      faint("Start opens a terminal in the folder above. Make default copies the preset's model, effort and mode into your settings."),
    ];
  },

  window: () => [
    head('Notifications and window'),
    h2('Notify me'),
    check('When Claude needs my OK', 'NotifyOnPermission'),
    check('When Claude finishes and waits for me', 'NotifyOnFinish'),
    check('When tools keep failing', 'NotifyOnErrors'),
    h('div', null, button('Send a test notification', () => call('test_notification'))),
    h2('Warn me when'),
    number("A session's context is this full (%)", 'ContextAlertPercent', 30, 99, 5),
    number('A plan limit is this used (%)', 'LimitAlertPercent', 30, 99, 5),
    number('I pass my own 5-hour token budget (used without the status line; 0 = off)', 'FiveHourTokenBudget', 0, 1e12, 100000),
    h2('Window'),
    check('Closing the window keeps Overseer running in the tray', 'CloseToTray'),
    check('Start in the tray', 'StartMinimized'),
    check('Show extensions from ~/.overseer/extensions (experimental)', 'LoadExtensions'),
    h('div.picker', null, h('span', null, 'Theme'), segmented(THEMES, data.config.Theme, (v) => setConfig('Theme', v), 'Theme')),
  ],

  privacy: () => [
    head('Privacy and backups'),
    h('p', null, 'Overseer runs only on this computer. It reads your Claude Code folder (~/.claude) but never your credentials, and sends nothing anywhere: no telemetry, no account. The one exception is checking for updates (Settings → Updates), which asks GitHub for the latest version number.'),
    h('p', null, 'It writes only when you change something here: ~/.claude/settings.json (with a backup made before its first change), and with live data on, small event and status files in ~/.overseer.'),
    h('p', null, 'For Reports, Overseer keeps a copy of your usage numbers in ~/.overseer/usage-history.json, so they stay after Claude Code deletes old conversations. It holds token counts, model names, project folders and session titles, never the conversations themselves.'),
    toggle('Hide private info', 'For screenshots and screen sharing: hides session titles, your prompts, commands, file paths, project names and emails everywhere in Overseer. Ctrl+Shift+H.', data.config.Redact, (on) => setConfig('Redact', on)),
    h(
      'div.row.wrap',
      null,
      button('Restore settings from backup…', () => ask('Replace your current settings.json with the copy Overseer saved before its first change?', 'Restore', 'restore_backup')),
      button('Open settings.json', () => place('settings')),
      button("Open Overseer's folder", () => place('overseer')),
      button('Delete usage history…', () => ask("Delete Overseer's usage history?\n\nReports will then only include conversations Claude Code still has. Usage from conversations it already deleted is gone for good.", 'Delete', 'clear_history')),
    ),
  ],

  rules() {
    const addRule = async (kind) => {
      if ((await act('change_rule', { kind, rule: value(`rule-${kind}`), add: true })).ok) clear(`rule-${kind}`);
    };
    const markdown = (title, list, what, prefix = '') =>
      h(
        'div.card',
        null,
        h2(title),
        list.map((m) => {
          const name = prefix + m.name;
          return h(
            'div.entry',
            { key: m.file },
            h('div.grow', null, h('b', { class: prefix && 'mono' }, name), h('p.faint.trim', null, m.description)),
            button('Open', () => call('open_text', { file: m.file })),
            danger('Trash', () => ask(`Move ${name} to Overseer's trash folder? You can restore it from ${data.trash}.`, 'Move to trash', 'trash_item', { file: m.file })),
          );
        }),
        h('div.row', null, input(`new-${what}`, `new-${what}-name`, `New ${what} name`, onEnter(() => create(what, `new-${what}`))), button('Create', () => create(what, `new-${what}`))),
      );
    return [
      h('p.muted', null, 'The parts of Claude Code that are fiddly to edit by hand: permission rules, hooks, instructions (CLAUDE.md), agents and commands.'),
      h(
        'div.two',
        null,
        h(
          'div',
          null,
          h(
            'div.card',
            null,
            h2('Permission rules'),
            data.rules.map((g) => [
              h('h3', null, g.title),
              faint(g.hint),
              g.rules.map((rule) =>
                h('div.split', { key: `${g.kind} ${rule}` }, h('code.break', null, rule), h('button.close', { type: 'button', 'aria-label': 'Remove rule', onclick: () => ask(`Remove "${rule}" from ${g.kind}?`, 'Remove', 'change_rule', { kind: g.kind, rule, add: false }) }, icon('Close', 10))),
              ),
              h('div.row', null, input(`rule-${g.kind}`, 'e.g. Bash(npm test:*)', g.title, onEnter(() => addRule(g.kind))), button('Add', () => addRule(g.kind))),
            ]),
          ),
          h(
            'div.card',
            null,
            h2('Hooks'),
            data.hookRows.map((r) =>
              h(
                'div.entry',
                null,
                h('div.grow', null, h('div.row', null, h('b', null, r.event), h('span.faint', null, r.matcher), r.ours && h('span.fg-accent2', null, 'Overseer')), h('p.mono.faint.trim', { title: r.command }, r.command)),
                danger('Remove', () => ask(`Remove this ${r.event} hook?\n${r.command}`, 'Remove', 'remove_hook', { event: r.event, command: r.command })),
              ),
            ),
            faint("Overseer's own hooks are switched on and off in Settings → Live data."),
          ),
        ),
        h(
          'div',
          null,
          h(
            'div.card',
            null,
            h2('Instructions (CLAUDE.md)'),
            h('select', { 'aria-label': 'Instructions file', value: local.memory, onchange: async (e) => (await loadMemory(e.target.value), redraw()) }, data.memoryFiles.map((m) => h('option', { value: m.file }, m.label))),
            h('textarea.mono', { id: 'memory', 'aria-label': 'Instructions text', spellcheck: 'false', value: local.memoryText, oninput: (e) => ((local.memoryText = e.target.value), local.memoryDirty || ((local.memoryDirty = true), redraw())) }),
            h(
              'div.row',
              null,
              primary('Save', saveMemory, { disabled: !local.memoryDirty }),
              button('Revert', async () => (await loadMemory(local.memory), redraw()), { disabled: !local.memoryDirty }),
              button('Open in editor', () => call('open_text', { file: local.memory })),
            ),
            faint('Saving keeps the previous version next to it as CLAUDE.md.overseer-backup.'),
          ),
          markdown('Agents (~/.claude/agents)', data.agents, 'agent'),
          markdown('Slash commands (~/.claude/commands)', data.commands, 'command', '/'),
        ),
      ),
    ];
  },

  updates() {
    const u = state.frame.updates;
    const loading = u.progress !== null;
    const install = async () => {
      if (!u.installSize || (await confirm(`Download Overseer ${u.version} (${u.installSize}) and install it? Overseer will close and reopen by itself.`, 'Download and install'))) call('install_update');
    };
    return [
      head('Updates'),
      h('div.split', null, h('div', null, h('b', null, `Overseer ${u.current}`), faint(u.lastChecked)), button('Check for updates', () => call('check_updates'), { disabled: u.busy })),
      u.status && h('p', null, u.status),
      u.version &&
        h(
          'div.card',
          null,
          h2(`Overseer ${u.version} is available`),
          u.notes && h('p.notes.muted.select', null, u.notes),
          loading && meter(u.progress, 'accent', 'tall'),
          h('div.row', null, primary(u.installSize ? 'Download and install' : 'Open download page', install, { disabled: u.busy }), loading && button('Cancel', () => call('cancel_update')), link('Read the full release notes', () => place('releases'))),
        ),
      faint(data.how),
      toggle(
        'Check once a day',
        'When Overseer starts, ask GitHub whether a newer version is out and tell you. It never installs anything without asking. The request goes only to GitHub and carries nothing about you or your sessions (GitHub sees your IP address, as with any web page).',
        data.config.CheckForUpdates,
        (on) => setConfig('CheckForUpdates', on),
      ),
      h('div', null, link('All releases on GitHub', () => place('releases'))),
    ];
  },
};

export function view() {
  const pick = (id) => {
    local.tab = id;
    redraw();
  };
  return h(
    'div.settings',
    { key: 'settings' },
    h('div.tabs', { role: 'tablist', 'aria-orientation': 'vertical', 'aria-label': 'Settings', onkeydown: arrows }, TABS.map(([id, name]) => h('button.item', { type: 'button', role: 'tab', 'aria-selected': String(id === local.tab), onclick: () => pick(id) }, name))),
    h('div.scroll.stack', { key: local.tab, role: 'tabpanel', class: local.tab === 'rules' ? 'wide' : '' }, data && sections[local.tab]()),
  );
}
