/*
 * true-code marketing site — progressive enhancement only.
 * Without JavaScript every section, tab panel and FAQ answer stays readable;
 * this file adds scroll reveals, the copy buttons, the theme preview and the
 * small interactive demos.
 */
(function () {
  'use strict';

  var root = document.documentElement;
  var reduceMotion = window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches;

  function $(sel, scope) {
    return (scope || document).querySelector(sel);
  }

  function $$(sel, scope) {
    return Array.prototype.slice.call((scope || document).querySelectorAll(sel));
  }

  /* ---------------------------------------------------------------- theme */

  var THEMES = ['midnight', 'aurora', 'sunset', 'forest', 'ocean', 'candy', 'tokyo', 'nord', 'gruvbox', 'amber', 'matrix', 'mono'];

  function setTheme(name) {
    if (THEMES.indexOf(name) === -1) return;
    root.setAttribute('data-theme', name);
    $$('[data-theme-pick]').forEach(function (btn) {
      btn.setAttribute('aria-pressed', btn.getAttribute('data-theme-pick') === name ? 'true' : 'false');
    });
    var meta = $('meta[name="theme-color"]');
    if (meta) {
      var bg = getComputedStyle(root).getPropertyValue('--tc-bg').trim();
      if (bg) meta.setAttribute('content', bg);
    }
  }

  $$('[data-theme-pick]').forEach(function (btn) {
    btn.addEventListener('click', function () {
      var name = btn.getAttribute('data-theme-pick');
      setTheme(name);
      try {
        localStorage.setItem('tc-site-theme', name);
      } catch (err) {
        /* storage can be blocked; the preview still works for this page view */
      }
    });
  });

  try {
    var saved = localStorage.getItem('tc-site-theme');
    if (saved && saved !== root.getAttribute('data-theme')) setTheme(saved);
  } catch (err) {
    /* ignore */
  }

  /* ---------------------------------------------------------------- mobile nav */

  var toggle = $('#mobileToggle');
  var mobileNav = $('#mobileNav');
  if (toggle && mobileNav) {
    var setOpen = function (open) {
      toggle.setAttribute('aria-expanded', open ? 'true' : 'false');
      toggle.setAttribute('aria-label', open ? 'Close menu' : 'Open menu');
      mobileNav.classList.toggle('is-open', open);
    };
    toggle.addEventListener('click', function () {
      setOpen(toggle.getAttribute('aria-expanded') !== 'true');
    });
    mobileNav.addEventListener('click', function (event) {
      if (event.target && event.target.closest && event.target.closest('a')) setOpen(false);
    });
    document.addEventListener('keydown', function (event) {
      if (event.key === 'Escape' && toggle.getAttribute('aria-expanded') === 'true') {
        setOpen(false);
        toggle.focus();
      }
    });
    window.addEventListener('resize', function () {
      if (window.innerWidth > 980) setOpen(false);
    });
  }

  /* ---------------------------------------------------------------- header + progress + parallax */

  var header = $('#siteHeader');
  var progress = $('#scrollProgress');
  var glows = $$('[data-parallax]');
  var ticking = false;

  function onScroll() {
    ticking = false;
    var y = window.scrollY || window.pageYOffset || 0;

    if (header) header.classList.toggle('is-scrolled', y > 8);

    if (progress) {
      var max = document.documentElement.scrollHeight - window.innerHeight;
      var ratio = max > 0 ? Math.min(1, Math.max(0, y / max)) : 0;
      progress.style.transform = 'scaleX(' + ratio.toFixed(4) + ')';
    }

    if (!reduceMotion && y < window.innerHeight * 1.6) {
      glows.forEach(function (el) {
        var factor = parseFloat(el.getAttribute('data-parallax')) || 0;
        el.style.transform = 'translate3d(0,' + Math.round(y * factor) + 'px,0)';
      });
    }
  }

  function requestScroll() {
    if (!ticking) {
      ticking = true;
      window.requestAnimationFrame(onScroll);
    }
  }

  window.addEventListener('scroll', requestScroll, { passive: true });
  window.addEventListener('resize', requestScroll);
  onScroll();

  /* ---------------------------------------------------------------- reveal on scroll */

  var revealEls = $$('.reveal');
  if (!('IntersectionObserver' in window) || reduceMotion) {
    revealEls.forEach(function (el) {
      el.classList.add('is-visible');
    });
  } else {
    var revealObserver = new IntersectionObserver(
      function (entries) {
        entries.forEach(function (entry) {
          if (entry.isIntersecting) {
            entry.target.classList.add('is-visible');
            revealObserver.unobserve(entry.target);
          }
        });
      },
      { rootMargin: '0px 0px -8% 0px', threshold: 0.08 }
    );
    revealEls.forEach(function (el) {
      revealObserver.observe(el);
    });
  }

  /* ---------------------------------------------------------------- bento carousel */

  $$('[data-carousel]').forEach(function (carousel) {
    var track = $('[data-carousel-track]', carousel);
    if (!track) return;
    var tiles = $$('.bento-tile', track);
    if (!tiles.length) return;
    var controls = $('.carousel-controls', carousel);
    var prev = $('[data-carousel-prev]', carousel);
    var next = $('[data-carousel-next]', carousel);
    var count = $('[data-carousel-count]', carousel);

    function stepSize() {
      var gap = parseFloat(getComputedStyle(track).columnGap) || 14;
      return tiles[0].getBoundingClientRect().width + gap;
    }

    function update() {
      var max = track.scrollWidth - track.clientWidth;
      var hasOverflow = max > 2;
      if (controls) controls.hidden = !hasOverflow;
      if (!hasOverflow) return;
      var index = Math.min(tiles.length, Math.max(1, Math.round(track.scrollLeft / stepSize()) + 1));
      if (count) count.textContent = index + ' / ' + tiles.length;
      if (prev) prev.disabled = track.scrollLeft <= 1;
      if (next) next.disabled = track.scrollLeft >= max - 1;
    }

    function scrollByTile(direction) {
      track.scrollBy({ left: direction * stepSize(), behavior: reduceMotion ? 'auto' : 'smooth' });
    }

    if (prev) prev.addEventListener('click', function () { scrollByTile(-1); });
    if (next) next.addEventListener('click', function () { scrollByTile(1); });

    var queued = false;
    track.addEventListener('scroll', function () {
      if (queued) return;
      queued = true;
      window.requestAnimationFrame(function () {
        queued = false;
        update();
      });
    }, { passive: true });
    window.addEventListener('resize', update);
    update();
  });

  /* ---------------------------------------------------------------- live hero + cost mock */

  function whenVisible(el, cb) {
    if (!el) return;
    if (!('IntersectionObserver' in window) || reduceMotion) {
      cb();
      return;
    }
    var obs = new IntersectionObserver(
      function (entries) {
        entries.forEach(function (entry) {
          if (entry.isIntersecting) {
            cb();
            obs.disconnect();
          }
        });
      },
      { threshold: 0.2 }
    );
    obs.observe(el);
  }

  whenVisible($('#tuiShell'), function () {
    var shell = $('#tuiShell');
    if (shell) shell.classList.add('is-live');
  });

  whenVisible($('#costPanel'), function () {
    var panel = $('#costPanel');
    if (panel) panel.classList.add('is-live');
  });

  /* ---------------------------------------------------------------- count-up numbers */

  if (!reduceMotion) {
    $$('[data-count]').forEach(function (el) {
      var target = parseInt(el.getAttribute('data-count'), 10);
      if (isNaN(target) || target <= 0) return;
      var done = false;
      whenVisible(el, function () {
        if (done) return;
        done = true;
        var start = null;
        var duration = 900;
        el.textContent = '0';
        var step = function (ts) {
          if (start === null) start = ts;
          var p = Math.min(1, (ts - start) / duration);
          var eased = 1 - Math.pow(1 - p, 3);
          el.textContent = String(Math.round(target * eased));
          if (p < 1) window.requestAnimationFrame(step);
          else el.textContent = String(target);
        };
        window.requestAnimationFrame(step);
      });
    });
  }

  /* ---------------------------------------------------------------- copy buttons */

  var status = $('#copyStatus');

  function announce(message) {
    if (!status) return;
    status.textContent = '';
    window.setTimeout(function () {
      status.textContent = message;
    }, 30);
  }

  function fallbackCopy(text) {
    var area = document.createElement('textarea');
    area.value = text;
    area.setAttribute('readonly', '');
    area.style.position = 'fixed';
    area.style.top = '-1000px';
    area.style.opacity = '0';
    document.body.appendChild(area);
    area.select();
    var ok = false;
    try {
      ok = document.execCommand('copy');
    } catch (err) {
      ok = false;
    }
    document.body.removeChild(area);
    return ok;
  }

  function copyText(text) {
    if (navigator.clipboard && navigator.clipboard.writeText) {
      return navigator.clipboard.writeText(text).then(
        function () {
          return true;
        },
        function () {
          return fallbackCopy(text);
        }
      );
    }
    return Promise.resolve(fallbackCopy(text));
  }

  $$('[data-copy]').forEach(function (btn) {
    var original = btn.innerHTML;
    var timer = null;
    btn.addEventListener('click', function () {
      var text = btn.getAttribute('data-copy') || '';
      copyText(text).then(function (ok) {
        if (ok) {
          btn.classList.add('is-copied');
          var label = $('.copy-label', btn);
          if (label) label.textContent = 'Copied';
          announce('Copied to clipboard.');
          window.clearTimeout(timer);
          timer = window.setTimeout(function () {
            btn.classList.remove('is-copied');
            if (label) label.textContent = 'Copy';
            else btn.innerHTML = original;
          }, 1800);
        } else {
          announce('Could not copy automatically. Select the command and copy it manually.');
        }
      });
    });
  });

  /* ---------------------------------------------------------------- demo tabs (approval + proof) */

  $$('[data-demo]').forEach(function (demo) {
    var tabs = $$('[role="tab"]', demo);
    if (!tabs.length) return;
    var panels = tabs.map(function (tab) {
      return document.getElementById(tab.getAttribute('aria-controls'));
    });

    function select(index, focusTab) {
      tabs.forEach(function (tab, i) {
        var on = i === index;
        tab.setAttribute('aria-selected', on ? 'true' : 'false');
        tab.setAttribute('tabindex', on ? '0' : '-1');
        if (panels[i]) panels[i].hidden = !on;
      });
      if (focusTab) tabs[index].focus();
    }

    tabs.forEach(function (tab, i) {
      tab.addEventListener('click', function () {
        select(i, false);
      });
      tab.addEventListener('keydown', function (event) {
        var next = null;
        if (event.key === 'ArrowRight') next = (i + 1) % tabs.length;
        else if (event.key === 'ArrowLeft') next = (i - 1 + tabs.length) % tabs.length;
        else if (event.key === 'Home') next = 0;
        else if (event.key === 'End') next = tabs.length - 1;
        if (next !== null) {
          event.preventDefault();
          select(next, true);
        }
      });
    });

    var initial = tabs.findIndex(function (tab) {
      return tab.getAttribute('aria-selected') === 'true';
    });
    select(initial === -1 ? 0 : initial, false);
  });

  /* ---------------------------------------------------------------- permission mode demo */

  $$('[data-demo="modes"]').forEach(function (demo) {
    var buttons = $$('[data-mode]', demo);
    var panels = $$('[data-mode-panel]', demo);
    if (!buttons.length) return;

    function select(mode) {
      buttons.forEach(function (btn) {
        btn.setAttribute('aria-pressed', btn.getAttribute('data-mode') === mode ? 'true' : 'false');
      });
      panels.forEach(function (panel) {
        panel.hidden = panel.getAttribute('data-mode-panel') !== mode;
      });
    }

    buttons.forEach(function (btn) {
      btn.addEventListener('click', function () {
        select(btn.getAttribute('data-mode'));
      });
    });

    var active = buttons.find(function (btn) {
      return btn.getAttribute('aria-pressed') === 'true';
    });
    select(active ? active.getAttribute('data-mode') : buttons[0].getAttribute('data-mode'));
  });

  /* ---------------------------------------------------------------- active nav link */

  var navLinks = $$('.site-nav a[href^="#"]');
  if (navLinks.length && 'IntersectionObserver' in window) {
    var sections = navLinks
      .map(function (link) {
        return document.getElementById(link.getAttribute('href').slice(1));
      })
      .filter(Boolean);

    var visible = {};
    var navObserver = new IntersectionObserver(
      function (entries) {
        entries.forEach(function (entry) {
          visible[entry.target.id] = entry.isIntersecting;
        });
        var currentId = null;
        sections.forEach(function (section) {
          if (visible[section.id]) currentId = section.id;
        });
        navLinks.forEach(function (link) {
          var on = link.getAttribute('href') === '#' + currentId;
          link.classList.toggle('is-current', on);
          if (on) link.setAttribute('aria-current', 'true');
          else link.removeAttribute('aria-current');
        });
      },
      { rootMargin: '-35% 0px -55% 0px', threshold: 0 }
    );
    sections.forEach(function (section) {
      navObserver.observe(section);
    });
  }
})();
