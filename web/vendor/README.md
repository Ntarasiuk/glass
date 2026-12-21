# Vendored

Copied as is from npm (no build step), source map comments removed:

- `xterm.mjs`, `xterm.css`: [@xterm/xterm](https://github.com/xtermjs/xterm.js) 6.0.0 (`lib/xterm.mjs`, `css/xterm.css`)
- `addon-fit.mjs`: @xterm/addon-fit 0.11.0 (`lib/addon-fit.mjs`)

MIT licensed; see `LICENSE-xterm`. Loaded only when the terminal is opened.
- `ui-sdk/`: [@ui-sdk/web](https://ui-sdk.dev) 0.1.0-beta.23 (`browser/`): `web.js` loads each component from `web/` the first time its tag appears; `web.css` is its default look. One local change, to redo on update: `web.js` catches a component that fails to load (dropped connection) and tries again the next time its tag appears. MIT licensed; see `LICENSE-ui-sdk`.
