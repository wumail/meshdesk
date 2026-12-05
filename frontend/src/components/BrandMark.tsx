export function BrandMark({ size = 20, className }: { size?: number; className?: string }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 32 32"
      fill="none"
      xmlns="http://www.w3.org/2000/svg"
      className={className}
      aria-hidden="true"
    >
      <defs>
        <linearGradient id="mesh-bg" x1="16" y1="2" x2="16" y2="30" gradientUnits="userSpaceOnUse">
          <stop offset="0" stopColor="#1b212e" />
          <stop offset="1" stopColor="#0d1017" />
        </linearGradient>
        <linearGradient id="mesh-seam" x1="16" y1="7" x2="16" y2="25" gradientUnits="userSpaceOnUse">
          <stop offset="0" stopColor="#3b82f6" />
          <stop offset="1" stopColor="#10b981" />
        </linearGradient>
      </defs>
      <rect
        x="1.5"
        y="1.5"
        width="29"
        height="29"
        rx="7.5"
        fill="url(#mesh-bg)"
        stroke="rgba(255,255,255,0.14)"
        strokeWidth="1"
      />
      <rect
        x="5.5"
        y="8.5"
        width="9.5"
        height="13.5"
        rx="2"
        fill="rgba(59,130,246,0.16)"
        stroke="#60a5fa"
        strokeOpacity="0.72"
        strokeWidth="1.2"
      />
      <rect
        x="17"
        y="6.5"
        width="9.5"
        height="17.5"
        rx="2"
        fill="rgba(16,185,129,0.15)"
        stroke="#34d399"
        strokeOpacity="0.78"
        strokeWidth="1.2"
      />
      <path d="M16 7.5V23.5" stroke="url(#mesh-seam)" strokeWidth="1.4" strokeLinecap="round" />
      <path
        d="M13.5 12.2L20.5 16.2L17.4 17.2L18.8 19.8L17.3 20.6L15.9 18L13.5 19.7V12.2Z"
        fill="#f8fafc"
        stroke="#0b0d12"
        strokeWidth="0.65"
        strokeLinejoin="round"
      />
    </svg>
  );
}
