/**
 * True in the public landing-page build (`VITE_SITE=landing`, set by
 * `pnpm deploy:site`): sign-in links are hidden and /console goes home.
 */
export const landingOnly = import.meta.env.VITE_SITE === "landing"
