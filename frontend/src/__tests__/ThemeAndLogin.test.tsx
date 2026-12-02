import React from 'react';
import { render, screen, fireEvent, act } from '@testing-library/react';
import { ThemeProvider, useTheme, THEME_STORAGE_KEY } from '../context/ThemeContext';
import {
  UiSettingsProvider,
  useUiSettings,
  DEFAULT_UI_SETTINGS,
  UI_SETTINGS_STORAGE_KEY,
} from '../context/UiSettingsContext';
import { LoginView } from '../components/LoginView';

const ThemeConsumer: React.FC = () => {
  const { theme, toggleTheme, setTheme } = useTheme();
  return (
    <div>
      <span data-testid="theme-value">{theme}</span>
      <button type="button" onClick={toggleTheme}>
        Toggle Theme
      </button>
      <button type="button" onClick={() => setTheme('light')}>
        Set Light
      </button>
      <button type="button" onClick={() => setTheme('dark')}>
        Set Dark
      </button>
    </div>
  );
};

const UiSettingsConsumer: React.FC = () => {
  const { settings, updateSettings, resetSettings } = useUiSettings();
  return (
    <div>
      <span data-testid="wf-colormap">{settings.waterfallColormap}</span>
      <span data-testid="wf-mindb">{settings.waterfallMinDb}</span>
      <span data-testid="wf-maxdb">{settings.waterfallMaxDb}</span>
      <span data-testid="wf-autorange">{String(settings.waterfallAutoRange)}</span>
      <span data-testid="wf-brightness">{settings.waterfallBrightness}</span>
      <span data-testid="wf-contrast">{settings.waterfallContrast}</span>
      <span data-testid="wf-zoom">{settings.waterfallZoom}</span>
      <span data-testid="wf-fps">{settings.waterfallFps}</span>
      <span data-testid="wf-volume">{settings.defaultVolume}</span>
      <span data-testid="wf-continuous">{String(settings.continuousPlayback)}</span>
      <button
        type="button"
        onClick={() =>
          updateSettings({
            waterfallColormap: 'inferno',
            waterfallMinDb: -115,
            waterfallMaxDb: -10,
            waterfallAutoRange: false,
            waterfallBrightness: 12,
            waterfallContrast: 1.4,
            waterfallZoom: 4,
            waterfallFps: 30,
          })
        }
      >
        Update Waterfall
      </button>
      <button type="button" onClick={resetSettings}>
        Reset Waterfall
      </button>
    </div>
  );
};

describe('Night/Light ThemeContext, NovaSDR UiSettingsContext & Dahua LoginView', () => {
  beforeEach(() => {
    localStorage.clear();
    sessionStorage.clear();
    document.documentElement.classList.remove('dark', 'light');
    document.documentElement.removeAttribute('data-theme');
    vi.restoreAllMocks();
  });

  test('ThemeProvider defaults to Night Mode (dark) even if matchMedia prefers light, and toggles/persists to Light Mode', () => {
    Object.defineProperty(window, 'matchMedia', {
      writable: true,
      value: vi.fn().mockImplementation((query: string) => ({
        matches: query === '(prefers-color-scheme: light)',
        media: query,
        onchange: null,
        addListener: vi.fn(),
        removeListener: vi.fn(),
        addEventListener: vi.fn(),
        removeEventListener: vi.fn(),
        dispatchEvent: vi.fn(),
      })),
    });

    render(
      <ThemeProvider>
        <ThemeConsumer />
      </ThemeProvider>
    );

    expect(screen.getByTestId('theme-value').textContent).toBe('dark');
    expect(document.documentElement.classList.contains('dark')).toBe(true);
    expect(document.documentElement.classList.contains('light')).toBe(false);
    expect(document.documentElement.getAttribute('data-theme')).toBe('dark');

    fireEvent.click(screen.getByText('Toggle Theme'));

    expect(screen.getByTestId('theme-value').textContent).toBe('light');
    expect(document.documentElement.classList.contains('light')).toBe(true);
    expect(document.documentElement.classList.contains('dark')).toBe(false);
    expect(document.documentElement.getAttribute('data-theme')).toBe('light');
    expect(localStorage.getItem(THEME_STORAGE_KEY)).toBe('light');

    fireEvent.click(screen.getByText('Set Dark'));
    expect(screen.getByTestId('theme-value').textContent).toBe('dark');
    expect(document.documentElement.classList.contains('dark')).toBe(true);
    expect(localStorage.getItem(THEME_STORAGE_KEY)).toBe('dark');
  });

  test('UiSettingsProvider provides NovaSDR waterfall defaults and persists updates', () => {
    render(
      <UiSettingsProvider>
        <UiSettingsConsumer />
      </UiSettingsProvider>
    );

    expect(screen.getByTestId('wf-colormap').textContent).toBe('turbo');
    expect(screen.getByTestId('wf-mindb').textContent).toBe('-105');
    expect(screen.getByTestId('wf-maxdb').textContent).toBe('-15');
    expect(screen.getByTestId('wf-autorange').textContent).toBe('true');
    expect(screen.getByTestId('wf-brightness').textContent).toBe('0');
    expect(screen.getByTestId('wf-contrast').textContent).toBe('1');
    expect(screen.getByTestId('wf-zoom').textContent).toBe('1');
    expect(screen.getByTestId('wf-fps').textContent).toBe('20');
    expect(screen.getByTestId('wf-volume').textContent).toBe(String(DEFAULT_UI_SETTINGS.defaultVolume));
    expect(screen.getByTestId('wf-continuous').textContent).toBe('false');

    fireEvent.click(screen.getByText('Update Waterfall'));

    expect(screen.getByTestId('wf-colormap').textContent).toBe('inferno');
    expect(screen.getByTestId('wf-zoom').textContent).toBe('4');
    expect(screen.getByTestId('wf-fps').textContent).toBe('30');

    const persisted = JSON.parse(localStorage.getItem(UI_SETTINGS_STORAGE_KEY) || '{}');
    expect(persisted.waterfallColormap).toBe('inferno');
    expect(persisted.waterfallMinDb).toBe(-115);
    expect(persisted.waterfallAutoRange).toBe(false);

    fireEvent.click(screen.getByText('Reset Waterfall'));
    expect(screen.getByTestId('wf-colormap').textContent).toBe('turbo');
    expect(screen.getByTestId('wf-fps').textContent).toBe('20');
  });

  test('Dahua LoginView renders NVR tokens, empty inputs, zero credential hint, and theme toggle', () => {
    const { container } = render(
      <ThemeProvider>
        <LoginView onLogin={vi.fn()} />
      </ThemeProvider>
    );

    const rootEl = container.firstElementChild as HTMLElement;
    expect(rootEl.className).toContain('bg-nvr-bg');

    const card = container.querySelector('[data-testid="nvr-login-card"]') as HTMLElement;
    expect(card).toBeInTheDocument();
    expect(card.className).toContain('bg-nvr-surface');
    expect(card.className).toContain('border-nvr-border');

    expect(screen.queryByText(/Default credentials/i)).not.toBeInTheDocument();

    const usernameInput = screen.getByLabelText(/username/i) as HTMLInputElement;
    const passwordInput = screen.getByLabelText(/password/i) as HTMLInputElement;
    expect(usernameInput.value).toBe('');
    expect(passwordInput.value).toBe('');
    expect(usernameInput.getAttribute('name')).toBe('username');
    expect(passwordInput.getAttribute('name')).toBe('password');

    const form = container.querySelector('form') as HTMLFormElement;
    expect(form.getAttribute('method')).toBe('post');

    const rememberCheckbox = screen.getByLabelText(/remember me/i) as HTMLInputElement;
    expect(rememberCheckbox.checked).toBe(false);

    const signInBtn = screen.getByRole('button', { name: /sign in/i });
    expect(signInBtn.textContent).toBe('Sign In');
    expect(signInBtn.textContent).not.toContain('->');
    expect(signInBtn.className).toContain('bg-nvr-accent');

    const themeBtn = screen.getByRole('button', { name: /switch to light mode|night mode|light mode/i });
    fireEvent.click(themeBtn);
    expect(document.documentElement.classList.contains('light')).toBe(true);
  });

  test('Dahua LoginView validates non-empty fields and submits (username, password, rememberMe)', async () => {
    const onLogin = vi.fn().mockResolvedValue(true);
    const { container } = render(
      <ThemeProvider>
        <LoginView onLogin={onLogin} />
      </ThemeProvider>
    );

    const form = container.querySelector('form') as HTMLFormElement;
    await act(async () => {
      fireEvent.change(screen.getByLabelText(/username/i), { target: { value: '   ' } });
      fireEvent.change(screen.getByLabelText(/password/i), { target: { value: '   ' } });
      fireEvent.submit(form);
    });

    expect(onLogin).not.toHaveBeenCalled();
    expect(screen.getByRole('alert')).toHaveTextContent(/please enter both username and password/i);

    await act(async () => {
      fireEvent.change(screen.getByLabelText(/username/i), { target: { value: 'admin' } });
      fireEvent.change(screen.getByLabelText(/password/i), { target: { value: 'secret123' } });
      fireEvent.click(screen.getByLabelText(/remember me/i));
      fireEvent.click(screen.getByRole('button', { name: /sign in/i }));
    });

    expect(onLogin).toHaveBeenCalledWith('admin', 'secret123', true);
  });

  test('setupTests Canvas 2D createImageData returns valid ImageData-shaped buffer', () => {
    const canvas = document.createElement('canvas');
    const ctx = canvas.getContext('2d');
    expect(ctx).not.toBeNull();
    const imgData = ctx!.createImageData(128, 2);
    expect(imgData.width).toBe(128);
    expect(imgData.height).toBe(2);
    expect(imgData.data).toBeInstanceOf(Uint8ClampedArray);
    expect(imgData.data.length).toBe(128 * 2 * 4);
  });
});
