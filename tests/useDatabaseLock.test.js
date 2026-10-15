import { afterEach, beforeEach, describe, expect, mock, test } from 'bun:test';
import { reactive } from 'vue';

let currentStore;
let clearManagedClipboardMock;
let originalWindowDescriptor;
let originalCustomEvent;
let dispatchedEvents;
let invokeCalls;
let invokeImpl;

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

mock.module('../src/composables/useClipboard.js', () => ({
    clearManagedClipboard: () => clearManagedClipboardMock(),
}));

mock.module('@tauri-apps/api/core', () => ({
    invoke: async (cmd, args) => {
        invokeCalls.push([cmd, args]);
        return invokeImpl(cmd, args);
    },
}));

const { lockDatabase } = await import('../src/composables/useDatabaseLock.js');
const { resetDatabaseActions, useDatabaseActions } =
    await import('../src/composables/useDatabaseActions.js');

beforeEach(() => {
    // The save queue is a module-level singleton; a test must not inherit the
    // instance — nor the store — that the previous one left behind.
    resetDatabaseActions();
    invokeImpl = async () => undefined;
    currentStore = {
        db: { id: 'db' },
        fileName: 'vault.kdbx',
        selectedGroupUuid: 'group-1',
        filePath: '/Users/test/vault.kdbx',
        knownMtime: 123,
    };
    clearManagedClipboardMock = mock(async () => {});
    dispatchedEvents = [];
    invokeCalls = [];

    originalWindowDescriptor = Object.getOwnPropertyDescriptor(
        globalThis,
        'window',
    );
    originalCustomEvent = globalThis.CustomEvent;

    globalThis.CustomEvent = class CustomEvent {
        constructor(type) {
            this.type = type;
        }
    };
    Object.defineProperty(globalThis, 'window', {
        configurable: true,
        value: {
            dispatchEvent: mock((event) => {
                dispatchedEvents.push(event.type);
            }),
        },
    });
});

afterEach(() => {
    if (originalWindowDescriptor) {
        Object.defineProperty(globalThis, 'window', originalWindowDescriptor);
    } else {
        delete globalThis.window;
    }
    globalThis.CustomEvent = originalCustomEvent;
});

describe('lockDatabase', () => {
    test('broadcasts before-lock, clears sensitive clipboard state and resets the open database', async () => {
        const router = { replace: mock(async () => {}) };

        await lockDatabase(router);

        expect(dispatchedEvents).toEqual(['kivarion:before-lock']);
        expect(clearManagedClipboardMock).toHaveBeenCalled();
        expect(currentStore.db).toBeNull();
        expect(currentStore.fileName).toBe('');
        expect(currentStore.selectedGroupUuid).toBeNull();
        expect(currentStore.filePath).toBe('/Users/test/vault.kdbx');
        expect(invokeCalls).toEqual([]);
        expect(router.replace).toHaveBeenCalledWith({ name: 'home' });
    });

    test('can forget the selected file when closing the database', async () => {
        await lockDatabase(null, { forgetFile: true });

        expect(currentStore.filePath).toBeNull();
        expect(currentStore.knownMtime).toBeNull();
        // The backend forgets the path *and* drops the access it granted for
        // it, so a compromised webview cannot keep using it after the close.
        expect(invokeCalls).toEqual([
            ['forget_database', { path: '/Users/test/vault.kdbx' }],
        ]);
    });

    test('waits for the pending write before dropping the database', async () => {
        // The save queue reads the database from `store.db`, so a version that
        // was queued while another write was in flight is written by the flush
        // — and only while the database is still there. The lock used to drop
        // it, and the change was lost.
        let releaseSave;
        const gate = new Promise((resolve) => {
            releaseSave = resolve;
        });
        invokeImpl = async (cmd) => {
            if (cmd === 'save_database') {
                await gate;
                return 4242;
            }
            return undefined;
        };

        currentStore.db = {
            save: async () => new Uint8Array([1, 2, 3]).buffer,
        };
        const actions = useDatabaseActions(currentStore);
        currentStore.dbVersion = 1;
        actions.saveDatabaseChanges({ debounce: true });

        const locked = lockDatabase(null);
        await Promise.resolve();

        // The lock is waiting for the write: the database is still open.
        expect(currentStore.db).not.toBeNull();

        releaseSave();
        await locked;
        expect(currentStore.db).toBeNull();
    });

    test('saves an edit made while lock is awaiting an in-flight write', async () => {
        let releaseSave;
        const gate = new Promise((resolve) => {
            releaseSave = resolve;
        });
        invokeImpl = async (cmd) => {
            if (cmd === 'save_database') {
                await gate;
                return 4242;
            }
            return undefined;
        };

        // The first write has serialized version 1, but is waiting for the
        // backend. The page is still visible while lockDatabase awaits it.
        currentStore = reactive({
            ...currentStore,
            db: { save: async () => new Uint8Array([1, 2, 3]).buffer },
            dbVersion: 0,
        });
        const actions = useDatabaseActions(currentStore);
        currentStore.dbVersion = 1;
        const firstSave = actions.saveDatabaseChanges();
        await Promise.resolve();
        await Promise.resolve();

        const locked = lockDatabase(null);
        currentStore.dbVersion = 2;
        actions.saveDatabaseChanges({ debounce: true });
        releaseSave();

        await locked;
        await firstSave;
        expect(
            invokeCalls.filter(([cmd]) => cmd === 'save_database'),
        ).toHaveLength(2);
        expect(currentStore.db).toBeNull();
    });

    test('does not lock a different database opened while the old write is in flight', async () => {
        let releaseSave;
        const gate = new Promise((resolve) => {
            releaseSave = resolve;
        });
        invokeImpl = async (cmd) => {
            if (cmd === 'save_database') {
                await gate;
                return 4242;
            }
        };
        currentStore = reactive({
            ...currentStore,
            db: { save: async () => new Uint8Array([1]).buffer },
            dbVersion: 0,
        });
        const actions = useDatabaseActions(currentStore);
        currentStore.dbVersion = 1;
        const firstSave = actions.saveDatabaseChanges();
        const locked = lockDatabase();
        const replacement = { id: 'new database' };
        currentStore.db = replacement;
        releaseSave();

        await locked;
        await firstSave;
        expect(currentStore.db.id).toBe(replacement.id);
    });

    test('does not retry a failed write behind the user’s back on lock', async () => {
        currentStore = reactive({
            ...currentStore,
            db: { save: async () => new Uint8Array([1]).buffer },
            dbVersion: 0,
        });
        invokeImpl = async (cmd) => {
            if (cmd === 'save_database') throw new Error('disk full');
        };
        const actions = useDatabaseActions(currentStore);
        currentStore.dbVersion = 1;
        actions.saveDatabaseChanges({ debounce: true });

        const error = console.error;
        console.error = mock(() => {});
        try {
            await lockDatabase();
        } finally {
            console.error = error;
        }
        expect(
            invokeCalls.filter(([cmd]) => cmd === 'save_database'),
        ).toHaveLength(1);
        expect(currentStore.db).toBeNull();
    });

    test('does not wait for the write when the user asked to close anyway', async () => {
        let releaseSave;
        const gate = new Promise((resolve) => {
            releaseSave = resolve;
        });
        invokeImpl = async (cmd) => {
            if (cmd === 'save_database') {
                await gate;
                return 4242;
            }
            return undefined;
        };

        currentStore.db = {
            save: async () => new Uint8Array([1, 2, 3]).buffer,
        };
        const actions = useDatabaseActions(currentStore);
        currentStore.dbVersion = 1;
        actions.saveDatabaseChanges({ debounce: true });

        await lockDatabase(null, { waitForSave: false });
        expect(currentStore.db).toBeNull();

        releaseSave();
    });
});
