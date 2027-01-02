/* TrueCode Pilot overlay — whiteboard ink, streaming draw-while-explaining,
 * modes, stop/takeover, voice state and privacy shutters.
 *
 * First slice: this page is a deterministic preview. It does not capture the
 * screen, record the microphone, call an STT/TTS engine, or execute OS input.
 * The same ink protocol and structure are ready for a native capture/input
 * adapter later.
 */
(() => {
  'use strict';

  const $ = (sel, root = document) => root.querySelector(sel);
  const TAU = Math.PI * 2;
  const FONT = 'system-ui, -apple-system, "Segoe UI", Roboto, "Helvetica Neue", Arial, sans-serif';
  const POINT_RE_SOURCE = '\\[POINT:\\s*(-?\\d+(?:\\.\\d+)?)\\s*,\\s*(-?\\d+(?:\\.\\d+)?)\\s*:\\s*([^\\]]+?)\\s*(?::\\s*screen\\s*:?\\s*(\\d+))?\\s*\\]';

  const MODES = {
    guide: {
      symbol: '◎',
      word: 'Guide',
      hint: 'Zeigt und zeichnet nur',
      status: 'Modus Guide ◎ – zeigt und zeichnet nur, führt nichts aus.',
      color: '#22d3ee',
    },
    assist: {
      symbol: '◆',
      word: 'Assist',
      hint: 'Schlägt vor, fragt vorher',
      status: 'Modus Assist ◆ – schlägt vor und fragt vor jeder Änderung.',
      color: '#fbbf24',
    },
    drive: {
      symbol: '▶',
      word: 'Drive',
      hint: 'Handelt – Esc stoppt sofort',
      status: 'Modus Drive ▶ – handelt nach Freigabe; Esc, Stopp oder Eingabe bricht sofort ab.',
      color: '#fb7185',
    },
    'dry-run': {
      symbol: '▦',
      word: 'Dry-run',
      hint: 'Plant nur, führt nichts aus',
      status: 'Modus Dry-run ▦ – plant und zeigt die Schritte, führt nichts aus.',
      color: '#a78bfa',
    },
  };
  const MODE_ORDER = ['guide', 'assist', 'drive', 'dry-run'];

  const state = {
    initialised: false,
    mode: 'guide',
    paused: false,
    stopped: false,
    clickThrough: false,
    ttlSec: 10,
    listening: false,
    speaking: false,
    speakingUntil: 0,
    micShutter: false,
    screenShutter: false,
    clock: 0,
    lastFrame: 0,
    objects: [],
    captionEvents: [],
    activeCaption: null,
    runId: 0,
    cssW: 1280,
    cssH: 800,
    resizeDirty: true,
    autoStarted: false,
    pttPointerHandled: false,
    reducedMotion: false,
    isTauri: false,
  };

  const el = {};
  let ctx = null;
  let clickNotice = null;

  function detectEnvironment() {
    const mq = window.matchMedia ? window.matchMedia('(prefers-reduced-motion: reduce)') : null;
    state.reducedMotion = !!(mq && mq.matches);
    if (mq && typeof mq.addEventListener === 'function') {
      mq.addEventListener('change', (event) => { state.reducedMotion = event.matches; });
    }
    state.isTauri = !!(window.__TAURI__ || window.__TAURI_INTERNALS__);
  }

  async function tauriInvoke(cmd, args) {
    const core = window.__TAURI__ && window.__TAURI__.core;
    if (core && typeof core.invoke === 'function') return core.invoke(cmd, args);
    const internals = window.__TAURI_INTERNALS__;
    if (internals && typeof internals.invoke === 'function') return internals.invoke(cmd, args);
    throw new Error('Tauri runtime is not available');
  }

  /* ------------------------------------------------------------ chrome/state */

  function setStatus(text) {
    if (el.statusLine) el.statusLine.textContent = text;
  }

  function syncModeUI() {
    const mode = MODES[state.mode] || MODES.guide;
    if (el.layer) el.layer.dataset.mode = state.mode;
    if (el.modeRing) {
      el.modeRing.dataset.mode = state.mode;
      el.modeRing.style.setProperty('--mode-color', mode.color);
      el.modeRing.setAttribute('aria-label',
        'Modus ' + mode.word + ' (' + mode.symbol + '). ' + mode.hint + '. Klicken zum Wechseln.');
      el.modeRing.title = 'Modus: ' + mode.word + ' (' + mode.symbol + ') – ' + mode.hint + ' · M oder 1–4';
    }
    if (el.modeSymbol) el.modeSymbol.textContent = mode.symbol;
    if (el.modeWord) el.modeWord.textContent = mode.word;
    if (el.modeHint) el.modeHint.textContent = mode.hint;
  }

  function syncChrome() {
    const body = document.body;
    body.classList.toggle('is-listening', state.listening && !state.stopped);
    body.classList.toggle('is-speaking', state.speaking && !state.stopped);
    body.classList.toggle('is-paused', state.paused && !state.stopped);

    if (el.pttOrb) {
      el.pttOrb.setAttribute('aria-pressed', state.listening && !state.stopped ? 'true' : 'false');
      el.pttOrb.setAttribute('aria-label', state.listening
        ? 'Push-to-Talk aktiv (Demo). Klicken beendet das Zuhören.'
        : state.speaking
          ? 'Push-to-Talk. Klicken bricht die Erklärung ab und hört zu (Demo).'
          : 'Push-to-Talk starten (Demo).');
    }
    if (el.pttLabel) {
      el.pttLabel.textContent = state.stopped
        ? 'Push-to-Talk (neu starten)'
        : state.listening
          ? 'Hört zu … (Klick: stopp)'
          : state.speaking
            ? 'Sprich dazwischen'
            : 'Push-to-Talk';
    }
    if (el.btnPause) {
      el.btnPause.disabled = state.stopped;
      el.btnPause.setAttribute('aria-pressed', state.paused && !state.stopped ? 'true' : 'false');
    }
    if (el.pauseIcon) el.pauseIcon.textContent = state.paused ? '▶' : 'Ⅱ';
    if (el.pauseLabel) el.pauseLabel.textContent = state.paused ? 'Weiter' : 'Pause';

    const micLive = state.micShutter || state.listening || state.speaking;
    if (el.micShutter) {
      el.micShutter.setAttribute('aria-pressed', state.micShutter ? 'true' : 'false');
      el.micShutter.classList.toggle('is-live', micLive && !state.stopped);
    }
    if (el.micState) {
      el.micState.textContent = state.listening
        ? 'Sprache (Demo)'
        : state.speaking
          ? 'Ausgabe (Demo)'
          : state.micShutter
            ? 'An (Demo)'
            : 'Aus';
    }
    if (el.screenShutter) {
      el.screenShutter.setAttribute('aria-pressed', state.screenShutter ? 'true' : 'false');
      el.screenShutter.classList.toggle('is-live', state.screenShutter);
    }
    if (el.screenState) el.screenState.textContent = state.screenShutter ? 'An (Demo)' : 'Aus';

    if (el.btnClickThrough) {
      el.btnClickThrough.setAttribute('aria-pressed', state.clickThrough ? 'true' : 'false');
      el.btnClickThrough.title = state.clickThrough
        ? 'Durchklick aktiv – T oder Esc holt das Overlay zurück'
        : 'Durchklick aktivieren (T): Eingaben gehen an den Desktop';
    }
    if (el.clickThroughLabel) el.clickThroughLabel.textContent = state.clickThrough ? 'Durchklick an' : 'Durchklick';
    body.classList.toggle('click-through', state.clickThrough);
    updateClickThroughNotice();
  }

  function updateClickThroughNotice() {
    if (state.clickThrough) {
      if (!clickNotice) {
        clickNotice = document.createElement('div');
        clickNotice.className = 'clickthrough-notice';
        clickNotice.setAttribute('role', 'status');
        clickNotice.setAttribute('aria-live', 'polite');
        document.body.appendChild(clickNotice);
      }
      clickNotice.textContent = 'Durchklick aktiv – Eingaben gehen an den Desktop · T oder Esc holt das Overlay zurück';
    } else if (clickNotice) {
      clickNotice.remove();
      clickNotice = null;
    }
  }

  function setMode(mode) {
    if (!MODES[mode]) return false;
    state.mode = mode;
    syncModeUI();
    syncChrome();
    setStatus(MODES[mode].status);
    return true;
  }

  function cycleMode() {
    const next = MODE_ORDER[(MODE_ORDER.indexOf(state.mode) + 1) % MODE_ORDER.length];
    setMode(next);
  }

  function hideStop() {
    if (el.stopBanner) el.stopBanner.hidden = true;
  }

  function showStop(detail) {
    if (el.stopDetail) el.stopDetail.textContent = detail;
    if (el.stopBanner) el.stopBanner.hidden = false;
  }

  function setSubtitle(speaker, text) {
    if (!el.subtitle) return;
    if (!text) {
      el.subtitle.hidden = true;
      if (el.subtitleText) el.subtitleText.textContent = '';
      return;
    }
    if (el.subtitleSpeaker) el.subtitleSpeaker.textContent = speaker || 'Pilot';
    if (el.subtitleText) el.subtitleText.textContent = text;
    el.subtitle.hidden = false;
  }

  function clearCaptionState() {
    state.captionEvents = [];
    state.activeCaption = null;
    state.speaking = false;
    state.speakingUntil = 0;
    setSubtitle('', '');
  }

  function interruptExplanation() {
    // Barge-in/stop: future ink and speech are cancelled; ink already drawn stays.
    state.objects = state.objects.filter((obj) => obj.startAt <= state.clock);
    clearCaptionState();
    syncChrome();
  }

  /* ------------------------------------------------------------ coordinates */

  function viewport() {
    return { w: state.cssW || 1280, h: state.cssH || 800 };
  }

  function coordX(value) {
    const n = Number(value);
    if (!Number.isFinite(n)) return 0.5;
    return Math.abs(n) <= 1 ? n : n / viewport().w;
  }

  function coordY(value) {
    const n = Number(value);
    if (!Number.isFinite(n)) return 0.5;
    return Math.abs(n) <= 1 ? n : n / viewport().h;
  }

  function fracW(value) {
    const n = Number(value);
    if (!Number.isFinite(n)) return 0;
    return Math.abs(n) <= 1 ? n : n / viewport().w;
  }

  function fracH(value) {
    const n = Number(value);
    if (!Number.isFinite(n)) return 0;
    return Math.abs(n) <= 1 ? n : n / viewport().h;
  }

  function radiusFrac(value) {
    const n = Number(value);
    if (!Number.isFinite(n)) return 0.04;
    const minDim = Math.min(viewport().w, viewport().h) || 800;
    return Math.abs(n) <= 1 ? n : n / minDim;
  }

  function pxX(fx) { return fx * viewport().w; }
  function pxY(fy) { return fy * viewport().h; }
  function unit() { return Math.min(viewport().w, viewport().h) / 800; }

  /* ------------------------------------------------------------ ink model */

  const KIND_ALIAS = {
    box: 'rect',
    rectangle: 'rect',
    ellipse: 'circle',
    path: 'freehand',
    pen: 'freehand',
    label: 'text',
    marker: 'point',
  };

  const DEFAULT_DURATION = { line: 460, arrow: 520, circle: 540, rect: 520, freehand: 680, text: 360, point: 360 };

  function defaultFontPx() {
    const { w, h } = viewport();
    return Math.round(Math.min(30, Math.max(15, Math.min(w, h) * 0.026)));
  }

  function normalizeInkSpec(spec, delay, runId) {
    if (!spec || typeof spec !== 'object') return null;
    const rawKind = String(spec.kind || spec.type || '').toLowerCase();
    const kind = KIND_ALIAS[rawKind] || rawKind;
    if (!DEFAULT_DURATION[kind]) return null;

    const ttlRaw = Number(spec.ttl);
    const ttl = Number.isFinite(ttlRaw) && ttlRaw >= 0 ? ttlRaw : state.ttlSec * 1000;
    const durRaw = Number(spec.duration);
    const duration = state.reducedMotion ? 1 : Math.max(1, Number.isFinite(durRaw) ? durRaw : DEFAULT_DURATION[kind]);
    const color = typeof spec.color === 'string' && spec.color ? spec.color : MODES[state.mode].color;
    const base = {
      kind,
      color,
      label: spec.label != null ? String(spec.label) : '',
      screen: spec.screen != null ? Math.trunc(Number(spec.screen)) : null,
      startAt: state.clock + Math.max(0, delay || 0),
      duration,
      ttl,
      runId,
    };

    if (kind === 'line' || kind === 'arrow') {
      let from = spec.from;
      let to = spec.to;
      if (!Array.isArray(from) || from.length < 2) {
        if (Number.isFinite(Number(spec.x1)) && Number.isFinite(Number(spec.y1))) {
          from = [spec.x1, spec.y1];
          to = [spec.x2, spec.y2];
        } else if (Array.isArray(spec.points) && spec.points.length >= 2) {
          from = spec.points[0];
          to = spec.points[1];
        }
      }
      if (!Array.isArray(from) || !Array.isArray(to) || from.length < 2 || to.length < 2) return null;
      return {
        ...base,
        from: [coordX(from[0]), coordY(from[1])],
        to: [coordX(to[0]), coordY(to[1])],
      };
    }

    if (kind === 'circle') {
      const cx = spec.cx != null ? spec.cx : spec.x;
      const cy = spec.cy != null ? spec.cy : spec.y;
      if (!Number.isFinite(Number(cx)) || !Number.isFinite(Number(cy))) return null;
      let radius = spec.r != null ? spec.r : spec.radius;
      if (radius == null && spec.w != null) radius = Number(spec.w) / 2;
      return {
        ...base,
        x: coordX(cx),
        y: coordY(cy),
        r: radiusFrac(radius == null ? 0.06 : radius),
      };
    }

    if (kind === 'rect') {
      const x = Number(spec.x);
      const y = Number(spec.y);
      let w = Number(spec.w != null ? spec.w : spec.width);
      let h = Number(spec.h != null ? spec.h : spec.height);
      if (!Number.isFinite(x) || !Number.isFinite(y) || !Number.isFinite(w) || !Number.isFinite(h)) return null;
      if (w < 0) { w = -w; }
      if (h < 0) { h = -h; }
      return {
        ...base,
        x: coordX(x),
        y: coordY(y),
        w: Math.abs(fracW(w)),
        h: Math.abs(fracH(h)),
      };
    }

    if (kind === 'freehand') {
      const source = Array.isArray(spec.points) ? spec.points : [];
      const pts = [];
      for (const item of source) {
        if (Array.isArray(item) && item.length >= 2) {
          pts.push([coordX(item[0]), coordY(item[1])]);
        } else if (item && typeof item === 'object' && item.x != null && item.y != null) {
          pts.push([coordX(item.x), coordY(item.y)]);
        }
      }
      if (pts.length < 2) return null;
      return { ...base, points: pts };
    }

    if (kind === 'text') {
      const x = Number(spec.x);
      const y = Number(spec.y);
      const text = String(spec.text != null ? spec.text : base.label);
      if (!Number.isFinite(x) || !Number.isFinite(y) || !text.trim()) return null;
      const fontRaw = Number(spec.fontPx != null ? spec.fontPx : spec.font);
      const fontPx = Number.isFinite(fontRaw) ? Math.min(64, Math.max(12, fontRaw)) : defaultFontPx();
      return {
        ...base,
        x: coordX(x),
        y: coordY(y),
        text,
        fontPx,
        align: spec.align === 'left' ? 'left' : 'center',
      };
    }

    if (kind === 'point') {
      const x = Number(spec.x);
      const y = Number(spec.y);
      if (!Number.isFinite(x) || !Number.isFinite(y)) return null;
      return {
        ...base,
        x: coordX(x),
        y: coordY(y),
        label: base.label || 'Punkt',
      };
    }

    return null;
  }

  function addInk(spec, delay = 0, runId = state.runId) {
    if (runId !== state.runId) return null;
    const obj = normalizeInkSpec(spec, delay, runId);
    if (!obj) return null;
    state.objects.push(obj);
    return obj;
  }

  /* ------------------------------------------------------------ script parser */

  function tokenizeLine(line) {
    const tokens = [];
    const re = /"((?:\\.|[^"\\])*)"|'((?:\\.|[^'\\])*)'|(\S+)/g;
    let m;
    while ((m = re.exec(line)) !== null) {
      if (m[1] !== undefined) tokens.push(m[1].replace(/\\"/g, '"').replace(/\\\\/g, '\\'));
      else if (m[2] !== undefined) tokens.push(m[2].replace(/\\'/g, "'").replace(/\\\\/g, '\\'));
      else tokens.push(m[3]);
    }
    return tokens;
  }

  function parsePointTags(text) {
    const out = [];
    if (typeof text !== 'string' || !text) return out;
    const re = new RegExp(POINT_RE_SOURCE, 'gi');
    let m;
    while ((m = re.exec(text)) !== null) {
      const label = String(m[3] || '').trim();
      const screen = m[4] ? Number(m[4]) : null;
      out.push({
        kind: 'point',
        x: Number(m[1]),
        y: Number(m[2]),
        label: label || 'Punkt',
        ...(Number.isFinite(screen) ? { screen } : {}),
      });
    }
    return out;
  }

  function parseOneLine(line) {
    const tokens = tokenizeLine(line);
    if (!tokens.length) return [];
    const cmd = tokens[0].toLowerCase();
    const num = (index, fallback = 0) => {
      const n = Number(tokens[index]);
      return Number.isFinite(n) ? n : fallback;
    };
    const restLabel = (from) => tokens.slice(from).join(' ').trim();

    if (cmd === 'wait' || cmd === 'delay') {
      return [{ kind: 'wait', ms: Math.max(0, num(1, 0)) }];
    }
    if (cmd === 'line' || cmd === 'arrow') {
      if (tokens.length < 5) return [];
      const label = restLabel(5);
      return [{ kind: cmd, x1: num(1), y1: num(2), x2: num(3), y2: num(4), ...(label ? { label } : {}) }];
    }
    if (cmd === 'circle') {
      if (tokens.length < 4) return [];
      const label = restLabel(4);
      return [{ kind: 'circle', x: num(1), y: num(2), r: num(3), ...(label ? { label } : {}) }];
    }
    if (cmd === 'rect' || cmd === 'box') {
      if (tokens.length < 5) return [];
      const label = restLabel(5);
      return [{ kind: 'rect', x: num(1), y: num(2), w: num(3), h: num(4), ...(label ? { label } : {}) }];
    }
    if (cmd === 'text') {
      if (tokens.length < 4) return [];
      return [{ kind: 'text', x: num(1), y: num(2), text: restLabel(3) }];
    }
    if (cmd === 'freehand' || cmd === 'pen') {
      const points = [];
      for (let i = 1; i + 1 < tokens.length; i += 2) {
        const x = Number(tokens[i]);
        const y = Number(tokens[i + 1]);
        if (!Number.isFinite(x) || !Number.isFinite(y)) break;
        points.push([x, y]);
      }
      return points.length >= 2 ? [{ kind: 'freehand', points }] : [];
    }
    if (cmd === 'point') {
      if (tokens.length < 3) return [];
      const label = restLabel(3);
      return [{ kind: 'point', x: num(1), y: num(2), label: label || 'Punkt' }];
    }
    return [];
  }

  function parseScript(input) {
    if (input == null) return [];
    if (Array.isArray(input)) {
      const out = [];
      for (const item of input) out.push(...parseScript(item));
      return out;
    }
    if (typeof input === 'object') {
      if (Array.isArray(input.actions)) return parseScript(input.actions);
      if (input.type || input.kind) return [{ ...input }];
      return [];
    }
    if (typeof input !== 'string') return [];
    const text = input.trim();
    if (!text) return [];

    if (text.startsWith('[') || text.startsWith('{')) {
      try {
        const parsed = JSON.parse(text);
        const actions = parseScript(parsed);
        if (actions.length) return actions;
      } catch (_) { /* fall through to line script */ }
    }

    const out = [];
    const pointTags = parsePointTags(text);
    const stripped = text.replace(new RegExp(POINT_RE_SOURCE, 'gi'), '\n');
    const lines = stripped.split(/\r?\n/);
    for (const point of pointTags) out.push(point);

    for (const rawLine of lines) {
      const line = rawLine.trim();
      if (!line || line.startsWith('#')) continue;
      if (line.startsWith('{') || line.startsWith('[')) {
        try {
          const parsed = JSON.parse(line);
          out.push(...parseScript(parsed));
          continue;
        } catch (_) { /* not JSON; try line grammar */ }
      }
      out.push(...parseOneLine(line));
    }
    return out;
  }

  /* ------------------------------------------------------------ runs/controls */

  function resetRun() {
    state.runId += 1;
    state.objects = [];
    state.captionEvents = [];
    state.activeCaption = null;
    state.speaking = false;
    state.speakingUntil = 0;
    state.listening = false;
    state.paused = false;
    state.stopped = false;
    state.pttPointerHandled = false;
    setSubtitle('', '');
    hideStop();
    syncChrome();
  }

  function scheduleCaptions(base, captions) {
    const events = captions.map((c) => ({
      at: base + Math.max(0, Number(c.delay) || 0),
      text: String(c.text || ''),
      speaker: c.speaker || 'Pilot',
      duration: Math.max(400, Number(c.duration) || 2000),
      fired: false,
    })).sort((a, b) => a.at - b.at);
    state.captionEvents.push(...events);
    state.captionEvents.sort((a, b) => a.at - b.at);
  }

  function runSample() {
    resetRun();
    const base = state.clock;
    const modeColor = MODES[state.mode].color;
    const add = (spec, delay) => addInk({ ttl: state.ttlSec * 1000, ...spec }, delay);

    add({ kind: 'text', x: 0.5, y: 0.14, text: 'TCP-Handshake', fontPx: 30, color: '#f8fafc', duration: 420 }, 0);
    add({ kind: 'rect', x: 0.10, y: 0.24, w: 0.24, h: 0.17, label: 'Client', color: modeColor, duration: 520 }, 350);
    add({ kind: 'rect', x: 0.66, y: 0.24, w: 0.24, h: 0.17, label: 'Server', color: modeColor, duration: 520 }, 650);
    add({ kind: 'arrow', from: [0.34, 0.29], to: [0.66, 0.29], label: '1  SYN', color: modeColor, duration: 560 }, 1100);
    add({ kind: 'arrow', from: [0.66, 0.34], to: [0.34, 0.34], label: '2  SYN-ACK', color: '#fbbf24', duration: 560 }, 3200);
    add({ kind: 'arrow', from: [0.34, 0.39], to: [0.66, 0.39], label: '3  ACK', color: '#34d399', duration: 560 }, 5300);
    add({ kind: 'point', x: 0.50, y: 0.50, label: 'Verbindung steht', screen: 1, color: '#34d399', duration: 420 }, 7300);
    add({ kind: 'text', x: 0.5, y: 0.63, text: 'SYN  →  SYN-ACK  →  ACK', fontPx: 24, color: '#f8fafc', duration: 420 }, 8000);
    add({ kind: 'freehand', points: [[0.37, 0.69], [0.50, 0.72], [0.63, 0.69]], color: modeColor, duration: 520 }, 8600);

    scheduleCaptions(base, [
      { delay: 1100, duration: 1900, text: 'Client sendet SYN – Sequenznummer x.' },
      { delay: 3200, duration: 1900, text: 'Server antwortet mit SYN-ACK – x+1, y.' },
      { delay: 5300, duration: 1900, text: 'Client bestätigt ACK – die Verbindung steht.' },
      { delay: 7300, duration: 2400, text: 'Drei Nachrichten, ein Ziel: Der Kanal ist aufgebaut.' },
    ]);

    setStatus('Demo: TCP-Handshake – Ink erscheint synchron zur Erklärung. Esc stoppt sofort.');
  }

  function runScript(input) {
    const actions = parseScript(input);
    if (!actions.length) {
      setStatus('Kein gültiger Ink-Befehl erkannt.');
      return 0;
    }
    resetRun();
    let at = 0;
    let count = 0;
    for (const action of actions) {
      const rawKind = String(action.kind || action.type || '').toLowerCase();
      if (rawKind === 'wait' || rawKind === 'delay') {
        const ms = Number(action.ms != null ? action.ms : action.delay);
        at += Number.isFinite(ms) ? Math.max(0, ms) : 0;
        continue;
      }
      const pause = Number(action.delay != null ? action.delay : action.after);
      if (Number.isFinite(pause)) at += Math.max(0, pause);
      const spec = { ...action };
      if (spec.ttl == null) spec.ttl = state.ttlSec * 1000;
      if (addInk(spec, at)) count += 1;
    }
    setStatus(count
      ? 'Skript geladen: ' + count + ' Ink-Element(e). Esc stoppt, Space pausiert.'
      : 'Skript enthielt keine darstellbaren Ink-Elemente.');
    return count;
  }

  function runPointTag(text) {
    const tags = parsePointTags(text);
    let count = 0;
    for (const tag of tags) {
      if (addInk({ ...tag, ttl: state.ttlSec * 1000 }, 0)) count += 1;
    }
    if (count) setStatus(count + ' POINT-Marker gesetzt (an echte Bildschirmkoordinaten geheftet).');
    return count;
  }

  function togglePause() {
    if (state.stopped) {
      setStatus('Gestoppt – R oder Replay startet neu, H leert das Whiteboard.');
      return;
    }
    state.paused = !state.paused;
    syncChrome();
    setStatus(state.paused
      ? 'Pausiert Ⅱ – Space setzt fort, Esc stoppt sofort.'
      : 'Fortgesetzt ▶ – Ink und Erklärung laufen weiter.');
  }

  function clearInk() {
    state.runId += 1;
    state.objects = [];
    state.captionEvents = [];
    state.activeCaption = null;
    state.speaking = false;
    state.speakingUntil = 0;
    state.listening = false;
    state.stopped = false;
    state.paused = false;
    state.pttPointerHandled = false;
    setSubtitle('', '');
    hideStop();
    syncChrome();
    setStatus('Whiteboard geleert. R startet die Demo, T schaltet Durchklick.');
  }

  function stopNow() {
    interruptExplanation();
    state.listening = false;
    state.stopped = true;
    state.paused = false;
    showStop('Esc gedrückt – Aktion sofort abgebrochen. Keine Eingabe, kein Klick, keine Sprache.');
    setStatus('■ GESTOPPT – keine weitere Aktion. R/Replay startet neu, H leert das Whiteboard.');
    syncChrome();
    if (state.clickThrough) {
      state.clickThrough = false;
      syncChrome();
      if (state.isTauri) void tauriInvoke('pilot_set_click_through', { ignore: false }).catch(() => {});
    }
  }

  function beginListening() {
    interruptExplanation();
    state.listening = true;
    state.stopped = false;
    state.paused = false;
    hideStop();
    setStatus('Hört zu (Demo) – Klick auf den Orb beendet. Keine echte Mikrofonaufnahme.');
    syncChrome();
  }

  function stopListening() {
    if (!state.listening) return;
    state.listening = false;
    setStatus('Zuhören beendet (Demo). Esc stoppt sofort, T schaltet Durchklick.');
    syncChrome();
  }

  function onPttClick() {
    if (state.listening && !state.speaking && !state.stopped) {
      stopListening();
      return;
    }
    beginListening();
  }

  async function toggleClickThrough(force, quiet) {
    const next = typeof force === 'boolean' ? force : !state.clickThrough;
    if (next === state.clickThrough) return;
    state.clickThrough = next;
    syncChrome();
    if (!quiet) {
      setStatus(next
        ? 'Durchklick aktiv ◌ – Eingaben gehen an den Desktop. T oder Esc holt das Overlay zurück.'
        : 'Durchklick aus – Overlay nimmt Bedienung an.');
    }
    if (state.isTauri) {
      try {
        await tauriInvoke('pilot_set_click_through', { ignore: next });
      } catch (err) {
        setStatus('Durchklick konnte nicht umgeschaltet werden: ' + String(err && err.message ? err.message : err));
      }
    }
  }

  async function closeOverlay() {
    if (!state.isTauri) {
      setStatus('Schließen ist im Desktop-Fenster verfügbar; diese Seite ist die Browser-Vorschau.');
      return;
    }
    try {
      await tauriInvoke('pilot_close_overlay');
    } catch (err) {
      setStatus('Overlay konnte nicht geschlossen werden: ' + String(err && err.message ? err.message : err));
    }
  }

  /* ------------------------------------------------------------ canvas */

  function resizeCanvas() {
    const w = Math.max(1, window.innerWidth || 1280);
    const h = Math.max(1, window.innerHeight || 800);
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    state.cssW = w;
    state.cssH = h;
    if (!el.canvas) return;
    if (el.canvas.width !== Math.round(w * dpr) || el.canvas.height !== Math.round(h * dpr)) {
      el.canvas.width = Math.round(w * dpr);
      el.canvas.height = Math.round(h * dpr);
    }
    el.canvas.style.width = w + 'px';
    el.canvas.style.height = h + 'px';
    if (ctx) ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    state.resizeDirty = false;
  }

  function easeOutCubic(t) {
    return 1 - Math.pow(1 - Math.min(1, Math.max(0, t)), 3);
  }

  function roundedRectPath(context, x, y, w, h, r) {
    const rr = Math.max(0, Math.min(r, w / 2, h / 2));
    context.beginPath();
    context.moveTo(x + rr, y);
    context.arcTo(x + w, y, x + w, y + h, rr);
    context.arcTo(x + w, y + h, x, y + h, rr);
    context.arcTo(x, y + h, x, y, rr);
    context.arcTo(x, y, x + w, y, rr);
    context.closePath();
  }

  function wrapCanvasLines(context, text, maxWidth) {
    const out = [];
    for (const paragraph of String(text).split('\n')) {
      const words = paragraph.split(/\s+/).filter(Boolean);
      if (!words.length) { out.push(''); continue; }
      let line = '';
      for (const word of words) {
        const test = line ? line + ' ' + word : word;
        if (context.measureText(test).width > maxWidth && line) {
          out.push(line);
          line = word;
        } else {
          line = test;
        }
      }
      out.push(line);
    }
    return out;
  }

  function strokeWithHalo(context, color, width, buildPath) {
    context.save();
    context.lineCap = 'round';
    context.lineJoin = 'round';
    context.beginPath();
    buildPath(context);
    context.strokeStyle = 'rgba(3, 7, 14, 0.78)';
    context.lineWidth = width + 4;
    context.stroke();
    context.beginPath();
    buildPath(context);
    context.strokeStyle = color;
    context.lineWidth = width;
    context.stroke();
    context.restore();
  }

  function drawLabelPill(context, text, anchorX, anchorY, color, alpha, fontPx, align) {
    const fs = Math.max(12, fontPx || 16);
    context.save();
    context.globalAlpha *= Math.max(0, Math.min(1, alpha));
    context.font = '600 ' + fs + 'px ' + FONT;
    const maxTextWidth = Math.min(viewport().w * 0.56, 520);
    const lines = wrapCanvasLines(context, text, maxTextWidth);
    const lineHeight = fs * 1.28;
    const padX = 12;
    const padY = 7;
    let textWidth = 0;
    for (const line of lines) textWidth = Math.max(textWidth, context.measureText(line).width);
    const w = textWidth + padX * 2;
    const h = Math.max(fs, lines.length * lineHeight) + padY * 2;
    let x = align === 'left' ? anchorX : anchorX - w / 2;
    let y = anchorY - h / 2;
    x = Math.min(Math.max(10, x), Math.max(10, viewport().w - w - 10));
    y = Math.min(Math.max(10, y), Math.max(10, viewport().h - h - 10));

    context.shadowColor = 'rgba(0, 0, 0, 0.45)';
    context.shadowBlur = 12;
    roundedRectPath(context, x, y, w, h, Math.min(12, h / 2));
    context.fillStyle = 'rgba(5, 10, 18, 0.88)';
    context.fill();
    context.shadowBlur = 0;
    context.strokeStyle = color;
    context.lineWidth = 1.5;
    context.stroke();

    context.fillStyle = '#f8fafc';
    context.textAlign = 'center';
    context.textBaseline = 'middle';
    lines.forEach((line, index) => {
      context.fillText(line, x + w / 2, y + padY + lineHeight * (index + 0.5));
    });
    context.restore();
  }

  function drawTextObject(context, obj, p, alpha) {
    const fs = Math.max(12, Math.min(64, obj.fontPx || defaultFontPx()));
    const cx = pxX(obj.x);
    const cy = pxY(obj.y);
    const reveal = Math.max(0, Math.min(1, p));
    context.save();
    context.font = '700 ' + fs + 'px ' + FONT;
    const maxTextWidth = Math.min(viewport().w * 0.78, 760);
    const lines = wrapCanvasLines(context, obj.text, maxTextWidth);
    const lineHeight = fs * 1.3;
    const padX = 16;
    const padY = 10;
    let textWidth = 0;
    for (const line of lines) textWidth = Math.max(textWidth, context.measureText(line).width);
    const w = textWidth + padX * 2;
    const h = lines.length * lineHeight + padY * 2;
    let x = obj.align === 'left' ? cx : cx - w / 2;
    let y = cy - h / 2;
    x = Math.min(Math.max(10, x), Math.max(10, viewport().w - w - 10));
    y = Math.min(Math.max(10, y), Math.max(10, viewport().h - h - 10));

    context.globalAlpha *= alpha * Math.min(1, reveal * 1.4);
    context.translate(0, (1 - easeOutCubic(reveal)) * 8);
    context.shadowColor = 'rgba(0, 0, 0, 0.5)';
    context.shadowBlur = 16;
    roundedRectPath(context, x, y, w, h, Math.min(16, h / 2));
    context.fillStyle = 'rgba(5, 10, 18, 0.84)';
    context.fill();
    context.shadowBlur = 0;
    context.strokeStyle = obj.color;
    context.lineWidth = 1.5;
    context.stroke();

    context.fillStyle = '#f8fafc';
    context.textAlign = 'center';
    context.textBaseline = 'middle';
    lines.forEach((line, index) => {
      context.fillText(line, x + w / 2, y + padY + lineHeight * (index + 0.5));
    });
    context.restore();
  }

  function drawObject(context, obj, p, alpha) {
    const color = obj.color || MODES[state.mode].color;
    const u = Math.max(0.75, Math.min(2, unit()));
    const lineWidth = Math.max(2, 3 * u);
    const q = easeOutCubic(p);

    if (obj.kind === 'line' || obj.kind === 'arrow') {
      const ax = pxX(obj.from[0]);
      const ay = pxY(obj.from[1]);
      const bx = pxX(obj.to[0]);
      const by = pxY(obj.to[1]);
      const ex = ax + (bx - ax) * q;
      const ey = ay + (by - ay) * q;
      context.save();
      context.globalAlpha *= alpha;
      strokeWithHalo(context, color, lineWidth, (c) => {
        c.moveTo(ax, ay);
        c.lineTo(ex, ey);
      });
      if (obj.kind === 'arrow' && q > 0.68) {
        const angle = Math.atan2(by - ay, bx - ax);
        const head = Math.max(10, 14 * u);
        const spread = Math.PI / 7;
        const hx1 = ex - head * Math.cos(angle - spread);
        const hy1 = ey - head * Math.sin(angle - spread);
        const hx2 = ex - head * Math.cos(angle + spread);
        const hy2 = ey - head * Math.sin(angle + spread);
        strokeWithHalo(context, color, lineWidth, (c) => {
          c.moveTo(hx1, hy1);
          c.lineTo(ex, ey);
          c.lineTo(hx2, hy2);
        });
      }
      context.restore();
      if (obj.label && q > 0.5) {
        const mx = ax + (bx - ax) * 0.5;
        const my = ay + (by - ay) * 0.5 - 20 * u;
        drawLabelPill(context, obj.label, mx, my, color, alpha * Math.min(1, (q - 0.5) * 3), Math.round(15 * Math.max(0.9, Math.min(1.4, u))));
      }
      return;
    }

    if (obj.kind === 'rect') {
      const x = pxX(obj.x);
      const y = pxY(obj.y);
      const w = Math.max(1, obj.w * viewport().w);
      const h = Math.max(1, obj.h * viewport().h);
      const perimeter = 2 * (w + h);
      let remaining = perimeter * q;
      const corners = [[x, y], [x + w, y], [x + w, y + h], [x, y + h], [x, y]];
      context.save();
      context.globalAlpha *= alpha;
      strokeWithHalo(context, color, lineWidth, (c) => {
        c.moveTo(corners[0][0], corners[0][1]);
        for (let i = 1; i < corners.length && remaining > 0; i += 1) {
          const [x1, y1] = corners[i - 1];
          const [x2, y2] = corners[i];
          const segLen = Math.hypot(x2 - x1, y2 - y1);
          if (remaining >= segLen) {
            c.lineTo(x2, y2);
            remaining -= segLen;
          } else {
            const t = segLen > 0 ? remaining / segLen : 0;
            c.lineTo(x1 + (x2 - x1) * t, y1 + (y2 - y1) * t);
            remaining = 0;
          }
        }
      });
      context.restore();
      if (obj.label && q > 0.45) {
        drawLabelPill(context, obj.label, x + w / 2, y + h / 2, color,
          alpha * Math.min(1, (q - 0.45) * 3), Math.round(17 * Math.max(0.9, Math.min(1.4, u))));
      }
      return;
    }

    if (obj.kind === 'circle') {
      const cx = pxX(obj.x);
      const cy = pxY(obj.y);
      const r = Math.max(4, obj.r * Math.min(viewport().w, viewport().h));
      context.save();
      context.globalAlpha *= alpha;
      strokeWithHalo(context, color, lineWidth, (c) => {
        c.arc(cx, cy, r, -Math.PI / 2, -Math.PI / 2 + TAU * q);
      });
      context.restore();
      if (obj.label && q > 0.5) {
        drawLabelPill(context, obj.label, cx, cy, color, alpha * Math.min(1, (q - 0.5) * 3), 16);
      }
      return;
    }

    if (obj.kind === 'freehand') {
      const pts = obj.points.map(([fx, fy]) => [pxX(fx), pxY(fy)]);
      const lengths = [];
      let total = 0;
      for (let i = 1; i < pts.length; i += 1) {
        const seg = Math.hypot(pts[i][0] - pts[i - 1][0], pts[i][1] - pts[i - 1][1]);
        lengths.push(seg);
        total += seg;
      }
      let remaining = total * q;
      context.save();
      context.globalAlpha *= alpha;
      strokeWithHalo(context, color, lineWidth, (c) => {
        c.moveTo(pts[0][0], pts[0][1]);
        for (let i = 1; i < pts.length && remaining > 0; i += 1) {
          const seg = lengths[i - 1];
          if (remaining >= seg) {
            c.lineTo(pts[i][0], pts[i][1]);
            remaining -= seg;
          } else {
            const t = seg > 0 ? remaining / seg : 0;
            c.lineTo(pts[i - 1][0] + (pts[i][0] - pts[i - 1][0]) * t,
              pts[i - 1][1] + (pts[i][1] - pts[i - 1][1]) * t);
            remaining = 0;
          }
        }
        if (pts.length === 2) c.lineTo(pts[1][0], pts[1][1]);
      });
      context.restore();
      return;
    }

    if (obj.kind === 'text') {
      drawTextObject(context, obj, p, alpha);
      return;
    }

    if (obj.kind === 'point') {
      const cx = pxX(obj.x);
      const cy = pxY(obj.y);
      const pulse = state.reducedMotion ? 0 : (Math.sin(state.clock / 240) + 1) / 2;
      const r = (18 + pulse * 7) * Math.max(0.8, u);
      context.save();
      context.globalAlpha *= alpha * Math.min(1, q * 1.6);
      context.lineCap = 'round';
      context.beginPath();
      context.arc(cx, cy, r + 8, 0, TAU);
      context.strokeStyle = 'rgba(3, 7, 14, 0.58)';
      context.lineWidth = 7;
      context.stroke();
      context.beginPath();
      context.arc(cx, cy, r * q, 0, TAU);
      context.strokeStyle = color;
      context.lineWidth = 3;
      context.stroke();

      const tick = 12 * Math.max(0.8, u);
      const offsets = [[-tick, 0, tick, 0], [0, -tick, 0, tick]];
      context.beginPath();
      for (const [dx1, dy1, dx2, dy2] of offsets) {
        context.moveTo(cx - dx1, cy - dy1);
        context.lineTo(cx + dx2, cy + dy2);
      }
      context.strokeStyle = 'rgba(3, 7, 14, 0.72)';
      context.lineWidth = 5;
      context.stroke();
      context.strokeStyle = color;
      context.lineWidth = 2;
      context.stroke();

      context.beginPath();
      context.arc(cx, cy, 4.5 * Math.max(0.9, u), 0, TAU);
      context.fillStyle = '#ffffff';
      context.fill();
      context.strokeStyle = color;
      context.lineWidth = 2;
      context.stroke();
      context.restore();

      const label = obj.label + (obj.screen ? ' · Screen ' + obj.screen : '');
      const fs = Math.round(16 * Math.max(0.9, Math.min(1.35, u)));
      const labelY = cy - r - 26 * Math.max(0.8, u);
      drawLabelPill(context, label, cx, labelY, color, alpha * Math.min(1, q * 1.8), fs);
    }
  }

  function processCaptionEvents() {
    let changed = false;
    for (let i = 0; i < state.captionEvents.length; i += 1) {
      const event = state.captionEvents[i];
      if (!event.fired && state.clock >= event.at) {
        event.fired = true;
        state.activeCaption = event;
        state.speaking = true;
        state.speakingUntil = event.at + event.duration;
        setSubtitle(event.speaker, event.text);
        changed = true;
        break;
      }
    }
    // Drop fired events after the active one.
    while (state.captionEvents.length && state.captionEvents[0].fired) state.captionEvents.shift();

    if (state.speaking && state.clock >= state.speakingUntil) {
      state.speaking = false;
      state.activeCaption = null;
      setSubtitle('', '');
      changed = true;
    }
    if (changed) syncChrome();
  }

  function drawFrame() {
    if (!ctx) return;
    if (state.resizeDirty) resizeCanvas();
    const { w, h } = viewport();
    ctx.clearRect(0, 0, w, h);
    if (state.stopped || state.paused) {
      // Still repaint already drawn ink, with the clock frozen.
    }

    const alive = [];
    for (const obj of state.objects) {
      const age = state.clock - obj.startAt;
      if (age < 0) {
        alive.push(obj);
        continue;
      }
      const duration = Math.max(1, obj.duration);
      const p = Math.min(1, age / duration);
      const fadeStart = duration + Math.max(0, obj.ttl);
      let alpha = 1;
      if (state.clock > fadeStart) {
        const fadeDuration = state.reducedMotion ? 0 : 700;
        if (fadeDuration === 0 || state.clock > fadeStart + fadeDuration) continue;
        alpha = 1 - (state.clock - fadeStart) / fadeDuration;
      }
      if (alpha <= 0.01) continue;
      drawObject(ctx, obj, p, alpha);
      alive.push(obj);
    }
    state.objects = alive;
  }

  function tick(ts) {
    if (!state.lastFrame) state.lastFrame = ts;
    const dt = Math.min(120, Math.max(0, ts - state.lastFrame));
    state.lastFrame = ts;
    if (!state.paused && !state.stopped) state.clock += dt;
    processCaptionEvents();
    drawFrame();
    requestAnimationFrame(tick);
  }

  /* ------------------------------------------------------------ events */

  function bindEvents() {
    if (el.canvas) {
      el.canvas.addEventListener('pointerdown', () => {
        // Ink never intercepts input; this also gives a harmless no-op target in preview.
      });
    }

    if (el.modeRing) {
      el.modeRing.addEventListener('click', cycleMode);
    }

    const actions = {
      sample: runSample,
      replay: runSample,
      pause: togglePause,
      clear: clearInk,
      clickthrough: () => { void toggleClickThrough(); },
      close: () => { void closeOverlay(); },
    };
    document.addEventListener('click', (event) => {
      const target = event.target && event.target.closest ? event.target.closest('[data-action]') : null;
      if (!target) return;
      const action = target.getAttribute('data-action');
      if (action && actions[action]) {
        event.preventDefault();
        actions[action]();
      }
    });

    if (el.pttOrb) {
      el.pttOrb.addEventListener('pointerdown', (event) => {
        if (event.button !== 0) return;
        state.pttPointerHandled = true;
        if (state.listening && !state.speaking && !state.stopped) stopListening();
        else onPttClick();
      });
      el.pttOrb.addEventListener('pointercancel', () => { state.pttPointerHandled = false; });
      el.pttOrb.addEventListener('click', () => {
        if (state.pttPointerHandled) {
          state.pttPointerHandled = false;
          return;
        }
        onPttClick();
      });
    }

    if (el.micShutter) {
      el.micShutter.addEventListener('click', () => {
        state.micShutter = !state.micShutter;
        syncChrome();
        setStatus(state.micShutter
          ? 'Mikrofon-Schalter geöffnet (nur Demo-Anzeige – keine echte Aufnahme).'
          : 'Mikrofon-Schalter geschlossen (Demo).');
      });
    }
    if (el.screenShutter) {
      el.screenShutter.addEventListener('click', () => {
        state.screenShutter = !state.screenShutter;
        syncChrome();
        setStatus(state.screenShutter
          ? 'Bildschirm-Schalter geöffnet (nur Demo-Anzeige – keine echte Aufnahme).'
          : 'Bildschirm-Schalter geschlossen (Demo).');
      });
    }

    if (el.ttlRange) {
      el.ttlRange.addEventListener('input', () => {
        const value = Math.min(20, Math.max(5, Number(el.ttlRange.value) || 10));
        state.ttlSec = value;
        if (el.ttlValue) el.ttlValue.textContent = value + ' s';
        setStatus('Neue Annotationen blenden nach ' + value + ' s aus.');
      });
    }

    document.addEventListener('keydown', (event) => {
      if (event.key === 'Escape') {
        event.preventDefault();
        stopNow();
        return;
      }
      const target = event.target;
      if (target && target.closest && target.closest('input, textarea, select, [contenteditable="true"]')) return;
      if (target && target.closest && target.closest('button') && (event.key === ' ' || event.key === 'Enter')) {
        return; // native button activation
      }
      if (event.ctrlKey || event.metaKey || event.altKey) return;
      switch (event.key) {
        case ' ':
          event.preventDefault();
          togglePause();
          break;
        case 'h': case 'H':
          event.preventDefault();
          clearInk();
          break;
        case 't': case 'T':
          event.preventDefault();
          void toggleClickThrough();
          break;
        case 'r': case 'R':
          event.preventDefault();
          runSample();
          break;
        case 'm': case 'M':
          event.preventDefault();
          cycleMode();
          break;
        case 'b': case 'B':
          event.preventDefault();
          onPttClick();
          break;
        case '1': setMode('guide'); break;
        case '2': setMode('assist'); break;
        case '3': setMode('drive'); break;
        case '4': setMode('dry-run'); break;
        default: break;
      }
    });

    window.addEventListener('resize', () => { state.resizeDirty = true; });
  }

  /* ------------------------------------------------------------ public API */

  function exposeApi() {
    window.TrueCodePilotOverlay = {
      version: '0.7.0-preview',
      modes: () => MODE_ORDER.map((id) => ({ id, ...MODES[id] })),
      getState: () => ({
        mode: state.mode,
        paused: state.paused,
        stopped: state.stopped,
        clickThrough: state.clickThrough,
        listening: state.listening,
        speaking: state.speaking,
        micShutter: state.micShutter,
        screenShutter: state.screenShutter,
        ttlSec: state.ttlSec,
        inkCount: state.objects.length,
        simulation: true,
      }),
      setMode,
      nextMode: cycleMode,
      stop: stopNow,
      pause: togglePause,
      clear: clearInk,
      replaySample: runSample,
      setListening: (active) => { if (active) beginListening(); else stopListening(); },
      setCapture: ({ mic, screen } = {}) => {
        if (typeof mic === 'boolean') state.micShutter = mic;
        if (typeof screen === 'boolean') state.screenShutter = screen;
        syncChrome();
      },
      parsePointTags,
      parseScript,
      runScript,
      runPointTag,
      draw: (action, delayMs = 0) => {
        const spec = { ttl: state.ttlSec * 1000, ...action };
        return !!addInk(spec, delayMs);
      },
      toggleClickThrough: () => toggleClickThrough(),
      close: closeOverlay,
    };
  }

  function init() {
    if (state.initialised) return;
    state.initialised = true;
    detectEnvironment();

    el.canvas = $('#inkCanvas');
    el.layer = $('#pilotLayer');
    el.modeRing = $('#modeRing');
    el.modeSymbol = $('#modeSymbol');
    el.modeWord = $('#modeWord');
    el.modeHint = $('#modeHint');
    el.btnPause = $('#btnPause');
    el.pauseIcon = $('#pauseIcon');
    el.pauseLabel = $('#pauseLabel');
    el.btnClickThrough = $('#btnClickThrough');
    el.clickThroughLabel = $('#clickThroughLabel');
    el.stopBanner = $('#stopBanner');
    el.stopDetail = $('#stopDetail');
    el.subtitle = $('#subtitle');
    el.subtitleSpeaker = $('#subtitleSpeaker');
    el.subtitleText = $('#subtitleText');
    el.micShutter = $('#micShutter');
    el.micState = $('#micState');
    el.screenShutter = $('#screenShutter');
    el.screenState = $('#screenState');
    el.pttOrb = $('#pttOrb');
    el.pttLabel = $('#pttLabel');
    el.statusLine = $('#statusLine');
    el.ttlRange = $('#ttlRange');
    el.ttlValue = $('#ttlValue');

    if (el.ttlRange) el.ttlRange.value = String(state.ttlSec);
    if (el.ttlValue) el.ttlValue.textContent = state.ttlSec + ' s';

    if (!state.isTauri) document.body.classList.add('preview');
    if (el.canvas) {
      const context = el.canvas.getContext('2d');
      ctx = context;
    }
    resizeCanvas();
    syncModeUI();
    syncChrome();
    bindEvents();
    exposeApi();

    const params = new URLSearchParams(window.location.search);
    if (params.get('demo') === '0') {
      setStatus('Bereit · Esc = Stopp · Space = Pause · T = Durchklick · 1–4 = Modus');
    } else {
      setStatus('Bereit – Demo startet … Esc stoppt sofort.');
      window.setTimeout(() => {
        if (state.autoStarted) return;
        state.autoStarted = true;
        runSample();
      }, 500);
    }

    requestAnimationFrame(tick);
  }

  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', init);
  else init();
})();
