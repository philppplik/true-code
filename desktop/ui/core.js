/* true-code desktop — core: bridge, state, helpers, markdown, theme. */
'use strict';

const $ = (sel, root = document) => root.querySelector(sel);
const $$ = (sel, root = document) => Array.from(root.querySelectorAll(sel));

/* ------------------------------------------------------------------ icons */

// Stroke icons in the Lucide style (24px grid, currentColor), inlined so the
// app works offline and every icon follows the active theme.
const ICONS = {
  'message-square': '<path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z"/>',
  'message-circle': '<path d="M7.9 20A9 9 0 1 0 4 16.1L2 22Z"/>',
  plus: '<path d="M5 12h14"/><path d="M12 5v14"/>',
  folder: '<path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/>',
  dashboard: '<rect width="7" height="9" x="3" y="3" rx="1"/><rect width="7" height="5" x="14" y="3" rx="1"/><rect width="7" height="9" x="14" y="12" rx="1"/><rect width="7" height="5" x="3" y="16" rx="1"/>',
  history: '<path d="M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"/><path d="M3 3v5h5"/><path d="M12 7v5l4 2"/>',
  wrench: '<path d="M14.7 6.3a1 1 0 0 0 0 1.4l1.6 1.6a1 1 0 0 0 1.4 0l3.77-3.77a6 6 0 0 1-7.94 7.94l-6.91 6.91a2.12 2.12 0 0 1-3-3l6.91-6.91a6 6 0 0 1 7.94-7.94l-3.76 3.76z"/>',
  shield: '<path d="M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z"/>',
  zap: '<path d="M4 14a1 1 0 0 1-.78-1.63l9.9-10.2a.5.5 0 0 1 .86.46l-1.92 6.02A1 1 0 0 0 13 10h7a1 1 0 0 1 .78 1.63l-9.9 10.2a.5.5 0 0 1-.86-.46l1.92-6.02A1 1 0 0 0 11 14z"/>',
  webhook: '<path d="M18 16.98h-5.99c-1.1 0-1.95.94-2.48 1.9A4 4 0 0 1 2 17c.01-.7.2-1.4.57-2"/><path d="m6 17 3.13-5.78c.53-.97.1-2.18-.5-3.1a4 4 0 1 1 6.89-4.06"/><path d="m12 6 3.13 5.73C15.66 12.7 16.9 13 18 13a4 4 0 0 1 0 8"/>',
  server: '<rect width="20" height="8" x="2" y="2" rx="2" ry="2"/><rect width="20" height="8" x="2" y="14" rx="2" ry="2"/><path d="M6 6h.01"/><path d="M6 18h.01"/>',
  plug: '<path d="M12 22v-5"/><path d="M9 8V2"/><path d="M15 8V2"/><path d="M18 8v5a4 4 0 0 1-4 4h-4a4 4 0 0 1-4-4V8Z"/>',
  stethoscope: '<path d="M11 2v2"/><path d="M5 2v2"/><path d="M5 3H4a2 2 0 0 0-2 2v4a6 6 0 0 0 12 0V5a2 2 0 0 0-2-2h-1"/><path d="M8 15a6 6 0 0 0 12 0v-3"/><circle cx="20" cy="10" r="2"/>',
  'check-circle': '<circle cx="12" cy="12" r="10"/><path d="m9 12 2 2 4-4"/>',
  graduation: '<path d="M21.42 10.92a1 1 0 0 0-.02-1.84L12.83 5.18a2 2 0 0 0-1.66 0L2.6 9.08a1 1 0 0 0 0 1.83l8.57 3.91a2 2 0 0 0 1.66 0z"/><path d="M22 10v6"/><path d="M6 12.5V16a6 3 0 0 0 12 0v-3.5"/>',
  settings: '<line x1="21" x2="14" y1="4" y2="4"/><line x1="10" x2="3" y1="4" y2="4"/><line x1="21" x2="12" y1="12" y2="12"/><line x1="8" x2="3" y1="12" y2="12"/><line x1="21" x2="16" y1="20" y2="20"/><line x1="12" x2="3" y1="20" y2="20"/><line x1="14" x2="14" y1="2" y2="6"/><line x1="8" x2="8" y1="10" y2="14"/><line x1="16" x2="16" y1="18" y2="22"/>',
  info: '<circle cx="12" cy="12" r="10"/><path d="M12 16v-4"/><path d="M12 8h.01"/>',
  search: '<circle cx="11" cy="11" r="8"/><path d="m21 21-4.3-4.3"/>',
  command: '<path d="M15 6v12a3 3 0 1 0 3-3H6a3 3 0 1 0 3 3V6a3 3 0 1 0-3 3h12a3 3 0 1 0-3-3"/>',
  'chevron-down': '<path d="m6 9 6 6 6-6"/>',
  'chevron-right': '<path d="m9 18 6-6-6-6"/>',
  minimize: '<path d="M5 12h14"/>',
  maximize: '<rect width="13" height="13" x="5.5" y="5.5" rx="1.5"/>',
  restore: '<rect width="11" height="11" x="8.5" y="8.5" rx="1.5"/><path d="M4.5 16V6.5a2 2 0 0 1 2-2H16"/>',
  x: '<path d="M18 6 6 18"/><path d="m6 6 12 12"/>',
  refresh: '<path d="M3 12a9 9 0 0 1 9-9 9.75 9.75 0 0 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/><path d="M21 12a9 9 0 0 1-9 9 9.75 9.75 0 0 1-6.74-2.74L3 16"/><path d="M8 16H3v5"/>',
  undo: '<path d="M9 14 4 9l5-5"/><path d="M4 9h10.5a5.5 5.5 0 0 1 5.5 5.5a5.5 5.5 0 0 1-5.5 5.5H11"/>',
  sparkles: '<path d="M9.94 15.5A2 2 0 0 0 8.5 14.06l-6.13-1.58a.5.5 0 0 1 0-.96L8.5 9.94A2 2 0 0 0 9.94 8.5l1.58-6.13a.5.5 0 0 1 .96 0l1.58 6.13A2 2 0 0 0 15.5 9.94l6.13 1.58a.5.5 0 0 1 0 .96l-6.13 1.58a2 2 0 0 0-1.44 1.44l-1.58 6.13a.5.5 0 0 1-.96 0z"/>',
  terminal: '<path d="m4 17 6-6-6-6"/><path d="M12 19h8"/>',
  dot: '<circle cx="12" cy="12" r="3"/>',
};

function icon(name, cls = '') {
  const body = ICONS[name];
  if (!body) return '';
  return '<svg class="ico' + (cls ? ' ' + cls : '') + '" viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" focusable="false">' + body + '</svg>';
}

function hydrateIcons(root = document) {
  for (const el of Array.from(root.querySelectorAll('[data-icon]'))) {
    el.innerHTML = icon(el.dataset.icon);
  }
}

function esc(value) {
  return String(value == null ? '' : value).replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
}

function clone(x) { return x == null ? x : JSON.parse(JSON.stringify(x)); }

/* ------------------------------------------------------------------ bridge */

const tauriCore = () => (window.__TAURI__ && window.__TAURI__.core) || window.__TAURI_INTERNALS__ || null;

function invoke(cmd, args) {
  const core = tauriCore();
  if (!core || typeof core.invoke !== 'function') return Promise.reject(new Error('Tauri runtime is not available.'));
  return core.invoke(cmd, args);
}

function api(action, params = {}) { return invoke('api', { action, params }); }

function eventListen(name, cb) {
  const ev = window.__TAURI__ && window.__TAURI__.event;
  if (!ev || typeof ev.listen !== 'function') return Promise.resolve(() => {});
  return ev.listen(name, (e) => cb(e.payload));
}

async function openExternal(url) {
  if (!url) return;
  try {
    const t = window.__TAURI__ || {};
    if (t.opener && t.opener.openUrl) { await t.opener.openUrl(url); return; }
    await invoke('plugin:opener|open_url', { url });
  } catch (err) {
    toast('Could not open link: ' + err, 'danger');
  }
}

async function chooseFolder() {
  try {
    const t = window.__TAURI__ || {};
    if (t.dialog && t.dialog.open) return await t.dialog.open({ directory: true, multiple: false, title: 'Choose a project folder' });
    return await invoke('plugin:dialog|open', { options: { directory: true, multiple: false, title: 'Choose a project folder' } });
  } catch (err) {
    toast('Folder picker failed: ' + err, 'danger');
    return null;
  }
}

/* ------------------------------------------------------------------ state */

const S = {
  state: null,
  view: 'chat',
  project: null,
  doctor: null,
  sessions: [],
  sessionsLoaded: false,
  sessionDetail: null,
  viewingSession: null,
  viewingDetail: null,
  viewingModel: '',
  liveTranscript: null,
  liveLastProof: null,
  liveOnboarding: null,
  scrollChatToTop: false,
  setupOpen: false,
  winMaximized: false,
  models: null,
  liveModels: null,
  liveProvider: '',
  modelFilter: '',
  about: null,
  aboutTab: 'about',
  updateInfo: null,
  verify: null,
  verifyRunning: false,
  mcpTesting: false,
  mcpTest: null,
  transcript: [],
  draft: '',
  composerFocused: false,
  running: false,
  lastProof: null,
  chatOnboarding: null,
  chatAutoTried: false,
  pendingApproval: null,
  question: null,
  paletteOpen: false,
  paletteFilter: '',
  paletteIndex: 0,
  modal: null,
  keyModal: null,
  workspaceModal: false,
  settings: null,
  chatPaletteIndex: 0,
  booting: false,
};

const VIEW_TITLES = {
  chat: 'Chat', overview: 'Overview', providers: 'Providers & Models', doctor: 'Doctor',
  verify: 'Verify', learn: 'Learn', sessions: 'Sessions', tools: 'Tools', rules: 'Rules',
  skills: 'Skills & Commands', hooks: 'Hooks', mcp: 'MCP servers', settings: 'Settings', about: 'About',
};

const NAV = [
  { group: 'Workspace', items: [
    ['overview', 'Overview', 'dashboard'],
    ['sessions', 'Sessions', 'history'],
    ['rules', 'Rules', 'shield'],
    ['skills', 'Skills & Commands', 'zap'],
    ['hooks', 'Hooks', 'webhook'],
    ['mcp', 'MCP servers', 'server'],
    ['tools', 'Tools', 'wrench'],
  ] },
  { group: 'Setup', collapsible: true, items: [
    ['providers', 'Providers & Models', 'plug'],
    ['doctor', 'Doctor', 'stethoscope'],
    ['verify', 'Verify', 'check-circle'],
    ['learn', 'Learn', 'graduation'],
  ] },
];

const SETUP_VIEWS = ['providers', 'doctor', 'verify', 'learn'];

/* ------------------------------------------------------------------ format */

function fmtMoney(usd) {
  const n = Number(usd || 0);
  return n >= 100 ? '$' + n.toFixed(0) : '$' + n.toFixed(n < 0.01 && n > 0 ? 4 : 2);
}
function fmtTokens(n) {
  const v = Number(n || 0);
  if (v >= 1000000) return (v / 1000000).toFixed(1) + 'M';
  if (v >= 1000) return (v / 1000).toFixed(1) + 'k';
  return String(v);
}
function fmtTime(iso) {
  if (!iso) return '—';
  const d = new Date(iso);
  return isNaN(d.getTime()) ? String(iso) : d.toLocaleString();
}
function fmtClock(iso) {
  if (!iso) return '';
  const d = new Date(iso);
  return isNaN(d.getTime()) ? '' : d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', second: '2-digit' });
}
function fmtDuration(ms) { return ms < 1000 ? ms + ' ms' : (ms / 1000).toFixed(1) + ' s'; }
function shortId(id) { return String(id || '').slice(0, 8); }
function plural(n, one, many) { return n === 1 ? one : (many || one + 's'); }
function relTime(iso) {
  if (!iso) return '';
  const d = new Date(iso);
  if (isNaN(d.getTime())) return '';
  const sec = Math.max(0, Math.floor((Date.now() - d.getTime()) / 1000));
  if (sec < 60) return 'just now';
  if (sec < 3600) return Math.floor(sec / 60) + 'm ago';
  if (sec < 86400) return Math.floor(sec / 3600) + 'h ago';
  if (sec < 7 * 86400) return Math.floor(sec / 86400) + 'd ago';
  return d.toLocaleDateString();
}

const MODE_LABELS = { 'read-only': 'Read-only', write: 'Write', full: 'Full access' };
const VENDOR_KIND = { native: 'native', gateway: 'gateway', local: 'local' };

/* ------------------------------------------------------------------ markdown */

function inlineMd(text) {
  let s = esc(text);
  s = s.replace(/`([^`]+)`/g, (_, code) => '<code>' + code + '</code>');
  s = s.replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>');
  s = s.replace(/(^|[^*])\*([^*\n]+)\*/g, '$1<em>$2</em>');
  s = s.replace(/\[([^\]]+)\]\((https?:\/\/[^\s)]+)\)/g, '<a href="$2" data-act="open-url" data-url="$2">$1</a>');
  return s;
}

function md(text) {
  const raw = String(text == null ? '' : text);
  const parts = raw.split('```');
  let html = '';
  for (let i = 0; i < parts.length; i++) {
    if (i % 2 === 1) {
      const chunk = parts[i];
      const nl = chunk.indexOf('\n');
      const body = nl >= 0 ? chunk.slice(nl + 1) : chunk;
      html += '<pre><code>' + esc(body.replace(/\n$/, '')) + '</code></pre>';
      continue;
    }
    const lines = parts[i].split('\n');
    let para = [];
    let list = null;
    const flushPara = () => {
      if (para.length) { html += '<p>' + para.map(inlineMd).join('<br>') + '</p>'; para = []; }
    };
    const flushList = () => { if (list) { html += '<' + list.tag + '>' + list.items.map((it) => '<li>' + inlineMd(it) + '</li>').join('') + '</' + list.tag + '>'; list = null; } };
    for (const line of lines) {
      const t = line.trim();
      if (/^#{1,6}\s+/.test(t)) {
        flushPara(); flushList();
        html += '<h3>' + inlineMd(t.replace(/^#{1,6}\s+/, '')) + '</h3>';
      } else if (/^[-*+]\s+/.test(t)) {
        flushPara();
        if (!list || list.tag !== 'ul') { flushList(); list = { tag: 'ul', items: [] }; }
        list.items.push(t.replace(/^[-*+]\s+/, ''));
      } else if (/^\d+[.)]\s+/.test(t)) {
        flushPara();
        if (!list || list.tag !== 'ol') { flushList(); list = { tag: 'ol', items: [] }; }
        list.items.push(t.replace(/^\d+[.)]\s+/, ''));
      } else if (t === '') {
        flushPara(); flushList();
      } else {
        flushList();
        para.push(line);
      }
    }
    flushPara(); flushList();
  }
  return '<div class="markdown">' + html + '</div>';
}

/* ------------------------------------------------------------------ theme */

const THEME_BG_DEFAULT = {
  midnight: '#09090c', aurora: '#0b1120', sunset: '#120d0c', forest: '#0a120e', ocean: '#071019',
  candy: '#140b13', tokyo: '#16161e', nord: '#242933', gruvbox: '#282828', amber: '#0d0903',
  matrix: '#020a06', mono: '#0b0b0d',
};

function applyTheme(resolved, themeCfg) {
  if (!resolved) return;
  const root = document.documentElement;
  const map = {
    accent: 'accent', 'accent-alt': 'accent_alt', mint: 'mint', warn: 'warn', danger: 'danger', text: 'text',
    muted: 'muted', border: 'border', surface: 'surface', 'on-accent': 'on_accent', logo: 'logo',
  };
  for (const cssVar in map) {
    const value = resolved[map[cssVar]];
    if (value) root.style.setProperty('--tc-' + cssVar, value);
  }
  root.style.setProperty('--tc-bg', resolved.background || THEME_BG_DEFAULT[resolved.name] || '#09090c');
  root.dataset.theme = resolved.name || 'midnight';

  const logo = $('#brandLogo');
  const style = resolved.logo_style || 'gradient';
  if (logo) {
    logo.hidden = style === 'minimal';
    logo.style.filter = style === 'solid' ? 'grayscale(1) brightness(2.2)' : '';
  }
  const bootLogo = $('#bootLogo');
  if (bootLogo) {
    bootLogo.src = style === 'solid' ? 'logo.svg' : 'logo-gradient.svg';
    bootLogo.hidden = style === 'minimal';
    if (style === 'solid') bootLogo.style.filter = 'none';
  }
  const dot = $('#sideThemeDot');
  if (dot) dot.style.background = resolved.accent || '';
  const nameEl = $('#sideThemeName');
  if (nameEl) nameEl.textContent = (resolved.name || 'midnight') + (themeCfg && themeCfg.name && themeCfg.name !== resolved.name ? '' : '');
}

/* ------------------------------------------------------------------ toast & clipboard */

function toast(text, kind = 'info', ms = 3600) {
  const host = $('#toasts');
  if (!host) return;
  const el = document.createElement('div');
  el.className = 'tc-toast tc-toast--' + kind;
  el.setAttribute('role', 'status');
  el.innerHTML = '<span class="tc-toast__dot"></span><div class="tc-toast__body">' + esc(text).replace(/\n/g, '<br>') + '</div>' +
    '<button class="tc-toast__close" type="button" aria-label="Dismiss">×</button>';
  const remove = () => { el.classList.add('is-leaving'); setTimeout(() => el.remove(), 180); };
  el.querySelector('.tc-toast__close').addEventListener('click', remove);
  host.appendChild(el);
  setTimeout(remove, ms);
}

async function copyText(text) {
  try {
    await navigator.clipboard.writeText(String(text));
    toast('Copied to clipboard.', 'ok', 1600);
  } catch (err) {
    toast('Copy failed: ' + err, 'danger');
  }
}

/* ------------------------------------------------------------------ small html blocks */

function panel(title, body, tools = '', cls = '') {
  return '<section class="tc-panel ' + cls + '"><div class="tc-panel__head"><span class="tc-panel__title">' + esc(title) + '</span>' +
    (tools ? '<span class="tc-panel__tools">' + tools + '</span>' : '') +
    '</div><div class="tc-panel__body">' + body + '</div></section>';
}

function alertBox(kind, title, body, actions = '') {
  return '<div class="tc-alert tc-alert--' + kind + '" role="' + (kind === 'danger' ? 'alert' : 'status') + '"><span class="tc-alert__icon">' + (kind === 'danger' ? '✕' : kind === 'warn' ? '!' : kind === 'success' ? '✓' : 'i') + '</span>' +
    '<div class="tc-alert__body"><div class="tc-alert__title">' + esc(title) + '</div>' +
    (body ? '<div class="tc-alert__text">' + body + '</div>' : '') +
    (actions ? '<div class="card-actions">' + actions + '</div>' : '') + '</div></div>';
}

function checkRow(ok, label, detail) {
  return '<div class="tc-check-row tc-check-row--' + (ok ? 'ok' : 'fail') + '"><span class="tc-check-row__icon">' + (ok ? '✓' : '✕') + '</span>' +
    '<span class="tc-check-row__label">' + esc(label) + '</span><span class="tc-check-row__detail">' + esc(detail || '') + '</span></div>';
}

function kv(rows) {
  return '<dl class="tc-kv">' + rows.map(([k, v]) => '<dt>' + esc(k) + '</dt><dd>' + v + '</dd>').join('') + '</dl>';
}

function badge(text, kind = '') {
  return '<span class="tc-badge' + (kind ? ' tc-badge--' + kind : '') + '">' + esc(text) + '</span>';
}

function emptyState(title, text, actions = '') {
  return '<div class="tc-empty"><span class="tc-empty__icon" aria-hidden="true">◇</span><span class="tc-empty__title">' + esc(title) + '</span>' +
    '<p class="tc-empty__text">' + text + '</p>' + (actions ? '<div class="card-actions">' + actions + '</div>' : '') + '</div>';
}

function progressBar(value, max, kind = '') {
  const pct = max > 0 ? Math.max(0, Math.min(100, (value / max) * 100)) : 0;
  return '<div class="tc-progress' + (kind ? ' tc-progress--' + kind : '') + '" role="progressbar" aria-valuemin="0" aria-valuemax="' + max + '" aria-valuenow="' + value + '"><div class="tc-progress__bar" style="width:' + pct.toFixed(1) + '%"></div></div>';
}

function meter(value, max, label) {
  const pct = max > 0 ? Math.max(0, Math.min(1, value / max)) : 0;
  let segs = '';
  for (let i = 0; i < 10; i++) segs += '<i class="' + (i < Math.round(pct * 10) ? 'is-on' : '') + '"></i>';
  return '<div class="tc-meter" title="' + esc(label || '') + '">' + segs + '</div>';
}

function diffHtml(effect) {
  const lines = String(effect.text || '').split('\n');
  let body = '';
  for (const line of lines) {
    let cls = '';
    if (line.startsWith('+++') || line.startsWith('---')) cls = ' is-meta';
    else if (line.startsWith('@@')) cls = ' is-hunk';
    else if (line.startsWith('+')) cls = ' is-add';
    else if (line.startsWith('-')) cls = ' is-del';
    body += '<div class="tc-diff__line' + cls + '">' + esc(line || ' ') + '</div>';
  }
  return '<div class="tc-diff"><div class="tc-diff__head"><span class="tc-diff__file">' + esc(effect.path || '') + '</span>' +
    (effect.kind === 'create' ? '<span class="tc-badge tc-badge--success">new file</span>' : '') +
    '<span class="tc-diff__stat"><span class="add">+' + esc(effect.added != null ? effect.added : '') + '</span><span class="del">-' + esc(effect.removed != null ? effect.removed : '') + '</span></span></div><div class="tc-diff__body">' + body + '</div></div>';
}

function proofModifier(verdict) {
  switch (verdict) {
    case 'verified': return 'verified';
    case 'partly verified': return 'partial';
    case 'FAILING': return 'failing';
    case 'nothing to show': return 'nothing';
    default: return 'unverified';
  }
}

function renderProof(proof) {
  if (!proof) return '';
  const verdict = String(proof.verdict || 'UNVERIFIED');
  const mod = proofModifier(verdict);
  const checks = Array.isArray(proof.checks) ? proof.checks : [];
  const rows = checks.map((c) => '<li class="' + (c.ok ? 'ok' : 'fail') + '">' + (c.ok ? '✓' : '✕') + ' ' + esc(c.kind || 'check') + ': <span class="muted">' + esc(c.command || '') + '</span> (exit ' + esc(c.exit_code) + ')</li>').join('');
  const violations = (Array.isArray(proof.violations) ? proof.violations : []).map((v) =>
    alertBox('danger', 'Breaks a project rule', esc(v.summary || v.description || '') + (v.description && v.summary !== v.description ? '<br><span class="small muted mono">' + esc(v.description) + '</span>' : ''))
  ).join('');
  return '<div class="tc-proof tc-proof--' + mod + '"><div class="tc-proof__verdict">Proof of work — ' + esc(verdict) + '</div>' +
    '<div class="tc-muted small">' + (proof.changed ? 'Changes were made in this turn.' : 'No files were changed.') + '</div>' +
    violations +
    (rows ? '<ul class="tc-proof__list">' + rows + '</ul>' : '') +
    (proof.advice ? '<p class="tc-proof__advice">' + esc(proof.advice) + '</p>' : '') + '</div>';
}

function setText(sel, text) { const el = $(sel); if (el) el.textContent = text; }
