// Starts the page, and says so when that can't be done.

const start = document.querySelector('#start');
let failed = false;

function say(title, words, detail) {
    const line = (tag, text) => Object.assign(document.createElement(tag), { textContent: text });
    start.replaceChildren(line('h1', title), line('p', words));
    if (detail) start.append(line('code', detail));
    const reload = line('button', 'Reload');
    reload.addEventListener('click', () => location.reload());
    start.append(reload);
}

function fail(title, words, detail) {
    if (failed) return;
    failed = true;
    // Nothing of what was drawn before can still be trusted.
    for (const part of document.querySelectorAll('canvas, [data-rune-a11y], [data-rune-error]')) part.remove();
    document.title = 'Flatline';
    say(title, words, detail);
}

const cannotDraw = detail =>
    fail('Flatline can’t draw in this browser', 'Try a current version of Chrome or Safari.', detail);

// Rust stopped halfway. The console has the rest.
addEventListener('runepanic', event => {
    fail('Flatline stopped working', 'Load this page again to continue.', event.detail?.message);
});

// Without WebGPU Rune draws without the graphics card. This is for when it can't draw at all.
new MutationObserver(() => {
    keepKeys();
    const error = document.querySelector('[data-rune-error]');
    if (error) cannotDraw(error.textContent);
}).observe(document.body, { childList: true });

// Rune gives the focus back to the page when nothing in it has it. Here the keys still belong to Flatline then, unless
// Tab just took the focus to the browser.
let leaving = false;
addEventListener('keydown', event => { leaving = event.key === 'Tab' && !event.defaultPrevented; });
addEventListener('pointerdown', () => { leaving = false; }, true);

// The browser keeps all its shortcuts: Flatline has no key with cmd, ctrl or alt, but Rune holds back those that it doesn't
// know. Only copying and selecting text are Rune's.
const primary = navigator.platform.startsWith('Mac') ? 'metaKey' : 'ctrlKey';
addEventListener('keydown', event => {
    const { target, key, metaKey, ctrlKey, altKey, shiftKey } = event;
    if (!(target instanceof HTMLCanvasElement) || !(metaKey || ctrlKey || altKey)) return;
    if (['Meta', 'Control', 'Alt', 'Shift'].includes(key)) return;
    const isForText = event[primary] && metaKey !== ctrlKey && !altKey && !shiftKey && ['a', 'c'].includes(key.toLowerCase());
    if (!isForText) event.stopPropagation();
}, true);

function keepKeys() {
    const canvas = document.querySelector('canvas');
    if (!canvas || leaving || !document.hasFocus() || ![document.body, start].includes(document.activeElement)) return;
    // By way of another element, or Rune takes this for a Tab into the page and selects its first button.
    start.focus({ preventScroll: true });
    canvas.focus({ preventScroll: true });
}
for (const event of ['focusout', 'pointerup']) addEventListener(event, () => setTimeout(keepKeys));

const slow = setTimeout(() => say('Flatline is still starting', 'If this stays, load the page again.'), 8000);

// On a busy Mac a download can break off. Under another name, because a browser can remember that a script failed.
async function load(tries = 3) {
    for (let i = 1; ; i++) {
        try {
            const { default: init } = await import(i === 1 ? './app.js' : `./app.js?try=${i}`);
            return await init();
        } catch (error) {
            // Anything else goes wrong again.
            if (i === tries || !(error instanceof TypeError)) throw error;
            await new Promise(done => setTimeout(done, 300 * i));
        }
    }
}

async function run() {
    if (typeof WebAssembly !== 'object') {
        return fail('Flatline needs WebAssembly', 'It is off or not supported here. Turn it on, or try a current version of Chrome or Safari.');
    }
    globalThis.FLATLINE_LIVE = new URL('live', import.meta.url).pathname;
    await load();
    if (!failed) start.replaceChildren();
    setTimeout(() => document.querySelector('canvas') ?? cannotDraw(), 2000);
}

run()
    .catch(error => fail('Flatline can’t start',
        'Load this page again. If that doesn’t help, try a current version of Chrome or Safari.', String(error)))
    .finally(() => clearTimeout(slow));
