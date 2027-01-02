/* true-code desktop — shell, rendering, overlays, events, boot. */
'use strict';

/* ------------------------------------------------------------------ shell */

function currentModel() { return (S.state && S.state.model) || {}; }

function navItemHtml([id, label, iconName]) {
  const active = S.view === id;
  return '<button type="button" class="tc-nav-item' + (active ? ' is-active' : '') + '" data-act="nav" data-to="' + id + '"' + (active ? ' aria-current="page"' : '') + '>' +
    '<span class="tc-nav-item__icon" aria-hidden="true">' + icon(iconName || 'dot') + '</span><span class="tc-nav-item__label">' + esc(label) + '</span></button>';
}

// Setup is not part of every day. The group stays collapsed until it is opened
// or one of its pages is active; a small count says when something is missing.
function setupIssueCount() {
  const st = S.state;
  if (!st) return 0;
  let issues = 0;
  const active = (st.providers || []).find((p) => p.active);
  if (!active || (active.key_required && !active.has_key) || (st.model && st.model.error)) issues++;
  if (S.doctor && S.doctor.ready === false && issues === 0) issues++;
  return issues;
}

function renderChats() {
  const host = $('#chatList');
  if (!host) return;
  const liveId = S.state && S.state.session && S.state.session.active ? S.state.session.id : null;
  const items = (S.sessions || []).map((s) => ({
    id: s.id,
    title: s.title || ('Session ' + shortId(s.id)),
    at: s.last_at || s.started_at,
    live: !!liveId && s.id === liveId,
  }));
  if (liveId && !items.some((it) => it.live)) {
    items.unshift({ id: liveId, title: 'Current chat', at: new Date().toISOString(), live: true });
  }
  let html = '<div class="tc-nav__section chats__head"><span>Chats</span>' + (S.sessionsLoaded ? '' : '<span class="chats__hint">loading…</span>') + '</div>';
  if (!items.length) {
    html += '<div class="chats__empty">' + (S.sessionsLoaded ? 'No chats yet. Start one with New chat.' : 'Loading chats…') + '</div>';
  } else {
    html += items.slice(0, 14).map((it) => {
      const active = it.live && !S.viewingSession && S.view === 'chat';
      const viewing = S.viewingSession === it.id && S.view === 'chat';
      return '<button type="button" class="tc-nav-item chat-item' + (active || viewing ? ' is-active' : '') + '" data-act="chat-open" data-id="' + esc(it.id) + '" data-live="' + (it.live ? '1' : '0') + '"' + (active || viewing ? ' aria-current="page"' : '') + ' title="' + esc(it.title) + '">' +
        '<span class="tc-nav-item__icon" aria-hidden="true">' + icon(it.live ? 'message-square' : 'message-circle') + '</span>' +
        '<span class="chat-item__body"><span class="chat-item__title">' + esc(it.title) + '</span>' +
        '<span class="chat-item__meta">' + esc(relTime(it.at)) + (it.live ? ' · live' : '') + '</span></span></button>';
    }).join('');
  }
  host.innerHTML = html;
}

function renderNav() {
  const nav = $('#nav');
  if (!nav) return;
  const [workspace, setup] = NAV;
  let html = '<div class="tc-nav__section">' + esc(workspace.group) + '</div>' + workspace.items.map(navItemHtml).join('');
  const setupOpen = S.setupOpen || SETUP_VIEWS.includes(S.view);
  const issues = setupIssueCount();
  html += '<button type="button" class="tc-nav__section tc-nav__toggle' + (setupOpen ? ' is-open' : '') + '" data-act="setup-toggle" aria-expanded="' + setupOpen + '" title="Setup: providers, doctor, verify, learn">' +
    '<span>' + esc(setup.group) + '</span>' + (issues ? '<span class="setup-dot" title="Setup needs attention">' + issues + '</span>' : '') +
    '<span class="tc-nav__chev" aria-hidden="true">' + icon('chevron-down') + '</span></button>';
  if (setupOpen) html += setup.items.map(navItemHtml).join('');
  nav.innerHTML = html;
  renderChats();
}

/* ------------------------------------------------------------------ window chrome */

function currentWindow() {
  const w = window.__TAURI__ && window.__TAURI__.window;
  if (!w) return null;
  try { if (typeof w.getCurrentWindow === 'function') return w.getCurrentWindow(); } catch (_) { /* ignore */ }
  return w.appWindow || null;
}

function isWindowsShell() {
  const os = S.state && S.state.app && S.state.app.os;
  return os ? os === 'windows' : /Windows/i.test(navigator.userAgent || '');
}

function updateWindowControls(maximized) {
  if (typeof maximized === 'boolean') S.winMaximized = maximized;
  const controls = $('#windowControls');
  if (!controls) return;
  const custom = isWindowsShell() && !!currentWindow();
  controls.hidden = !custom;
  document.body.classList.toggle('custom-titlebar', custom);
  const close = $('#winClose');
  if (close) close.innerHTML = icon('x');
  const min = $('#winMin');
  if (min) min.innerHTML = icon('minimize');
  const max = $('#winMax');
  if (max) {
    max.innerHTML = icon(S.winMaximized ? 'restore' : 'maximize');
    const label = S.winMaximized ? 'Restore' : 'Maximize';
    max.title = label;
    max.setAttribute('aria-label', label);
  }
}

async function setupWindowChrome() {
  updateWindowControls(false);
  const win = currentWindow();
  if (!win || !isWindowsShell()) return;
  try { updateWindowControls(await win.isMaximized()); } catch (_) { /* ignore */ }
  try {
    await win.onResized(async () => {
      try { updateWindowControls(await win.isMaximized()); } catch (_) { /* ignore */ }
    });
  } catch (_) { /* ignore */ }
}

function updateTopbar() {
  const st = S.state;
  if (!st) return;
  const model = currentModel();
  const titleEl = $('#viewTitle');
  if (titleEl) {
    titleEl.textContent = VIEW_TITLES[S.view] || 'true-code';
    titleEl.hidden = S.view !== 'chat';
  }
  setText('#topbarMeta', [model.id || st.config.model, st.cwd_name].filter(Boolean).join(' · '));
  const mb = $('#modeBadge');
  if (mb) {
    mb.textContent = MODE_LABELS[S.mode] || S.mode;
    mb.className = 'tc-badge ' + (S.mode === 'full' ? 'tc-badge--warn' : S.mode === 'write' ? 'tc-badge--accent' : '');
    mb.title = 'Permission mode: ' + (MODE_LABELS[S.mode] || S.mode) + ' — click to change';
  }
  const budget = st.config.budget || { session_limit_usd: 0 };
  setText('#costPill', fmtMoney(st.session.spent_usd) + ' / ' + fmtMoney(budget.session_limit_usd));
  const costPill = $('#costPill');
  if (costPill) {
    const limit = Number(budget.session_limit_usd || 0);
    const spent = Number(st.session.spent_usd || 0);
    costPill.classList.toggle('is-warn', limit > 0 && spent >= limit * (Number(budget.warn_at_percent || 80) / 100) && spent < limit);
    costPill.classList.toggle('is-danger', limit > 0 && spent >= limit);
  }
  const rp = $('#runPill');
  if (rp) rp.hidden = !S.running;
  document.title = (VIEW_TITLES[S.view] || 'true-code') + ' — true-code';
}

function renderShell() {
  const st = S.state;
  if (!st) return;
  setText('#brandVer', 'v' + (st.app.version || ''));
  setText('#workspaceName', st.cwd_name || 'project');
  setText('#workspacePath', st.cwd || '');
  const ws = $('#workspaceBtn');
  if (ws) ws.title = st.cwd + ' — click to switch project folder';
  renderNav();
  const activeProvider = (st.providers || []).find((p) => p.active);
  setText('#sideStatus', (st.config.provider || '') + ' · ' + (st.app.os || '') + (activeProvider && !activeProvider.has_key && activeProvider.key_required ? ' · no key' : ''));
  const wsIcon = $('#workspaceIcon');
  if (wsIcon && !wsIcon.dataset.ready) { wsIcon.innerHTML = icon('folder'); wsIcon.dataset.ready = '1'; }
  updateTopbar();
  updateWindowControls();
}

function render() {
  if (!S.state) return;
  const view = $('#view');
  if (!view) return;
  const prevScroll = view.scrollTop;
  let html = '';
  switch (S.view) {
    case 'overview': html = renderOverview(); break;
    case 'providers': html = renderProviders(); break;
    case 'doctor': html = renderDoctor(); break;
    case 'verify': html = renderVerify(); break;
    case 'learn': html = renderLearn(); break;
    case 'sessions': html = renderSessions(); break;
    case 'tools': html = renderTools(); break;
    case 'rules': html = renderRules(); break;
    case 'skills': html = renderSkills(); break;
    case 'hooks': html = renderHooks(); break;
    case 'mcp': html = renderMcp(); break;
    case 'settings': html = renderSettings(); break;
    case 'about': html = renderAbout(); break;
    default: html = renderChat();
  }
  view.innerHTML = html;
  renderShell();
  if (S.view === 'chat') {
    if (S.scrollChatToTop) {
      S.scrollChatToTop = false;
      const t = $('#chatTranscript');
      if (t) t.scrollTop = 0;
    } else {
      scrollChatBottom();
    }
    autoGrowComposer();
    if (S.composerFocused) focusComposer();
  } else {
    view.scrollTop = S.switchViewScrolled ? 0 : prevScroll;
    S.switchViewScrolled = false;
  }
}

function updateChatPalette() {
  const slot = $('#chatPaletteSlot');
  if (slot) slot.innerHTML = chatPaletteHtml();
}

function refreshChatAside() {
  updateTopbar();
  const aside = $('.chat-aside');
  if (aside && S.view === 'chat') aside.innerHTML = chatAsideHtml();
}

function scrollChatBottom() {
  const t = $('#chatTranscript');
  if (t) t.scrollTop = t.scrollHeight;
}

function autoGrowComposer() {
  const input = $('#chatInput');
  if (!input) return;
  input.style.height = 'auto';
  input.style.height = Math.min(input.scrollHeight, 190) + 'px';
}

function focusComposer() {
  const input = $('#chatInput');
  if (!input || input.disabled) return;
  if (S.pendingApproval || S.question || S.modal || S.paletteOpen || S.keyModal || S.workspaceModal) return;
  input.focus();
  const len = input.value.length;
  try { input.setSelectionRange(len, len); } catch (_) { /* ignore */ }
}

function refreshTranscriptNow() {
  const inner = $('#chatInner');
  if (!inner || S.view !== 'chat') return;
  inner.innerHTML = S.transcript.length ? S.transcript.map(renderEntry).join('') : (S.chatOnboarding ? chatOnboardingHtml() : chatEmptyHtml());
  scrollChatBottom();
}

let transcriptFrame = false;
function scheduleTranscriptRefresh() {
  if (transcriptFrame) return;
  transcriptFrame = true;
  requestAnimationFrame(() => {
    transcriptFrame = false;
    refreshTranscriptNow();
  });
}

/* ------------------------------------------------------------------ navigation & data */

async function loadViewData(name) {
  switch (name) {
    case 'chat':
      if (!S.chatAutoTried && !S.state.session.active && !S.chatOnboarding) {
        S.chatAutoTried = true;
        const ok = await startSession(S.mode || 'read-only', S.learn || false, false);
        if (!ok) S.chatAutoTried = true;
      }
      if (!S.project) loadProject().then(() => { if (S.view === 'chat') updateChatPalette(); });
      break;
    case 'overview':
      await Promise.all([loadProject(), loadDoctor(), loadSessions()]);
      break;
    case 'providers':
      await loadModels();
      break;
    case 'doctor':
      await loadDoctor();
      break;
    case 'learn':
    case 'rules':
    case 'skills':
    case 'hooks':
    case 'mcp':
      await loadProject();
      break;
    case 'sessions':
      await loadSessions();
      break;
    case 'settings':
      ensureSettings(false);
      if (!S.project) loadProject().then(() => { if (S.view === 'settings') render(); });
      break;
    case 'about':
      if (!S.about) await loadAbout();
      break;
    default:
      break;
  }
}

async function go(name) {
  if (!VIEW_TITLES[name]) name = 'chat';
  if (name === 'chat' && S.viewingSession) leaveViewingSession();
  S.view = name;
  S.switchViewScrolled = true;
  if (name === 'chat' && !S.project) loadProject();
  if (name === 'settings') ensureSettings(false);
  render();
  await loadViewData(name);
  if (S.view === name) render();
}

/* ------------------------------------------------------------------ overlays */

function overlayBackdrop(inner, cls = '', act = '') {
  return '<div class="overlay-backdrop ' + cls + '"' + (act ? ' data-act="' + act + '"' : '') + '>' + inner + '</div>';
}

function approvalOverlayHtml(a) {
  const eff = a.effect || { type: 'read_only' };
  let body = '';
  if (eff.type === 'write') {
    body = diffHtml(eff);
  } else if (eff.type === 'execute') {
    body = (eff.risk === 'high' ? alertBox('danger', 'High-risk command', esc(eff.reason || 'This command can do serious damage.')) : '') +
      '<div class="tc-log"><div class="tc-log__head"><span>shell</span><span>' + (eff.risk === 'high' ? 'high risk' : 'confirmed before running') + '</span></div><pre class="tc-log__body">' + esc(eff.command || '') + '</pre></div>';
  } else if (eff.type === 'fetch') {
    body = '<div class="tc-tool tc-tool--done"><div class="tc-tool__head"><span class="tc-tool__glyph">↧</span><span class="tc-tool__name">fetch</span><span class="tc-tool__summary">' + esc(eff.url || '') + '</span></div></div>' +
      '<p class="small muted" style="margin:0">true-code asks before it sends data to a URL that the model chose.</p>';
  }
  const violations = (a.violations || []).map((v) =>
    alertBox('danger', 'Breaks a project rule', esc(v.summary || v.description || '') + (v.description && v.summary !== v.description ? '<br><span class="small muted">' + esc(v.description) + '</span>' : '') + (v.evidence ? '<br><span class="small muted mono">' + esc(v.evidence) + '</span>' : ''))
  ).join('');
  return overlayBackdrop(
    '<div class="tc-modal tc-modal--wide" role="alertdialog" aria-modal="true" aria-labelledby="approvalTitle" tabindex="-1">' +
      '<div class="tc-modal__head"><div class="tc-modal__title" id="approvalTitle">Approve this change?</div>' +
        '<div class="tc-modal__desc"><span class="mono">' + esc(a.tool || 'tool') + '</span> wants to act in your project. Nothing has been applied yet.</div></div>' +
      '<div class="tc-modal__body stack-12">' + violations + body + '</div>' +
      '<div class="tc-modal__foot">' +
        '<span class="approval-shortcuts"><span class="tc-kbd">Y</span> approve <span class="tc-kbd">A</span> allow tool <span class="tc-kbd">N</span> deny <span class="tc-kbd">Esc</span> abort</span>' +
        '<button type="button" class="tc-btn tc-btn--ghost tc-btn--sm" data-act="approval" data-decision="abort">Abort run</button>' +
        '<button type="button" class="tc-btn tc-btn--danger tc-btn--sm" data-act="approval" data-decision="deny">Deny</button>' +
        '<button type="button" class="tc-btn tc-btn--secondary tc-btn--sm" data-act="approval" data-decision="approve_tool" title="Allow this tool for the rest of this session">Always allow ' + esc(a.tool || 'tool') + '</button>' +
        '<button type="button" class="tc-btn tc-btn--primary tc-btn--sm" data-act="approval" data-decision="approve">Approve once</button>' +
      '</div>' +
    '</div>');
}

function questionOverlayHtml(q) {
  const options = (q.options || []).map((o, i) =>
    '<button type="button" class="option-btn" data-act="answer-question" data-index="' + i + '"><span class="option-key">' + (i + 1) + '</span><span>' + esc(o) + '</span></button>').join('');
  return overlayBackdrop(
    '<div class="tc-modal" role="dialog" aria-modal="true" aria-labelledby="questionTitle" tabindex="-1">' +
      '<div class="tc-modal__head"><div class="tc-pill-list" style="margin-bottom:6px"><span class="tc-badge tc-badge--accent">Learn · ' + esc(q.concept || 'question') + '</span></div>' +
        '<div class="tc-modal__title" id="questionTitle">' + esc(q.question || '') + '</div>' +
        '<div class="tc-modal__desc">Pick an answer. You will see why either way — it never blocks your work.</div></div>' +
      '<div class="tc-modal__body stack-8">' + options + '</div>' +
      '<div class="tc-modal__foot"><span class="small muted" style="margin-right:auto">Keys <span class="tc-kbd">1</span>–<span class="tc-kbd">' + Math.max(1, (q.options || []).length) + '</span> answer · <span class="tc-kbd">Esc</span> dismiss</span>' +
        '<button type="button" class="tc-btn tc-btn--ghost tc-btn--sm" data-act="question-dismiss">Skip for now</button></div>' +
    '</div>');
}

function keyModalHtml(k) {
  return overlayBackdrop(
    '<div class="tc-modal" role="dialog" aria-modal="true" aria-labelledby="keyTitle">' +
      '<div class="tc-modal__head"><div class="tc-modal__title" id="keyTitle">Store an API key for ' + esc(k.name) + '</div>' +
        '<div class="tc-modal__desc">The key goes to your operating system\'s credential store. It is never written to the project, the session log or the interface.</div></div>' +
      '<div class="tc-modal__body"><form id="keyForm" class="modal-inline-form" autocomplete="off">' +
        '<label class="tc-field"><span class="tc-label">API key</span><input class="tc-input tc-input--mono" id="keyInput" type="password" placeholder="paste the key from ' + esc(k.name) + '" autocomplete="off" spellcheck="false"></label>' +
        '<div class="tc-error" id="keyError" role="alert"></div>' +
        '<p class="tc-hint" style="margin:0">Prefer environment variables? Set the provider\'s variable in your shell and close this dialog' + (k.signup ? ' — or get a key from the provider first.' : '.') + '</p>' +
      '</form></div>' +
      '<div class="tc-modal__foot">' +
        (k.signup ? '<button type="button" class="tc-btn tc-btn--ghost tc-btn--sm" data-act="open-url" data-url="' + esc(k.signup) + '">Get a key ↗</button>' : '') +
        '<button type="button" class="tc-btn tc-btn--ghost tc-btn--sm" data-act="key-cancel">Cancel</button>' +
        '<button type="button" class="tc-btn tc-btn--primary tc-btn--sm" data-act="key-save">Store key</button>' +
      '</div>' +
    '</div>');
}

function workspaceModalHtml() {
  const recents = recentList().filter((p) => p !== S.state.cwd);
  return overlayBackdrop(
    '<div class="tc-modal" role="dialog" aria-modal="true" aria-labelledby="wsTitle">' +
      '<div class="tc-modal__head"><div class="tc-modal__title" id="wsTitle">Switch project folder</div>' +
        '<div class="tc-modal__desc">true-code works only inside the folder you choose. Sessions, rules and config stay with that folder.</div></div>' +
      '<div class="tc-modal__body stack-8">' +
        '<div class="tc-field"><span class="tc-label">Current project</span><div class="mono small wrap-anywhere">' + esc(S.state.cwd) + '</div></div>' +
        '<button type="button" class="tc-btn tc-btn--primary" data-act="choose-folder">Choose folder…</button>' +
        (recents.length ? '<div class="tc-field" style="margin-top:6px"><span class="tc-label">Recent projects</span>' +
          '<div class="stack-8">' + recents.map((p) => '<button type="button" class="option-btn" data-act="use-workspace" data-path="' + esc(p) + '"><span class="option-key">▣</span><span class="mono small wrap-anywhere">' + esc(p) + '</span></button>').join('') + '</div></div>' : '') +
        '<p class="tc-hint" style="margin:4px 0 0">Switching stops the current session in this window. Its log stays in the previous project\'s .truecode/sessions/.</p>' +
      '</div>' +
      '<div class="tc-modal__foot"><button type="button" class="tc-btn tc-btn--ghost tc-btn--sm" data-act="workspace-close">Cancel</button></div>' +
    '</div>');
}

function confirmModalHtml(m) {
  return overlayBackdrop(
    '<div class="tc-modal" role="dialog" aria-modal="true" aria-labelledby="confirmTitle">' +
      '<div class="tc-modal__head"><div class="tc-modal__title" id="confirmTitle">' + esc(m.title || 'Are you sure?') + '</div>' +
        (m.desc ? '<div class="tc-modal__desc">' + esc(m.desc) + '</div>' : '') + '</div>' +
      (m.bodyHtml ? '<div class="tc-modal__body">' + m.bodyHtml + '</div>' : '') +
      '<div class="tc-modal__foot">' +
        '<button type="button" class="tc-btn tc-btn--ghost tc-btn--sm" data-act="modal-cancel">Cancel</button>' +
        '<button type="button" class="tc-btn ' + (m.danger ? 'tc-btn--danger-solid' : 'tc-btn--primary') + ' tc-btn--sm" data-act="modal-confirm">' + esc(m.okLabel || 'Continue') + '</button>' +
      '</div>' +
    '</div>');
}

function paletteListHtml() {
  const items = filteredPaletteItems();
  if (!items.length) return '<div class="tc-palette" style="border:0;box-shadow:none"><div class="muted small" style="padding:14px">Nothing matches “' + esc(S.paletteFilter) + '”. Try “models”, “session” or “theme”.</div></div>';
  const idx = Math.max(0, Math.min(S.paletteIndex, items.length - 1));
  let html = '<div class="tc-palette" style="border:0;box-shadow:none;border-radius:0;max-height:52vh" id="paletteListInner">';
  let lastKind = '';
  items.forEach((it, i) => {
    if (it.kind !== lastKind) { html += '<div class="palette-label">' + esc(it.kind) + '</div>'; lastKind = it.kind; }
    html += '<button type="button" class="tc-palette__item' + (i === idx ? ' is-active' : '') + '" role="option" aria-selected="' + (i === idx) + '" data-act="palette-run" data-index="' + i + '" data-palette-item="' + i + '">' +
      '<span class="palette-icon">' + (ICONS[it.icon] ? icon(it.icon) : esc(it.icon || '›')) + '</span><span class="palette-text"><span class="palette-title">' + esc(it.title) + '</span><span class="palette-hint">' + esc(it.hint || '') + '</span></span></button>';
  });
  html += '</div>';
  return html;
}

function paletteOverlayHtml() {
  return overlayBackdrop(
    '<div class="palette-modal" role="dialog" aria-modal="true" aria-label="Command palette">' +
      '<div class="tc-search"><span class="tc-search__icon">⌘</span>' +
        '<input class="tc-input" id="paletteInput" type="text" placeholder="Jump to a page or run an action…" autocomplete="off" spellcheck="false" value="' + esc(S.paletteFilter) + '" aria-label="Search commands and pages">' +
        '<span class="tc-search__kbd tc-kbd">Esc</span></div>' +
      '<div id="paletteList">' + paletteListHtml() + '</div>' +
      '<div class="small muted" style="padding:8px 14px;border-top:1px solid var(--tc-border-subtle);display:flex;gap:12px"><span><span class="tc-kbd">↑</span> <span class="tc-kbd">↓</span> move</span><span><span class="tc-kbd">Enter</span> run</span><span><span class="tc-kbd">Esc</span> close</span></div>' +
    '</div>', 'palette-backdrop', 'palette-backdrop');
}

function updatePaletteList() {
  const host = $('#paletteList');
  if (!host) return;
  host.innerHTML = paletteListHtml();
  const active = host.querySelector('.tc-palette__item.is-active');
  if (active && active.scrollIntoView) active.scrollIntoView({ block: 'nearest' });
}

function renderOverlays() {
  const host = $('#overlayHost');
  if (!host) return;
  let html = '';
  if (S.pendingApproval) html += approvalOverlayHtml(S.pendingApproval);
  else if (S.question) html += questionOverlayHtml(S.question);
  if (S.keyModal) html += keyModalHtml(S.keyModal);
  if (S.workspaceModal) html += workspaceModalHtml();
  if (S.modal) html += confirmModalHtml(S.modal);
  if (S.paletteOpen) html += paletteOverlayHtml();
  host.innerHTML = html;
  if (S.paletteOpen) {
    const input = $('#paletteInput');
    if (input) { input.focus(); const len = input.value.length; try { input.setSelectionRange(len, len); } catch (_) { /* ignore */ } }
  } else if (S.pendingApproval || S.question) {
    const dlg = host.querySelector('.tc-modal');
    if (dlg) dlg.focus();
  } else if (S.keyModal) {
    const input = $('#keyInput');
    if (input) input.focus();
  } else if (S.modal) {
    const cancel = host.querySelector('[data-act="modal-cancel"]');
    if (cancel) cancel.focus();
  } else if (S.workspaceModal) {
    const first = host.querySelector('[data-act="choose-folder"]');
    if (first) first.focus();
  }
}

function openConfirm(opts) {
  S.modal = opts;
  renderOverlays();
}

function openPalette() {
  S.paletteOpen = true;
  S.paletteFilter = '';
  S.paletteIndex = 0;
  renderOverlays();
}

function closePalette() {
  S.paletteOpen = false;
  S.paletteFilter = '';
  renderOverlays();
  if (S.view === 'chat') { S.composerFocused = true; focusComposer(); }
}

async function runPaletteIndex(index) {
  const items = filteredPaletteItems();
  const item = items[index];
  if (!item) return;
  S.paletteOpen = false;
  S.paletteFilter = '';
  renderOverlays();
  await item.run();
}

/* ------------------------------------------------------------------ agent events */

function finalizeStreaming() {
  for (const e of S.transcript) if (e.kind === 'assistant') e.streaming = false;
}

function lastEntry() { return S.transcript[S.transcript.length - 1]; }

function handleAgentEvent(ev) {
  if (!ev || !ev.type || !S.state) return;
  // A past session is read-only. Live events still belong to the live session
  // and must never leak into the transcript of an older chat.
  if (S.viewingSession) {
    if (ev.type === 'finished' || ev.type === 'failed') loadSessions();
    return;
  }
  switch (ev.type) {
    case 'started':
      break;
    case 'text': {
      const last = lastEntry();
      if (last && last.kind === 'assistant' && last.streaming) last.text += ev.text || '';
      else {
        finalizeStreaming();
        S.transcript.push({ kind: 'assistant', text: ev.text || '', streaming: true, at: new Date().toISOString() });
      }
      scheduleTranscriptRefresh();
      break;
    }
    case 'tool_started': {
      finalizeStreaming();
      S.transcript.push({ kind: 'tool', name: ev.tool || 'tool', summary: ev.summary || '', status: 'running' });
      scheduleTranscriptRefresh();
      break;
    }
    case 'tool_finished': {
      const name = ev.tool || '';
      for (let i = S.transcript.length - 1; i >= 0; i--) {
        const e = S.transcript[i];
        if (e.kind === 'tool' && e.status === 'running' && (!name || e.name === name)) { e.status = ev.is_error ? 'error' : 'done'; break; }
      }
      scheduleTranscriptRefresh();
      break;
    }
    case 'tool_declined': {
      finalizeStreaming();
      S.transcript.push({ kind: 'tool', name: ev.tool || 'tool', summary: ev.summary || '', status: 'declined' });
      scheduleTranscriptRefresh();
      break;
    }
    case 'turn_completed': {
      const session = S.state.session;
      session.spent_usd = Number(session.spent_usd || 0) + Number((ev.cost && ev.cost.usd) || 0);
      const u = ev.usage || {};
      const cur = session.usage || {};
      const sum = (key) => Number(cur[key] || 0) + Number(u[key] || 0);
      const inputTok = sum('input_tokens');
      const outTok = sum('output_tokens');
      const cacheRead = sum('cache_read_tokens');
      const cacheWrite = sum('cache_write_tokens');
      const totalInput = inputTok + cacheRead + cacheWrite;
      session.usage = {
        input_tokens: inputTok, output_tokens: outTok, cache_read_tokens: cacheRead, cache_write_tokens: cacheWrite,
        total_input: totalInput, cache_hit_rate: totalInput > 0 ? cacheRead / totalInput : 0,
      };
      const budget = S.state.config.budget || { session_limit_usd: 0, warn_at_percent: 80 };
      const limit = Number(budget.session_limit_usd || 0);
      const spent = Number(session.spent_usd || 0);
      updateTopbar();
      refreshChatAside();
      if (limit > 0 && spent >= limit && !S.budgetToastLimit) {
        S.budgetToastLimit = true;
        toast('Session budget reached (' + fmtMoney(spent) + ' of ' + fmtMoney(limit) + '). The next turn will stop.', 'warn', 6500);
      } else if (limit > 0 && spent >= limit * (Number(budget.warn_at_percent || 80) / 100) && !S.budgetToastWarn) {
        S.budgetToastWarn = true;
        toast('Budget warning: ' + fmtMoney(spent) + ' of ' + fmtMoney(limit) + ' spent.', 'warn', 5000);
      }
      break;
    }
    case 'proven':
      S.lastProof = ev.proof;
      S.transcript.push({ kind: 'proof', proof: ev.proof });
      if (S.view === 'chat') render(); else updateTopbar();
      break;
    case 'asked':
      S.question = ev.question;
      renderOverlays();
      break;
    case 'plan':
      if (S.state.session) S.state.session.todos = ev.todos || [];
      refreshChatAside();
      break;
    case 'notice':
      S.transcript.push({ kind: 'notice', text: ev.text || '' });
      if (S.view === 'chat') render(); else toast(ev.text || '', 'info', 4000);
      break;
    case 'finished': {
      finalizeStreaming();
      const reason = ev.reason || { kind: 'completed', message: '' };
      if (reason.kind !== 'completed') S.transcript.push({ kind: 'notice', text: reason.message || ('Run ended: ' + prettyKind(reason.kind)) });
      S.running = false;
      if (S.view === 'chat') render(); else updateTopbar();
      refreshState().then(() => { updateTopbar(); refreshChatAside(); });
      loadSessions().then(() => renderNav());
      break;
    }
    case 'failed':
      finalizeStreaming();
      S.transcript.push({ kind: 'error', text: ev.message || 'The run failed.' });
      S.running = false;
      render();
      break;
    default:
      break;
  }
}

async function registerEvents() {
  await eventListen('agent-event', handleAgentEvent);
  await eventListen('approval-request', (payload) => {
    if (!payload || !payload.id) return;
    S.pendingApproval = payload;
    renderOverlays();
  });
  await eventListen('run-state', (payload) => {
    const wasRunning = S.running;
    S.running = !!(payload && payload.running);
    if (!S.running) {
      S.pendingApproval = null;
      finalizeStreaming();
      renderOverlays();
      if (wasRunning || S.view === 'chat') {
        if (S.view === 'chat') render(); else updateTopbar();
      }
      if (wasRunning) refreshState().then(() => { updateTopbar(); refreshChatAside(); });
    } else {
      updateTopbar();
    }
  });
}

/* ------------------------------------------------------------------ boot intro */

async function playBoot(cfg, allowSkipOverride) {
  const overlay = $('#boot');
  if (!overlay) return;
  const conf = cfg || {};
  const dur = Math.max(200, Math.min(3000, Number(conf.duration_ms || 900)));
  const anim = conf.animation || 'logo';
  const canSkip = allowSkipOverride === true ? true : conf.skip_on_key !== false;
  const logo = $('#bootLogo');
  const word = $('#bootWordmark');
  const bar = $('#bootBar');
  const hint = $('#bootHint');
  if (logo) logo.style.display = anim === 'logo' ? '' : 'none';
  if (word) {
    word.style.display = anim === 'wordmark' ? '' : (anim === 'none' ? 'none' : '');
    word.innerHTML = 'true<b>-</b>code';
  }
  if (hint) hint.style.opacity = canSkip ? '1' : '0';
  if (bar) { bar.style.transition = 'none'; bar.style.width = '0%'; }
  S.booting = true;
  overlay.hidden = false;
  overlay.classList.remove('is-leaving');
  requestAnimationFrame(() => {
    if (bar) { bar.style.transition = 'width ' + dur + 'ms linear'; bar.style.width = '100%'; }
  });
  await new Promise((resolve) => {
    let done = false;
    const finish = () => {
      if (done) return;
      done = true;
      clearTimeout(timer);
      document.removeEventListener('keydown', onSkipKey, true);
      overlay.removeEventListener('click', onSkipClick);
      resolve();
    };
    const onSkipKey = () => { if (canSkip) finish(); };
    const onSkipClick = () => { if (canSkip) finish(); };
    const timer = setTimeout(finish, dur);
    document.addEventListener('keydown', onSkipKey, true);
    overlay.addEventListener('click', onSkipClick);
  });
  overlay.classList.add('is-leaving');
  await new Promise((r) => setTimeout(r, 260));
  overlay.classList.remove('is-leaving');
  overlay.hidden = true;
  S.booting = false;
}

/* ------------------------------------------------------------------ input events */

function hasOpenOverlay() {
  return !!(S.pendingApproval || S.keyModal || S.workspaceModal || S.modal || S.paletteOpen);
}

function onDocumentClick(e) {
  const el = e.target.closest('[data-act]');
  if (!el) return;
  const act = el.dataset.act;
  if (act === 'palette-backdrop') {
    if (e.target === el) closePalette();
    return;
  }
  if (el.disabled) return;
  const handler = ACTIONS[act];
  if (!handler) return;
  if (el.tagName === 'A') e.preventDefault();
  Promise.resolve()
    .then(() => handler(el, e))
    .catch((err) => toast(String((err && err.message) || err), 'danger'));
}

function onDocumentKeydown(e) {
  if (e.isComposing || S.booting) return;
  const mod = e.ctrlKey || e.metaKey;
  if (mod && !e.altKey && (e.key === 'k' || e.key === 'K')) { e.preventDefault(); if (S.paletteOpen) closePalette(); else openPalette(); return; }
  if (mod && !e.altKey && e.key === ',') { e.preventDefault(); closeAllOverlays(); go('settings'); return; }
  if (mod && !e.altKey && !e.shiftKey && (e.key === 'n' || e.key === 'N')) { e.preventDefault(); closeAllOverlays(); requestNewSession(); return; }

  if (S.paletteOpen) {
    const items = filteredPaletteItems();
    if (e.key === 'ArrowDown') { e.preventDefault(); if (items.length) { S.paletteIndex = (S.paletteIndex + 1) % items.length; updatePaletteList(); } return; }
    if (e.key === 'ArrowUp') { e.preventDefault(); if (items.length) { S.paletteIndex = (S.paletteIndex - 1 + items.length) % items.length; updatePaletteList(); } return; }
    if (e.key === 'Enter') { e.preventDefault(); runPaletteIndex(Math.max(0, Math.min(S.paletteIndex, Math.max(0, items.length - 1)))); return; }
    if (e.key === 'Escape') { e.preventDefault(); closePalette(); return; }
    return;
  }

  if (S.keyModal) {
    if (e.key === 'Enter' && e.target && e.target.id === 'keyInput') {
      e.preventDefault();
      Promise.resolve(ACTIONS['key-save']()).catch((err) => toast(String(err), 'danger'));
      return;
    }
  }

  if (S.pendingApproval) {
    const key = e.key.toLowerCase();
    if (key === 'y') { e.preventDefault(); decideApproval('approve'); }
    else if (key === 'a') { e.preventDefault(); decideApproval('approve_tool'); }
    else if (key === 'n') { e.preventDefault(); decideApproval('deny'); }
    else if (e.key === 'Escape') { e.preventDefault(); decideApproval('abort'); }
    return;
  }

  if (S.question) {
    if (/^[1-9]$/.test(e.key)) { e.preventDefault(); answerQuestion(Number(e.key) - 1); return; }
    if (e.key === 'Escape') { e.preventDefault(); dismissQuestion(); return; }
    return;
  }

  if (e.key === 'Escape') {
    if (S.keyModal) { S.keyModal = null; renderOverlays(); return; }
    if (S.workspaceModal) { S.workspaceModal = false; renderOverlays(); return; }
    if (S.modal) { S.modal = null; renderOverlays(); return; }
    if (S.view === 'chat' && S.running) { e.preventDefault(); abortRun(); return; }
    return;
  }

  // composer keys
  if (e.target && e.target.id === 'chatInput') {
    const items = chatPaletteItems();
    if (items.length) {
      if (e.key === 'ArrowDown') { e.preventDefault(); S.chatPaletteIndex = (S.chatPaletteIndex + 1) % items.length; updateChatPalette(); return; }
      if (e.key === 'ArrowUp') { e.preventDefault(); S.chatPaletteIndex = (S.chatPaletteIndex - 1 + items.length) % items.length; updateChatPalette(); return; }
      if (e.key === 'Tab') { e.preventDefault(); const item = items[Math.max(0, Math.min(S.chatPaletteIndex, items.length - 1))]; if (item) { S.draft = item.name + ' '; e.target.value = S.draft; S.chatPaletteIndex = 0; updateChatPalette(); autoGrowComposer(); } return; }
    }
    if (e.key === 'Enter' && !e.shiftKey && !e.altKey) {
      e.preventDefault();
      if (!S.running && !S.chatOnboarding) sendDraft();
      return;
    }
  }
}

function onDocumentInput(e) {
  const t = e.target;
  if (!t || !t.matches) return;
  if (t.id === 'chatInput') {
    S.draft = t.value;
    S.chatPaletteIndex = 0;
    autoGrowComposer();
    updateChatPalette();
  } else if (t.id === 'modelFilter') {
    S.modelFilter = t.value;
    const q = t.value.trim().toLowerCase();
    for (const row of $$('#modelRows tr[data-model-row]')) row.hidden = q !== '' && !(row.dataset.search || '').includes(q);
  } else if (t.id === 'paletteInput') {
    S.paletteFilter = t.value;
    S.paletteIndex = 0;
    updatePaletteList();
  } else if (t.matches('[data-color-picker]')) {
    onColorInput(t.dataset.colorPicker, t.value, 'picker');
  } else if (t.matches('[data-color-text]')) {
    onColorInput(t.dataset.colorText, t.value, 'text');
  } else if (t.matches('[data-boot-range]')) {
    const s = ensureSettings();
    s.boot.duration_ms = Number(t.value);
    const label = $('#bootDurationLabel');
    if (label) label.textContent = s.boot.duration_ms + ' ms';
  }
}

function onDocumentChange(e) {
  const t = e.target;
  if (!t || !t.matches) return;
  if (t.matches('[data-setting-toggle]')) {
    const s = ensureSettings();
    s.theme[t.dataset.settingToggle] = t.checked;
    scheduleSettingsPreview();
  } else if (t.matches('[data-boot-toggle]')) {
    const s = ensureSettings();
    s.boot[t.dataset.bootToggle] = t.checked;
  } else if (t.id === 'liveProvider') {
    S.liveProvider = t.value;
  } else if (t.matches('[data-color-picker]')) {
    onColorInput(t.dataset.colorPicker, t.value, 'picker');
  } else if (t.matches('[data-color-text]')) {
    onColorInput(t.dataset.colorText, t.value, 'text');
  } else if (t.matches('[data-boot-range]')) {
    const s = ensureSettings();
    s.boot.duration_ms = Number(t.value);
    const label = $('#bootDurationLabel');
    if (label) label.textContent = s.boot.duration_ms + ' ms';
  }
}

function closeAllOverlays() {
  S.paletteOpen = false;
  S.paletteFilter = '';
  S.keyModal = null;
  S.workspaceModal = false;
  S.modal = null;
  renderOverlays();
}

function showFatal(err) {
  const app = $('#app');
  if (app) app.hidden = true;
  const host = $('#overlayHost');
  if (host) host.innerHTML = '<div class="overlay-backdrop"><div class="tc-modal"><div class="tc-modal__head"><div class="tc-modal__title">true-code could not start</div>' +
    '<div class="tc-modal__desc">The backend did not answer. Close the app and open it again. If this keeps happening, run <span class="mono">truecode doctor</span> in a terminal.</div></div>' +
    '<div class="tc-modal__body"><pre class="tc-log__body" style="border:1px solid var(--tc-border);border-radius:var(--tc-radius-sm);background:var(--tc-inset)">' + esc(String(err)) + '</pre></div></div></div>';
}

/* ------------------------------------------------------------------ start */

async function init() {
  document.addEventListener('click', onDocumentClick);
  document.addEventListener('keydown', onDocumentKeydown);
  document.addEventListener('input', onDocumentInput);
  document.addEventListener('change', onDocumentChange);
  document.addEventListener('focusin', (e) => { if (e.target && e.target.id === 'chatInput') S.composerFocused = true; });
  document.addEventListener('focusout', (e) => { if (e.target && e.target.id === 'chatInput') { setTimeout(() => { S.composerFocused = document.activeElement && document.activeElement.id === 'chatInput'; }, 0); } });

  const modeBadge = $('#modeBadge');
  if (modeBadge) modeBadge.addEventListener('click', () => {
    const order = ['read-only', 'write', 'full'];
    requestMode(order[(order.indexOf(S.mode) + 1) % order.length]);
  });
  const paletteBtn = $('#paletteBtn');
  if (paletteBtn) paletteBtn.addEventListener('click', () => { if (S.paletteOpen) closePalette(); else openPalette(); });
  const newChatBtn = $('#newChatBtn');
  if (newChatBtn) newChatBtn.addEventListener('click', () => requestNewSession());
  const wsBtn = $('#workspaceBtn');
  if (wsBtn) wsBtn.addEventListener('click', () => { S.workspaceModal = true; renderOverlays(); });
  const sideTheme = $('#sideTheme');
  if (sideTheme) sideTheme.addEventListener('click', () => ACTIONS['settings-open']());
  const pilotBtn = $('#pilotBtn');
  if (pilotBtn) pilotBtn.addEventListener('click', async () => {
    try { await invoke('open_pilot_overlay'); } catch (err) { toast('Pilot overlay could not open: ' + err, 'danger'); }
  });

  let st;
  try {
    st = await api('state');
  } catch (err) {
    showFatal(err);
    return;
  }
  S.state = st;
  S.mode = (st.session && st.session.mode) || 'read-only';
  S.learn = !!(st.session && st.session.teaching);
  S.running = !!(st.session && st.session.running);
  applyTheme(st.resolved_theme, st.config.theme);
  const app = $('#app');
  if (app) app.hidden = false;
  hydrateIcons();
  await registerEvents();
  await loadSessions();
  setupWindowChrome();
  renderShell();

  const bootCfg = st.config.boot || {};
  const showIntro = bootCfg.enabled !== false && (bootCfg.animation || 'logo') !== 'none';
  if (showIntro) {
    const playing = playBoot(bootCfg);
    await go('chat');
    await playing;
  } else {
    await go('chat');
  }
  if (S.view === 'chat') { S.composerFocused = true; focusComposer(); }
}

if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', init);
else init();
