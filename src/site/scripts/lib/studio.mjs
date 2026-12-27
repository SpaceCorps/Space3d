// Where Space3d Studio lives: the ONE place the site knows its address.
// Pages and templates write @STUDIO_URL@ (for example href="@STUDIO_URL@/#/signup") and the build swaps
// it in (the studio-url plugin in vite.config.ts, which also runs in `vp dev`), so a custom domain
// later is a one-line change here. Never write the address into a page.
export const STUDIO_URL = "https://space3d-studio.sliplane.app";
// The deep links the Studio app honours (hash routes).
export const STUDIO_LOGIN = `${STUDIO_URL}/#/login`;
export const STUDIO_SIGNUP = `${STUDIO_URL}/#/signup`;
