import { beforeEach, describe, expect, mock, test } from 'bun:test';
import { nextTick, ref } from 'vue';
import { loadVueComponent, renderer } from './helpers/vueSfc.js';

let store;
let actions;
let router;
let pageHandler;
let closeRequested;
let quitRequested;
let destroyWindow;
let hideWindow;
let isMac;
let invoke;
let unlistenClose;
let unlistenQuit;
let clearClipboard;

async function tick() {
    await Promise.resolve();
    await nextTick();
    await Promise.resolve();
}

async function mountApp() {
    const App = await loadVueComponent('src/App.vue', {
        'vue-router': { useRouter: () => router },
        './store.js': { useStore: () => store },
        './composables/useClipboard.js': {
            clearManagedClipboard: () => clearClipboard(),
        },
        './composables/useAutoLock.js': { useAutoLock: mock(() => {}) },
        './composables/useDatabaseActions.js': {
            useDatabaseActions: () => actions,
        },
        './teardownGuard.js': {
            teardownPageHandler: () => pageHandler,
        },
        './composables/usePlatform.js': {
            usePlatform: () => ({ isMac }),
        },
        // Only the teardown wiring is under test here; the toast host is a
        // sibling of the router view that wants a real `window` to listen on.
        './components/ToastHost.vue': { default: { render: () => null } },
        '@tauri-apps/api/core': {
            invoke: (...args) => invoke(...args),
        },
        '@tauri-apps/api/event': {
            listen: mock(async (event, handler) => {
                expect(event).toBe('kivarion:quit-requested');
                quitRequested = handler;
                return unlistenQuit;
            }),
        },
        '@tauri-apps/api/window': {
            getCurrentWindow: () => ({
                onCloseRequested: mock(async (handler) => {
                    closeRequested = handler;
                    return unlistenClose;
                }),
                destroy: (...args) => destroyWindow(...args),
                hide: (...args) => hideWindow(...args),
            }),
        },
    });
    const app = renderer.createApp(App);
    app.component('RouterView', { render: () => null });
    app.mount({ type: 'root', children: [] });
    await tick();
    return app;
}

beforeEach(() => {
    clearClipboard = mock(async () => {});
    store = { db: { id: 'open' } };
    actions = {
        isSaving: ref(false),
        hasUnsavedChanges: ref(false),
        saveDatabaseChanges: mock(async () => true),
    };
    router = { push: mock(async () => {}) };
    pageHandler = null;
    closeRequested = null;
    quitRequested = null;
    destroyWindow = mock(async () => {});
    hideWindow = mock(async () => {});
    isMac = ref(false);
    invoke = mock(async () => {});
    unlistenClose = mock(() => {});
    unlistenQuit = mock(() => {});
});

describe('application-level teardown guard', () => {
    test.each([false, true])(
        'waits for clipboard cleanup before quit (macOS: %s)',
        async (mac) => {
            isMac.value = mac;
            const cleanup = deferred();
            clearClipboard = mock(() => cleanup.promise);
            const app = await mountApp();
            const quitting = quitRequested();
            await tick();
            expect(clearClipboard).toHaveBeenCalledTimes(1);
            expect(invoke).not.toHaveBeenCalled();
            cleanup.resolve();
            await quitting;
            expect(invoke).toHaveBeenCalledWith('quit_app');
            app.unmount();
        },
    );

    test('prevents native close synchronously and waits for clipboard cleanup', async () => {
        const cleanup = deferred();
        clearClipboard = mock(() => cleanup.promise);
        const app = await mountApp();
        const event = { preventDefault: mock(() => {}) };
        const closing = closeRequested(event);
        expect(event.preventDefault).toHaveBeenCalledTimes(1);
        await tick();
        expect(destroyWindow).not.toHaveBeenCalled();
        cleanup.resolve();
        await closing;
        expect(destroyWindow).toHaveBeenCalledTimes(1);
        app.unmount();
    });

    test('registers one app-lifetime close and quit listener and removes both', async () => {
        const app = await mountApp();

        expect(closeRequested).toBeFunction();
        expect(quitRequested).toBeFunction();

        app.unmount();
        expect(unlistenClose).toHaveBeenCalledTimes(1);
        expect(unlistenQuit).toHaveBeenCalledTimes(1);
    });

    test('cleans the clipboard before closing a clean native window', async () => {
        const app = await mountApp();
        const event = { preventDefault: mock(() => {}) };

        await closeRequested(event);

        expect(event.preventDefault).toHaveBeenCalledTimes(1);
        expect(clearClipboard).toHaveBeenCalledTimes(1);
        expect(destroyWindow).toHaveBeenCalledTimes(1);
        app.unmount();
    });

    test('lets DatabasePage own a guarded close and supplies a non-recursive finish', async () => {
        let finish;
        pageHandler = mock((complete) => {
            finish = complete;
            return true;
        });
        const app = await mountApp();
        const event = { preventDefault: mock(() => {}) };

        await closeRequested(event);

        expect(pageHandler).toHaveBeenCalledTimes(1);
        expect(event.preventDefault).toHaveBeenCalledTimes(1);
        expect(destroyWindow).not.toHaveBeenCalled();

        await finish();
        expect(destroyWindow).toHaveBeenCalledTimes(1);
        app.unmount();
    });

    test('returns from Settings to DatabasePage before handing over unsaved work', async () => {
        actions.hasUnsavedChanges.value = true;
        const databasePageHandler = mock(() => true);
        router.push = mock(async () => {
            pageHandler = databasePageHandler;
        });
        const app = await mountApp();
        const event = { preventDefault: mock(() => {}) };

        await closeRequested(event);

        expect(router.push).toHaveBeenCalledWith({ name: 'database' });
        expect(databasePageHandler).toHaveBeenCalledTimes(1);
        expect(actions.saveDatabaseChanges).not.toHaveBeenCalled();
        expect(event.preventDefault).toHaveBeenCalledTimes(1);
        app.unmount();
    });

    test('falls back to flushing when DatabasePage cannot take over', async () => {
        actions.isSaving.value = true;
        const save = deferred();
        actions.saveDatabaseChanges = mock(() => save.promise);
        const app = await mountApp();
        const event = { preventDefault: mock(() => {}) };

        await closeRequested(event);

        expect(router.push).toHaveBeenCalledWith({ name: 'database' });
        expect(event.preventDefault).toHaveBeenCalledTimes(1);
        expect(destroyWindow).not.toHaveBeenCalled();

        save.resolve(true);
        await tick();
        expect(destroyWindow).toHaveBeenCalledTimes(1);
        app.unmount();
    });

    test('does not finish the fallback teardown when the flush fails', async () => {
        actions.hasUnsavedChanges.value = true;
        actions.saveDatabaseChanges = mock(async () => false);
        const app = await mountApp();
        const event = { preventDefault: mock(() => {}) };

        await closeRequested(event);
        await tick();

        expect(event.preventDefault).toHaveBeenCalledTimes(1);
        expect(destroyWindow).not.toHaveBeenCalled();
        app.unmount();
    });

    test('on macOS a clean close hides the window instead of letting Tauri destroy it', async () => {
        isMac.value = true;
        const app = await mountApp();
        const event = { preventDefault: mock(() => {}) };

        await closeRequested(event);

        // Unprevented closes are finalized by Tauri's wrapper with destroy(),
        // so the macOS branch must always prevent before hiding.
        expect(event.preventDefault).toHaveBeenCalledTimes(1);
        expect(hideWindow).toHaveBeenCalledTimes(1);
        expect(clearClipboard).not.toHaveBeenCalled();
        expect(destroyWindow).not.toHaveBeenCalled();
        app.unmount();
    });

    test('on macOS a guarded close hides the window only after finish', async () => {
        isMac.value = true;
        let finish;
        pageHandler = mock((complete) => {
            finish = complete;
            return true;
        });
        const app = await mountApp();
        const event = { preventDefault: mock(() => {}) };

        await closeRequested(event);

        expect(event.preventDefault).toHaveBeenCalledTimes(1);
        expect(hideWindow).not.toHaveBeenCalled();

        finish();
        expect(hideWindow).toHaveBeenCalledTimes(1);
        expect(clearClipboard).not.toHaveBeenCalled();
        expect(destroyWindow).not.toHaveBeenCalled();
        app.unmount();
    });

    test('guards quit through the same flow and invokes the backend only after finish', async () => {
        let finish;
        pageHandler = mock((complete) => {
            finish = complete;
            return true;
        });
        const app = await mountApp();

        await quitRequested();
        expect(invoke).not.toHaveBeenCalled();

        await finish();
        expect(invoke).toHaveBeenCalledWith('quit_app');
        app.unmount();
    });
});

function deferred() {
    let resolve;
    const promise = new Promise((done) => {
        resolve = done;
    });
    return { promise, resolve };
}
