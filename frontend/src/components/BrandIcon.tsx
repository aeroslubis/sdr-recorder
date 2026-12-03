import React from 'react';

export interface BrandIconProps {
  className?: string;
}

/**
 * Concept 1 ("Antenna + REC Pulse") brand SVG on a transparent background.
 * Tower mast uses `currentColor` so it adapts cleanly across Night and Light themes.
 */
export const BrandIcon: React.FC<BrandIconProps> = ({ className = 'w-5 h-5' }) => {
  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      viewBox="0 0 64 64"
      fill="none"
      data-testid="brand-icon"
      aria-hidden="true"
      className={className}
    >
      {/* Top-right NVR REC indicator */}
      <circle cx="51.5" cy="12.5" r="4.5" fill="#ef4444" />
      {/* RF wave arcs */}
      <path
        d="M 24.8 16.8 A 10.2 10.2 0 0 0 24.8 31.2"
        stroke="#0ea5e9"
        strokeWidth="3.6"
        strokeLinecap="round"
      />
      <path
        d="M 39.2 16.8 A 10.2 10.2 0 0 1 39.2 31.2"
        stroke="#0ea5e9"
        strokeWidth="3.6"
        strokeLinecap="round"
      />
      <path
        d="M 19.6 11.6 A 17.5 17.5 0 0 0 19.6 36.4"
        stroke="#0088cc"
        strokeWidth="3.6"
        strokeLinecap="round"
      />
      <path
        d="M 44.4 11.6 A 17.5 17.5 0 0 1 44.4 36.4"
        stroke="#0088cc"
        strokeWidth="3.6"
        strokeLinecap="round"
      />
      {/* RF emitter core */}
      <circle cx="32" cy="24" r="4.2" fill="#0ea5e9" />
      <circle cx="32" cy="24" r="1.8" fill="#e0f2fe" />
      {/* Antenna mast & base */}
      <path d="M 30 30 L 34 30 L 36.4 51.5 L 27.6 51.5 Z" fill="currentColor" />
      <rect x="21.5" y="51.5" width="21" height="4.5" rx="2.25" fill="currentColor" />
    </svg>
  );
};
