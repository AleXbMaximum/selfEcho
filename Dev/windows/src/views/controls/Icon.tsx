import type { ReactNode } from "react";
import type { Platform } from "../../bindings";

const paths = {
  chat: <path d="M2 3h12v8H7l-3 2.5V11H2z" />,
  image: (
    <>
      <rect x="2" y="3" width="12" height="10" rx="1" />
      <path d="m2.5 11.5 3.5-3.5 2.5 2.5 2-2 3 3" />
    </>
  ),
  folder: <path d="M1.8 12.5v-9h4l1.5 1.8h6.9v7.2z" />,
  file: <path d="M4 1.8h5l3.2 3.2v9.2H4zM9 1.8V5h3.2" />,
  pdf: <path d="M4 1.8h5l3.2 3.2v9.2H4zM9 1.8V5h3.2M6 8.5h4M6 10.5h4M6 12.5h2.5" />,
  video: (
    <>
      <rect x="1.8" y="3.5" width="12.4" height="9" rx="1" />
      <path d="M6.8 6.2v3.6L9.9 8z" />
    </>
  ),
  play: <path d="M5.5 3.2v9.6L13 8z" fill="currentColor" />,
  more: <path d="M3.5 8h.01M8 8h.01M12.5 8h.01" strokeWidth="2.4" />,
  sendTo: <path d="M9.5 3.5 13 7l-3.5 3.5M13 7H6.5A3.5 3.5 0 0 0 3 10.5V13" />,
  transfer: <path d="M5 13V3M2.6 5.4 5 3l2.4 2.4M11 3v10M8.6 10.6 11 13l2.4-2.4" />,
  clock: (
    <>
      <circle cx="8" cy="8" r="6.2" />
      <path d="M8 4.8V8l2.2 1.4" />
    </>
  ),
  drive: (
    <>
      <rect x="1.8" y="4.5" width="12.4" height="7" rx="1.2" />
      <path d="M4.3 8h.01M11.7 8H9.5" />
    </>
  ),
  shield: <path d="M8 1.8 13 3.6v4c0 3.2-2.1 5.4-5 6.6-2.9-1.2-5-3.4-5-6.6v-4zM8 5.5v3M8 10.5v.01" />,
  plus: <path d="M8 3v10M3 8h10" />,
  settings: (
    <>
      <circle cx="8" cy="8" r="2" />
      <path d="M6.9 1.8h2.2l.4 1.7 1.3.7 1.6-.6 1.1 1.9-1.3 1.2v1.5l1.3 1.2-1.1 1.9-1.6-.6-1.3.7-.4 1.7H6.9l-.4-1.7-1.3-.7-1.6.6-1.1-1.9 1.3-1.2V6.7L2.5 5.5l1.1-1.9 1.6.6 1.3-.7z" />
    </>
  ),
  search: (
    <>
      <circle cx="7" cy="7" r="4.2" />
      <path d="m10.2 10.2 3.6 3.6" />
    </>
  ),
  attach: <path d="M12.5 7.2 7.6 12a2.8 2.8 0 0 1-4-4l5-5a1.9 1.9 0 0 1 2.7 2.7l-5 5a.9.9 0 0 1-1.3-1.3l4.4-4.4" />,
  send: <path d="M8 13V3M3.8 7.2 8 3l4.2 4.2" />,
  close: <path d="m4 4 8 8M12 4l-8 8" />,
  pin: <path d="M5.5 2h5l-.7 4.2 2.2 2.3H4l2.2-2.3zM8 8.5V14" />,
  pinned: (
    <>
      <path d="M5.5 2h5l-.7 4.2 2.2 2.3H4l2.2-2.3z" fill="currentColor" />
      <path d="M8 8.5V14" />
    </>
  ),
  text: <path d="M3.5 4V2.8h9V4M8 2.8v10.4M6.3 13.2h3.4" />,
  down: <path d="M8 3v10M3.8 8.8 8 13l4.2-4.2" />,
  recall: <path d="M6 2 2 6l4 4M2 6h8a4 4 0 0 1 0 8H6" />,
  copy: (
    <>
      <rect x="5.5" y="5.5" width="8" height="8.5" rx="1" />
      <path d="M3.5 10.5H3a1 1 0 0 1-1-1V3a1 1 0 0 1 1-1h5.5a1 1 0 0 1 1 1v.5" />
    </>
  ),
  check: <path d="m3.5 8.5 3 3 6-7" />,
  open: <path d="M9 2.5h4.5V7M13.5 2.5 7.5 8.5M12 9.5v3.5a.5.5 0 0 1-.5.5h-8a.5.5 0 0 1-.5-.5v-8a.5.5 0 0 1 .5-.5H7" />,
  reveal: (
    <>
      <path d="M1.8 12.5v-9h4l1.5 1.8h6.9v2.2" />
      <circle cx="10.5" cy="10.5" r="2.3" />
      <path d="m12.2 12.2 1.8 1.8" />
    </>
  ),
  warning: <path d="M8 2.2 14.3 13.3H1.7zM8 6.6v3.2M8 11.3v.3" />,
  info: (
    <>
      <circle cx="8" cy="8" r="6.2" />
      <path d="M8 7.2v4M8 4.9v.3" />
    </>
  ),
  pause: <path d="M6 3.5v9M10 3.5v9" />,
  drop: <path d="M8 10.5v-8M4.5 6 8 2.5 11.5 6M2.5 10v3.5h11V10" />,
  chevron: <path d="m4 6 4 4 4-4" />,
  mac: (
    <>
      <rect x="3" y="3.5" width="10" height="7" rx="1" />
      <path d="M1.5 12.5h13" />
    </>
  ),
  windows: (
    <>
      <rect x="2" y="2.5" width="12" height="8" rx="1" />
      <path d="M8 10.5v3M5 13.5h6" />
    </>
  ),
  iphone: (
    <>
      <rect x="4.5" y="1.5" width="7" height="13" rx="1.5" />
      <path d="M7.2 12.5h1.6" />
    </>
  ),
  other: (
    <>
      <rect x="1.5" y="3" width="9" height="7" rx="1" />
      <rect x="11" y="5" width="3.5" height="7.5" rx="1" />
      <path d="M4 12.5h5" />
    </>
  ),
  devices: (
    <>
      <rect x="1.5" y="2.5" width="9.5" height="7" rx="1" />
      <path d="M4 12.5h4.5" />
      <rect x="11.5" y="6" width="3" height="7" rx="1" />
    </>
  ),
} satisfies Record<string, ReactNode>;

export type IconName = keyof typeof paths;

/** Drawn on a 16-unit grid; always beside a label or inside a labelled control. */
export function Icon({ name, size = 16, className }: { name: IconName; size?: number; className?: string }) {
  return (
    <svg
      className={className ? `icon ${className}` : "icon"}
      width={size}
      height={size}
      viewBox="0 0 16 16"
      aria-hidden="true"
      focusable="false"
    >
      {paths[name]}
    </svg>
  );
}

export function PlatformIcon({ platform, size = 16 }: { platform: Platform; size?: number }) {
  return <Icon name={platform} size={size} className={`device-${platform}`} />;
}
