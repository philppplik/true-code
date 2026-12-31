/* true-code desktop — views part 1: chat, overview, providers, doctor, verify, learn. */
'use strict';

/* ------------------------------------------------------------------ chat */

function chatCommands() {
  const builtin = ((S.state && S.state.builtin_commands) || []).map((c) => ({
    name: c.name.startsWith('/') ? c.name : '/' + c.name,
    description: c.description || '',
  }));
  const project = ((S.project && S.project.commands && S.project.commands.items) || []).map((c) => ({
    name: c.name.startsWith('/') ? c.name : '/' + c.name,
    description: [c.description, c.argument_hint ? '(' + c.argument_hint + ')' : ''].filter(Boolean).join(' '),
    project: true,
  }));
  return [...project, ...builtin];
}

function chatPaletteItems() {
  const d = S.draft;
  if (!d.startsWith('/') || /\s/.test(d)) return [];
  const q = d.slice(1).toLowerCase();
  return chatCommands().filter((c) => c.name.slice(1).toLowerCase().startsWith(q)).slice(0, 10);
}

function chatPaletteHtml() {
  const items = chatPaletteItems();
  if (!items.length) return '';
  const idx = Math.max(0, Math.min(S.chatPaletteIndex, items.length - 1));
  return '<div class="tc-palette chat-palette" role="listbox" aria-label="Slash commands">' +
    '<div class="palette-label">' + (items[0].project ? 'Project & built-in commands' : 'Commands') + '</div>' +
    items.map((c, i) => '<button type="button" class="tc-palette__item' + (i === idx ? ' is-active' : '') + '" role="option" aria-selected="' + (i === idx) + '" data-act="palette-pick" data-cmd="' + esc(c.name) + '">' +
      '<span class="palette-icon">/</span><span class="palette-text"><span class="palette-title">' + esc(c.name.slice(1)) + '</span><span class="palette-hint">' + esc(c.description) + '</span></span></button>').join('') +
    '</div>';
}

function todoGlyph(status) {
  const st = String(status || '').toLowerCase();
  if (st === 'completed' || st === 'done') return { glyph: '✓', cls: 'tc-todo__mark is-done' };
  if (st === 'in_progress' || st === 'active') return { glyph: '◐', cls: 'tc-todo__mark is-active' };
  if (st === 'cancelled' || st === 'canceled') return { glyph: '×', cls: 'tc-todo__mark' };
  return { glyph: '○', cls: 'tc-todo__mark' };
}

function todosHtml(todos) {
  const list = Array.isArray(todos) ? todos : [];
  if (!list.length) return '<div class="muted small">No plan yet. For multi-step work, true-code writes one here.</div>';
  const done = list.filter((t) => ['completed', 'done', 'cancelled', 'canceled'].includes(String(t.status || '').toLowerCase())).length;
  const rows = list.map((t) => {
    const g = todoGlyph(t.status);
    const cancelled = ['cancelled', 'canceled'].includes(String(t.status || '').toLowerCase());
    return '<li class="tc-todo" style="display:flex;gap:8px;align-items:flex-start;margin-bottom:6px;opacity:' + (cancelled ? '0.55' : '1') + '">' +
      '<span class="' + g.cls + '" style="color:' + (g.glyph === '✓' ? 'var(--tc-success)' : g.glyph === '◐' ? 'var(--tc-accent)' : 'var(--tc-muted)') + '">' + g.glyph + '</span>' +
      '<span style="font-size:var(--tc-text-xs);text-decoration:' + (cancelled ? 'line-through' : 'none') + '">' + esc(t.content || t.title || '') + '</span></li>';
  }).join('');
  return '<div class="small muted" style="margin-bottom:8px">' + done + ' of ' + list.length + ' steps done</div><ul style="list-style:none;margin:0;padding:0">' + rows + '</ul>';
}

function renderEntry(e) {
  if (e.kind === 'user') {
    return '<div class="tc-msg tc-msg--user"><span class="tc-avatar tc-avatar--sm">pp</span><div class="tc-msg__body"><div class="tc-msg__meta"><span class="tc-msg__name">You</span><span>' + fmtClock(e.at) + '</span></div><div class="tc-msg__content">' + md(e.text) + '</div></div></div>';
  }
  if (e.kind === 'assistant') {
    const modelId = (S.state && S.state.model && S.state.model.id) || 'model';
    return '<div class="tc-msg tc-msg--assistant"><span class="tc-avatar tc-avatar--sm">tc</span><div class="tc-msg__body"><div class="tc-msg__meta"><span class="tc-msg__name">true-code</span><span class="tc-mono">' + esc(e.model || S.viewingModel || modelId) + '</span>' + (e.streaming ? '<span class="tc-status tc-status--live"><span class="tc-status__dot"></span>writing</span>' : '') + '</div><div class="tc-msg__content">' + md(e.text) + '</div></div></div>';
  }
  if (e.kind === 'tool') {
    const status = e.status || 'done';
    const glyph = { read: '◉', write: '✎', shell: '▸', fetch: '↧', todo: '☰' }[e.name] || '⚒';
    const stateLabel = status === 'running' ? 'running' : status === 'error' ? 'error' : status === 'declined' ? 'declined' : 'done';
    return '<div class="tc-tool tc-tool--' + status + '"><div class="tc-tool__head"><span class="tc-tool__glyph">' + glyph + '</span><span class="tc-tool__name">' + esc(e.name) + '</span><span class="tc-tool__summary">' + esc(e.summary || '') + '</span><span class="tc-tool__state">' + stateLabel + '</span></div>' +
      (e.body ? '<pre class="tc-tool__body">' + esc(e.body) + '</pre>' : '') + '</div>';
  }
  if (e.kind === 'notice') {
    return '<div class="tc-msg tc-msg--system"><span class="tc-avatar tc-avatar--sm">i</span><div class="tc-msg__body"><div class="tc-msg__content"><pre style="margin:0;white-space:pre-wrap;font:var(--tc-text-xs)/1.6 var(--tc-font-mono);color:var(--tc-text)">' + esc(e.text) + '</pre></div></div></div>';
  }
  if (e.kind === 'proof') {
    return renderProof(e.proof);
  }
  if (e.kind === 'error') {
    return alertBox('danger', 'The run failed', esc(e.text));
  }
  return '';
}

function chatOnboardingHtml() {
  return '<div class="tc-empty" style="text-align:left;align-items:flex-start;gap:10px;padding:var(--tc-space-6)">' +
    '<span class="tc-empty__icon" aria-hidden="true">◆</span>' +
    '<span class="tc-empty__title">Connect a provider to start</span>' +
    '<p class="tc-empty__text" style="max-width:62ch;white-space:pre-wrap">' + esc(S.chatOnboarding || 'No model is ready yet.') + '</p>' +
    '<div class="card-actions"><button class="tc-btn tc-btn--primary" type="button" data-act="nav" data-to="providers">Set up provider & key</button>' +
    '<button class="tc-btn tc-btn--secondary" type="button" data-act="chat-retry">Try again</button>' +
    '<button class="tc-btn tc-btn--ghost" type="button" data-act="nav" data-to="doctor">Run doctor</button></div></div>';
}

function chatEmptyHtml() {
  const suggestions = [
    'Explain the structure of this project.',
    'Find the most important open issue in this codebase.',
    'Summarise what changed recently and what is risky.',
    '/help',
  ];
  return '<div class="chat-empty">' +
    '<img class="logo" src="' + (S.state.resolved_theme && S.state.resolved_theme.logo_style === 'solid' ? 'logo.svg' : 'logo-gradient.svg') + '" alt="">' +
    '<h2>What should we work on?</h2>' +
    '<p>true-code reads your code before it answers. Every change is shown as a diff, every command is confirmed, and each run ends with evidence of what was checked.</p>' +
    '<div class="suggestions">' + suggestions.map((s) => '<button type="button" class="suggestion" data-act="suggest" data-text="' + esc(s) + '">' + esc(s.replace(/^\/help$/, 'List commands')) + '</button>').join('') + '</div>' +
    '<div class="muted small" style="margin-top:16px">Permission mode: <strong>' + esc(MODE_LABELS[S.mode] || S.mode) + '</strong> · change it in the session panel.</div>' +
    '</div>';
}

function summarizeToolInput(input) {
  if (input == null) return '';
  if (typeof input === 'string') return clipText(input, 140);
  if (typeof input !== 'object') return '';
  const pick = input.path || input.file || input.command || input.url || input.query || input.pattern || input.name;
  if (typeof pick === 'string' && pick) return clipText(pick, 140);
  try { return clipText(JSON.stringify(input), 140); } catch (_) { return ''; }
}

// Rebuilds a readable transcript from an append-only session log. Only events a
// person wrote or needs to audit become bubbles; bookkeeping stays in the log.
function transcriptFromEvents(events) {
  const out = [];
  const toolIndex = new Map();
  for (const ev of events || []) {
    const at = ev.at || '';
    switch (ev.kind) {
      case 'session_started':
        if (ev.model) S.viewingModel = ev.model;
        break;
      case 'user_message':
        out.push({ kind: 'user', text: ev.content || '', at });
        break;
      case 'assistant_message':
        out.push({ kind: 'assistant', text: ev.content || '', at, model: S.viewingModel });
        break;
      case 'tool_called': {
        const entry = { kind: 'tool', name: ev.tool || 'tool', summary: summarizeToolInput(ev.input), status: 'done' };
        out.push(entry);
        if (ev.call_id) toolIndex.set(ev.call_id, entry);
        break;
      }
      case 'tool_completed': {
        const entry = ev.call_id ? toolIndex.get(ev.call_id) : null;
        if (entry) entry.status = ev.is_error ? 'error' : 'done';
        break;
      }
      case 'constraint_violated':
        out.push({ kind: 'notice', text: 'Rule broken: ' + (ev.description || '') + (ev.evidence ? '\n' + ev.evidence : '') });
        break;
      case 'checkpointed':
        out.push({ kind: 'notice', text: 'Checkpoint saved: ' + (ev.path || '') });
        break;
      case 'reverted':
        out.push({ kind: 'notice', text: 'Reverted: ' + (ev.path || '') });
        break;
      case 'error':
        out.push({ kind: 'error', text: ev.message || 'The run failed.' });
        break;
      default:
        break;
    }
  }
  return out;
}

function chatViewingBannerHtml() {
  const id = S.viewingSession;
  const d = S.viewingDetail || {};
  const session = (S.sessions || []).find((s) => s.id === id) || {};
  const title = session.title || ('Session ' + shortId(id));
  const undo = d.undoable
    ? '<button class="tc-btn tc-btn--danger tc-btn--sm" type="button" data-act="session-undo" data-id="' + esc(id) + '"' + (S.running || S.undoing ? ' disabled' : '') + '>' + icon('undo') + ' ' + (S.undoing ? 'Undoing…' : 'Undo newest change') + '</button>'
    : '';
  return '<div class="viewing-banner">' + alertBox('info', 'You are reading a past session',
    '<strong>' + esc(title) + '</strong> · ' + esc(fmtTime(session.started_at || (d.events && d.events[0] && d.events[0].at))) + (S.viewingModel ? ' · <span class="mono">' + esc(S.viewingModel) + '</span>' : '') +
    '<br>It is read-only here. Start a new chat to continue, or go back to the live session.',
    '<button class="tc-btn tc-btn--primary tc-btn--sm" type="button" data-act="chat-live">' + icon('message-square') + ' Back to live chat</button>' + undo +
    '<button class="tc-btn tc-btn--ghost tc-btn--sm" type="button" data-act="nav" data-to="sessions">All sessions</button>') + '</div>';
}

function chatAsidePastHtml() {
  const d = S.viewingDetail || {};
  const session = (S.sessions || []).find((s) => s.id === S.viewingSession) || {};
  const events = Array.isArray(d.events) ? d.events : [];
  const users = events.filter((e) => e.kind === 'user_message').length;
  const replies = events.filter((e) => e.kind === 'assistant_message').length;
  const tools = events.filter((e) => e.kind === 'tool_called').length;
  return panel('Past session',
    kv([
      ['Title', esc(session.title || ('Session ' + shortId(S.viewingSession)))],
      ['Model', '<span class="mono">' + esc(S.viewingModel || session.model || '—') + '</span>'],
      ['Started', esc(fmtTime(session.started_at || (events[0] && events[0].at)))],
      ['Messages', esc(String(session.user_messages != null ? session.user_messages : users)) + ' you · ' + esc(String(session.assistant_messages != null ? session.assistant_messages : replies)) + ' assistant'],
      ['Tools', esc(String(session.tool_calls != null ? session.tool_calls : tools))],
      ['Spend', fmtMoney(session.spent_usd || 0)],
    ]) +
    '<p class="small-note" style="margin:10px 0 0">A past session cannot continue. Start a new chat to pick the work up again.</p>',
    '<button class="tc-btn tc-btn--secondary tc-btn--sm" type="button" data-act="chat-live">' + icon('message-square') + ' Live chat</button>');
}

function chatAsideHtml() {
  const st = S.state;
  const session = st.session;
  const model = st.model || {};
  const budget = st.config.budget || { session_limit_usd: 5, warn_at_percent: 80 };
  const limit = Number(budget.session_limit_usd || 0);
  const spent = Number(session.spent_usd || 0);
  const usage = session.usage || {};
  const ctx = Number(model.context_window || 0);
  const fill = ctx > 0 ? (Number(usage.total_input || 0) / ctx) : 0;
  const ratio = limit > 0 ? spent / limit : 0;
  const budgetKind = ratio >= 1 ? 'danger' : spent >= limit * (Number(budget.warn_at_percent || 80) / 100) ? 'warn' : '';
  const todos = session.todos || [];
  const doneTodos = todos.filter((t) => ['completed', 'done', 'cancelled', 'canceled'].includes(String(t.status || '').toLowerCase())).length;
  const modeButtons = ['read-only', 'write', 'full'].map((m) =>
    '<button type="button" class="' + (S.mode === m ? 'is-active' : '') + '" aria-pressed="' + (S.mode === m) + '" data-act="set-mode" data-mode="' + m + '">' + esc(MODE_LABELS[m]) + '</button>').join('');

  const sessionPanel = panel('Session',
    kv([
      ['Model', '<span class="mono">' + esc(model.id || st.config.model || '—') + '</span>'],
      ['Provider', esc(model.vendor_name || st.config.provider || '—')],
      ['Mode', esc(MODE_LABELS[S.mode] || S.mode)],
      ['Learn', session.teaching ? badge('on', 'accent') : badge('off')],
    ]) +
    '<div class="stack-8" style="margin-top:12px">' +
      '<div><div class="row-between small muted" style="display:flex;justify-content:space-between"><span>Budget</span><span class="mono">' + fmtMoney(spent) + ' of ' + (limit > 0 ? fmtMoney(limit) : 'no limit') + '</span></div>' + progressBar(spent, limit || 1, budgetKind) + '</div>' +
      '<div><div class="small muted" style="display:flex;justify-content:space-between"><span>Context window</span><span class="mono">' + fmtTokens(usage.total_input) + (ctx ? ' / ' + fmtTokens(ctx) : '') + '</span></div>' + meter(usage.total_input || 0, ctx || 1, 'Context used') + '</div>' +
      '<div class="small muted">Cache hit rate: <span class="mono">' + (usage.cache_hit_rate != null ? Math.round(Number(usage.cache_hit_rate) * 100) + '%' : '—') + '</span> · Output: <span class="mono">' + fmtTokens(usage.output_tokens) + '</span> tokens</div>' +
    '</div>' +
    (session.path ? '<div class="small muted" style="margin-top:10px">Session log<br><span class="mono wrap-anywhere" style="font-size:var(--tc-text-2xs)">' + esc(session.path) + '</span></div>' : ''),
    '<button class="tc-btn tc-btn--ghost tc-btn--sm" type="button" data-act="copy-session-path" title="Copy session log path">Copy</button>');

  const modePanel = '<div class="tc-panel"><div class="tc-panel__head"><span class="tc-panel__title">Permission mode</span></div><div class="tc-panel__body">' +
    '<div class="tc-segmented tc-segmented--full" style="width:100%">' + modeButtons + '</div>' +
    '<p class="small-note" style="margin:8px 0 0">Read-only only inspects. Write asks before every change. Full runs commands without asking. Changing mode starts a new session.</p></div></div>';

  const planPanel = panel('Plan', todosHtml(todos), todos.length ? '<span class="tc-badge tc-badge--outline">' + doneTodos + '/' + todos.length + '</span>' : '');
  const proofPanel = S.lastProof ? panel('Latest proof', renderProof(S.lastProof)) : '';
  const tip = '<div class="tc-panel"><div class="tc-panel__head"><span class="tc-panel__title">Shortcuts</span></div><div class="tc-panel__body stack-8 small muted">' +
    '<div><span class="tc-kbd">Enter</span> send · <span class="tc-kbd">Shift Enter</span> new line</div>' +
    '<div><span class="tc-kbd">/</span> commands · <span class="tc-kbd">Ctrl K</span> palette</div>' +
    '<div><span class="tc-kbd">Esc</span> stop a run</div></div></div>';

  return sessionPanel + modePanel + planPanel + proofPanel + tip;
}

function renderChat() {
  const st = S.state;
  const session = st.session;
  const model = st.model || {};
  const viewing = S.viewingSession;
  const disabled = !session.active || !!S.chatOnboarding;
  let inner = '';
  if (viewing) {
    inner = chatViewingBannerHtml() + (S.transcript.length ? S.transcript.map(renderEntry).join('') : '<div class="muted" style="padding:var(--tc-space-4)">This session has no messages to show.</div>');
  } else if (S.transcript.length === 0) inner = S.chatOnboarding ? chatOnboardingHtml() : chatEmptyHtml();
  else inner = S.transcript.map(renderEntry).join('');

  const modelLabel = model.id || st.config.model || 'no model';
  const composer = viewing ? '' : '<div class="composer-wrap"><div class="composer-inner">' +
    '<div id="chatPaletteSlot">' + chatPaletteHtml() + '</div>' +
    '<div class="tc-composer">' +
      '<textarea id="chatInput" class="tc-composer__input" rows="1" placeholder="' + (disabled ? 'Connect a provider to start chatting…' : (S.running ? 'true-code is working. Stop it first, or keep typing…' : 'Ask true-code to read, explain or change the project…')) + '"' + (disabled ? ' disabled' : '') + ' aria-label="Message">' + esc(S.draft) + '</textarea>' +
      '<div class="tc-composer__bar">' +
        '<span class="tc-badge tc-badge--outline mono" title="Model">' + esc(modelLabel) + '</span>' +
        '<span class="tc-badge" title="Permission mode">' + esc(MODE_LABELS[S.mode] || S.mode) + '</span>' +
        (session.teaching ? '<span class="tc-badge tc-badge--accent">learn</span>' : '') +
        '<span class="tc-composer__hint"><span class="tc-kbd">Enter</span> send <span class="tc-kbd">/</span> commands</span>' +
        (S.running
          ? '<button type="button" class="tc-btn tc-btn--primary composer-send is-stop" data-act="abort" title="Stop the run (Esc)">■ Stop</button>'
          : '<button type="button" class="tc-btn tc-btn--primary composer-send" data-act="send" title="Send (Enter)"' + (disabled ? ' disabled' : '') + '>Send ↵</button>') +
      '</div>' +
    '</div>' +
    '<div class="chat-statusline"><span>' + (S.running ? 'Working — tool calls that change files or run commands need your approval.' : (disabled ? 'Start a provider first.' : 'Every change and command is confirmed by you.')) + '</span><span class="grow"></span><span>Shift+Enter new line</span></div>' +
    '</div></div>';

  return '<div class="chat-shell">' +
    '<div class="chat-main">' +
      '<div class="chat-transcript" id="chatTranscript" aria-live="polite"><div class="chat-inner" id="chatInner">' + inner + '</div></div>' +
      composer +
    '</div>' +
    '<aside class="chat-aside" aria-label="Session details">' + (viewing ? chatAsidePastHtml() : chatAsideHtml()) + '</aside>' +
    '</div>';
}

/* ------------------------------------------------------------------ overview */

function stepsHtml(steps) {
  return '<ol class="tc-steps">' + steps.map((s) => '<li class="' + (s.done ? 'is-done' : s.current ? 'is-current' : '') + '">' + esc(s.label) + '</li>').join('') + '</ol>';
}

function renderOverview() {
  const st = S.state;
  const doc = S.doctor;
  const proj = S.project;
  const sessions = S.sessions || [];
  const model = st.model || {};
  const budget = st.config.budget || { session_limit_usd: 5, warn_at_percent: 80 };
  const spent = st.session.spent_usd || 0;
  const p = proj || { rules: { constraints: [], reminders: [] }, skills: [], commands: { items: [] }, hooks: { items: [] }, mcp: { servers: [] }, instructions: { sources: [] }, learning: { concepts: [], weak_spots: [] } };
  const activeProvider = (st.providers || []).find((x) => x.active) || {};
  const weakCount = ((p.learning && p.learning.weak_spots) || []).length;
  const ready = doc && doc.ready;
  const steps = [
    { label: 'Provider', done: !!doc && doc.checks.some((c) => c.label === 'provider' && c.ok) },
    { label: 'Model', done: !!doc && doc.checks.some((c) => c.label === 'model' && c.ok) },
    { label: 'API key', done: !!doc && doc.checks.some((c) => c.label === 'api key' && c.ok) },
    { label: 'Rules & session dir', done: !!doc && doc.ready, current: true },
  ];

  const head = '<div class="view-head"><div><h2>Overview</h2><p>' + esc(st.cwd) + '</p></div><span class="grow"></span>' +
    '<button class="tc-btn tc-btn--primary" type="button" data-act="nav" data-to="chat">Open chat</button>' +
    '<button class="tc-btn tc-btn--secondary" type="button" data-act="nav" data-to="verify">Verify project</button></div>';

  const onboarding = ready ? '' : alertBox('warn', 'Setup is not finished yet', 'A few checks still need attention before true-code can run reliably. The steps below show what is missing.',
    '<button class="tc-btn tc-btn--primary tc-btn--sm" type="button" data-act="nav" data-to="providers">Open providers & models</button><button class="tc-btn tc-btn--secondary tc-btn--sm" type="button" data-act="nav" data-to="doctor">Open doctor</button>');

  const stats = '<div class="grid-cards tight">' +
    '<div class="tc-stat tc-stat--accent"><span class="tc-stat__label">Model</span><span class="tc-stat__value" style="font-size:var(--tc-text-lg);word-break:break-all">' + esc(model.id || 'not set') + '</span><span class="tc-stat__meta">' + esc(model.vendor_name || st.config.provider || '') + (model.context_window ? ' · ' + fmtTokens(model.context_window) + ' context' : '') + '</span></div>' +
    '<div class="tc-stat"><span class="tc-stat__label">Session spend</span><span class="tc-stat__value">' + fmtMoney(spent) + '</span><span class="tc-stat__meta">of ' + fmtMoney(budget.session_limit_usd) + ' budget</span></div>' +
    '<div class="tc-stat"><span class="tc-stat__label">Project rules</span><span class="tc-stat__value">' + (p.rules.constraints || []).length + '</span><span class="tc-stat__meta">' + (p.rules.reminders || []).length + ' reminders</span></div>' +
    '<div class="tc-stat"><span class="tc-stat__label">Sessions</span><span class="tc-stat__value">' + sessions.length + '</span><span class="tc-stat__meta">stored in .truecode/sessions</span></div>' +
    '</div>';

  const left = panel('Readiness',
    '<div class="stack-12">' + stepsHtml(steps) + (doc ? doc.checks.slice(0, 5).map((c) => checkRow(c.ok, c.label, c.detail)).join('') : '<div class="small muted">Loading checks…</div>') + '</div>',
    '<button class="tc-btn tc-btn--ghost tc-btn--sm" type="button" data-act="nav" data-to="doctor">All checks</button>');

  const modelPanel = panel('Model & key',
    kv([
      ['Model', '<span class="mono">' + esc(model.id || '—') + '</span>'],
      ['Provider', esc(model.vendor_name || st.config.provider || '—')],
      ['Endpoint', '<span class="mono small">' + esc(model.base_url || st.config.base_url || '—') + '</span>'],
      ['API key', activeProvider.has_key ? badge(activeProvider.source || 'found', 'success') : (activeProvider.key_required === false ? badge('not needed') : badge('missing', 'danger'))],
      ['Theme', esc(st.resolved_theme.name)],
    ]),
    '<button class="tc-btn tc-btn--ghost tc-btn--sm" type="button" data-act="nav" data-to="providers">Manage</button>');

  const projectPanel = panel('Project setup',
    kv([
      ['Skills', String((p.skills || []).length)],
      ['Commands', String(((p.commands && p.commands.items) || []).length)],
      ['Hooks', String(((p.hooks && p.hooks.items) || []).length)],
      ['MCP servers', String(((p.mcp && p.mcp.servers) || []).length)],
      ['Notes', (p.instructions.sources || []).length ? esc((p.instructions.sources || []).join(', ')) : 'none'],
      ['Learning', (p.learning.concepts || []).length + ' ' + plural((p.learning.concepts || []).length, 'concept') + (weakCount ? ' · ' + weakCount + ' to revisit' : '')],
    ]),
    '<button class="tc-btn tc-btn--ghost tc-btn--sm" type="button" data-act="nav" data-to="rules">Rules</button>');

  const recent = sessions.slice(0, 4);
  const sessionsPanel = panel('Recent sessions',
    recent.length
      ? '<div class="tc-table-wrap"><table class="tc-table tc-table--compact"><thead><tr><th>Session</th><th>Model</th><th>Started</th><th>Spend</th><th></th></tr></thead><tbody>' +
        recent.map((s) => '<tr><td class="mono">' + esc(shortId(s.id)) + '</td><td class="mono small">' + esc(s.model || '—') + '</td><td class="small muted nowrap">' + esc(fmtTime(s.started_at)) + '</td><td class="mono">' + fmtMoney(s.spent_usd) + '</td>' +
          '<td><button class="tc-btn tc-btn--ghost tc-btn--sm" type="button" data-act="session-open" data-id="' + esc(s.id) + '" data-goto="sessions">Open</button></td></tr>').join('') +
        '</tbody></table></div>'
      : '<div class="muted small">No sessions yet. Start chatting and this list fills up.</div>',
    '<button class="tc-btn tc-btn--ghost tc-btn--sm" type="button" data-act="nav" data-to="sessions">All sessions</button>');

  const quick = panel('Quick actions',
    '<div class="card-actions" style="margin-top:0">' +
      '<button class="tc-btn tc-btn--secondary tc-btn--sm" type="button" data-act="nav" data-to="chat">Chat</button>' +
      '<button class="tc-btn tc-btn--secondary tc-btn--sm" type="button" data-act="nav" data-to="providers">Models</button>' +
      '<button class="tc-btn tc-btn--secondary tc-btn--sm" type="button" data-act="nav" data-to="verify">Verify</button>' +
      '<button class="tc-btn tc-btn--secondary tc-btn--sm" type="button" data-act="nav" data-to="sessions">Sessions</button>' +
      '<button class="tc-btn tc-btn--secondary tc-btn--sm" type="button" data-act="nav" data-to="settings">Appearance</button>' +
      '<button class="tc-btn tc-btn--ghost tc-btn--sm" type="button" data-act="nav" data-to="about">About</button>' +
    '</div>');

  return '<div class="view-pad">' + head + '<div class="stack-16">' + onboarding + stats +
    '<div class="two-col">' + left + modelPanel + '</div>' +
    '<div class="two-col">' + sessionsPanel + '<div class="stack-16">' + projectPanel + quick + '</div></div>' +
    '</div></div>';
}

/* ------------------------------------------------------------------ providers & models */

function priceCell(price, field) {
  if (!price || price[field] == null) return '<span class="muted">—</span>';
  return '$' + Number(price[field]).toFixed(2);
}

function providerCard(p) {
  const kindBadge = p.local ? badge('local', 'success') : badge(p.kind || 'native');
  return '<div class="provider-card' + (p.active ? ' is-active' : '') + '">' +
    '<h4>' + esc(p.name) + (p.active ? ' ' + badge('active', 'accent') : '') + ' ' + kindBadge + (p.accepts_any_model ? ' ' + badge('any model', 'outline') : '') + '</h4>' +
    '<span class="meta">' + esc(p.base_url || 'custom base_url required') + '</span>' +
    '<span class="meta">default model: ' + esc(p.default_model || '—') + '</span>' +
    '<span class="tc-status ' + (p.has_key ? 'tc-status--ok' : p.key_required ? 'tc-status--warn' : 'tc-status--ok') + '"><span class="tc-status__dot"></span>' +
      (p.has_key ? 'key in ' + esc(p.source || 'secure storage') : p.key_required ? 'key required' : 'no key needed') + '</span>' +
    '<div class="actions">' +
      (!p.active ? '<button class="tc-btn tc-btn--secondary tc-btn--sm" type="button" data-act="provider-use" data-id="' + esc(p.id) + '">Use ' + esc(p.name) + '</button>' : '') +
      '<button class="tc-btn tc-btn--sm" type="button" data-act="provider-key" data-id="' + esc(p.id) + '">' + (p.has_key ? 'Replace key' : 'Store key') + '</button>' +
      (p.has_key && p.source === 'system keyring' ? '<button class="tc-btn tc-btn--ghost tc-btn--sm" type="button" data-act="provider-logout" data-id="' + esc(p.id) + '">Remove key</button>' : '') +
      (p.signup_url ? '<button class="tc-btn tc-btn--ghost tc-btn--sm" type="button" data-act="open-url" data-url="' + esc(p.signup_url) + '">Get a key ↗</button>' : '') +
    '</div></div>';
}

function modelRowsHtml() {
  const all = (S.models && S.models.models) || [];
  const q = (S.modelFilter || '').trim().toLowerCase();
  const rows = all.filter((m) => !q || (m.id + ' ' + m.vendor_name + ' ' + m.api_model).toLowerCase().includes(q));
  if (!rows.length) return '<tr><td colspan="6" class="muted">No model matches this filter.</td></tr>';
  return rows.map((m) => '<tr data-model-row data-search="' + esc((m.id + ' ' + m.vendor_name + ' ' + m.api_model).toLowerCase()) + '">' +
    '<td><span class="mono">' + esc(m.id) + '</span>' + (m.active ? ' ' + badge('active', 'accent') : '') + (m.id !== m.api_model ? '<div class="small muted mono">api: ' + esc(m.api_model) + '</div>' : '') + '</td>' +
    '<td class="small">' + esc(m.vendor_name) + '</td>' +
    '<td class="mono small nowrap">' + (m.context_window ? fmtTokens(m.context_window) : '—') + '</td>' +
    '<td class="mono small nowrap">' + priceCell(m.price, 'input_per_mtok') + '</td>' +
    '<td class="mono small nowrap">' + priceCell(m.price, 'output_per_mtok') + '</td>' +
    '<td><button class="tc-btn tc-btn--secondary tc-btn--sm" type="button" data-act="model-use" data-provider="' + esc(m.vendor_id) + '" data-model="' + esc(m.id) + '">Use</button></td></tr>').join('');
}

function liveModelsHtml() {
  const live = S.liveModels;
  if (!live) return '';
  if (!live.ok) return alertBox('warn', 'Live list unavailable', esc(live.message || 'The endpoint did not answer.'));
  const rows = (live.models || []).map((m) => '<tr data-live-row data-search="' + esc(((m.id || '') + ' ' + (m.owned_by || '')).toLowerCase()) + '">' +
    '<td class="mono small">' + esc(m.id) + (m.owned_by ? '<div class="small muted">' + esc(m.owned_by) + '</div>' : '') + '</td>' +
    '<td class="mono small nowrap">' + (m.context ? fmtTokens(m.context) : '—') + '</td>' +
    '<td class="mono small nowrap">' + (m.price_in != null ? '$' + Number(m.price_in).toFixed(2) : '—') + '</td>' +
    '<td class="mono small nowrap">' + (m.price_out != null ? '$' + Number(m.price_out).toFixed(2) : '—') + '</td>' +
    '<td><button class="tc-btn tc-btn--secondary tc-btn--sm" type="button" data-act="model-use" data-provider="' + esc(live.provider) + '" data-model="' + esc(m.id) + '">Use</button></td></tr>').join('');
  return '<div class="stack-8" style="margin-top: var(--tc-space-4)">' +
    '<div class="small muted">' + esc(live.count) + ' live ' + plural(live.count, 'model') + ' from <span class="mono">' + esc(live.url) + '</span>. Pick one with <strong>Use</strong> — models not in the built-in catalogue show as unverified prices.</div>' +
    '<div class="tc-table-wrap" style="max-height:340px;overflow:auto"><table class="tc-table tc-table--compact"><thead><tr><th>Model</th><th>Context</th><th>In / Mtok</th><th>Out / Mtok</th><th></th></tr></thead><tbody>' + (rows || '<tr><td colspan="5" class="muted">The endpoint returned an empty list.</td></tr>') + '</tbody></table></div></div>';
}

function renderProviders() {
  const st = S.state;
  const model = st.model || {};
  const providers = st.providers || [];
  const active = providers.find((p) => p.active) || {};
  const liveProviders = providers.filter((p) => p.id === 'openrouter' || p.local || p.id === 'custom');
  const catalog = (S.models && S.models.models) || [];

  const head = '<div class="view-head"><div><h2>Providers & Models</h2><p>Pick the model that fits the job. Keys are stored in your OS keyring or read from the environment — never in the project.</p></div><span class="grow"></span>' +
    '<button class="tc-btn tc-btn--ghost tc-btn--sm" type="button" data-act="nav" data-to="doctor">Doctor</button></div>';

  const current = panel('Current model',
    '<div class="two-field"><div>' + kv([
      ['Model', '<span class="mono">' + esc(model.id || '—') + '</span>'],
      ['Provider', esc(model.vendor_name || st.config.provider || '—')],
      ['Protocol', esc(model.protocol || '—')],
      ['Context', model.context_window ? fmtTokens(model.context_window) + ' tokens' : '—'],
    ]) + '</div><div>' + kv([
      ['Base URL', '<span class="mono small wrap-anywhere">' + esc(model.base_url || st.config.base_url || '—') + '</span>'],
      ['Input / Mtok', model.price ? '$' + Number(model.price.input_per_mtok).toFixed(2) : 'unknown (unverified)'],
      ['Output / Mtok', model.price ? '$' + Number(model.price.output_per_mtok).toFixed(2) : '—'],
      ['API key', active.has_key ? badge(active.source || 'found', 'success') : (active.key_required === false ? badge('not needed') : badge('missing', 'danger'))],
    ]) + '</div></div>' +
    (model.error ? alertBox('danger', 'Model problem', esc(model.error)) : ''),
    '<button class="tc-btn tc-btn--ghost tc-btn--sm" type="button" data-act="persist-model" title="Write provider and model to .truecode/config.toml">Save to project config</button>');

  const providerGrid = '<div class="grid-cards">' + providers.map(providerCard).join('') + '</div>';

  const liveSelect = '<select class="tc-select tc-select--sm" id="liveProvider" aria-label="Provider for live list" style="width:auto">' +
    liveProviders.map((p) => '<option value="' + esc(p.id) + '"' + (p.id === (S.liveProvider || st.config.provider) ? ' selected' : '') + '>' + esc(p.name) + '</option>').join('') + '</select>';
  const modelsPanel = panel('Model catalogue',
    '<div class="tc-toolbar" style="margin-bottom:10px;display:flex;gap:8px;flex-wrap:wrap;align-items:center">' +
      '<div class="tc-search" style="flex:1;min-width:200px"><span class="tc-search__icon">⌕</span><input class="tc-input" id="modelFilter" type="search" placeholder="Filter models by name or vendor…" value="' + esc(S.modelFilter) + '" aria-label="Filter models"></div>' +
      liveSelect +
      '<button class="tc-btn tc-btn--secondary tc-btn--sm" type="button" data-act="live-models">' + (S.liveLoading ? 'Loading…' : 'Fetch live list') + '</button>' +
      '<label class="tc-check small"><input type="checkbox" id="persistModel" checked> Save choice to project</label>' +
    '</div>' +
    '<div class="tc-table-wrap" style="max-height:420px;overflow:auto"><table class="tc-table tc-table--compact" id="modelTable"><thead><tr><th>Model</th><th>Vendor</th><th>Context</th><th>In / Mtok</th><th>Out / Mtok</th><th></th></tr></thead><tbody id="modelRows">' + (S.models ? modelRowsHtml() : '<tr><td colspan="6"><span class="tc-spinner tc-spinner--sm"></span> Loading catalogue…</td></tr>') + '</tbody></table></div>' +
    (catalog.length ? '<div class="small muted" style="margin-top:8px">' + catalog.length + ' models in the built-in catalogue. Prices are per million tokens in USD and may be unverified for new models.</div>' : '') +
    liveModelsHtml());

  const custom = panel('Custom endpoint',
    '<div class="two-field">' +
      '<label class="tc-field"><span class="tc-label">Base URL</span><input class="tc-input tc-input--mono" id="customBase" placeholder="https://host/v1" value="' + esc(st.config.base_url || '') + '"></label>' +
      '<label class="tc-field"><span class="tc-label">API style</span><select class="tc-select" id="customStyle">' +
        ['openai', 'anthropic', 'google'].map((s) => '<option value="' + s + '"' + ((st.config.api_style || 'openai') === s ? ' selected' : '') + '>' + s + '</option>').join('') +
      '</select></label>' +
      '<label class="tc-field"><span class="tc-label">Model id <span class="tc-label__optional">required</span></span><input class="tc-input tc-input--mono" id="customModel" placeholder="e.g. llama-3.3-70b" value="' + esc(st.config.provider === 'custom' ? st.config.model : '') + '"></label>' +
      '<label class="tc-field"><span class="tc-label">API key env var <span class="tc-label__optional">optional</span></span><input class="tc-input tc-input--mono" id="customEnv" placeholder="' + esc(st.config.has_custom_key_env ? 'currently set — leave empty to keep' : 'e.g. MY_LOCAL_KEY') + '" value=""></label>' +
    '</div>' +
    '<p class="small-note" style="margin:8px 0 10px">For llama.cpp, vLLM, LM Studio or any OpenAI/Anthropic-compatible gateway. Leave the key empty for local servers. Settings are written to <span class="mono">.truecode/config.toml</span>.</p>' +
    '<button class="tc-btn tc-btn--secondary tc-btn--sm" type="button" data-act="custom-save">Activate custom endpoint</button>');

  const note = alertBox('info', 'About keys', 'Storing a key writes it to your operating system\'s credential store. Environment variables also work. Nothing secret is written into the project folder, session logs or this interface.');

  return '<div class="view-pad">' + head + '<div class="stack-16">' + current + modelsPanel +
    '<div><div class="tc-section-title" style="font-weight:600;color:var(--tc-text-strong);margin-bottom:8px">Providers</div>' + providerGrid + '</div>' +
    '<div class="two-col">' + custom + note + '</div>' +
    '</div></div>';
}

/* ------------------------------------------------------------------ doctor */

function renderDoctor() {
  const doc = S.doctor;
  const head = '<div class="view-head"><div><h2>Doctor</h2><p>Checks the provider, model, key, project rules, notes, skills and session folder in one pass.</p></div><span class="grow"></span>' +
    '<button class="tc-btn tc-btn--secondary tc-btn--sm" type="button" data-act="doctor-run">Run checks again</button></div>';
  if (!doc) return '<div class="view-pad">' + head + '<div class="muted"><span class="tc-spinner tc-spinner--sm"></span> Running checks…</div></div>';
  const alert = doc.ready
    ? alertBox('success', 'true-code is ready', 'Every check passed. You can start or continue a session on the Chat page.')
    : alertBox('danger', 'Some checks need attention', 'Fix the failed checks below, then run the checks again.',
      '<button class="tc-btn tc-btn--primary tc-btn--sm" type="button" data-act="nav" data-to="providers">Open providers</button><button class="tc-btn tc-btn--secondary tc-btn--sm" type="button" data-act="nav" data-to="rules">Open rules</button>');
  const rows = (doc.checks || []).map((c) => checkRow(c.ok, c.label, c.detail)).join('');
  return '<div class="view-pad">' + head + '<div class="stack-16">' + alert +
    panel('Checks', rows || '<div class="muted">No checks reported.</div>', '<span class="tc-badge tc-badge--outline">v' + esc(doc.version || '') + '</span>') +
    '<div class="card-actions"><button class="tc-btn tc-btn--secondary tc-btn--sm" type="button" data-act="nav" data-to="verify">Run project verification</button><button class="tc-btn tc-btn--ghost tc-btn--sm" type="button" data-act="nav" data-to="mcp">Test MCP connections</button></div>' +
    '</div></div>';
}

/* ------------------------------------------------------------------ verify */

function verifyResultsHtml() {
  const v = S.verify;
  if (!v) return emptyState('No verification yet', 'Run the project checks to see build and test evidence. true-code uses the same checks for its proof of work.',
    '<button class="tc-btn tc-btn--primary" type="button" data-act="verify-run">Run verification</button>');
  const rows = (v.results || []).map((r) =>
    '<div class="tc-accordion" style="margin-bottom:10px"><div class="tc-accordion__head">' +
      '<span class="tc-check-row__icon ' + (r.ok ? 'check-icon-ok' : 'check-icon-fail') + '" style="width:20px;height:20px;display:inline-flex;align-items:center;justify-content:center;border-radius:50%;background:' + (r.ok ? 'var(--tc-success-soft)' : 'var(--tc-danger-soft)') + '">' + (r.ok ? '✓' : '✕') + '</span>' +
      '<strong>' + esc(r.kind) + '</strong> ' + badge(r.ok ? 'passed' : 'failed', r.ok ? 'success' : 'danger') +
      '<span class="mono small muted">' + esc(r.command) + '</span><span class="grow"></span><span class="tc-badge tc-badge--outline mono">exit ' + esc(r.exit_code) + '</span></div>' +
      '<pre class="tc-log__body" style="margin-top:8px;border:1px solid var(--tc-border);border-radius:var(--tc-radius-sm);background:var(--tc-inset);max-height:260px">' + esc(r.output || '(no output)') + '</pre>' +
    '</div>').join('');
  return '<div class="stack-12">' +
    alertBox(v.passed ? 'success' : 'danger', (v.profile || 'Project') + ': ' + (v.passed ? 'all checks passed' : 'some checks failed'),
      (v.results || []).length + ' ' + plural((v.results || []).length, 'check') + ' ran in the project folder.') +
    (rows || '<div class="muted">No checks in this profile.</div>') + '</div>';
}

function renderVerify() {
  const head = '<div class="view-head"><div><h2>Verify</h2><p>Detects the project type and runs its checks, so you can see for yourself what passes. Verification runs from the project folder with your normal toolchain.</p></div><span class="grow"></span>' +
    '<button class="tc-btn tc-btn--primary tc-btn--sm" type="button" data-act="verify-run"' + (S.verifyRunning ? ' disabled' : '') + '>' + (S.verifyRunning ? '<span class="tc-spinner tc-spinner--sm"></span> Running…' : 'Run verification') + '</button></div>';
  return '<div class="view-pad">' + head + '<div class="stack-16">' + verifyResultsHtml() +
    alertBox('info', 'Why verify matters', 'A model can claim a fix without proving it. true-code treats work as <strong>UNVERIFIED</strong> until checks pass, and tells you when a verification is only partial.') +
    '</div></div>';
}

/* ------------------------------------------------------------------ learn */

function renderLearn() {
  const proj = S.project;
  const learning = (proj && proj.learning) || { concepts: [], weak_spots: [] };
  const concepts = learning.concepts || [];
  const weak = learning.weak_spots || [];
  const head = '<div class="view-head"><div><h2>Learn</h2><p>Learning mode asks one short question after a change. It is for your understanding — there is no score, no streak and no badge.</p></div><span class="grow"></span>' +
    '<button class="tc-btn tc-btn--primary tc-btn--sm" type="button" data-act="learn-start-session">Start a learning session</button></div>';

  const explain = panel('How learning mode works',
    '<ul class="clean-list">' +
      '<li><span class="bullet">•</span><span>When a session starts with learning on, true-code asks one question after it changes code — about the thing you just touched.</span></li>' +
      '<li><span class="bullet">•</span><span>Answer with a click. You always see why an answer is right or wrong; a wrong answer never stops the work.</span></li>' +
      '<li><span class="bullet">•</span><span>Concepts you miss are marked <strong>revisit</strong> and come up again later. Solid concepts fade into the background.</span></li>' +
      '<li><span class="bullet">•</span><span>The profile lives in <span class="mono">.truecode/learning.json</span> and never leaves your project.</span></li>' +
    '</ul>' +
    '<div class="small muted" style="margin-top:10px">Current session learning mode: <strong>' + (S.state.session.teaching ? 'on' : 'off') + '</strong>.</div>');

  const weakBox = weak.length
    ? alertBox('warn', 'Worth revisiting', 'These concepts were answered incorrectly or not yet answered correctly: <strong>' + weak.map(esc).join(', ') + '</strong>. true-code picks them again in future learning sessions.')
    : '';

  const table = concepts.length
    ? '<div class="tc-table-wrap"><table class="tc-table tc-table--compact"><thead><tr><th>Concept</th><th>Asked</th><th>Correct</th><th>Rate</th><th>Status</th></tr></thead><tbody>' +
      concepts.map((c) => {
        const rate = c.seen > 0 ? Math.round((c.correct / c.seen) * 100) + '%' : '—';
        const st = c.solid ? badge('solid', 'success') : c.revisit ? badge('revisit', 'warn') : badge('learning');
        return '<tr><td><strong>' + esc(c.concept) + '</strong></td><td class="mono">' + esc(c.seen) + '</td><td class="mono">' + esc(c.correct) + '</td><td class="mono">' + rate + '</td><td>' + st + '</td></tr>';
      }).join('') + '</tbody></table></div>'
    : emptyState('No learning history yet', 'Start a learning session from the button above. After a change, true-code asks one question about the code you just touched.');

  return '<div class="view-pad">' + head + '<div class="stack-16">' + weakBox + explain +
    panel('Concepts', table, '<span class="tc-badge tc-badge--outline">' + concepts.length + ' tracked</span>') + '</div></div>';
}
