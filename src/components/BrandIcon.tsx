import { useId } from "react";

interface BrandIconProps {
  className?: string;
}

/**
 * Redesigned LexBuddy minimalist icon: open dictionary pages + subtle AI sparkle.
 */
export function BrandIcon({ className = "w-5 h-5" }: BrandIconProps) {
  const uid = useId();
  const bgId = `${uid}-bg`;
  const sparkId = `${uid}-spark`;

  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      viewBox="0 0 256 256"
      className={className}
      aria-hidden="true"
    >
      <defs>
        <linearGradient id={bgId} x1="12%" y1="8%" x2="88%" y2="92%">
          <stop offset="0%" stopColor="var(--accent)" />
          <stop offset="100%" stopColor="var(--accent-end, #6366f1)" />
        </linearGradient>
        <linearGradient id={sparkId} x1="0%" y1="0%" x2="100%" y2="100%">
          <stop offset="0%" stopColor="#FEF08A" />
          <stop offset="100%" stopColor="#FBBF24" />
        </linearGradient>
      </defs>
      <rect x="10" y="10" width="236" height="236" rx="58" fill={`url(#${bgId})`} />
      {/* Left page */}
      <path
        d="M124 88 C102 74, 68 74, 50 84 C45 87, 42 92, 42 98 L42 178 C42 184, 48 188, 54 185 C74 176, 102 176, 124 190 Z"
        fill="#FFFFFF"
      />
      {/* Right page */}
      <path
        d="M132 88 C154 74, 188 74, 206 84 C211 87, 214 92, 214 98 L214 178 C214 184, 208 188, 202 185 C182 176, 154 176, 132 190 Z"
        fill="#F1F5F9"
      />
      {/* Spine */}
      <rect x="124" y="88" width="8" height="102" rx="4" fill="#0F172A" fillOpacity="0.18" />
      {/* Subtle text strokes */}
      <path
        d="M64 115 C79 111, 95 112, 108 118"
        stroke="var(--accent)"
        strokeOpacity="0.45"
        strokeWidth="8"
        strokeLinecap="round"
        fill="none"
      />
      <path
        d="M64 138 C79 134, 95 135, 108 141"
        stroke="var(--accent)"
        strokeOpacity="0.28"
        strokeWidth="8"
        strokeLinecap="round"
        fill="none"
      />
      <path
        d="M148 138 C162 135, 178 134, 192 138"
        stroke="var(--accent)"
        strokeOpacity="0.42"
        strokeWidth="8"
        strokeLinecap="round"
        fill="none"
      />
      {/* 4-point sparkle */}
      <path
        d="M180 42 C182 58, 187 63, 203 65 C187 67, 182 72, 180 88 C178 72, 173 67, 157 65 C173 63, 178 58, 180 42 Z"
        fill={`url(#${sparkId})`}
      />
      <circle cx="152" cy="49" r="6" fill="#FEF08A" fillOpacity="0.92" />
    </svg>
  );
}
