/* true-code design system — docs interactions. Progressive enhancement only. */
'use strict';

(function () {
  const root = document.documentElement;
  const THEMES = ['midnight', 'aurora', 'sunset', 'forest', 'ocean', 'candy', 'tokyo', 'nord', 'gruvbox', 'amber', 'matrix', 'mono'];
  const HEX_TOKENS = ['bg', 'panel', 'surface', 'border', 'text', 'muted', 'accent', 'accent-alt', 'success', 'warning', 'danger', 'on-accent', 'logo'];

  const $ = (sel, ctx) => (ctx || document).querySelector(sel);
  const $$ = (sel, ctx) => Array.from((ctx || document).querySelectorAll(sel));

  function toast(message, kind) {
    const region = $('#toasts');
    if (!region) return;
    const el = document.createElement('div');
    el.className = 'tc-toast' + (kind ? ' tc-toast--' + kind : '');
    el.setAttribute('role', 'status');
    const text = document.createElement('span');
    text.textContent = message;
    const close = document.createElement('button');
    close.className = 'tc-toast__close';
    close.type = 'button';
    close.setAttribute('aria-label', 'Dismiss');
    close.textContent = '×';
    close.addEventListener('click', () => el.remove());
    el.append(text, close);
    region.appendChild(el);
    setTimeout(() => el.remove(), 3600);
  }

  // ---------------------------------------------------------------- theme switching
  function setTheme(name) {
    if (!THEMES.includes(name)) return;
    root.dataset.theme = name;
    try { localStorage.setItem('tc-theme', name); } catch (_) { /* private mode */ }
    $$('[data-theme-pick]').forEach((btn) => {
      const on = btn.dataset.themePick === name;
      btn.classList.toggle('is-active', on);
      btn.setAttribute('aria-pressed', String(on));
    });
    const select = $('#themeSelect');
    if (select) select.value = name;
    refreshHex();
  }

  function refreshHex() {
    const style = getComputedStyle(root);
    $$('[data-hex]').forEach((el) => {
      const token = el.dataset.hex;
      const value = style.getPropertyValue('--tc-' + token).trim();
      el.textContent = value || '—';
    });
    $$('[data-space-sample]').forEach((el) => {
      const token = el.dataset.spaceSample;
      el.style.width = 'var(--tc-space-' + token + ')';
    });
  }

  // ------------------------------------------------------------------ clipboard
  function copy(text, label) {
    const done = () => toast((label || 'Copied') + ': ' + text, 'success');
    if (navigator.clipboard && navigator.clipboard.writeText) {
      navigator.clipboard.writeText(text).then(done).catch(() => fallbackCopy(text, done));
    } else {
      fallbackCopy(text, done);
    }
  }
  function fallbackCopy(text, done) {
    const area = document.createElement('textarea');
    area.value = text;
    area.style.position = 'fixed';
    area.style.opacity = '0';
    document.body.appendChild(area);
    area.select();
    try { document.execCommand('copy'); done(); } catch (_) { /* ignore */ }
    area.remove();
  }

  // ---------------------------------------------------------------------- init
  document.addEventListener('click', (event) => {
    const pick = event.target.closest('[data-theme-pick]');
    if (pick) { setTheme(pick.dataset.themePick); return; }

    const copyBtn = event.target.closest('[data-copy]');
    if (copyBtn) {
      let text = copyBtn.dataset.copy;
      if (text === 'self') {
        const from = copyBtn.dataset.copyFrom;
        text = from ? ($(from) ? $(from).textContent.trim() : '') : copyBtn.textContent.trim();
      } else if (text === 'token') {
        text = 'var(--tc-' + copyBtn.dataset.token + ')';
      } else if (text === 'hex') {
        text = getComputedStyle(root).getPropertyValue('--tc-' + copyBtn.dataset.token).trim();
      }
      copy(text, copyBtn.dataset.copyLabel || 'Copied');
      return;
    }

    // Segmented controls
    const seg = event.target.closest('.tc-segmented button');
    if (seg && seg.parentElement && !seg.hasAttribute('data-no-toggle')) {
      $$('button', seg.parentElement).forEach((b) => {
        b.classList.remove('is-active');
        b.setAttribute('aria-pressed', 'false');
      });
      seg.classList.add('is-active');
      seg.setAttribute('aria-pressed', 'true');
      return;
    }

    // Tabs
    const tab = event.target.closest('[role="tab"]');
    if (tab && tab.dataset.tabTarget) {
      const group = tab.closest('[data-tabs]');
      if (group) {
        $$('[role="tab"]', group).forEach((t) => {
          const on = t === tab;
          t.classList.toggle('is-active', on);
          t.setAttribute('aria-selected', String(on));
          t.tabIndex = on ? 0 : -1;
          const panel = document.getElementById(t.dataset.tabTarget);
          if (panel) panel.hidden = !on;
        });
      }
      return;
    }

    // Modal / drawer openers
    const opener = event.target.closest('[data-open]');
    if (opener) {
      const target = document.getElementById(opener.dataset.open);
      if (target) {
        target.hidden = false;
        const focusable = target.querySelector('button, [href], input, select, textarea');
        if (focusable) focusable.focus();
      }
      return;
    }

    // Closers (button or backdrop itself)
    const closer = event.target.closest('[data-close]');
    if (closer) {
      const overlay = closer.closest('.tc-modal-backdrop, .tc-drawer-backdrop');
      if (overlay) overlay.hidden = true;
      return;
    }
    if (event.target.classList.contains('tc-modal-backdrop') || event.target.classList.contains('tc-drawer-backdrop')) {
      event.target.hidden = true;
      return;
    }

    // Demo toasts
    const toastBtn = event.target.closest('[data-toast]');
    if (toastBtn) { toast(toastBtn.dataset.toast, toastBtn.dataset.toastKind || 'info'); return; }

    // Option cards
    const option = event.target.closest('.tc-option-card[data-selectable]');
    if (option) {
      const group = option.closest('[data-option-group]') || option.parentElement;
      $$('.tc-option-card', group).forEach((card) => {
        card.classList.remove('is-selected');
        card.setAttribute('aria-pressed', 'false');
      });
      option.classList.add('is-selected');
      option.setAttribute('aria-pressed', 'true');
      return;
    }

    // Pagination demo
    const page = event.target.closest('.tc-pagination button[data-page]');
    if (page && !page.disabled) {
      $$('button[data-page]', page.parentElement).forEach((b) => b.classList.remove('is-active'));
      page.classList.add('is-active');
      return;
    }

    // Tag remove demo
    const remove = event.target.closest('.tc-tag__remove');
    if (remove) {
      const tag = remove.closest('.tc-tag');
      if (tag) tag.remove();
      return;
    }
  });

  document.addEventListener('keydown', (event) => {
    if (event.key === 'Escape') {
      $$('.tc-modal-backdrop:not([hidden]), .tc-drawer-backdrop:not([hidden])').forEach((el) => { el.hidden = true; });
    }
  });

  // Theme select in the header
  const themeSelect = $('#themeSelect');
  if (themeSelect) {
    themeSelect.addEventListener('change', () => setTheme(themeSelect.value));
  }

  // Density toggle
  const density = $('#densityToggle');
  if (density) {
    density.addEventListener('click', () => {
      const compact = root.dataset.density === 'compact';
      if (compact) delete root.dataset.density; else root.dataset.density = 'compact';
      density.textContent = compact ? 'Density: comfortable' : 'Density: compact';
      density.setAttribute('aria-pressed', String(!compact));
    });
  }

  // Palette filter + keyboard selection
  const paletteFilter = $('#paletteFilter');
  if (paletteFilter) {
    const items = $$('#paletteDemo .tc-palette__item');
    paletteFilter.addEventListener('input', () => {
      const q = paletteFilter.value.trim().toLowerCase();
      items.forEach((item) => {
        item.style.display = !q || item.textContent.toLowerCase().includes(q) ? '' : 'none';
      });
    });
    paletteFilter.addEventListener('keydown', (event) => {
      if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp') return;
      const visible = items.filter((item) => item.style.display !== 'none');
      if (!visible.length) return;
      event.preventDefault();
      let index = visible.findIndex((item) => item.classList.contains('is-selected'));
      index = event.key === 'ArrowDown' ? (index + 1) % visible.length : (index - 1 + visible.length) % visible.length;
      visible.forEach((item) => item.classList.remove('is-selected'));
      visible[index].classList.add('is-selected');
      visible[index].scrollIntoView({ block: 'nearest' });
    });
    paletteFilter.addEventListener('keydown', (event) => {
      if (event.key === 'Enter') {
        event.preventDefault();
        const active = $('#paletteDemo .tc-palette__item.is-selected');
        if (active) toast('Run ' + active.querySelector('.cmd').textContent);
      }
    });
  }

  // Composer auto-grow + counter
  const composer = $('#demoComposerInput');
  if (composer) {
    const count = $('#demoComposerCount');
    const sync = () => {
      composer.style.height = 'auto';
      composer.style.height = Math.min(composer.scrollHeight, 190) + 'px';
      if (count) count.textContent = composer.value.length + ' / 4000';
    };
    composer.addEventListener('input', sync);
    sync();
  }

  // Scroll-spy for the section index
  const links = $$('.doc-toc a[href^="#"]');
  if (links.length && 'IntersectionObserver' in window) {
    const byId = new Map(links.map((a) => [a.getAttribute('href').slice(1), a]));
    const observer = new IntersectionObserver((entries) => {
      entries.forEach((entry) => {
        if (!entry.isIntersecting) return;
        links.forEach((a) => a.classList.remove('is-active'));
        const link = byId.get(entry.target.id);
        if (link) link.classList.add('is-active');
      });
    }, { rootMargin: '-80px 0px -70% 0px' });
    $$('article.doc-comp[id], section.doc-section[id]').forEach((el) => observer.observe(el));
  }

  // Initial theme
  let saved = null;
  try { saved = localStorage.getItem('tc-theme'); } catch (_) { /* ignore */ }
  setTheme(THEMES.includes(saved) ? saved : 'midnight');
  refreshHex();
})();
