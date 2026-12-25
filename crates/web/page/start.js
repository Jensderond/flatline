// Starts the page, and says so when that can't be done.

const start = document.querySelector('#start');
let failed = false;

function say(title, words, detail) {
    const line = (tag, text) => Object.assign(document.createElement(tag), { textContent: text });
    start.replaceChildren(line('h1', title), line('p', words));
    if (detail) start.append(line('code', detail));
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
    const error = document.querySelector('[data-rune-error]');
    if (error) cannotDraw(error.textContent);
}).observe(document.body, { childList: true });

const slow = setTimeout(() => say('Flatline is still starting', 'If this stays, load the page again.'), 8000);

async function run() {
    if (typeof WebAssembly !== 'object') {
        return fail('Flatline needs WebAssembly', 'It is off or not supported here. Turn it on, or try a current version of Chrome or Safari.');
    }
    globalThis.FLATLINE_LIVE = new URL('live', import.meta.url).pathname;
    const { default: init } = await import('./app.js');
    await init();
    if (!failed) start.replaceChildren();
    setTimeout(() => document.querySelector('canvas') ?? cannotDraw(), 2000);
}

run()
    .catch(error => fail('Flatline can’t start',
        'Load this page again. If that doesn’t help, try a current version of Chrome or Safari.', String(error)))
    .finally(() => clearTimeout(slow));
