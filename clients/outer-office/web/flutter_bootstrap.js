// The public ai6.cfg beside this page is asked for here, before anything else, and the app reads
// the same answer from window.ooConfig instead of asking again: one request per load. It resolves
// to the HTTP status (0 when unreachable), text and content type, and never rejects.
window.ooConfig = fetch('ai6.cfg', {cache: 'no-cache'}).then(
  async (response) => ({status: response.status, text: response.ok ? await response.text() : '',
    contentType: response.headers.get('content-type')}),
  () => ({status: 0, text: '', contentType: null}),
);

window.ooLoadBrowserNoise = () => import('./coqui_peer_noise.js');

{{flutter_js}}
{{flutter_build_config}}

// Where the engine may fetch from, by the `[oo.assets] cdn` of the public ai6.cfg beside this
// page, which `ai6 config public` writes. The engine reads it before the app starts, so this file,
// not the app, reads that one key. "none" (the default) loads nothing from another origin:
// CanvasKit from canvaskit/ and fallback glyph fonts from assets/fonts/fallback/, which
// tool/cdn_files.dart fills. "fonts" takes fallback fonts from Google Fonts; "all" also takes the
// engine from Flutter's CDN.
const ooOrigins = {
  "none": {"canvasKitBaseUrl": "canvaskit/", "fontFallbackBaseUrl": "assets/fonts/fallback/"},
  "fonts": {"canvasKitBaseUrl": "canvaskit/"},
  "all": {}
};

// The `cdn` value of `[oo.assets]`, in the formats ai6.cfg takes: JSON after a `#!json` line, YAML
// after `#!yaml`, TOML otherwise. Anything unreadable is "none".
async function ooCdn() {
  const answer = await window.ooConfig;
  if (answer.status !== 200) return 'none';
  const text = answer.text;
  const mediaType = answer.contentType?.split(';')[0].trim().toLowerCase();
  if (mediaType === 'text/html' || mediaType === 'application/xhtml+xml' || text.trimStart().startsWith('<')) return 'none';
  const lines = text.split(/\r?\n/);
  const first = lines[0].trim();
  let value = null;
  try {
    if (first === '#!json') {
      value = JSON.parse(lines.slice(1).join('\n'))?.oo?.assets?.cdn;
    } else if (first === '#!yaml') {
      // Three levels by their indentation: oo:, then assets:, then cdn:.
      let section = false;
      let table = null;
      for (const line of lines.slice(1)) {
        if (/^\S/.test(line)) { section = /^oo:\s*(#.*)?$/.test(line); table = null; continue; }
        const indent = line.search(/\S/);
        if (!section || indent < 0) continue;
        if (table === null || indent <= table.indent) {
          table = /^\s+assets:\s*(#.*)?$/.test(line) ? {indent} : null;
          continue;
        }
        const match = line.match(/^\s+cdn:\s*["']?(\w+)["']?\s*(#.*)?$/);
        if (match) value = match[1];
      }
    } else {
      let table = '';
      for (const line of lines) {
        const header = line.match(/^\s*\[([^\]]+)\]\s*(#.*)?$/);
        if (header) table = header[1].trim();
        const match = table === 'oo.assets' && line.match(/^\s*cdn\s*=\s*"(\w+)"\s*(#.*)?$/);
        if (match) value = match[1];
      }
    }
  } catch (_) {
    value = null;
  }
  if (value in ooOrigins) return value;
  if (value != null) console.warn('ai6.cfg: [oo.assets] cdn is not none, fonts or all; using none');
  return 'none';
}

// Starts the engine with caney's start (caney_bootstrap.js, loaded before this file), which also
// decides whether the browser's windows are views of the running app and leaves why not for the
// app (`window.caneyViewsReason`). The origins above go to it as its `config`; for "fonts" and
// "all" the page also opts into Flutter's CDN defaults, which caney's own would otherwise fill.
function ooStart(cdn) {
  if (cdn !== 'none') {
    const source = document.createElement('meta');
    source.name = 'caney-engine-source';
    source.content = 'cdn';
    document.head.append(source);
  }
  caneyStart({config: ooOrigins[cdn]});
}

// A start that failed leaves the splash up, so the splash says so and offers a reload; caney's start
// catches nothing. An engine that does not load rejects a promise; an app script that is missing or
// throws is an `error` event, which a script element's own does not bubble. The splash's next step
// writes over the words, so each failure writes them again; the first frame takes the splash away.
function ooStartFailed() {
  const text = document.querySelector('#caney-splash .caney-splash-text');
  if (!text || text.querySelector('button')) return;
  text.textContent = 'Outer Office could not start. Reload this page to try again.';
  text.setAttribute('aria-live', 'assertive');
  const reload = document.createElement('button');
  reload.type = 'button';
  reload.textContent = 'Reload page';
  reload.addEventListener('click', () => window.location.reload());
  text.append(' ', reload);
}
window.addEventListener('unhandledrejection', ooStartFailed);
window.addEventListener('error', (event) => {
  if (event instanceof ErrorEvent || event.target instanceof HTMLScriptElement) ooStartFailed();
}, {capture: true});

ooCdn().then(ooStart);
