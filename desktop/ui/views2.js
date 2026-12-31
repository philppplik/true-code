/* true-code desktop — views part 2: sessions, tools, rules, skills, hooks, mcp, settings, about. */
'use strict';

/* ------------------------------------------------------------------ sessions */

function clipText(text, max) {
  const s = String(text == null ? '' : text);
  return s.length > max ? s.slice(0, max) + '…' : s;
}

function prettyKind(kind) { return String(kind || 'event').replace(/_/g, ' '); }

function eventInfo(ev) {
  const k = ev.kind || 'event';
  const known = ['seq', 'at', 'kind'];
  const rest = {};
  for (const key of Object.keys(ev)) if (!known.includes(key)) rest[key] = ev[key];
  const cost = ev.cost && typeof ev.cost === 'object' ? (ev.cost.display || (ev.cost.usd != null ? fmtMoney(ev.cost.usd) : '')) : '';
  const table = {
    session_started: ['Session started', [ev.model, ev.mode].filter(Boolean).join(' · '), 'is-accent'],
    user_message: ['You', clipText(ev.content, 700), ''],
    assistant_message: ['Assistant', clipText(ev.content, 700), ''],
    tool_called: ['Tool · ' + (ev.tool || ''), clipText(ev.summary || JSON.stringify(ev.input || ''), 500), ''],
    approval_decided: ['Approval · ' + (ev.approved ? 'allowed' : 'declined'), clipText(ev.summary || ev.tool || '', 500), ev.approved ? 'is-success' : 'is-danger'],
    tool_completed: ['Tool finished' + (ev.is_error ? ' — failed' : ' — ok'), [ev.duration_ms != null ? ev.duration_ms + ' ms' : '', ev.output_bytes != null ? fmtTokens(ev.output_bytes) + ' bytes output' : ''].filter(Boolean).join(' · '), ev.is_error ? 'is-danger' : ''],
    constraint_violated: ['Rule broken', clipText((ev.description || '') + (ev.evidence ? ' — ' + ev.evidence : ''), 500), 'is-danger'],
    checkpointed: ['Checkpoint saved', ev.path || '', 'is-accent'],
    reverted: ['Change reverted', ev.path || '', 'is-success'],
    turn_completed: ['Turn completed', cost, ''],
    error: ['Error', clipText(ev.message || '', 500), 'is-danger'],
    compacted: ['Conversation compacted', ev.replaced_messages != null ? ev.replaced_messages + ' ' + plural(ev.replaced_messages, 'message') + ' replaced by a summary' : '', ''],
    asked: ['Question asked', [ev.concept, ev.question].filter(Boolean).join(' — '), ''],
    answered: ['Question answered', (ev.concept || '') + (ev.correct === true ? ' — correct' : ev.correct === false ? ' — not quite, marked for revisiting' : ''), ev.correct === true ? 'is-success' : 'is-warn'],
  };
  if (table[k]) return { title: table[k][0], text: table[k][1], cls: table[k][2] };
  let text = '';
  try { text = JSON.stringify(rest); } catch (_) { text = ''; }
  return { title: prettyKind(k), text: clipText(text, 400), cls: '' };
}

function renderSessions() {
  const rows = S.sessions || [];
  const head = '<div class="view-head"><div><h2>Sessions</h2><p>Every session is an append-only log in <span class="mono">.truecode/sessions/</span>. Read a session\'s history, or undo the newest change it made.</p></div><span class="grow"></span>' +
    '<button class="tc-btn tc-btn--ghost tc-btn--sm" type="button" data-act="sessions-refresh">Refresh</button></div>';

  if (!S.sessionsLoaded) return '<div class="view-pad">' + head + panel('All sessions', '<div class="muted"><span class="tc-spinner tc-spinner--sm"></span> Loading sessions…</div>') + '</div>';

  const table = rows.length
    ? '<div class="tc-table-wrap"><table class="tc-table tc-table--compact"><thead><tr><th>Session</th><th>Model</th><th>Started</th><th>Messages</th><th>Tools</th><th>Changes</th><th>Spend</th><th>Undo</th><th></th></tr></thead><tbody>' +
      rows.map((s) => '<tr><td class="mono">' + esc(shortId(s.id)) + (S.state.session.id === s.id ? ' ' + badge('live', 'accent') : '') + (s.errors ? ' ' + badge(s.errors + ' ' + plural(s.errors, 'error'), 'danger') : '') + '</td>' +
        '<td class="mono small">' + esc(s.model || '—') + '</td>' +
        '<td class="small muted nowrap">' + esc(fmtTime(s.started_at)) + '</td>' +
        '<td class="mono small">' + esc(s.user_messages) + ' / ' + esc(s.assistant_messages) + '</td>' +
        '<td class="mono small">' + esc(s.tool_calls) + '</td>' +
        '<td class="mono small">' + esc(s.checkpoints) + (s.reverted ? ' (' + esc(s.reverted) + ' reverted)' : '') + '</td>' +
        '<td class="mono small">' + fmtMoney(s.spent_usd) + '</td>' +
        '<td>' + (s.undoable ? badge('yes', 'success') : '<span class="muted small">no</span>') + '</td>' +
        '<td><button class="tc-btn tc-btn--secondary tc-btn--sm" type="button" data-act="session-open" data-id="' + esc(s.id) + '">Open</button></td></tr>').join('') +
      '</tbody></table></div>'
    : emptyState('No sessions yet', 'Sessions appear here after your first prompt. They stay in the project folder, so nothing is lost when the window closes.');

  let detail = '';
  if (S.sessionDetail) {
    const d = S.sessionDetail;
    const events = Array.isArray(d.events) ? d.events : [];
    const timeline = events.map((ev) => {
      const info = eventInfo(ev);
      return '<li class="' + info.cls + '"><span class="tc-timeline__time">' + fmtClock(ev.at) + ' · ' + esc(prettyKind(ev.kind)) + '</span>' +
        '<div class="tc-timeline__title">' + esc(info.title) + '</div>' +
        (info.text ? '<div class="tc-timeline__text">' + esc(info.text) + '</div>' : '') + '</li>';
    }).join('');
    const titleRow = (S.sessions || []).find((s) => s.id === d.id);
    detail = panel(titleRow && titleRow.title ? titleRow.title : ('Session ' + shortId(d.id)),
      (d.undoable ? alertBox('warn', 'This session can undo its newest change',
        'Undo reverts <span class="mono">' + esc(d.undoable.path) + '</span>' + (d.undoable.backup ? ' to the saved backup.' : ' by deleting the file true-code created.') + ' Undoing does not undo earlier changes in the same session one by one — run it again only when the newest change is reverted.',
        '<button class="tc-btn tc-btn--danger tc-btn--sm" type="button" data-act="session-undo" data-id="' + esc(d.id) + '"' + (S.running || S.undoing ? ' disabled' : '') + '>' + (S.undoing ? 'Undoing…' : 'Undo newest change') + '</button>') : '') +
      (timeline ? '<ol class="tc-timeline" style="margin-top:12px">' + timeline + '</ol>' : '<div class="muted small">No events in this session.</div>'),
      '<button class="tc-btn tc-btn--secondary tc-btn--sm" type="button" data-act="chat-open" data-id="' + esc(d.id) + '">' + icon('message-square') + ' Open in chat</button>' +
      '<button class="tc-btn tc-btn--ghost tc-btn--sm" type="button" data-act="session-close">Close</button>');
  }

  return '<div class="view-pad">' + head + '<div class="stack-16">' +
    (detail || '') +
    panel('All sessions', table, '<span class="tc-badge tc-badge--outline">' + rows.length + '</span>') +
    alertBox('info', 'About undo', 'true-code keeps a backup before it edits a file, so undo never loses your work. Undo reverts the newest change in the session — check the change first, and run verification afterwards.') +
    '</div></div>';
}

/* ------------------------------------------------------------------ tools */

function renderTools() {
  const modes = S.state.tools || [];
  const description = { 'read-only': 'Inspects the project. Nothing is changed, no command is run, nothing is fetched.', write: 'Reads and proposes edits. Every file change is shown as a diff before it is applied.', full: 'Reads, edits and runs shell commands. Every change and command is still confirmed.' };
  const modeCards = '<div class="grid-cards">' + modes.map((m) =>
    '<div class="tc-card ' + (S.mode === m.mode ? 'tc-card--accent' : '') + '"><div class="tc-card__header"><span class="tc-card__title">' + esc(MODE_LABELS[m.mode] || m.mode) + '</span>' +
      (S.mode === m.mode ? badge('current mode', 'accent') : '') + '</div><div class="tc-card__body"><p class="tc-card__desc">' + esc(description[m.mode] || '') + '</p>' +
      '<div class="pill-list">' + (m.tools || []).map((t) => '<span class="tc-tag mono">' + esc(t.name) + '</span>').join('') + '</div>' +
      '<div class="small muted" style="margin-top:8px">' + (m.tools || []).length + ' ' + plural((m.tools || []).length, 'tool') + '</div>' +
      (S.mode !== m.mode ? '<div class="card-actions"><button class="tc-btn tc-btn--secondary tc-btn--sm" type="button" data-act="set-mode" data-mode="' + esc(m.mode) + '">Switch to ' + esc(m.mode) + '</button></div>' : '') +
      '</div></div>').join('') + '</div>';

  const seen = new Map();
  for (const m of modes) for (const t of m.tools || []) {
    if (!seen.has(t.name)) seen.set(t.name, { name: t.name, description: t.description, read_only: t.read_only, modes: [] });
    seen.get(t.name).modes.push(m.mode);
  }
  const tableRows = Array.from(seen.values()).map((t) => '<tr><td class="mono small"><strong>' + esc(t.name) + '</strong></td><td class="small">' + esc(t.description || '') + '</td>' +
    '<td>' + (t.read_only ? badge('read-only', 'success') : badge('changes state', 'warn')) + '</td>' +
    '<td>' + t.modes.map((m) => '<span class="tc-tag" style="margin:1px">' + esc(m) + '</span>').join(' ') + '</td></tr>').join('');

  return '<div class="view-pad">' +
    '<div class="view-head"><div><h2>Tools</h2><p>What the model can do depends on the permission mode. Each tool has one clear job, and anything that changes state is shown to you first.</p></div></div>' +
    '<div class="stack-16">' + modeCards +
    panel('Tool reference', '<div class="tc-table-wrap"><table class="tc-table tc-table--compact"><thead><tr><th>Tool</th><th>What it does</th><th>Kind</th><th>Allowed in</th></tr></thead><tbody>' + tableRows + '</tbody></table></div>') +
    '<div class="two-col">' +
    alertBox('info', 'Boundaries built in', 'Every tool result is capped at 32 kB with a visible marker. No tool can read or write outside the project root. Paths are canonicalised before access. Shell commands that are catastrophic are refused outright.') +
    alertBox('info', 'More tools', 'Skills add one <span class="mono">skill</span> tool that loads instructions on demand. MCP servers add <span class="mono">mcp__&lt;server&gt;__&lt;tool&gt;</span> tools — every call is confirmed, even if the server calls itself read-only.',
      '<button class="tc-btn tc-btn--secondary tc-btn--sm" type="button" data-act="nav" data-to="mcp">MCP servers</button><button class="tc-btn tc-btn--ghost tc-btn--sm" type="button" data-act="nav" data-to="skills">Skills</button>') +
    '</div></div></div>';
}

/* ------------------------------------------------------------------ rules */

function fileEditorCard(title, path, editorId, text, exists, hint, extraButtons = '') {
  return panel(title,
    '<div class="stack-8">' +
      '<div class="small muted">File: <span class="mono">' + esc(path) + '</span>' + (exists ? '' : ' (not created yet)') + '</div>' +
      (hint ? '<div class="small muted">' + hint + '</div>' : '') +
      '<textarea class="tc-textarea editor-area mono" id="' + editorId + '" spellcheck="false" aria-label="' + esc(title) + '">' + esc(text || '') + '</textarea>' +
      '<div class="card-actions">' +
        '<button class="tc-btn tc-btn--primary tc-btn--sm" type="button" data-act="file-save" data-path="' + esc(path) + '" data-editor="' + editorId + '">Save</button>' +
        '<button class="tc-btn tc-btn--ghost tc-btn--sm" type="button" data-act="file-reload" data-path="' + esc(path) + '">Reload</button>' +
        extraButtons +
      '</div>' +
    '</div>',
    '', 'editor-card');
}

function renderRules() {
  const p = S.project;
  if (!p) return '<div class="view-pad"><div class="muted"><span class="tc-spinner tc-spinner--sm"></span> Loading rules…</div></div>';
  const rules = p.rules || { constraints: [], reminders: [] };
  const file = (p.files && p.files.constraints) || { exists: false, text: '' };

  const head = '<div class="view-head"><div><h2>Rules</h2><p>Rules are plain language promises about the project. true-code checks them mechanically against every change before asking for approval.</p></div><span class="grow"></span>' +
    (file.exists ? '' : '<button class="tc-btn tc-btn--secondary tc-btn--sm" type="button" data-act="rules-init">Create starter file</button>') + '</div>';

  const parseError = rules.ok === false ? alertBox('danger', 'The rules file cannot be read', esc(rules.error || '') + '<br><span class="small">Fix the TOML in the editor below and save. Approvals are blocked while the file is invalid.</span>') : '';

  const constraints = (rules.constraints || []).length
    ? '<ul class="clean-list">' + rules.constraints.map((c) => '<li><span class="bullet">✓</span><span>' + esc(c) + '</span></li>').join('') + '</ul>'
    : '<div class="muted small">No checked rules yet. Add <span class="mono">[[rule]]</span> entries with <span class="mono">check = "…"</span> in the editor below.</div>';

  const reminders = (rules.reminders || []).length
    ? '<ul class="clean-list">' + rules.reminders.map((r) => '<li><span class="bullet" style="color:var(--tc-warning)">○</span><span>' + esc(r) + '</span></li>').join('') + '</ul>' +
      '<p class="small-note" style="margin:8px 0 0">Reminders are shown to the model, but they are <strong>not checked</strong> before a change. Only checked rules can block a change or be reported in the proof.</p>'
    : '<div class="muted small">No reminders. A reminder is a rule without a mechanical check — useful for style guidance, never for guarantees.</div>';

  const template = '[[rule]]\ndescription = "Do not add new dependencies without asking"\ncheck = "deps"\nevidence = "new crate or package added"\n';
  const hint = 'Format: <span class="mono">[[rule]]</span> with <span class="mono">description</span> and a <span class="mono">check</span> — for example <span class="mono">path</span>, <span class="mono">pattern</span> or <span class="mono">deps</span>. Without a check it is a reminder.';

  return '<div class="view-pad">' + head + '<div class="stack-16">' + parseError +
    '<div class="two-col">' +
      panel('Checked rules', constraints, '<span class="tc-badge tc-badge--success">' + (rules.constraints || []).length + '</span>') +
      panel('Reminders', reminders, '<span class="tc-badge">' + (rules.reminders || []).length + '</span>') +
    '</div>' +
    fileEditorCard('Constraints file', '.truecode/constraints.toml', 'ed-constraints', file.text, file.exists, hint) +
    (!file.exists ? panel('Starter example', '<pre class="tc-log__body" style="border:1px solid var(--tc-border);border-radius:var(--tc-radius-sm);background:var(--tc-inset)">' + esc(template) + '</pre>') : '') +
    '</div></div>';
}

/* ------------------------------------------------------------------ skills & commands */

function renderSkills() {
  const p = S.project;
  if (!p) return '<div class="view-pad"><div class="muted"><span class="tc-spinner tc-spinner--sm"></span> Loading skills…</div></div>';
  const skills = p.skills || [];
  const commands = (p.commands && p.commands.items) || [];
  const instr = p.instructions || { sources: [], chars: 0 };
  const files = (p.files && p.files.instructions) || [];

  const skillsHtml = skills.length
    ? '<div class="stack-12">' + skills.map((sk) =>
      '<details class="tc-accordion"><summary><div class="tc-accordion__head"><strong class="mono">' + esc(sk.name) + '</strong><span class="small muted">' + esc(sk.description || '') + '</span>' +
      '<span class="grow"></span><span class="small faint mono">' + esc(sk.path || '') + '</span></div></summary>' +
      '<div class="tc-accordion__body"><pre class="tc-log__body" style="border:1px solid var(--tc-border);border-radius:var(--tc-radius-sm);background:var(--tc-inset);max-height:300px">' + esc(sk.body || '') + '</pre></div></details>').join('') + '</div>'
    : emptyState('No skills yet', 'A skill is a folder in <span class="mono">.truecode/skills/&lt;name&gt;/SKILL.md</span> with a short description at the top. The model sees the description and loads the body only when the task matches.');

  const commandsHtml = p.commands && p.commands.ok === false
    ? alertBox('danger', 'Commands cannot be loaded', esc(p.commands.error || ''))
    : commands.length
      ? '<div class="stack-12">' + commands.map((c) =>
        '<details class="tc-accordion"><summary><div class="tc-accordion__head"><strong class="mono">/' + esc(c.name) + '</strong>' + (c.argument_hint ? '<span class="tc-badge tc-badge--outline mono">' + esc(c.argument_hint) + '</span>' : '') +
        '<span class="small muted">' + esc(c.description || '') + '</span></div></summary><div class="tc-accordion__body"><pre class="tc-log__body" style="border:1px solid var(--tc-border);border-radius:var(--tc-radius-sm);background:var(--tc-inset);max-height:260px">' + esc(c.body || '') + '</pre></div></details>').join('') + '</div>'
      : emptyState('No project commands yet', 'Project commands are Markdown files in <span class="mono">.truecode/commands/&lt;name&gt;.md</span>. Type <span class="mono">/name</span> in the composer to run one.');

  const noteFiles = files.length ? files : ['TRUECODE.md', 'AGENTS.md', 'CLAUDE.md'].map((name) => ({ name, text: { exists: false, text: '' } }));
  const instrHtml = '<div class="stack-12">' + noteFiles.map((f, i) => {
    const edId = 'ed-note-' + i;
    const fexists = !!(f.text && f.text.exists);
    return '<details class="tc-accordion"><summary><div class="tc-accordion__head"><strong class="mono">' + esc(f.name) + '</strong>' + (fexists ? '' : badge('missing')) +
      '<span class="grow"></span><span class="small muted">' + (fexists ? esc(String((f.text.text || '').length)) + ' characters' : 'not created yet') + '</span></div></summary>' +
      '<div class="tc-accordion__body stack-8"><div class="small muted">Included in every session. Plain Markdown, plain language: build steps, conventions, things the model should not touch.</div>' +
      '<textarea class="tc-textarea editor-area mono" id="' + edId + '" style="min-height:180px" spellcheck="false" aria-label="' + esc(f.name) + '">' + esc(fexists ? (f.text.text || '') : '') + '</textarea>' +
      '<div class="card-actions"><button class="tc-btn tc-btn--primary tc-btn--sm" type="button" data-act="file-save" data-path="' + esc(f.name) + '" data-editor="' + edId + '">Save ' + esc(f.name) + '</button>' +
      '<button class="tc-btn tc-btn--ghost tc-btn--sm" type="button" data-act="project-refresh">Reload</button></div></div></details>';
  }).join('') + '</div>';

  return '<div class="view-pad">' +
    '<div class="view-head"><div><h2>Skills & Commands</h2><p>Skills teach the model a procedure on demand. Commands are reusable prompts you trigger with a slash in the composer.</p></div><span class="grow"></span>' +
    '<button class="tc-btn tc-btn--ghost tc-btn--sm" type="button" data-act="project-refresh">Refresh</button></div>' +
    '<div class="stack-16">' +
      panel('Skills', skillsHtml, '<span class="tc-badge tc-badge--outline">' + skills.length + '</span>') +
      panel('Project commands', commandsHtml, '<span class="tc-badge tc-badge--outline">' + commands.length + '</span>') +
      panel('Project notes', instrHtml, instr.chars ? '<span class="tc-badge tc-badge--outline">' + fmtTokens(instr.chars) + ' chars in context</span>' : '') +
    '</div></div>';
}

/* ------------------------------------------------------------------ hooks */

function renderHooks() {
  const p = S.project;
  if (!p) return '<div class="view-pad"><div class="muted"><span class="tc-spinner tc-spinner--sm"></span> Loading hooks…</div></div>';
  const hooks = p.hooks || { ok: true, items: [] };
  const file = (p.files && p.files.hooks) || { exists: false, text: '' };
  const sample = '[[hook]]\nevent = "pre-tool"              # pre-tool | post-tool | stop\nmatches = "write|edit"          # regex on the tool name; omit for every tool\ncommand = "test -z \\"$(git status --porcelain)\\" || exit 2"\n\n[[hook]]\nevent = "stop"\ncommand = "cargo test -q"\n';
  const evLabel = { 'pre-tool': 'Before a tool', 'post-tool': 'After a tool', stop: 'When the run ends' };
  const list = hooks.ok === false
    ? alertBox('danger', 'Hooks file cannot be loaded', esc(hooks.error || ''))
    : (hooks.items || []).length
      ? '<div class="stack-8">' + hooks.items.map((h) => '<div class="tc-tool tc-tool--done"><div class="tc-tool__head"><span class="tc-tool__glyph">↯</span><span class="tc-tool__name">' + esc(h.event) + '</span>' +
        '<span class="tc-tool__summary">' + esc(h.matches ? 'matches /' + h.matches + '/' : 'every tool') + '</span></div><pre class="tc-tool__body">' + esc(h.command) + '</pre></div>').join('') + '</div>'
      : emptyState('No hooks configured', 'Hooks run shell commands around tool calls and at the end of a run. Create <span class="mono">.truecode/hooks.toml</span> with the editor below.');

  return '<div class="view-pad">' +
    '<div class="view-head"><div><h2>Hooks</h2><p>Shell commands that run before or after tool calls, or when a run ends. A failing stop hook becomes evidence: its result is part of the proof.</p></div><span class="grow"></span>' +
    '<button class="tc-btn tc-btn--ghost tc-btn--sm" type="button" data-act="project-refresh">Refresh</button></div>' +
    '<div class="stack-16">' +
      alertBox('warn', 'Hooks are not a security boundary', 'They run shell commands with your full privileges from a file in the repository. Review this list before you start a session in a project you do not know.') +
      panel('Configured hooks', list, '<span class="tc-badge tc-badge--outline">' + (hooks.items || []).length + '</span>') +
      fileEditorCard('Hooks file', '.truecode/hooks.toml', 'ed-hooks', file.text || (file.exists ? '' : sample), file.exists,
        'Exit code <strong>2</strong> blocks the tool call and tells the model why. Any other non-zero exit is reported but does not block. Each hook gets 60 seconds.') +
      (!file.exists ? '' : '<div class="small muted">Events: pre-tool · post-tool · stop. <span class="mono">matches</span> is a regex on the tool name.</div>') +
    '</div></div>';
}

/* ------------------------------------------------------------------ mcp */

function renderMcp() {
  const p = S.project;
  if (!p) return '<div class="view-pad"><div class="muted"><span class="tc-spinner tc-spinner--sm"></span> Loading MCP servers…</div></div>';
  const mcp = p.mcp || { ok: true, servers: [] };
  const file = (p.files && p.files.mcp) || { exists: false, text: '' };
  const sample = '[servers.files]\ncommand = "npx"\nargs = ["-y", "@modelcontextprotocol/server-filesystem", "."]\n\n[servers.later]\ncommand = "whatever"\nenabled = false\n';
  const test = S.mcpTest;
  const testMap = {};
  if (test && Array.isArray(test.servers)) for (const s of test.servers) testMap[s.name] = s;

  const cards = mcp.ok === false
    ? alertBox('danger', 'MCP file cannot be loaded', esc(mcp.error || ''))
    : (mcp.servers || []).length
      ? '<div class="grid-cards">' + mcp.servers.map((s) => {
        const t = testMap[s.name];
        return '<div class="tc-card"><div class="tc-card__header"><span class="tc-card__title mono">' + esc(s.name) + '</span>' + (s.enabled ? badge('enabled', 'success') : badge('disabled')) + '</div>' +
          '<div class="tc-card__body"><div class="mono small muted wrap-anywhere">' + esc(s.command) + ' ' + esc((s.args || []).join(' ')) + '</div>' +
          ((s.env_keys || []).length ? '<div class="small muted" style="margin-top:4px">env: ' + esc((s.env_keys || []).join(', ')) + '</div>' : '') +
          (t ? (t.error ? alertBox('danger', 'Connection failed', esc(t.error)) : alertBox('success', t.tool_count + ' ' + plural(t.tool_count, 'tool') + ' available', (t.tools || []).map(esc).join('<br>'))) : '') +
          '</div></div>';
      }).join('') + '</div>'
      : emptyState('No MCP servers configured', 'Add servers in <span class="mono">.truecode/mcp.toml</span>. Each server is started when a session begins, and its tools are named <span class="mono">mcp__&lt;server&gt;__&lt;tool&gt;</span>.');

  const head = '<div class="view-head"><div><h2>MCP servers</h2><p>Connect external tools through the Model Context Protocol. Every MCP tool call is confirmed by you before it runs — including calls the server labels read-only.</p></div><span class="grow"></span>' +
    '<button class="tc-btn tc-btn--secondary tc-btn--sm" type="button" data-act="mcp-test"' + (S.mcpTesting ? ' disabled' : '') + '>' + (S.mcpTesting ? '<span class="tc-spinner tc-spinner--sm"></span> Testing…' : 'Test connections') + '</button></div>';

  const testSummary = test ? (test.servers && test.servers.length
    ? alertBox(test.ok ? 'success' : 'warn', test.ok ? 'All enabled servers connected' : 'Some servers did not connect', esc(String(test.connected || 0)) + ' connected · ' + (test.disabled ? test.disabled + ' disabled · ' : '') + (test.message ? esc(test.message) : 'See the cards above for details.'))
    : alertBox('info', test.message ? esc(test.message) : 'No servers configured.')) : '';

  return '<div class="view-pad">' + head + '<div class="stack-16">' + testSummary +
    panel('Servers', cards, '<span class="tc-badge tc-badge--outline">' + (mcp.servers || []).length + '</span>') +
    alertBox('info', 'How MCP is sandboxed', 'The server name comes from your config, not from the server — a server cannot rename itself into another namespace. Environment values are literal (no variable expansion). Server tools are only available when the server is enabled and reachable.') +
    fileEditorCard('MCP file', '.truecode/mcp.toml', 'ed-mcp', file.text || (file.exists ? '' : sample), file.exists,
      'One table per server: <span class="mono">[servers.name]</span> with <span class="mono">command</span>, <span class="mono">args</span>, optional <span class="mono">env</span> and <span class="mono">enabled</span>.') +
    '</div></div>';
}

/* ------------------------------------------------------------------ settings */

const THEME_COLORS = [
  ['accent', 'Accent'], ['accent_alt', 'Accent alt'], ['mint', 'Mint'], ['warn', 'Warning'], ['danger', 'Danger'],
  ['text', 'Text'], ['muted', 'Muted'], ['border', 'Border'], ['surface', 'Surface'], ['on_accent', 'On accent'], ['logo', 'Logo'], ['background', 'Background'],
];

function ensureSettings(reset) {
  if (!S.settings || reset) {
    const st = S.state;
    S.settings = {
      tab: S.settings ? S.settings.tab : 'theme',
      theme: clone(st.config.theme),
      boot: clone(st.config.boot),
      previewResolved: st.resolved_theme,
      previewTimer: null,
    };
  }
  return S.settings;
}

function normHex(value) {
  if (!value) return '';
  let v = String(value).trim().toLowerCase();
  if (!v.startsWith('#')) v = '#' + v;
  if (/^#[0-9a-f]{3}$/.test(v)) v = '#' + v[1] + v[1] + v[2] + v[2] + v[3] + v[3];
  return /^#[0-9a-f]{6}$/.test(v) ? v : '';
}

function effectiveColor(s, field) {
  const r = s.previewResolved || {};
  if (s.theme[field]) return normHex(s.theme[field]) || '#888888';
  if (field === 'background') return normHex(r.background || THEME_BG_DEFAULT[s.theme.name] || '#09090c') || '#09090c';
  return normHex(r[field]) || '#888888';
}

function themePreviewHtml() {
  const s = S.settings;
  const r = s.previewResolved || {};
  const theme = s.theme || {};
  const styleMap = {
    rounded: 'border-radius:10px;border:1px solid var(--tc-border)',
    plain: 'border-radius:2px;border:1px solid var(--tc-border)',
    double: 'border-radius:6px;border:double 3px var(--tc-border-strong)',
    thick: 'border-radius:8px;border:2px solid var(--tc-border-strong)',
  };
  const boxStyle = styleMap[theme.border_style] || styleMap.rounded;
  return panel('Live preview',
    '<div class="preview-box">' +
      '<div class="preview-swatch-row">' +
        ['accent', 'accent_alt', 'mint', 'warn', 'danger', 'logo'].map((f) => '<span class="preview-swatch" style="background:' + effectiveColor(s, f) + '" title="' + f + '"></span>').join('') +
      '</div>' +
      '<div><div style="font-size:var(--tc-text-lg);font-weight:700;color:var(--tc-text-strong);letter-spacing:-0.01em">' + esc(theme.name || r.name || 'theme') + '</div>' +
      '<div class="small muted">' + esc((S.state.themes.find((t) => t.name === theme.name) || {}).description || r.description || 'Your theme, live from the real tokens.') + '</div></div>' +
      '<div style="display:flex;gap:8px;flex-wrap:wrap;align-items:center"><button type="button" class="tc-btn tc-btn--primary tc-btn--sm">Primary</button><button type="button" class="tc-btn tc-btn--secondary tc-btn--sm">Secondary</button>' +
      badge('accent', 'accent') + badge('verified', 'success') + badge('warning', 'warn') + '</div>' +
      '<div style="' + boxStyle + ';padding:10px 12px;background:var(--tc-panel)"><div class="small" style="color:var(--tc-text)">A card with the chosen border style <span class="mono">(' + esc(theme.border_style || 'rounded') + ')</span>. Bold is <strong style="color:var(--tc-text-strong);font-weight:' + (theme.bold === false ? '400' : '700') + '">' + (theme.bold === false ? 'off' : 'on') + '</strong>, italic is <em style="font-style:' + (theme.italic ? 'italic' : 'normal') + '">' + (theme.italic ? 'on' : 'off') + '</em>.</div></div>' +
      '<div class="tc-diff"><div class="tc-diff__body"><div class="tc-diff__line is-del">- old line</div><div class="tc-diff__line is-add">+ new line</div></div></div>' +
      '<div class="preview-line">$ cargo test --workspace<br><span style="color:var(--tc-success)">test result: ok.</span> <span style="color:var(--tc-muted)">glyphs: ' + (theme.glyphs === 'ascii' ? '# . o x' : '● ◐ ○ ✓ ✕') + '</span></div>' +
    '</div>') +
    '<div class="small muted" style="margin-top:10px">Changes preview immediately and apply to the whole app. Press <strong>Save</strong> to keep them for CLI and next launch.</div>';
}

function updateSettingsPreview() {
  const s = S.settings;
  if (!s || S.view !== 'settings') return;
  const host = $('#settingsPreview');
  if (host) host.innerHTML = themePreviewHtml();
  for (const [field] of THEME_COLORS) {
    const picker = document.querySelector('[data-color-picker="' + field + '"]');
    const text = document.querySelector('[data-color-text="' + field + '"]');
    const eff = effectiveColor(s, field);
    if (picker) picker.value = eff;
    if (text) {
      text.value = s.theme[field] || '';
      text.setAttribute('placeholder', eff);
    }
  }
  const nameEl = $('#sideThemeName');
  if (nameEl) nameEl.textContent = (s.theme.name || 'midnight');
  const dot = $('#sideThemeDot');
  if (dot) dot.style.background = effectiveColor(s, 'accent');
}

function scheduleSettingsPreview() {
  const s = ensureSettings();
  clearTimeout(s.previewTimer);
  s.previewTimer = setTimeout(async () => {
    try {
      const res = await api('preview_theme', { theme: s.theme });
      if (res && res.ok) {
        s.previewResolved = res.resolved;
        applyTheme(res.resolved, s.theme);
        updateSettingsPreview();
      }
    } catch (err) {
      /* preview is best-effort */
    }
  }, 70);
}

function segmentedHtml(key, value, options, act = 'settings-set') {
  return '<div class="tc-segmented" role="group" aria-label="' + esc(key) + '">' + options.map(([v, label]) =>
    '<button type="button" class="' + (value === v ? 'is-active' : '') + '" aria-pressed="' + (value === v) + '" data-act="' + act + '" data-key="' + esc(key) + '" data-value="' + esc(v) + '">' + esc(label) + '</button>').join('') + '</div>';
}

function settingsThemeTab() {
  const s = S.settings;
  const st = S.state;
  const themes = st.themes || [];
  const picks = '<div class="theme-pick-grid">' + themes.map((t) => {
    const swatches = [t.accent || '#888', '#1a1a22', '#2a2a35'].map((c) => '<i style="background:' + esc(c) + '"></i>').join('');
    return '<button type="button" class="tc-theme-pick' + (s.theme.name === t.name ? ' is-active' : '') + '" data-act="settings-pick-theme" data-name="' + esc(t.name) + '" aria-pressed="' + (s.theme.name === t.name) + '" title="' + esc(t.description || '') + '">' +
      '<span class="tc-theme-pick__swatch">' + swatches + '</span><span class="tc-theme-pick__name">' + esc(t.name) + '</span>' + (t.active ? ' ' + badge('saved', 'success') : '') + '</button>';
  }).join('') + '</div>';

  const builtin = themes.filter((t) => t.builtin).map((t) => '<option value="' + esc(t.name) + '">' + esc(t.name) + '</option>').join('');
  const custom = panel('Create a custom theme',
    '<div class="two-field">' +
      '<label class="tc-field"><span class="tc-label">Theme name</span><input class="tc-input" id="newThemeName" placeholder="e.g. ocean-night" spellcheck="false"></label>' +
      '<label class="tc-field"><span class="tc-label">Start from</span><select class="tc-select" id="newThemeBase">' + builtin + '</select></label>' +
    '</div>' +
    '<label class="tc-field" style="margin-top:10px"><span class="tc-label">Description <span class="tc-label__optional">optional</span></span><input class="tc-input" id="newThemeDesc" placeholder="Short note shown on the theme card"></label>' +
    '<div class="small muted" style="margin:8px 0 10px">Writes a commented template to <span class="mono">.truecode/themes/&lt;name&gt;.toml</span>. Edit it here or pick it as your theme afterwards.</div>' +
    '<button class="tc-btn tc-btn--secondary tc-btn--sm" type="button" data-act="custom-theme-create">Create theme file</button>');

  return panel('Theme',
    '<div class="small muted" style="margin-bottom:10px">Pick a built-in or project theme. The same palette drives the CLI and this app.</div>' + picks +
    '<div class="card-actions"><button class="tc-btn tc-btn--primary tc-btn--sm" type="button" data-act="settings-save">Save theme</button>' +
    '<button class="tc-btn tc-btn--ghost tc-btn--sm" type="button" data-act="settings-reset">Reset changes</button>' +
    '<span class="small muted" style="align-self:center">Saved to <span class="mono">' + esc(st.paths.user_config || '~/.config/true-code/config.toml') + '</span></span></div>') + custom;
}

function settingsColorsTab() {
  const s = S.settings;
  const rows = THEME_COLORS.map(([field, label]) => {
    const eff = effectiveColor(s, field);
    return '<div class="tc-field"><label class="tc-label">' + esc(label) + ' <span class="tc-label__optional">' + (s.theme[field] ? 'overridden' : 'inherited') + '</span></label>' +
      '<div class="tc-input-group">' +
        '<input type="color" class="tc-color-field__swatch" style="width:34px;height:34px;padding:2px;border:1px solid var(--tc-border);border-radius:6px;background:var(--tc-panel);cursor:pointer" data-color-picker="' + field + '" value="' + eff + '" aria-label="' + esc(label) + ' colour">' +
        '<input class="tc-input tc-input--mono tc-input--sm" data-color-text="' + field + '" value="' + esc(s.theme[field] || '') + '" placeholder="' + eff + '" spellcheck="false" aria-label="' + esc(label) + ' hex value">' +
        '<button type="button" class="tc-btn tc-btn--ghost tc-btn--sm" data-act="settings-color-reset" data-field="' + field + '" title="Inherit from theme"' + (s.theme[field] ? '' : ' disabled') + '>↺</button>' +
      '</div></div>';
  }).join('');
  return panel('Colors',
    '<div class="small muted" style="margin-bottom:10px">Override single colours of the current theme. Empty means inherit. Hex values like <span class="mono">#7aa2f7</span> work too.</div>' +
    '<div class="color-rows">' + rows + '</div>' +
    '<div class="card-actions"><button class="tc-btn tc-btn--primary tc-btn--sm" type="button" data-act="settings-save">Save theme</button>' +
    '<button class="tc-btn tc-btn--ghost tc-btn--sm" type="button" data-act="settings-reset">Reset changes</button></div>');
}

function settingsStyleTab() {
  const s = S.settings;
  const t = s.theme;
  return '<div class="stack-16">' +
    panel('Borders & glyphs',
      '<div class="stack-12">' +
        '<div class="tc-field"><span class="tc-label">Border style</span>' + segmentedHtml('border_style', t.border_style || 'rounded', [['rounded', 'Rounded'], ['plain', 'Plain'], ['double', 'Double'], ['thick', 'Thick']]) + '</div>' +
        '<div class="tc-field"><span class="tc-label">Glyph set</span>' + segmentedHtml('glyphs', t.glyphs || 'unicode', [['unicode', 'Unicode ● ◐ ✓'], ['ascii', 'ASCII # . x']]) + '<span class="tc-hint">ASCII keeps the CLI readable in terminals without Unicode support. The desktop app always uses vector icons.</span></div>' +
      '</div>') +
    panel('Typography',
      '<div class="stack-12">' +
        '<label class="tc-switch"><input type="checkbox" data-setting-toggle="bold"' + (t.bold === false ? '' : ' checked') + '><span class="tc-switch__track"></span>Bold headings</label>' +
        '<label class="tc-switch"><input type="checkbox" data-setting-toggle="italic"' + (t.italic ? ' checked' : '') + '><span class="tc-switch__track"></span>Italic for secondary text</label>' +
      '</div>') +
    panel('Logo',
      '<div class="tc-field"><span class="tc-label">Logo style</span>' + segmentedHtml('logo_style', t.logo_style || 'gradient', [['gradient', 'Gradient'], ['solid', 'Solid'], ['minimal', 'Minimal']]) + '<span class="tc-hint">Minimal hides the mark and shows the wordmark only.</span></div>') +
    '<div class="card-actions"><button class="tc-btn tc-btn--primary tc-btn--sm" type="button" data-act="settings-save">Save theme</button><button class="tc-btn tc-btn--ghost tc-btn--sm" type="button" data-act="settings-reset">Reset changes</button></div>' +
    '</div>';
}

function settingsBootTab() {
  const s = S.settings;
  const b = s.boot;
  return panel('Boot intro',
    '<div class="stack-12">' +
      '<label class="tc-switch"><input type="checkbox" data-boot-toggle="enabled"' + (b.enabled === false ? '' : ' checked') + '><span class="tc-switch__track"></span>Play the intro when the app opens</label>' +
      '<div class="tc-field"><span class="tc-label">Animation</span>' + segmentedHtml('animation', b.animation || 'logo', [['logo', 'Logo + wordmark'], ['wordmark', 'Wordmark only'], ['none', 'None']], 'settings-set-boot') + '</div>' +
      '<label class="tc-field"><span class="tc-label">Duration <span class="tc-label__optional"><span id="bootDurationLabel">' + esc(b.duration_ms || 900) + ' ms</span></span></span>' +
        '<input class="tc-range" type="range" min="200" max="3000" step="50" value="' + esc(b.duration_ms || 900) + '" data-boot-range aria-label="Intro duration"></label>' +
      '<label class="tc-switch"><input type="checkbox" data-boot-toggle="skip_on_key"' + (b.skip_on_key === false ? '' : ' checked') + '><span class="tc-switch__track"></span>Any key or click skips the intro</label>' +
      '<div class="card-actions"><button class="tc-btn tc-btn--secondary tc-btn--sm" type="button" data-act="boot-preview">Preview intro</button>' +
      '<button class="tc-btn tc-btn--primary tc-btn--sm" type="button" data-act="settings-save">Save boot settings</button>' +
      '<button class="tc-btn tc-btn--ghost tc-btn--sm" type="button" data-act="settings-reset">Reset changes</button></div>' +
      '<p class="small-note" style="margin:0">The intro also plays in the CLI. Keep it short; it never blocks input when skipping is on.</p>' +
    '</div>');
}

function settingsSessionTab() {
  const st = S.state;
  const cfg = st.config;
  const budget = cfg.budget || { session_limit_usd: 5, warn_at_percent: 80 };
  const file = (S.project && S.project.files && S.project.files.config) || { exists: false, text: '' };
  const form = panel('Project session settings',
    '<div class="two-field">' +
      '<label class="tc-field"><span class="tc-label">Session budget (USD)</span><input class="tc-input" id="setBudgetLimit" type="number" min="0" step="0.5" value="' + esc(budget.session_limit_usd) + '"><span class="tc-hint">0 turns the budget warning off. A session stops when the limit is reached.</span></label>' +
      '<label class="tc-field"><span class="tc-label">Warn at (%)</span><input class="tc-input" id="setBudgetWarn" type="number" min="1" max="100" step="5" value="' + esc(budget.warn_at_percent) + '"></label>' +
      '<label class="tc-field"><span class="tc-label">Base URL override <span class="tc-label__optional">optional</span></span><input class="tc-input tc-input--mono" id="setBaseUrl" value="' + esc(cfg.base_url || '') + '" placeholder="provider default"></label>' +
      '<label class="tc-field"><span class="tc-label">API style</span><select class="tc-select" id="setApiStyle"><option value="">provider default</option>' +
        ['openai', 'anthropic', 'google'].map((s) => '<option value="' + s + '"' + (cfg.api_style === s ? ' selected' : '') + '>' + s + '</option>').join('') + '</select></label>' +
      '<label class="tc-field"><span class="tc-label">API key env var <span class="tc-label__optional">optional — leave empty to keep current</span></span><input class="tc-input tc-input--mono" id="setKeyEnv" placeholder="' + (cfg.has_custom_key_env ? 'custom variable is set' : 'provider default') + '"></label>' +
    '</div>' +
    '<label class="tc-field" style="margin-top:12px"><span class="tc-label">Extra system prompt <span class="tc-label__optional">appended to the built-in prompt</span></span>' +
      '<textarea class="tc-textarea" id="setSystemPrompt" rows="3" placeholder="Project-specific instructions for every session…">' + esc(cfg.system_prompt || '') + '</textarea></label>' +
    '<div class="small muted" style="margin:8px 0 10px">Written to the project file <span class="mono">.truecode/config.toml</span>. Budget and prompt take effect on the next session.</div>' +
    '<button class="tc-btn tc-btn--primary tc-btn--sm" type="button" data-act="settings-session-save">Save project settings</button>');
  const model = st.model || {};
  const activeProvider = (st.providers || []).find((p) => p.active) || {};
  const resolvedCard = panel('Resolved configuration',
    kv([
      ['Effective model', '<span class="mono">' + esc(model.id || '—') + '</span>'],
      ['Provider', esc(model.vendor_name || '—')],
      ['Protocol', esc(model.protocol || '—')],
      ['Endpoint', '<span class="mono small wrap-anywhere">' + esc(model.base_url || '—') + '</span>'],
      ['API key', activeProvider.has_key ? badge(activeProvider.source || 'found', 'success') : (activeProvider.key_required === false ? badge('not needed') : badge('missing', 'danger'))],
      ['Theme', esc(cfg.theme.name || '—') + (cfg.theme.description ? ' — ' + esc(cfg.theme.description) : '')],
      ['Boot intro', (st.config.boot && st.config.boot.enabled === false ? 'off' : 'on') + ' · ' + esc((st.config.boot && st.config.boot.animation) || 'logo') + ' · ' + esc((st.config.boot && st.config.boot.duration_ms) || 900) + ' ms'],
      ['User config', '<span class="mono small wrap-anywhere">' + esc(st.paths.user_config || '—') + '</span>'],
      ['Project config', '<span class="mono small wrap-anywhere">' + esc(st.paths.project_config || '—') + '</span>'],
    ]),
    '<button class="tc-btn tc-btn--ghost tc-btn--sm" type="button" data-act="settings-refresh">Refresh</button>');
  const editor = fileEditorCard('Project config file', '.truecode/config.toml', 'ed-config', file.text, file.exists,
    'Raw TOML editor for the project. Saving validates the file and reloads the config. Provider keys are never stored here.');
  return '<div class="stack-16">' + form + resolvedCard + editor + '</div>';
}

function renderSettings() {
  const s = ensureSettings();
  const tabs = [['theme', 'Theme'], ['colors', 'Colors'], ['style', 'Style'], ['boot', 'Boot'], ['session', 'Session & project']];
  const tabsHtml = '<div class="tc-tabs tabs-row" role="tablist" aria-label="Settings sections">' + tabs.map(([id, label]) =>
    '<button type="button" class="tc-tab' + (s.tab === id ? ' is-active' : '') + '" role="tab" aria-selected="' + (s.tab === id) + '" data-act="settings-tab" data-tab="' + id + '">' + label + '</button>').join('') + '</div>';
  let left = '';
  if (s.tab === 'colors') left = settingsColorsTab();
  else if (s.tab === 'style') left = settingsStyleTab();
  else if (s.tab === 'boot') left = settingsBootTab();
  else if (s.tab === 'session') left = settingsSessionTab();
  else left = settingsThemeTab();

  return '<div class="view-pad">' +
    '<div class="view-head"><div><h2>Settings</h2><p>Appearance and session settings. Theme and boot are saved to your user config; project options live in <span class="mono">.truecode/config.toml</span>.</p></div></div>' +
    tabsHtml +
    '<div class="settings-grid"><div>' + left + '</div><div class="sticky-preview" id="settingsPreview">' + themePreviewHtml() + '</div></div>' +
    '</div>';
}

/* ------------------------------------------------------------------ about */

function renderAbout() {
  const a = S.about;
  const st = S.state;
  const head = '<div class="view-head"><div><h2>About</h2><p>What true-code is, who makes it, and what it is built on.</p></div></div>';
  if (!a) return '<div class="view-pad">' + head + '<div class="muted"><span class="tc-spinner tc-spinner--sm"></span> Loading…</div></div>';
  const info = a.about || {};
  const app = a.app || st.app || {};
  const tabs = [['about', 'About'], ['developer', 'Developer'], ['licenses', 'Licenses'], ['update', 'Update']];
  const tab = S.aboutTab || 'about';
  const tabsHtml = '<div class="tc-tabs tabs-row" role="tablist">' + tabs.map(([id, label]) =>
    '<button type="button" class="tc-tab' + (tab === id ? ' is-active' : '') + '" role="tab" aria-selected="' + (tab === id) + '" data-act="about-tab" data-tab="' + id + '">' + label + '</button>').join('') + '</div>';

  const logoSrc = (st.resolved_theme || {}).logo_style === 'solid' ? 'logo.svg' : 'logo-gradient.svg';
  const hero = '<div class="tc-card"><div class="tc-card__body about-hero">' +
    ((st.resolved_theme || {}).logo_style === 'minimal' ? '' : '<img src="' + logoSrc + '" alt="">') +
    '<div class="grow"><h2>' + esc(info.name || 'true-code') + '</h2><p>' + esc(info.tagline || app.tagline || '') + '</p>' +
      '<div class="pill-list" style="margin-top:8px">' + badge('v' + (app.version || info.version || ''), 'accent') + badge('desktop · ' + (app.os || '') + ' ' + (app.arch || '')) + badge('license ' + (info.license || 'MIT')) + '</div></div>' +
    '<div class="card-actions" style="margin-top:0">' +
      '<button class="tc-btn tc-btn--secondary tc-btn--sm" type="button" data-act="open-url" data-url="' + esc(info.repository || 'https://github.com/philppplik/true-code') + '">Repository ↗</button>' +
      (info.website ? '<button class="tc-btn tc-btn--ghost tc-btn--sm" type="button" data-act="open-url" data-url="' + esc(info.website) + '">Website ↗</button>' : '') +
    '</div></div></div>';

  let body = '';
  if (tab === 'developer') {
    body = panel('Developer',
      '<div class="prose">' + (info.developer_prose || []).map((p) => '<p>' + esc(p) + '</p>').join('') + '</div>' +
      kv([['Developer', esc(info.developer || '')], ['GitHub', '<button class="tc-link" type="button" data-act="open-url" data-url="' + esc(info.developer_github || '') + '">' + esc(info.developer_github || '') + '</button>']]));
  } else if (tab === 'licenses') {
    const crates = info.crates || [];
    body = '<div class="stack-16">' + panel('Crates', '<div class="tc-table-wrap"><table class="tc-table tc-table--compact"><thead><tr><th>Crate</th><th>License</th><th>Purpose</th></tr></thead><tbody>' +
      crates.map((c) => '<tr><td class="mono">' + esc(c.name) + '</td><td>' + badge(c.license || '', 'outline') + '</td><td class="small">' + esc(c.purpose || '') + '</td></tr>').join('') +
      '</tbody></table></div>', '<span class="tc-badge tc-badge--outline">' + crates.length + ' crates</span>') +
      panel('License', '<div class="mono small muted" style="margin-bottom:6px">' + esc(info.license || '') + '</div><pre class="tc-log__body" style="border:1px solid var(--tc-border);border-radius:var(--tc-radius-sm);background:var(--tc-inset);max-height:300px">' + esc(info.license_text || '') + '</pre>') + '</div>';
  } else if (tab === 'update') {
    const u = S.updateInfo;
    let result = '';
    if (u) {
      if (!u.ok) result = alertBox('warn', 'Update check failed', esc(u.message || 'GitHub could not be reached. Check your network and try again.'));
      else if (u.update_available) result = alertBox('info', 'Version ' + esc(u.latest) + ' is available', 'You have <strong>' + esc(u.current) + '</strong>' + (u.published_at ? ' · released ' + esc(String(u.published_at).slice(0, 10)) : '') + (u.assets ? ' · ' + esc(u.assets) + ' downloadable ' + plural(u.assets, 'asset') : '') + '. Install the newest release for your operating system, or update the CLI with <span class="mono">truecode update --yes</span>.',
        '<button class="tc-btn tc-btn--primary tc-btn--sm" type="button" data-act="open-url" data-url="' + esc(u.url || info.repository) + '">Open release ↗</button>') +
        (u.notes ? '<pre class="tc-log__body" style="margin-top:10px;border:1px solid var(--tc-border);border-radius:var(--tc-radius-sm);background:var(--tc-inset)">' + esc(u.notes) + '</pre>' : '');
      else result = alertBox('success', 'You are up to date', 'Version <strong>' + esc(u.current) + '</strong> is the newest release on GitHub.');
    }
    body = panel('Updates',
      '<div class="prose"><p>This app is version <strong>' + esc(app.version || '') + '</strong>. Desktop releases are published on GitHub for Windows, macOS and Linux. The CLI updates itself with <span class="mono">truecode update --yes</span>.</p></div>' +
      '<div class="card-actions"><button class="tc-btn tc-btn--primary tc-btn--sm" type="button" data-act="update-check"' + (S.updateChecking ? ' disabled' : '') + '>' + (S.updateChecking ? '<span class="tc-spinner tc-spinner--sm"></span> Checking…' : 'Check for updates') + '</button>' +
      '<button class="tc-btn tc-btn--secondary tc-btn--sm" type="button" data-act="open-url" data-url="' + esc(info.repository || '') + '/releases">All releases ↗</button></div>' +
      (result ? '<div style="margin-top:12px">' + result + '</div>' : ''));
  } else {
    body = panel('About true-code',
      '<div class="prose">' + (info.about || []).map((p) => '<p>' + esc(p) + '</p>').join('') + '</div>' +
      '<div style="margin-top:12px">' + kv([
        ['Version', esc(info.version || app.version || '')],
        ['License', esc(info.license || '')],
        ['Repository', '<button class="tc-link" type="button" data-act="open-url" data-url="' + esc(info.repository || '') + '">' + esc(info.repository || '') + '</button>'],
        ['Website', '<button class="tc-link" type="button" data-act="open-url" data-url="' + esc(info.website || '') + '">' + esc(info.website || '') + '</button>'],
        ['This build', esc('true-code desktop · ' + (app.os || '') + ' · ' + (app.arch || ''))],
        ['Design system', '<button class="tc-link" type="button" data-act="open-url" data-url="' + esc((info.repository || 'https://github.com/philppplik/true-code') + '/blob/main/design/index.html') + '">design/index.html — live component docs ↗</button>'],
      ]) + '</div>');
  }

  return '<div class="view-pad">' + head + '<div class="stack-16">' + hero + tabsHtml + body +
    '<div class="small muted">The desktop app is an interface over the same engine as the CLI: every session, rule, proof and theme behaves the same way.</div>' +
    '</div></div>';
}
