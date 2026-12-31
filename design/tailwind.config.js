// true-code design system — Tailwind config.
//
// Every value points at a CSS custom property from design/tokens.css, so all
// twelve themes (`data-theme="midnight" | "aurora" | ...`) work automatically.
//
// Usage:
//   npx tailwindcss -i input.css -o out.css --config design/tailwind.config.js
//
// input.css should define the three @tailwind directives and import tokens.css:
//   @import "../tokens.css";
//   @tailwind base; @tailwind components; @tailwind utilities;
//
// Tailwind v4 users can keep using these tokens with @theme:
//   @theme { --color-accent: var(--tc-accent); --spacing-4: var(--tc-space-4); }

/** @type {import('tailwindcss').Config} */
module.exports = {
  content: [
    './design/*.html',
    './design/*.js',
    './desktop/ui/*.html',
    './desktop/ui/*.js',
    './site/**/*.html',
  ],
  darkMode: ['selector', '[data-theme]'],
  theme: {
    extend: {
      colors: {
        bg: {
          DEFAULT: 'var(--tc-bg)',
          elevated: 'var(--tc-bg-elevated)',
          inset: 'var(--tc-inset)',
        },
        panel: 'var(--tc-panel)',
        surface: {
          DEFAULT: 'var(--tc-surface)',
          hover: 'var(--tc-surface-hover)',
          active: 'var(--tc-surface-active)',
        },
        border: {
          DEFAULT: 'var(--tc-border)',
          subtle: 'var(--tc-border-subtle)',
          strong: 'var(--tc-border-strong)',
          accent: 'var(--tc-border-accent)',
        },
        text: {
          DEFAULT: 'var(--tc-text)',
          strong: 'var(--tc-text-strong)',
          muted: 'var(--tc-muted)',
          faint: 'var(--tc-faint)',
          onAccent: 'var(--tc-on-accent)',
        },
        accent: {
          DEFAULT: 'var(--tc-accent)',
          alt: 'var(--tc-accent-alt)',
          soft: 'var(--tc-accent-soft)',
        },
        mint: 'var(--tc-mint)',
        success: {
          DEFAULT: 'var(--tc-success)',
          soft: 'var(--tc-success-soft)',
        },
        info: {
          DEFAULT: 'var(--tc-info)',
          soft: 'var(--tc-info-soft)',
        },
        warn: {
          DEFAULT: 'var(--tc-warn)',
          soft: 'var(--tc-warning-soft)',
        },
        danger: {
          DEFAULT: 'var(--tc-danger)',
          ink: 'var(--tc-danger-ink)',
          soft: 'var(--tc-danger-soft)',
        },
        logo: {
          DEFAULT: 'var(--tc-logo)',
          alt: 'var(--tc-logo-alt)',
        },
        diff: {
          add: 'var(--tc-diff-add)',
          del: 'var(--tc-diff-del)',
          addBg: 'var(--tc-diff-add-bg)',
          delBg: 'var(--tc-diff-del-bg)',
        },
      },
      spacing: {
        0: 'var(--tc-space-0)',
        1: 'var(--tc-space-1)',
        2: 'var(--tc-space-2)',
        3: 'var(--tc-space-3)',
        4: 'var(--tc-space-4)',
        5: 'var(--tc-space-5)',
        6: 'var(--tc-space-6)',
        7: 'var(--tc-space-7)',
        8: 'var(--tc-space-8)',
        9: 'var(--tc-space-9)',
        10: 'var(--tc-space-10)',
        11: 'var(--tc-space-11)',
        12: 'var(--tc-space-12)',
      },
      fontSize: {
        '2xs': ['var(--tc-text-2xs)', { lineHeight: 'var(--tc-leading-snug)' }],
        xs: ['var(--tc-text-xs)', { lineHeight: 'var(--tc-leading-base)' }],
        sm: ['var(--tc-text-sm)', { lineHeight: 'var(--tc-leading-base)' }],
        base: ['var(--tc-text-base)', { lineHeight: 'var(--tc-leading-base)' }],
        md: ['var(--tc-text-md)', { lineHeight: 'var(--tc-leading-snug)' }],
        lg: ['var(--tc-text-lg)', { lineHeight: 'var(--tc-leading-snug)' }],
        xl: ['var(--tc-text-xl)', { lineHeight: 'var(--tc-leading-tight)' }],
        '2xl': ['var(--tc-text-2xl)', { lineHeight: 'var(--tc-leading-tight)' }],
        '3xl': ['var(--tc-text-3xl)', { lineHeight: 'var(--tc-leading-tight)' }],
        '4xl': ['var(--tc-text-4xl)', { lineHeight: 'var(--tc-leading-tight)' }],
        '5xl': ['var(--tc-text-5xl)', { lineHeight: 'var(--tc-leading-tight)' }],
      },
      fontFamily: {
        sans: 'var(--tc-font-sans)',
        mono: 'var(--tc-font-mono)',
      },
      fontWeight: {
        normal: 'var(--tc-weight-normal)',
        medium: 'var(--tc-weight-medium)',
        semibold: 'var(--tc-weight-semibold)',
        bold: 'var(--tc-weight-bold)',
      },
      lineHeight: {
        tight: 'var(--tc-leading-tight)',
        snug: 'var(--tc-leading-snug)',
        base: 'var(--tc-leading-base)',
        relaxed: 'var(--tc-leading-relaxed)',
      },
      letterSpacing: {
        tight: 'var(--tc-tracking-tight)',
        normal: 'var(--tc-tracking-normal)',
        wide: 'var(--tc-tracking-wide)',
        wider: 'var(--tc-tracking-wider)',
      },
      borderRadius: {
        xs: 'var(--tc-radius-xs)',
        sm: 'var(--tc-radius-sm)',
        md: 'var(--tc-radius-md)',
        lg: 'var(--tc-radius-lg)',
        xl: 'var(--tc-radius-xl)',
        pill: 'var(--tc-radius-pill)',
      },
      boxShadow: {
        sm: 'var(--tc-shadow-sm)',
        md: 'var(--tc-shadow-md)',
        lg: 'var(--tc-shadow-lg)',
        glow: 'var(--tc-shadow-glow)',
      },
      transitionDuration: {
        fast: 'var(--tc-duration-fast)',
        base: 'var(--tc-duration-base)',
        slow: 'var(--tc-duration-slow)',
      },
      transitionTimingFunction: {
        DEFAULT: 'var(--tc-ease)',
        out: 'var(--tc-ease-out)',
      },
      zIndex: {
        base: 'var(--tc-z-base)',
        sticky: 'var(--tc-z-sticky)',
        dropdown: 'var(--tc-z-dropdown)',
        overlay: 'var(--tc-z-overlay)',
        modal: 'var(--tc-z-modal)',
        toast: 'var(--tc-z-toast)',
        boot: 'var(--tc-z-boot)',
      },
      width: { sidebar: 'var(--tc-sidebar-width)' },
      height: { topbar: 'var(--tc-topbar-height)' },
      maxWidth: { container: 'var(--tc-container)' },
    },
  },
  plugins: [],
};
