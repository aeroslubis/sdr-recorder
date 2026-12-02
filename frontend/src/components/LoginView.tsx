import React, { useState } from 'react';
import { Radio, LogIn, AlertCircle, Lock, User as UserIcon, Sun, Moon, Shield } from 'lucide-react';
import { useTheme } from '../context/ThemeContext';

export interface LoginViewProps {
  onLogin?: (username: string, password: string, rememberMe?: boolean) => void | Promise<void | boolean>;
  error?: string | null;
  isLoading?: boolean;
}

/**
 * Dahua/Hikvision NVR-style authentication screen supporting Night and Light modes
 * with empty default inputs and zero credential hints.
 */
export const LoginView: React.FC<LoginViewProps> = ({
  onLogin,
  error: externalError,
  isLoading = false,
}) => {
  const { theme, toggleTheme } = useTheme();
  const [username, setUsername] = useState('');
  const [password, setPassword] = useState('');
  const [rememberMe, setRememberMe] = useState(false);
  const [internalError, setInternalError] = useState<string | null>(null);
  const [submitting, setSubmitting] = useState(false);

  const displayError = externalError || internalError;

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setInternalError(null);

    if (!username.trim() || !password.trim()) {
      setInternalError('Please enter both username and password');
      return;
    }

    if (onLogin) {
      setSubmitting(true);
      try {
        await onLogin(username, password, rememberMe);
      } catch (err: unknown) {
        const msg = err instanceof Error && err.message ? err.message : 'Login failed';
        setInternalError(msg);
      } finally {
        setSubmitting(false);
      }
    }
  };

  return (
    <div className="min-h-screen bg-nvr-bg text-nvr-text flex flex-col items-center justify-center p-4 relative transition-colors duration-200">
      {/* Subtle Night/Light Mode Toggle */}
      <button
        type="button"
        onClick={toggleTheme}
        aria-label={theme === 'dark' ? 'Switch to Light Mode' : 'Switch to Night Mode'}
        title={theme === 'dark' ? 'Switch to Light Mode' : 'Switch to Night Mode'}
        className="absolute top-4 right-4 inline-flex items-center gap-1.5 px-3 py-1.5 rounded-inputs bg-nvr-surface border border-nvr-border text-xs font-medium text-nvr-muted hover:text-nvr-text hover:border-nvr-accent/60 transition-colors cursor-pointer"
      >
        {theme === 'dark' ? (
          <>
            <Sun className="w-3.5 h-3.5 text-nvr-warn" />
            <span>Light Mode</span>
          </>
        ) : (
          <>
            <Moon className="w-3.5 h-3.5 text-nvr-accent" />
            <span>Night Mode</span>
          </>
        )}
      </button>

      {/* NVR Brand Header */}
      <div className="mb-6 text-center">
        <div className="inline-flex items-center justify-center w-14 h-14 rounded-cards bg-nvr-surface border border-nvr-border shadow-sm mb-3 relative">
          <div className="absolute inset-0 rounded-cards bg-nvr-accent/15 blur-md pointer-events-none" />
          <Radio className="w-7 h-7 text-nvr-accent relative z-10" />
        </div>
        <h1 className="text-xl font-semibold tracking-wide text-nvr-text uppercase">
          SDR <span className="text-nvr-accent">RECORDER</span>
        </h1>
        <p className="text-xs text-nvr-muted mt-1">
          Radio Communications Recording &amp; Monitoring
        </p>
      </div>

      {/* Dahua/Hikvision Surveillance Login Card */}
      <div
        data-testid="nvr-login-card"
        className="w-full max-w-sm bg-nvr-surface border border-nvr-border border-t-2 border-t-nvr-accent rounded-cards p-6 sm:p-7 shadow-sm"
      >
        <div className="flex items-center justify-between pb-4 mb-5 border-b border-nvr-border">
          <div>
            <h2 className="text-base font-semibold text-nvr-text">Operator Sign In</h2>
            <p className="text-xs text-nvr-muted mt-0.5">
              Authenticate to access the NVR console
            </p>
          </div>
          <div className="p-2 rounded-inputs bg-nvr-elevated border border-nvr-border text-nvr-accent">
            <Shield className="w-4 h-4" />
          </div>
        </div>

        {displayError && (
          <div
            role="alert"
            className="mb-4 flex items-start gap-2.5 p-3 rounded-inputs bg-nvr-rec/10 border border-nvr-rec/40 text-nvr-rec text-xs"
          >
            <AlertCircle className="w-4 h-4 shrink-0 mt-0.5" />
            <span className="leading-tight">{displayError}</span>
          </div>
        )}

        <form method="post" noValidate onSubmit={handleSubmit} className="space-y-4">
          <div>
            <label
              htmlFor="username"
              className="block text-xs font-medium text-nvr-muted mb-1.5"
            >
              Username
            </label>
            <div className="relative">
              <div className="absolute inset-y-0 left-0 pl-3 flex items-center pointer-events-none text-nvr-muted">
                <UserIcon className="w-4 h-4" />
              </div>
              <input
                id="username"
                name="username"
                type="text"
                value={username}
                onChange={(e) => setUsername(e.target.value)}
                placeholder="Enter username"
                autoComplete="username"
                required
                className="w-full pl-9 pr-3 py-2 bg-nvr-bg border border-nvr-border rounded-inputs text-sm text-nvr-text placeholder-nvr-muted/60 focus:border-nvr-accent focus:outline-none transition-colors"
              />
            </div>
          </div>

          <div>
            <label
              htmlFor="password"
              className="block text-xs font-medium text-nvr-muted mb-1.5"
            >
              Password
            </label>
            <div className="relative">
              <div className="absolute inset-y-0 left-0 pl-3 flex items-center pointer-events-none text-nvr-muted">
                <Lock className="w-4 h-4" />
              </div>
              <input
                id="password"
                name="password"
                type="password"
                value={password}
                onChange={(e) => setPassword(e.target.value)}
                placeholder="Enter password"
                autoComplete="current-password"
                required
                className="w-full pl-9 pr-3 py-2 bg-nvr-bg border border-nvr-border rounded-inputs text-sm text-nvr-text placeholder-nvr-muted/60 focus:border-nvr-accent focus:outline-none transition-colors"
              />
            </div>
          </div>

          <div className="flex items-center justify-between pt-0.5">
            <label
              htmlFor="remember-me"
              className="inline-flex items-center gap-2 text-xs text-nvr-muted hover:text-nvr-text cursor-pointer select-none"
            >
              <input
                id="remember-me"
                type="checkbox"
                checked={rememberMe}
                onChange={(e) => setRememberMe(e.target.checked)}
                className="w-3.5 h-3.5 rounded border border-nvr-border bg-nvr-bg accent-nvr-accent cursor-pointer"
              />
              <span>Remember me</span>
            </label>
            <span className="text-[11px] font-mono text-nvr-muted">NVR AUTH</span>
          </div>

          <button
            type="submit"
            disabled={isLoading || submitting}
            className="w-full mt-2 py-2.5 px-4 bg-nvr-accent text-white font-medium text-sm rounded-buttons hover:bg-nvr-accent/90 active:scale-[0.99] transition-all flex items-center justify-center gap-2 disabled:opacity-50 disabled:cursor-not-allowed cursor-pointer"
          >
            <span>{isLoading || submitting ? 'Signing In...' : 'Sign In'}</span>
            {!isLoading && !submitting && <LogIn className="w-4 h-4" />}
          </button>
        </form>
      </div>

      <div className="mt-6 text-[11px] text-nvr-muted font-mono tracking-wide">
        v2.0.0 · Continuous Radio Monitoring &amp; Archiving System
      </div>
    </div>
  );
};
