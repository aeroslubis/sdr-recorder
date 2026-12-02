/**
 * Format a frequency in Hz as a MHz string with the requested decimal precision.
 */
export function formatFreqMHz(hz: number, decimals = 3): string {
  return (hz / 1_000_000).toFixed(decimals);
}
