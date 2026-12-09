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
        // Dahua / Hikvision dual-theme tokens
        ui: {
          bg: withOpacity('--ui-bg-rgb'),
          surface: withOpacity('--ui-surface-rgb'),
          elevated: withOpacity('--ui-elevated-rgb'),
          border: withOpacity('--ui-border-rgb'),
          text: withOpacity('--ui-text-rgb'),
          muted: withOpacity('--ui-muted-rgb'),
          accent: withOpacity('--ui-accent-rgb'),
          rec: withOpacity('--ui-rec-rgb'),
          ok: withOpacity('--ui-ok-rgb'),
          warn: withOpacity('--ui-warn-rgb'),
        },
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
