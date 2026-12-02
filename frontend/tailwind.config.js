/** @type {import('tailwindcss').Config} */
function withOpacity(variableName) {
  return ({ opacityValue }) => {
    if (opacityValue !== undefined) {
      return `rgb(var(${variableName}) / ${opacityValue})`;
    }
    return `rgb(var(${variableName}))`;
  };
}

export default {
  content: [
    "./index.html",
    "./src/**/*.{js,ts,jsx,tsx}",
  ],
  darkMode: 'class',
  theme: {
    extend: {
      colors: {
        // Dahua / Hikvision NVR dual-theme tokens
        nvr: {
          bg: withOpacity('--nvr-bg-rgb'),
          surface: withOpacity('--nvr-surface-rgb'),
          elevated: withOpacity('--nvr-elevated-rgb'),
          border: withOpacity('--nvr-border-rgb'),
          text: withOpacity('--nvr-text-rgb'),
          muted: withOpacity('--nvr-muted-rgb'),
          accent: withOpacity('--nvr-accent-rgb'),
          rec: withOpacity('--nvr-rec-rgb'),
          ok: withOpacity('--nvr-ok-rgb'),
          warn: withOpacity('--nvr-warn-rgb'),
        },
        // Legacy v1 color aliases (preserved until Tasks 9-10 migrate remaining components)
        obsidian: withOpacity('--color-obsidian-rgb'),
        ash: withOpacity('--color-ash-rgb'),
        charcoal: withOpacity('--color-charcoal-rgb'),
        slate: withOpacity('--color-slate-rgb'),
        graphite: withOpacity('--color-graphite-rgb'),
        smoke: withOpacity('--color-smoke-rgb'),
        'silver-mist': withOpacity('--color-silver-mist-rgb'),
        snow: withOpacity('--color-snow-rgb'),
        'phosphor-green': withOpacity('--color-phosphor-green-rgb'),
        'mint-pulse': withOpacity('--color-mint-pulse-rgb'),
        'forest-depth': withOpacity('--color-forest-depth-rgb'),
        'midnight-emerald': withOpacity('--color-midnight-emerald-rgb'),
      },
      fontFamily: {
        circular: ['Inter', 'Circular', 'ui-sans-serif', 'system-ui', '-apple-system', 'BlinkMacSystemFont', '"Segoe UI"', 'Roboto', 'sans-serif'],
        mono: ['JetBrains Mono', 'Source Code Pro', 'ui-monospace', 'SFMono-Regular', 'Menlo', 'Monaco', 'Consolas', 'monospace'],
      },
      borderRadius: {
        cards: '10px',
        inputs: '6px',
        buttons: '6px',
        pill: '9999px',
      },
      boxShadow: {
        sm: 'var(--shadow-sm)',
      },
    },
  },
  plugins: [],
};
