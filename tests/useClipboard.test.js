import { afterEach, beforeEach, describe, expect, mock, test } from 'bun:test';
import { createRenderer, nextTick, ref } from 'vue';
import { loadVueComponent, renderer as appRenderer } from './helpers/vueSfc.js';

let currentStore;
let timers;
let nextTimerId;
let clearTimeoutMock;
let originalSetTimeout;
let originalClearTimeout;
let originalNavigatorDescriptor;
let clipboardText;
let clipboardWrites;

mock.module('../src/store.js', () => ({
    SETTING_LIMITS: {
        backupDepth: { min: 1, max: 20, defaultValue: 3 },
    },
    clampNumberSetting: (value, { min, max, defaultValue }) => {
        const number = Number(value);
        if (!Number.isFinite(number)) return defaultValue;
        return Math.min(max, Math.max(min, Math.trunc(number)));
    },
    useStore: () => currentStore,
}));

const { useClipboard, clearManagedClipboard } =
    await import('../src/composables/useClipboard.js');

const renderer = createRenderer({
    patchProp() {},
    insert(child, parent) {
        parent.children ||= [];
        parent.children.push(child);
    },
    remove() {},
    createElement(type) {
        return { type };
    },
    createText(text) {
        return { text };
    },
    createComment(text) {
        return { comment: text };
    },
    setText(node, text) {
        node.text = text;
    },
    setElementText(node, text) {
        node.text = text;
    },
    parentNode() {
        return null;
    },
    nextSibling() {
        return null;
    },
});

function mountClipboard() {
    let api;
    const app = renderer.createApp({
        setup() {
            api = useClipboard();
            return () => null;
        },
    });
    app.mount({});
    return { api, unmount: () => app.unmount() };
}

beforeEach(async () => {
    currentStore = { clipboardTimeout: 30 };
    timers = [];
    nextTimerId = 1;
    clipboardText = '';
    clipboardWrites = [];

    originalSetTimeout = globalThis.setTimeout;
    originalClearTimeout = globalThis.clearTimeout;
    originalNavigatorDescriptor = Object.getOwnPropertyDescriptor(
        globalThis,
        'navigator',
    );

    globalThis.setTimeout = mock((callback, delay) => {
        const id = nextTimerId++;
        timers.push({ id, callback, delay });
        return id;
    });
    clearTimeoutMock = mock(() => {});
    globalThis.clearTimeout = clearTimeoutMock;

    Object.defineProperty(globalThis, 'navigator', {
        configurable: true,
        value: {
            clipboard: {
                readText: mock(async () => clipboardText),
                writeText: mock(async (text) => {
                    clipboardText = text;
                    clipboardWrites.push(text);
                }),
            },
        },
    });

    await clearManagedClipboard();
});

afterEach(async () => {
    await clearManagedClipboard();

    globalThis.setTimeout = originalSetTimeout;
    globalThis.clearTimeout = originalClearTimeout;

    if (originalNavigatorDescriptor) {
        Object.defineProperty(
            globalThis,
            'navigator',
            originalNavigatorDescriptor,
        );
    } else {
        delete globalThis.navigator;
    }
});

describe('useClipboard', () => {
    for (const mode of [
        'quit',
        'close',
        'hide',
        'guarded quit',
        'close anyway',
        'foreign',
    ]) {
        test(`real clipboard cleanup on ${mode}`, async () => {
            let closeRequested;
            let quitRequested;
            let finish;
            let atExit;
            const mac = mode === 'hide';
            const guarded = mode === 'guarded quit' || mode === 'close anyway';
            const { api, unmount } = mountClipboard();
            const App = await loadVueComponent('src/App.vue', {
                'vue-router': { useRouter: () => ({}) },
                './store.js': { useStore: () => ({ db: {} }) },
                './composables/useAutoLock.js': { useAutoLock() {} },
                './composables/useDatabaseActions.js': {
                    useDatabaseActions: () => ({
                        isSaving: ref(false),
                        hasUnsavedChanges: ref(false),
                    }),
                },
                './teardownGuard.js': {
                    teardownPageHandler: () =>
                        guarded
                            ? (complete) => {
                                  finish = complete;
                                  return true;
                              }
                            : null,
                },
                './composables/usePlatform.js': {
                    usePlatform: () => ({ isMac: ref(mac) }),
                },
                './components/ToastHost.vue': {
                    default: { render: () => null },
                },
                '@tauri-apps/api/core': {
                    invoke: async () => {
                        atExit = clipboardText;
                    },
                },
                '@tauri-apps/api/event': {
                    listen: async (_, callback) => {
                        quitRequested = callback;
                        return () => {};
                    },
                },
                '@tauri-apps/api/window': {
                    getCurrentWindow: () => ({
                        onCloseRequested: async (callback) => {
                            closeRequested = callback;
                            return () => {};
                        },
                        destroy: async () => {
                            atExit = clipboardText;
                        },
                        hide: async () => {
                            atExit = clipboardText;
                        },
                    }),
                },
            });
            const app = appRenderer.createApp(App);
            app.component('RouterView', { render: () => null });
            app.mount({ type: 'root', children: [] });
            await nextTick();
            await Promise.resolve();
            await api.copy('fixture-secret', null, { autoClear: true });
            if (mode === 'foreign') clipboardText = 'new unrelated value';
            if (mode === 'close' || mac)
                await closeRequested({ preventDefault() {} });
            else await quitRequested();
            if (guarded) {
                expect(atExit).toBeUndefined();
                expect(clipboardText).toBe('fixture-secret');
                await finish();
            }
            expect(atExit).toBe(
                mac
                    ? 'fixture-secret'
                    : mode === 'foreign'
                      ? 'new unrelated value'
                      : '',
            );
            app.unmount();
            unmount();
        });
    }

    for (const cleanup of ['timer', 'lock']) {
        test(`a newer secret survives a delayed old read and is cleared by ${cleanup}`, async () => {
            const { api, unmount } = mountClipboard();
            await api.copy('old', null, { autoClear: true });
            const oldTimer = timers.at(-1);
            let resolveRead;
            navigator.clipboard.readText = mock(
                () =>
                    new Promise((resolve) => {
                        resolveRead = resolve;
                    }),
            );
            const oldClear = oldTimer.callback();
            await api.copy('new', null, { autoClear: true });
            resolveRead('old');
            await oldClear;
            expect(clipboardText).toBe('new');
            expect(clipboardWrites).not.toContain('');
            navigator.clipboard.readText = mock(async () => clipboardText);
            if (cleanup === 'timer') await timers.at(-1).callback();
            else await clearManagedClipboard();
            expect(clipboardText).toBe('');
            unmount();
        });

        test(`a newer secret waits for an old clear write and remains tracked for ${cleanup}`, async () => {
            const { api, unmount } = mountClipboard();
            await api.copy('old', null, { autoClear: true });
            let releaseClear;
            let started;
            const clearStarted = new Promise((resolve) => {
                started = resolve;
            });
            navigator.clipboard.writeText = mock(async (text) => {
                if (text === '') {
                    started();
                    await new Promise((resolve) => {
                        releaseClear = resolve;
                    });
                }
                clipboardText = text;
                clipboardWrites.push(text);
            });
            const oldClear = timers.at(-1).callback();
            await clearStarted;
            const copy = api.copy('new', null, { autoClear: true });
            expect(clipboardText).toBe('old');
            releaseClear();
            await oldClear;
            await copy;
            expect(clipboardText).toBe('new');
            navigator.clipboard.writeText = mock(async (text) => {
                clipboardText = text;
            });
            if (cleanup === 'timer') await timers.at(-1).callback();
            else await clearManagedClipboard();
            expect(clipboardText).toBe('');
            unmount();
        });
    }

    test('lock retries for a secret copied while its clipboard read is pending', async () => {
        const { api, unmount } = mountClipboard();
        await api.copy('old', null, { autoClear: true });
        let release;
        let first = true;
        navigator.clipboard.readText = mock(() => {
            if (first) {
                first = false;
                return new Promise((resolve) => {
                    release = resolve;
                });
            }
            return Promise.resolve(clipboardText);
        });
        const lock = clearManagedClipboard();
        await Promise.resolve();
        await api.copy('new', null, { autoClear: true });
        release('old');
        await lock;
        expect(clipboardText).toBe('');
        unmount();
    });

    test('lock waits for a pending copy and clears it', async () => {
        const { api, unmount } = mountClipboard();
        let release;
        navigator.clipboard.writeText = mock(async (text) => {
            if (text === 'new')
                await new Promise((resolve) => {
                    release = resolve;
                });
            clipboardText = text;
        });
        const copy = api.copy('new', null, { autoClear: true });
        const lock = clearManagedClipboard();
        release();
        await copy;
        await lock;
        expect(clipboardText).toBe('');
        unmount();
    });

    test('failed newer copy leaves the old secret tracked and its timer effective', async () => {
        const { api, unmount } = mountClipboard();
        await api.copy('old', null, { autoClear: true });
        navigator.clipboard.writeText = mock(async (text) => {
            if (text === 'new') throw new Error('copy failed');
            clipboardText = text;
        });
        expect(await api.copy('new', null, { autoClear: true })).toBe(false);
        await timers.at(-1).callback();
        expect(clipboardText).toBe('');
        unmount();
    });

    test('new nonsecret copy invalidates the old timer even with identical text', async () => {
        const { api, unmount } = mountClipboard();
        await api.copy('same', null, { autoClear: true });
        const oldTimer = timers.at(-1);
        await api.copy('same');
        await oldTimer.callback();
        await clearManagedClipboard();
        expect(clipboardText).toBe('same');
        unmount();
    });

    test('keeps the auto-clear timer alive after the component unmounts', async () => {
        const { api, unmount } = mountClipboard();

        await api.copy('secret-password', 'password', { autoClear: true });

        const toastTimer = timers.find((timer) => timer.delay === 1500);
        const clearTimer = timers.find((timer) => timer.delay === 30_000);
        expect(toastTimer).toBeTruthy();
        expect(clearTimer).toBeTruthy();
        expect(clipboardText).toBe('secret-password');

        unmount();

        expect(clearTimeoutMock).toHaveBeenCalledWith(toastTimer.id);
        expect(clearTimeoutMock).not.toHaveBeenCalledWith(clearTimer.id);

        await clearTimer.callback();

        expect(clipboardText).toBe('');
        expect(clipboardWrites).toContain('');
    });

    test('preserves the clipboard when it cannot be read and retries later', async () => {
        const { api, unmount } = mountClipboard();
        await api.copy('secret-password', null, { autoClear: true });

        // A failed read cannot distinguish our secret from a newer value.
        navigator.clipboard.readText = mock(async () => {
            throw new Error('Document is not focused');
        });

        const clearTimer = timers.find((timer) => timer.delay === 30_000);
        await clearTimer.callback();

        expect(clipboardWrites).not.toContain('');
        navigator.clipboard.readText = mock(async () => clipboardText);
        await clearManagedClipboard();
        expect(clipboardText).toBe('');
        unmount();
    });

    test('keeps tracking the secret when clearing fails so a later lock retries', async () => {
        const { api, unmount } = mountClipboard();
        await api.copy('secret-password', null, { autoClear: true });

        navigator.clipboard.writeText = mock(async () => {
            throw new Error('Clipboard write blocked');
        });

        const clearTimer = timers.find((timer) => timer.delay === 30_000);
        await clearTimer.callback();
        expect(clipboardText).toBe('secret-password');

        // Writing works again (e.g. the window regained focus) — locking the
        // database must still be able to wipe the value.
        navigator.clipboard.writeText = mock(async (text) => {
            clipboardText = text;
            clipboardWrites.push(text);
        });
        await clearManagedClipboard();

        expect(clipboardText).toBe('');
        unmount();
    });

    test('tracks protected copies even when timed auto-clear is disabled so lock can clear them', async () => {
        currentStore.clipboardTimeout = 0;
        const { api, unmount } = mountClipboard();

        await api.copy('secret-password', null, { autoClear: true });

        expect(timers).toHaveLength(0);
        expect(clipboardText).toBe('secret-password');

        unmount();
        await clearManagedClipboard();

        expect(clipboardText).toBe('');
    });
});
