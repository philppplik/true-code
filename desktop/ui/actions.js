/* true-code desktop — action handlers. */
'use strict';

/* ------------------------------------------------------------------ data loaders */

async function refreshState() {
  try {
    const st = await api('state');
    S.state = st;
    applyTheme(st.resolved_theme, st.config.theme);
    if (st.session && st.session.mode) S.mode = st.session.mode;
    if (S.chatOnboarding) {
      const active = (st.providers || []).find((p) => p.active);
      const usable = active && (active.has_key || !active.key_required) && st.model && !st.model.error;
      if (usable) { S.chatOnboarding = null; S.chatAutoTried = false; }
    }
  } catch (err) {
    toast('Could not refresh state: ' + err, 'danger');
  }
}

async function loadProject() {
  try { S.project = await api('project'); } catch (err) { toast('Could not load project files: ' + err, 'danger'); }
}
async function loadDoctor() {
  try { S.doctor = await api('doctor'); } catch (err) { toast('Doctor failed: ' + err, 'danger'); }
}
async function loadSessions() {
  try { const res = await api('sessions'); S.sessions = (res && res.sessions) || []; } catch (err) { toast('Could not list sessions: ' + err, 'danger'); }
  S.sessionsLoaded = true;
  if (S.state && $('#nav')) renderNav();
}
async function loadModels() {
  try { S.models = await api('models'); } catch (err) { toast('Could not load models: ' + err, 'danger'); }
}
async function loadAbout() {
  try { S.about = await api('about'); } catch (err) { toast('Could not load about: ' + err, 'danger'); }
}

/* ------------------------------------------------------------------ chat flows */

async function startSession(mode, learn, clear) {
  if (S.running) { toast('Stop the current run first.', 'info'); return false; }
  let res;
  try { res = await api('start_session', { mode, learn: !!learn }); } catch (err) { toast(String(err), 'danger'); return false; }
  if (!res || !res.ok) {
    S.chatOnboarding = (res && res.message) || 'No model is ready yet. Open Providers & Models to choose one and store a key.';
    renderOverlays();
    if (S.view === 'chat') render();
    return false;
  }
  S.chatOnboarding = null;
  if (clear) {
    S.transcript = []; S.lastProof = null; S.draft = ''; S.budgetToastWarn = false; S.budgetToastLimit = false;
    S.viewingSession = null; S.viewingDetail = null; S.viewingModel = '';
    S.liveTranscript = null; S.liveLastProof = null; S.liveOnboarding = null;
  }
  S.mode = mode; S.learn = !!learn; S.running = false;
  S.state = res.state;
  S.chatAutoTried = true;
  applyTheme(S.state.resolved_theme, S.state.config.theme);
  for (const w of (res.warnings || [])) toast(w, 'warn', 8000);
  if (clear) toast((MODE_LABELS[mode] || mode) + ' session started' + (learn ? ' · learning on' : ''), 'ok', 2200);
  render();
  if (S.view === 'chat' && !S.chatOnboarding) { S.composerFocused = true; focusComposer(); }
  loadSessions();
  return true;
}

// Leaves the read-only view of a past session and restores the live transcript
// that was on screen before.
function leaveViewingSession() {
  if (!S.viewingSession) return;
  S.viewingSession = null;
  S.viewingDetail = null;
  S.viewingModel = '';
  if (S.liveTranscript) { S.transcript = S.liveTranscript; S.lastProof = S.liveLastProof || null; }
  if (S.liveOnboarding != null) S.chatOnboarding = S.liveOnboarding;
  S.liveTranscript = null;
  S.liveLastProof = null;
  S.liveOnboarding = null;
  S.composerFocused = true;
}

async function openChat(id, isLive) {
  if (!id) return;
  const liveId = S.state && S.state.session && S.state.session.active ? S.state.session.id : null;
  if (isLive || (liveId && id === liveId)) {
    const wasViewing = !!S.viewingSession;
    leaveViewingSession();
    if (S.view !== 'chat') await go('chat'); else render();
    if (wasViewing) { S.composerFocused = true; focusComposer(); }
    return;
  }
  if (S.running) { toast('Stop the current run before opening another chat.', 'info', 4000); return; }
  let res;
  try { res = await api('session_events', { id }); } catch (err) { toast(String(err), 'danger', 6000); return; }
  if (!S.viewingSession) {
    S.liveTranscript = S.transcript;
    S.liveLastProof = S.lastProof;
    S.liveOnboarding = S.chatOnboarding;
  }
  S.viewingSession = id;
  S.viewingDetail = res;
  S.viewingModel = '';
  S.transcript = transcriptFromEvents((res && res.events) || []);
  S.lastProof = null;
  S.chatOnboarding = null;
  S.composerFocused = false;
  S.scrollChatToTop = true;
  if (S.view !== 'chat') { S.view = 'chat'; S.switchViewScrolled = true; }
  render();
}

async function windowMinimize() {
  const w = currentWindow();
  if (!w) return;
  try { await w.minimize(); } catch (_) { /* ignore */ }
}

async function windowToggleMaximize() {
  const w = currentWindow();
  if (!w) return;
  try { await w.toggleMaximize(); updateWindowControls(await w.isMaximized()); } catch (_) { /* ignore */ }
}

async function windowClose() {
  const w = currentWindow();
  if (!w) return;
  try { await w.close(); } catch (_) { /* ignore */ }
}

async function retryChatStart() {
  S.chatOnboarding = null;
  await refreshState();
  const ok = await startSession(S.mode || 'read-only', S.learn || false, false);
  if (!ok && S.view === 'chat') render();
}

async function sendDraft() {
  const input = $('#chatInput');
  const text = String(S.draft || '').trim();
  if (!text) return;
  if (S.running) { toast('true-code is still working. Wait for it to finish or stop the run.', 'info'); return; }
  if (S.chatOnboarding) { toast('Connect a provider first.', 'info'); return; }
  if (!S.state.session.active) {
    const started = await startSession(S.mode, S.learn, false);
    if (!started) return;
  }
  S.draft = '';
  if (input) { input.value = ''; autoGrowComposer(); }
  updateChatPalette();
  let res;
  try { res = await api('submit', { text }); } catch (err) { S.draft = text; render(); toast(String(err), 'danger'); return; }
  if (!res) { render(); return; }
  switch (res.kind) {
    case 'prompt':
      S.transcript.push({ kind: 'user', text: res.display || text, at: new Date().toISOString() });
      S.running = true;
      render();
      break;
    case 'started':
      S.running = true;
      render();
      break;
    case 'notice':
    case 'help': {
      S.transcript.push({ kind: 'notice', text: res.text || '' });
      const changed = res.theme_changed || res.model_changed;
      render();
      if (changed) {
        await refreshState();
        if (res.model_changed) await loadModels();
        render();
      }
      break;
    }
    case 'navigate':
      await go(res.to);
      break;
    case 'busy':
      S.draft = text;
      toast('true-code is still working. Wait for it or stop the run.', 'info');
      render();
      break;
    case 'empty':
      break;
    default:
      if (res.ok === false) {
        if (res.error === 'missing_key' || res.error === 'config') {
          S.chatOnboarding = res.message || 'Connect a provider first.';
          S.draft = text;
        } else {
          S.transcript.push({ kind: 'error', text: res.message || 'The request failed.' });
        }
      }
      render();
  }
}

async function abortRun() {
  if (!S.running) return;
  try { await api('abort'); } catch (err) { toast(String(err), 'danger'); }
  S.running = false;
  S.pendingApproval = null;
  S.question = null;
  renderOverlays();
  updateTopbar();
}

async function decideApproval(decision) {
  const a = S.pendingApproval;
  if (!a) return;
  S.pendingApproval = null;
  renderOverlays();
  try { await api('approval', { id: a.id, decision }); } catch (err) { toast(String(err), 'danger'); }
  if (decision === 'abort') { /* the engine finishes the run and emits run-state */ }
}

function dismissQuestion() {
  S.question = null;
  renderOverlays();
}

async function answerQuestion(chosen) {
  const q = S.question;
  if (!q) return;
  if (chosen == null || chosen < 0 || chosen >= (q.options || []).length) { dismissQuestion(); return; }
  S.question = null;
  renderOverlays();
  try {
    const res = await api('answer_question', { chosen });
    if (res && res.ok === false) toast(res.message || 'Could not record the answer.', 'warn');
  } catch (err) { toast(String(err), 'danger'); }
}

async function requestMode(mode) {
  if (!MODE_LABELS[mode]) return;
  if (S.running) { toast('Stop the current run before changing the mode.', 'info'); return; }
  if (mode === S.mode && S.state.session.active) return;
  const doIt = async () => { await startSession(mode, S.learn, true); if (S.view !== 'chat') await go('chat'); };
  if (S.transcript.length && S.state.session.active) {
    openConfirm({
      title: 'Switch to ' + MODE_LABELS[mode] + '?',
      desc: 'The permission mode is fixed for the life of a session. Switching starts a new session. This transcript leaves the window but stays in .truecode/sessions/.',
      okLabel: 'Start ' + mode + ' session',
      onOk: doIt,
    });
  } else {
    await doIt();
  }
}

async function requestNewSession() {
  if (S.running) { toast('Stop the current run first.', 'info'); return; }
  const doIt = async () => {
    const ok = await startSession(S.mode, S.learn, true);
    if (ok && S.view !== 'chat') await go('chat');
  };
  if (S.transcript.length === 0 || S.viewingSession) { await doIt(); return; }
  openConfirm({
    title: 'Start a new session?',
    desc: 'The current transcript leaves the window. It stays in .truecode/sessions/ and is available on the Sessions page.',
    okLabel: 'Start new session',
    onOk: doIt,
  });
}

async function requestLearningSession() {
  if (S.running) { toast('Stop the current run first.', 'info'); return; }
  const mode = S.mode === 'read-only' ? 'write' : S.mode;
  const doIt = async () => {
    const ok = await startSession(mode, true, true);
    if (ok) { await go('chat'); toast('Learning session started. Answer the question after the first change.', 'info', 5000); }
  };
  if (S.transcript.length && !S.viewingSession) {
    openConfirm({
      title: 'Start a learning session?',
      desc: 'Learning asks one question after each change. It works best in write mode, so the session will use ' + mode + ' and replace the current transcript in this window.',
      okLabel: 'Start learning session',
      onOk: doIt,
    });
  } else await doIt();
}

/* ------------------------------------------------------------------ workspace */

function recentList() {
  try {
    const raw = JSON.parse(localStorage.getItem('tc.recents.v1') || '[]');
    return Array.isArray(raw) ? raw.filter((x) => typeof x === 'string') : [];
  } catch (_) { return []; }
}

function rememberRecent(path) {
  try {
    const next = [path, ...recentList().filter((p) => p !== path)].slice(0, 8);
    localStorage.setItem('tc.recents.v1', JSON.stringify(next));
  } catch (_) { /* storage is optional */ }
}

async function changeWorkspace(path) {
  if (S.running) { toast('Stop the current run before switching projects.', 'info'); return; }
  const target = String(path || '').trim();
  if (!target) return;
  let res;
  try { res = await api('set_cwd', { cwd: target }); } catch (err) { toast(String(err), 'danger'); return; }
  if (!res || !res.ok) return;
  S.workspaceModal = false;
  S.pendingApproval = null; S.question = null; S.modal = null; S.keyModal = null;
  S.state = res.state;
  S.transcript = []; S.lastProof = null; S.sessionDetail = null; S.project = null; S.doctor = null;
  S.viewingSession = null; S.viewingDetail = null; S.viewingModel = '';
  S.liveTranscript = null; S.liveLastProof = null; S.liveOnboarding = null;
  S.sessions = []; S.sessionsLoaded = false; S.models = null; S.liveModels = null; S.liveProvider = ''; S.modelFilter = '';
  S.verify = null; S.verifyRunning = false; S.mcpTest = null; S.mcpTesting = false;
  S.chatOnboarding = null; S.chatAutoTried = false; S.running = false; S.mode = 'read-only'; S.learn = false;
  S.draft = ''; S.settings = null; S.updateInfo = null;
  rememberRecent(res.state.cwd);
  applyTheme(S.state.resolved_theme, S.state.config.theme);
  renderOverlays();
  toast('Switched to ' + res.state.cwd_name, 'ok', 2200);
  const keep = S.view;
  await go(keep);
}

/* ------------------------------------------------------------------ providers & models */

function findProvider(id) { return ((S.state && S.state.providers) || []).find((p) => p.id === id); }

async function applyModelSwitch(provider, model, persist) {
  let res;
  try { res = await api('switch_model', { provider, model, persist: !!persist }); } catch (err) { toast(String(err), 'danger'); return null; }
  if (res && res.ok) {
    S.chatOnboarding = null;
    S.chatAutoTried = false;
    await refreshState();
    await loadModels();
    toast('Now using ' + model + (persist ? ' (saved to project)' : '') + '.', 'ok');
    render();
    return res;
  }
  const p = findProvider(provider);
  toast((res && res.message) || 'Could not switch the model.', 'warn', 5500);
  if (p && !p.has_key && p.key_required) openKeyModal(provider, { provider, model, persist: !!persist });
  return res || null;
}

async function useProvider(id) {
  const p = findProvider(id);
  if (!p) return;
  await applyModelSwitch(p.id, p.default_model, false);
}

async function useModel(el) {
  const persistEl = $('#persistModel');
  await applyModelSwitch(el.dataset.provider, el.dataset.model, persistEl ? persistEl.checked : false);
}

function openKeyModal(providerId, pending) {
  const p = findProvider(providerId);
  if (!p) return;
  S.keyModal = { id: p.id, name: p.name, hasKey: p.has_key, signup: p.signup_url || '', pending: pending || null };
  renderOverlays();
  setTimeout(() => { const i = $('#keyInput'); if (i) i.focus(); }, 0);
}

async function saveKey() {
  const modal = S.keyModal;
  if (!modal) return;
  const input = $('#keyInput');
  const key = input ? input.value.trim() : '';
  const errEl = $('#keyError');
  if (!key) { if (errEl) errEl.textContent = 'Enter a key first — nothing was stored.'; return; }
  let res;
  try { res = await api('auth_login', { provider: modal.id, key }); } catch (err) {
    if (errEl) errEl.textContent = String(err);
    return;
  }
  if (input) input.value = '';
  S.keyModal = null;
  if (res && res.state) { S.state = res.state; applyTheme(S.state.resolved_theme, S.state.config.theme); }
  S.chatOnboarding = null;
  S.chatAutoTried = false;
  renderOverlays();
  toast('Key stored for ' + modal.name + ' in the system keyring.', 'ok');
  await refreshState();
  if (modal.pending) { await applyModelSwitch(modal.pending.provider, modal.pending.model, modal.pending.persist); return; }
  if (S.view === 'providers') await loadModels();
  if (S.view === 'chat' && !S.state.session.active) { await loadViewData('chat'); render(); }
  else render();
}

async function removeKey(providerId) {
  const p = findProvider(providerId);
  if (!p) return;
  openConfirm({
    title: 'Remove the stored key for ' + p.name + '?',
    desc: 'The key is deleted from your operating system\'s credential store. Keys set through environment variables are not touched.',
    okLabel: 'Remove key',
    danger: true,
    onOk: async () => {
      try {
        const res = await api('auth_logout', { provider: providerId });
        if (res && res.state) { S.state = res.state; applyTheme(S.state.resolved_theme, S.state.config.theme); }
        toast('Stored key removed for ' + p.name + '.', 'ok');
        await refreshState();
        if (S.view === 'providers') await loadModels();
        render();
      } catch (err) { toast(String(err), 'danger'); }
    },
  });
}

async function saveCustomEndpoint() {
  const base = ($('#customBase') || {}).value ? $('#customBase').value.trim() : '';
  const style = ($('#customStyle') || {}).value || 'openai';
  const model = ($('#customModel') || {}).value ? $('#customModel').value.trim() : '';
  const env = ($('#customEnv') || {}).value ? $('#customEnv').value.trim() : '';
  if (!base) { toast('Base URL is required for a custom endpoint.', 'warn'); return; }
  if (!model) { toast('Model id is required for a custom endpoint.', 'warn'); return; }
  const params = { provider: 'custom', model, base_url: base, api_style: style };
  if (env) params.api_key_env = env;
  try {
    let res = await api('save_project_config', params);
    if (res && res.state) { S.state = res.state; applyTheme(S.state.resolved_theme, S.state.config.theme); }
    res = await api('switch_model', { provider: 'custom', model, persist: true });
    if (res && res.ok) {
      await refreshState();
      await loadModels();
      toast('Custom endpoint active: ' + model, 'ok');
      render();
    } else {
      toast((res && res.message) || 'Could not activate the custom endpoint.', 'warn', 5500);
      await refreshState();
      render();
    }
  } catch (err) { toast(String(err), 'danger'); }
}

async function fetchLiveModels() {
  if (S.liveLoading) return;
  const sel = $('#liveProvider');
  const provider = sel ? sel.value : (S.state.config.provider || '');
  S.liveProvider = provider;
  S.liveLoading = true;
  render();
  try {
    S.liveModels = await api('live_models', { provider });
  } catch (err) {
    S.liveModels = { ok: false, message: String(err) };
  }
  S.liveLoading = false;
  render();
  if (S.liveModels && !S.liveModels.ok) toast(S.liveModels.message || 'Live list unavailable.', 'warn', 5000);
}

/* ------------------------------------------------------------------ files & project tools */

async function saveEditor(el) {
  const editor = $('#' + el.dataset.editor);
  if (!editor) return;
  const path = el.dataset.path;
  try {
    await api('project_file_write', { path, text: editor.value });
    toast('Saved ' + path, 'ok', 2200);
    if (path === '.truecode/config.toml') await refreshState();
    await loadProject();
    render();
  } catch (err) { toast(String(err), 'danger', 7000); }
}

async function reloadEditor(el) {
  await loadProject();
  if (el.dataset.path === '.truecode/config.toml') await refreshState();
  render();
  toast('Reloaded from disk.', 'info', 1800);
}

async function runVerify() {
  if (S.verifyRunning) return;
  S.verifyRunning = true;
  S.verify = null;
  render();
  try {
    const res = await api('verify');
    S.verify = res;
  } catch (err) {
    S.verify = null;
    toast(String(err), 'danger', 7000);
  }
  S.verifyRunning = false;
  if (S.view === 'verify') render();
  if (S.verify) toast(S.verify.passed ? 'Verification passed.' : 'Verification failed — see the results.', S.verify.passed ? 'ok' : 'warn', 4000);
}

async function runMcpTest() {
  if (S.mcpTesting) return;
  S.mcpTesting = true;
  S.mcpTest = null;
  render();
  try { S.mcpTest = await api('test_mcp'); } catch (err) { S.mcpTest = { ok: false, servers: [], message: String(err) }; }
  S.mcpTesting = false;
  if (S.view === 'mcp') render();
}

async function runDoctor() {
  S.doctor = null;
  render();
  await loadDoctor();
  if (S.view === 'doctor' || S.view === 'overview') render();
}

async function openSession(id, gotoView) {
  try { S.sessionDetail = await api('session_events', { id }); } catch (err) { toast(String(err), 'danger'); return; }
  if (gotoView) await go(gotoView); else render();
}

async function undoSession(id) {
  if (S.undoing) return;
  S.undoing = true;
  render();
  try {
    const res = await api('undo_session', { id });
    if (res && res.ok) toast(res.text || 'Reverted the newest change.', 'ok', 5500);
  } catch (err) { toast(String(err), 'danger', 7000); }
  S.undoing = false;
  await refreshState();
  await loadSessions();
  try { S.sessionDetail = await api('session_events', { id }); } catch (_) { S.sessionDetail = null; }
  if (S.view === 'sessions') render();
  else if (S.viewingSession === id) {
    S.viewingDetail = S.sessionDetail;
    S.transcript = transcriptFromEvents((S.sessionDetail && S.sessionDetail.events) || []);
    render();
  } else updateTopbar();
}

/* ------------------------------------------------------------------ settings */

async function previewNow() {
  const s = ensureSettings();
  try {
    const res = await api('preview_theme', { theme: s.theme });
    if (res && res.ok) { s.previewResolved = res.resolved; applyTheme(res.resolved, s.theme); }
  } catch (_) { /* best effort */ }
}

function onColorInput(field, value, from) {
  const s = ensureSettings();
  let v = String(value || '').trim();
  if (from === 'text') {
    if (v === '') s.theme[field] = null;
    else {
      if (!v.startsWith('#')) v = '#' + v;
      if (!/^#([0-9a-fA-F]{3}|[0-9a-fA-F]{6})$/.test(v)) return;
      s.theme[field] = v.toLowerCase();
    }
  } else {
    s.theme[field] = v.toLowerCase();
  }
  const picker = document.querySelector('[data-color-picker="' + field + '"]');
  const text = document.querySelector('[data-color-text="' + field + '"]');
  if (picker && s.theme[field] && normHex(s.theme[field])) picker.value = normHex(s.theme[field]);
  if (text && from !== 'text') text.value = s.theme[field] || '';
  if (text) { const label = text.closest('.tc-field') && text.closest('.tc-field').querySelector('.tc-label__optional'); if (label) label.textContent = s.theme[field] ? 'overridden' : 'inherited'; }
  scheduleSettingsPreview();
}

async function saveSettings() {
  const s = ensureSettings();
  try {
    const res = await api('save_theme', { theme: s.theme, boot: s.boot });
    if (res && res.ok && res.state) {
      S.state = res.state;
      s.theme = clone(S.state.config.theme);
      s.boot = clone(S.state.config.boot);
      s.previewResolved = S.state.resolved_theme;
      applyTheme(S.state.resolved_theme, S.state.config.theme);
      toast('Theme and boot settings saved to your user config.', 'ok');
      render();
    }
  } catch (err) { toast(String(err), 'danger', 7000); }
}

function resetSettings() {
  const s = ensureSettings();
  s.theme = clone(S.state.config.theme);
  s.boot = clone(S.state.config.boot);
  s.previewResolved = S.state.resolved_theme;
  applyTheme(S.state.resolved_theme, S.state.config.theme);
  toast('Unsaved changes discarded.', 'info', 1800);
  render();
}

async function saveSessionSettings() {
  const limitEl = $('#setBudgetLimit');
  const warnEl = $('#setBudgetWarn');
  const limit = limitEl ? parseFloat(limitEl.value) : NaN;
  const warn = warnEl ? parseInt(warnEl.value, 10) : NaN;
  if (!isFinite(limit) || limit < 0) { toast('Budget must be 0 or more.', 'warn'); return; }
  if (!isFinite(warn) || warn < 1 || warn > 100) { toast('Warn percentage must be between 1 and 100.', 'warn'); return; }
  const params = {
    budget: { session_limit_usd: limit, warn_at_percent: warn },
    system_prompt: ($('#setSystemPrompt') || {}).value || '',
    base_url: ($('#setBaseUrl') || {}).value || '',
    api_style: ($('#setApiStyle') || {}).value || '',
  };
  const envEl = $('#setKeyEnv');
  if (envEl && envEl.value.trim()) params.api_key_env = envEl.value.trim();
  try {
    const res = await api('save_project_config', params);
    if (res && res.state) { S.state = res.state; applyTheme(S.state.resolved_theme, S.state.config.theme); }
    toast('Project settings saved. Budget and prompt apply to the next session.', 'ok', 4500);
    await loadProject();
    render();
  } catch (err) { toast(String(err), 'danger', 7000); }
}

/* ------------------------------------------------------------------ command palette */

function paletteItems() {
  const items = [];
  items.push({ kind: 'Go to', title: 'Chat', hint: 'Live conversation', icon: 'message-square', run: async () => { await go('chat'); } });
  for (const g of NAV) for (const [id, label, iconName] of g.items) {
    items.push({ kind: 'Go to', title: label, hint: g.group + ' · ' + VIEW_TITLES[id], icon: iconName, run: async () => { await go(id); } });
  }
  for (const [id, label, iconName] of [['settings', 'Settings', 'settings'], ['about', 'About', 'info']]) {
    items.push({ kind: 'Go to', title: label, hint: 'true-code · ' + VIEW_TITLES[id], icon: iconName, run: async () => { await go(id); } });
  }
  items.push({ kind: 'Action', title: 'New chat', hint: 'Start a fresh conversation · Ctrl+N', icon: 'plus', run: () => requestNewSession() });
  items.push({ kind: 'Action', title: 'Cycle permission mode', hint: 'read-only → write → full', icon: 'shield', run: () => { const order = ['read-only', 'write', 'full']; requestMode(order[(order.indexOf(S.mode) + 1) % order.length]); } });
  items.push({ kind: 'Action', title: 'Switch project folder…', hint: 'Pick another folder', icon: 'folder', run: () => { S.workspaceModal = true; renderOverlays(); } });
  items.push({ kind: 'Action', title: 'Open Setup · Providers & Models', hint: 'Keys and model choice', icon: 'plug', run: async () => { S.setupOpen = true; await go('providers'); } });
  items.push({ kind: 'Action', title: 'Preview boot intro', hint: 'Replay the startup animation', icon: 'sparkles', run: () => playBoot(S.state.config.boot || {}) });
  items.push({ kind: 'Action', title: 'Check for updates', hint: 'About → Update', icon: 'refresh', run: async () => { await go('about'); S.aboutTab = 'update'; render(); await runUpdateCheck(); } });
  for (const c of chatCommands()) {
    items.push({ kind: 'Slash command', title: c.name, hint: c.description, icon: 'terminal', run: async () => { if (S.view !== 'chat') await go('chat'); S.draft = c.name + ' '; S.composerFocused = true; render(); focusComposer(); } });
  }
  return items;
}

function filteredPaletteItems() {
  const q = (S.paletteFilter || '').trim().toLowerCase();
  const all = paletteItems();
  if (!q) return all;
  return all.filter((it) => (it.title + ' ' + it.hint + ' ' + it.kind).toLowerCase().includes(q));
}

async function runUpdateCheck() {
  if (S.updateChecking) return;
  S.updateChecking = true;
  if (S.view === 'about' && S.aboutTab === 'update') render();
  try { S.updateInfo = await api('update_check'); } catch (err) { S.updateInfo = { ok: false, message: String(err) }; }
  S.updateChecking = false;
  if (S.view === 'about' && S.aboutTab === 'update') render();
  else if (S.updateInfo && S.updateInfo.ok) toast(S.updateInfo.update_available ? 'true-code ' + S.updateInfo.latest + ' is available.' : 'You are up to date.', 'info', 3500);
}

/* ------------------------------------------------------------------ action table */

const ACTIONS = {
  'nav': async (el) => { S.modal = null; renderOverlays(); await go(el.dataset.to); },
  'open-url': (el) => openExternal(el.dataset.url),
  'settings-open': async () => { if (S.settings) S.settings.tab = 'theme'; await go('settings'); },

  /* chat */
  'send': () => sendDraft(),
  'abort': () => abortRun(),
  'suggest': (el) => { S.draft = el.dataset.text; S.composerFocused = true; render(); focusComposer(); autoGrowComposer(); },
  'palette-pick': (el) => { S.draft = el.dataset.cmd + ' '; S.chatPaletteIndex = 0; S.composerFocused = true; updateChatPalette(); const i = $('#chatInput'); if (i) { i.value = S.draft; focusComposer(); autoGrowComposer(); } },
  'chat-retry': () => retryChatStart(),
  'set-mode': (el) => requestMode(el.dataset.mode),
  'new-session': () => requestNewSession(),
  'copy-session-path': () => copyText(S.state.session.path || ''),
  'answer-question': (el) => answerQuestion(Number(el.dataset.index)),
  'question-dismiss': () => dismissQuestion(),
  'approval': (el) => decideApproval(el.dataset.decision),

  /* workspace */
  'pick-workspace': () => { S.workspaceModal = true; renderOverlays(); },
  'workspace-close': () => { S.workspaceModal = false; renderOverlays(); },
  'choose-folder': async () => {
    const picked = await chooseFolder();
    if (picked) await changeWorkspace(String(picked));
  },
  'use-workspace': (el) => changeWorkspace(el.dataset.path),

  /* providers & models */
  'provider-use': (el) => useProvider(el.dataset.id),
  'provider-key': (el) => openKeyModal(el.dataset.id),
  'key-save': () => saveKey(),
  'key-cancel': () => { S.keyModal = null; renderOverlays(); },
  'provider-logout': (el) => removeKey(el.dataset.id),
  'model-use': (el) => useModel(el),
  'live-models': () => fetchLiveModels(),
  'custom-save': () => saveCustomEndpoint(),
  'settings-refresh': async () => {
    await refreshState();
    if (!S.state.session.active) S.chatAutoTried = false;
    S.settings = null;
    ensureSettings(false);
    toast('Configuration reloaded.', 'ok', 1600);
    render();
  },
  'persist-model': async () => {
    try {
      const res = await api('save_project_config', { provider: S.state.config.provider, model: (S.state.model && S.state.model.id) || S.state.config.model });
      if (res && res.state) { S.state = res.state; applyTheme(S.state.resolved_theme, S.state.config.theme); }
      toast('Provider and model saved to .truecode/config.toml.', 'ok');
      render();
    } catch (err) { toast(String(err), 'danger', 6000); }
  },

  /* sidebar chats, setup group, window controls */
  'chat-open': (el) => openChat(el.dataset.id, el.dataset.live === '1'),
  'chat-live': async () => {
    leaveViewingSession();
    if (S.view !== 'chat') await go('chat'); else render();
    S.composerFocused = true; focusComposer();
  },
  'setup-toggle': () => { S.setupOpen = !S.setupOpen; renderNav(); },
  'win-min': () => windowMinimize(),
  'win-max': () => windowToggleMaximize(),
  'win-close': () => windowClose(),

  /* doctor, verify, learn, sessions */
  'doctor-run': () => runDoctor(),
  'verify-run': () => runVerify(),
  'learn-start-session': () => requestLearningSession(),
  'sessions-refresh': async () => { await loadSessions(); await refreshState(); render(); },
  'session-open': (el) => openSession(el.dataset.id, el.dataset.goto || ''),
  'session-close': () => { S.sessionDetail = null; render(); },
  'session-undo': (el) => undoSession(el.dataset.id),
  'project-refresh': async () => { await loadProject(); render(); toast('Project files reloaded.', 'ok', 1600); },

  /* files */
  'rules-init': async () => {
    try {
      const res = await api('init_rules');
      await loadProject();
      toast('Created ' + (res.path || '.truecode/constraints.toml'), 'ok');
      render();
    } catch (err) { toast(String(err), 'danger', 6000); }
  },
  'file-save': (el) => saveEditor(el),
  'file-reload': (el) => reloadEditor(el),
  'mcp-test': () => runMcpTest(),

  /* settings */
  'settings-tab': (el) => { ensureSettings().tab = el.dataset.tab; render(); },
  'settings-pick-theme': async (el) => {
    const s = ensureSettings();
    s.theme.name = el.dataset.name;
    s.theme.description = null;
    await previewNow();
    render();
  },
  'settings-save': () => saveSettings(),
  'settings-reset': () => resetSettings(),
  'settings-color-reset': async (el) => {
    const s = ensureSettings();
    s.theme[el.dataset.field] = null;
    await previewNow();
    render();
  },
  'settings-set': async (el) => {
    const s = ensureSettings();
    const key = el.dataset.key;
    s.theme[key] = el.dataset.value;
    if (key === 'border_style' || key === 'logo_style') { await previewNow(); }
    render();
  },
  'settings-set-boot': (el) => { ensureSettings().boot.animation = el.dataset.value; render(); },
  'boot-preview': () => playBoot(ensureSettings().boot),
  'custom-theme-create': async () => {
    const name = (($('#newThemeName') || {}).value || '').trim();
    const base = ($('#newThemeBase') || {}).value || 'midnight';
    const description = (($('#newThemeDesc') || {}).value || '').trim();
    if (!name) { toast('Give the theme a name first.', 'warn'); return; }
    try {
      const res = await api('save_custom_theme', { name, base, description });
      await refreshState();
      const s = ensureSettings();
      s.theme.name = name.toLowerCase().replace(/[^a-z0-9-]+/g, '-').replace(/^-+|-+$/g, '');
      s.theme.description = null;
      await previewNow();
      toast('Theme file created at ' + (res.path || ('.truecode/themes/' + name + '.toml')) + '. Pick it on the left and press Save to use it.', 'ok', 6500);
      render();
    } catch (err) { toast(String(err), 'danger', 6500); }
  },
  'settings-session-save': () => saveSessionSettings(),

  /* about */
  'about-tab': (el) => { S.aboutTab = el.dataset.tab; render(); },
  'update-check': () => runUpdateCheck(),

  /* modal */
  'modal-confirm': async () => {
    const m = S.modal;
    S.modal = null;
    renderOverlays();
    if (m && typeof m.onOk === 'function') await m.onOk();
  },
  'modal-cancel': () => { S.modal = null; renderOverlays(); },

  /* palette */
  'palette-close': () => closePalette(),
  'palette-run': (el) => runPaletteIndex(Number(el.dataset.index)),
};
