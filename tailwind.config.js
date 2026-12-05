/** @type {import('tailwindcss').Config} */
export default {
  content: [
    "./index.html",
    "./src/**/*.{js,ts,jsx,tsx}",
  ],
  darkMode: 'class',
  theme: {
    extend: {
      colors: {
        background: 'var(--color-bg)',
        'bg-secondary': 'var(--color-bg-secondary)',
        surface: 'var(--color-surface)',
        'surface-hover': 'var(--color-surface-hover)',
        'surface-active': 'var(--color-surface-active)',
        border: 'var(--color-border)',
        'border-strong': 'var(--color-border-strong)',
        'border-subtle': 'var(--color-border-subtle)',
        'border-faint': 'var(--color-border-faint)',
        accent: {
          DEFAULT: 'var(--color-accent)',
          light: 'var(--color-accent-light)',
          dark: 'var(--color-accent-dark)',
          hover: 'var(--color-accent-hover)',
          bg: 'var(--color-accent-bg)',
          border: 'var(--color-accent-border)',
        },
        danger: {
          DEFAULT: 'var(--color-danger)',
          bg: 'var(--color-danger-bg)',
        },
        'diff-add': {
          DEFAULT: 'var(--color-diff-add)',
          word: 'var(--color-diff-add-word)',
          gutter: 'var(--color-diff-add-gutter)',
          bar: 'var(--color-diff-add-bar)',
          text: 'var(--color-diff-add-text)',
        },
        'diff-del': {
          DEFAULT: 'var(--color-diff-del)',
          word: 'var(--color-diff-del-word)',
          gutter: 'var(--color-diff-del-gutter)',
          bar: 'var(--color-diff-del-bar)',
          text: 'var(--color-diff-del-text)',
        },
        'diff-change': {
          DEFAULT: 'var(--color-diff-change)',
          bar: 'var(--color-diff-change-bar)',
        },
      },
      boxShadow: {
        card: 'var(--shadow-card)',
        'card-hover': 'var(--shadow-card-hover)',
        overlay: 'var(--shadow-overlay)',
      },
      // Controls 6px, surfaces 8px; md sits inside a 6px control.
      borderRadius: {
        md: '4px',
        lg: '6px',
        xl: '8px',
      },
      textColor: {
        primary: 'var(--color-text-primary)',
        secondary: 'var(--color-text-secondary)',
        tertiary: 'var(--color-text-tertiary)',
        muted: 'var(--color-text-muted)',
        faint: 'var(--color-text-faint)',
        'on-accent': 'var(--color-accent-fg)',
      },
      fontFamily: {
        sans: [
          '"Geist Variable"',
          '"PingFang SC"',
          '"Hiragino Sans GB"',
          '"Noto Sans SC"',
          '"Microsoft YaHei"',
          '"Malgun Gothic"',
          '-apple-system',
          'BlinkMacSystemFont',
          '"Segoe UI"',
          'system-ui',
          'sans-serif',
        ],
        mono: [
          '"Geist Mono Variable"',
          '"SF Mono"',
          '"Fira Code"',
          '"JetBrains Mono"',
          'Menlo',
          'Monaco',
          'monospace',
        ],
      },
    },
  },
  plugins: [],
}
