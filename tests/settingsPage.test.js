import {
    afterEach,
    beforeEach,
    describe,
    expect,
    mock,
    spyOn,
    test,
} from 'bun:test';
import { nextTick, ref, shallowReactive } from 'vue';
import * as kdbxweb from 'kdbxweb';
import {
    allText,
    findFirst,
    installDomGlobals,
    loadVueComponent,
    makeStubComponent,
    mount,
    renderer,
} from './helpers/vueSfc.js';
import { resetToasts, toasts } from '../src/toast.js';
import {
    resetDatabaseActions,
    useDatabaseActions,
} from '../src/composables/useDatabaseActions.js';
import { useDatabaseTeardown } from '../src/composables/useDatabaseTeardown.js';
import { setTeardownPageHandler } from '../src/teardownGuard.js';

let store;
let handlers;
let calls;
let restored;
let loadSpy;
let consoleErrorSpy;
let unmounts;
let routerPushes;

mock.module('../src/store.js', () => ({
    useStore: () => store,
    SETTING_LIMITS: {
        backupDepth: { min: 1, max: 20, defaultValue: 3 },
    },
    clampNumberSetting: (value, { min, max, defaultValue }) => {
        const number = Number(value);
        if (!Number.isFinite(number)) return defaultValue;
        return Math.min(max, Math.max(min, Math.trunc(number)));
    },
}));
mock.module('@tauri-apps/api/core', () => ({
    invoke: (cmd, ...args) => {
        calls.push({ cmd, args });
        return handlers[cmd]?.(...args) ?? Promise.resolve();
    },
}));

function deferred() {
    let resolve;
    let reject;
    const promise = new Promise((res, rej) => {
        resolve = res;
        reject = rej;
    });
    return { promise, resolve, reject };
}

async function waitFor(check) {
    for (let i = 0; i < 50; i++) {
        if (check()) return;
        await nextTick();
    }
    throw new Error('Expected asynchronous restore stage was not reached');
}

const commandCalls = (cmd) => calls.filter((call) => call.cmd === cmd);
const backup = { path: '/tmp/vault.kdbx.bak', mtime: 10, size: 3 };

async function mountPage() {
    let modal;
    const component = await loadVueComponent('src/pages/SettingsPage.vue', {
        // These form controls are unrelated to restore; runtime-dom's select
        // directive expects DOM options, which the no-DOM renderer has not got.
        vue: {
            ...(await import('vue')),
            vModelSelect: {},
            vModelCheckbox: {},
        },
        '../store.js': { useStore: () => store },
        'vue-router': {
            useRouter: () => ({
                back() {},
                replace() {},
                push: async (route) => {
                    routerPushes.push(route);
                },
            }),
        },
        '../components/RestoreBackupModal.vue': {
            default: {
                props: ['show', 'busy', 'backups'],
                inheritAttrs: false,
                setup(props, { attrs }) {
                    modal = { props, attrs };
                    return () => null;
                },
            },
        },
        '../components/ConfirmModal.vue': {
            default: makeStubComponent('ConfirmModal'),
        },
        '../components/AboutModal.vue': {
            default: makeStubComponent('AboutModal'),
        },
    });
    const mounted = mount(component, () => ({}));
    unmounts.push(mounted.unmount);
    return {
        ...mounted,
        modal,
        open: () =>
            findFirst(
                mounted.root,
                (node) =>
                    node.type === 'button' && allText(node) === 'Restore…',
            ).props.onClick(),
        restore: (item = backup) => modal.attrs.onRestore(item),
    };
}

beforeEach(() => {
    resetDatabaseActions();
    installDomGlobals();
    globalThis.localStorage = {
        getItem: () => null,
        setItem() {},
        removeItem() {},
    };
    store = shallowReactive({
        db: {
            credentials: { id: 'original-credentials' },
            save: mock(async () => new Uint8Array([7, 8, 9]).buffer),
        },
        filePath: '/tmp/vault.kdbx',
        fileName: 'vault.kdbx',
        knownMtime: 10,
        selectedGroupUuid: 'original-group',
        dbVersion: 0,
        backupEnabled: true,
        backupDepth: 3,
        touchDb() {
            store.dbVersion++;
        },
    });
    restored = {
        meta: {},
        groups: [],
        getDefaultGroup: () => ({ uuid: { id: 'restored-root' } }),
        save: mock(async () => new Uint8Array([4, 5, 6]).buffer),
    };
    calls = [];
    handlers = {
        list_backups: async () => [backup],
        read_database: async () => new Uint8Array([1, 2, 3]).buffer,
        save_database: async () => 20,
    };
    loadSpy = spyOn(kdbxweb.Kdbx, 'load').mockImplementation(
        async () => restored,
    );
    consoleErrorSpy = spyOn(console, 'error').mockImplementation(() => {});
    unmounts = [];
    routerPushes = [];
    setTeardownPageHandler(null);
    resetToasts();
});

afterEach(() => {
    for (const unmount of unmounts) unmount();
    resetDatabaseActions();
    setTeardownPageHandler(null);
    loadSpy?.mockRestore();
    consoleErrorSpy.mockRestore();
    resetToasts();
});

// Mount App's real native-close guard and the real page-owned teardown flow.
// The router only substitutes the new page's children, not its save decisions.
async function mountNativeGuard(page, { isMac = false } = {}) {
    let closeRequested;
    let quitRequested;
    let teardown;
    const destroy = mock(async () => {});
    const hide = mock(async () => {});
    const actions = useDatabaseActions(store);
    const App = await loadVueComponent('src/App.vue', {
        './store.js': { useStore: () => store },
        './composables/useAutoLock.js': { useAutoLock() {} },
        './composables/usePlatform.js': {
            usePlatform: () => ({ isMac: ref(isMac) }),
        },
        './components/ToastHost.vue': {
            default: makeStubComponent('ToastHost'),
        },
        'vue-router': {
            useRouter: () => ({
                push: async () => {
                    page.unmount();
                    if (teardown) return;
                    const app = renderer.createApp({
                        setup() {
                            teardown = useDatabaseTeardown({
                                store,
                                router: {},
                                actions,
                                selection: {
                                    hasDraft: () => false,
                                    requestNavigation: (run) => run(),
                                    discardDraft() {},
                                    restoreSelectionAfterReload() {},
                                },
                            });
                            return () => null;
                        },
                    });
                    app.mount({});
                    unmounts.push(() => app.unmount());
                },
            }),
        },
        '@tauri-apps/api/window': {
            getCurrentWindow: () => ({
                onCloseRequested: async (run) => {
                    closeRequested = run;
                    return () => {};
                },
                destroy,
                hide,
            }),
        },
        '@tauri-apps/api/event': {
            listen: async (_, run) => {
                quitRequested = run;
                return () => {};
            },
        },
    });
    const app = renderer.createApp(App);
    app.component('RouterView', { render: () => null });
    app.mount({ type: 'root', children: [] });
    unmounts.push(() => app.unmount());
    await waitFor(() => closeRequested && quitRequested);
    return {
        destroy,
        hide,
        get teardown() {
            return teardown;
        },
        close: () => {
            const event = { preventDefault: mock(() => {}) };
            return closeRequested(event).then(() => event);
        },
        quit: () => quitRequested(),
    };
}

describe('SettingsPage backup restore session', () => {
    test('restores the selected backup to its original path using captured credentials', async () => {
        const original = store.db;
        const page = await mountPage();
        await page.open();
        await nextTick();
        expect(page.modal.props.backups).toEqual([backup]);
        expect(page.modal.props.show).toBe(true);

        await page.restore();
        await useDatabaseActions(store).flushPendingSave();
        await nextTick();

        expect(loadSpy.mock.calls[0][1]).toBe(original.credentials);
        expect(commandCalls('read_database')[0].args[0]).toEqual({
            path: backup.path,
        });
        const write = commandCalls('save_database')[0];
        expect([...write.args[0]]).toEqual([4, 5, 6]);
        expect(
            decodeURIComponent(write.args[1].headers['x-kivarion-path']),
        ).toBe('/tmp/vault.kdbx');
        expect(
            write.args[1].headers['x-kivarion-expected-mtime'],
        ).toBeUndefined();
        expect(store.db).toBe(restored);
        expect(store.filePath).toBe('/tmp/vault.kdbx');
        expect(store.selectedGroupUuid).toBe('restored-root');
        expect(store.knownMtime).toBe(20);
        expect(store.dbVersion).toBe(1);
        expect(page.modal.props.show).toBe(false);
        expect(page.modal.props.busy).toBe(false);
        expect(routerPushes).toContainEqual({ name: 'database' });
    });

    test('round trips a real KDBX backup with the original credentials', async () => {
        loadSpy.mockRestore();
        loadSpy = null;
        const credentials = new kdbxweb.Credentials(
            kdbxweb.ProtectedValue.fromString('fixture-password'),
        );
        await credentials.ready;
        const savedBackup = kdbxweb.Kdbx.create(
            credentials,
            'Historical vault',
        );
        savedBackup.setKdf(kdbxweb.Consts.KdfId.Aes);
        const entry = savedBackup.createEntry(savedBackup.getDefaultGroup());
        entry.fields.set('Title', 'Historical entry');
        const backupBytes = await savedBackup.save();
        handlers.read_database = async () => backupBytes;
        store.db = kdbxweb.Kdbx.create(credentials, 'Current vault');
        const page = await mountPage();
        await page.open();
        await page.restore();
        await useDatabaseActions(store).flushPendingSave();

        const written = commandCalls('save_database')[0].args[0];
        const onDisk = await kdbxweb.Kdbx.load(written.buffer, credentials);
        expect(store.db.meta.name).toBe('Historical vault');
        expect(onDisk.meta.name).toBe('Historical vault');
        expect(onDisk.getDefaultGroup().entries[0].fields.get('Title')).toBe(
            'Historical entry',
        );
        expect(store.filePath).toBe('/tmp/vault.kdbx');
    });

    const invalidations = {
        'lock starts before store.db is cleared': () => {
            window.dispatchEvent(new CustomEvent('kivarion:before-lock'));
        },
        'lock completes': () => {
            store.db = null;
        },
        'another database opens': () => {
            store.db = { credentials: { id: 'other-credentials' } };
            store.filePath = '/tmp/other.kdbx';
            store.fileName = 'other.kdbx';
            store.knownMtime = 99;
            store.selectedGroupUuid = 'other-group';
        },
        'same file reopens in a different session': () => {
            store.db = { credentials: { id: 'new-session-credentials' } };
        },
        'path changes without replacing the object': () => {
            store.filePath = '/tmp/other.kdbx';
            store.knownMtime = 99;
        },
        'session changes and returns in the same tick': () => {
            const original = store.db;
            store.db = null;
            store.db = original;
        },
        'path changes and returns in the same tick': () => {
            const original = store.filePath;
            store.filePath = '/tmp/other.kdbx';
            store.filePath = original;
        },
        'page unmounts': (page) => page.unmount(),
    };

    for (const stage of ['read', 'load', 'serialize']) {
        for (const [reason, invalidate] of Object.entries(invalidations)) {
            const acceptedMutation =
                stage === 'serialize' &&
                (reason === 'page unmounts' ||
                    reason === 'lock starts before store.db is cleared');
            test(`${acceptedMutation ? 'flushes an accepted restore' : 'cancels'} during ${stage} when ${reason}`, async () => {
                const waiting = deferred();
                if (stage === 'read')
                    handlers.read_database = () => waiting.promise;
                if (stage === 'load')
                    loadSpy.mockImplementation(() => waiting.promise);
                if (stage === 'serialize')
                    restored.save.mockImplementation(() => waiting.promise);
                const page = await mountPage();
                await page.open();
                const pending = page.restore();
                await waitFor(() =>
                    stage === 'read'
                        ? commandCalls('read_database').length > 0
                        : stage === 'load'
                          ? loadSpy.mock.calls.length > 0
                          : restored.save.mock.calls.length > 0,
                );

                const actions = useDatabaseActions(store);
                const saving =
                    stage === 'serialize' ? actions.flushPendingSave() : null;
                invalidate(page);
                const expected = {
                    db: store.db,
                    path: store.filePath,
                    mtime: store.knownMtime,
                    selection: store.selectedGroupUuid,
                    version: store.dbVersion,
                };
                waiting.resolve(
                    stage === 'load'
                        ? restored
                        : new Uint8Array([1, 2, 3]).buffer,
                );
                await pending;
                if (saving) await saving;
                await nextTick();

                expect(commandCalls('save_database')).toHaveLength(
                    acceptedMutation ? 1 : 0,
                );
                if (stage === 'read') expect(loadSpy).not.toHaveBeenCalled();
                expect(store.db).toBe(expected.db);
                expect(store.filePath).toBe(expected.path);
                expect(store.knownMtime).toBe(
                    acceptedMutation ? 20 : expected.mtime,
                );
                expect(store.selectedGroupUuid).toBe(expected.selection);
                expect(store.dbVersion).toBe(expected.version);
                expect(toasts.value).toHaveLength(0);
                if (reason !== 'page unmounts') {
                    expect(page.modal.props.show).toBe(false);
                    expect(page.modal.props.busy).toBe(false);
                }
            });
        }
    }

    test('a write already handed to IPC stays on the original path and cannot adopt its result into a new session', async () => {
        const writing = deferred();
        handlers.save_database = () => writing.promise;
        const page = await mountPage();
        await page.open();
        const pending = page.restore();
        await waitFor(() => commandCalls('save_database').length > 0);

        const saving = useDatabaseActions(store).flushPendingSave();
        invalidations['another database opens']();
        const replacement = store.db;
        const version = store.dbVersion;
        writing.resolve(20);
        await pending;
        await saving;

        const writes = commandCalls('save_database');
        expect(writes).toHaveLength(1);
        expect(
            decodeURIComponent(writes[0].args[1].headers['x-kivarion-path']),
        ).toBe('/tmp/vault.kdbx');
        expect(store.db).toBe(replacement);
        expect(store.knownMtime).toBe(99);
        expect(store.selectedGroupUuid).toBe('other-group');
        expect(store.dbVersion).toBe(version);
        expect(toasts.value).toHaveLength(0);
    });

    test('a cancelled write cannot overwrite the mtime of a reopened session of the same file', async () => {
        const writing = deferred();
        handlers.save_database = () => writing.promise;
        const page = await mountPage();
        await page.open();
        const pending = page.restore();
        await waitFor(() => commandCalls('save_database').length > 0);

        const saving = useDatabaseActions(store).flushPendingSave();
        invalidations['same file reopens in a different session']();
        const replacement = store.db;
        const version = store.dbVersion;
        store.knownMtime = 99;
        writing.resolve(20);
        await pending;
        await saving;

        expect(store.db).toBe(replacement);
        expect(store.knownMtime).toBe(99);
        expect(store.dbVersion).toBe(version);
    });

    test('keeps an accepted restore dirty after a failed write and retries the restored data', async () => {
        const writing = deferred();
        handlers.save_database = () => writing.promise;
        const page = await mountPage();
        const actions = useDatabaseActions(store);
        await page.open();
        await page.restore();
        const saving = actions.flushPendingSave();
        await waitFor(() => commandCalls('save_database').length > 0);
        expect(store.db).toBe(restored);
        expect(actions.isSaving.value).toBe(true);
        expect(actions.hasUnsavedChanges.value).toBe(true);
        writing.reject(new Error('Disk full'));
        expect(await saving).toBe(false);
        await nextTick();

        expect(store.db).toBe(restored);
        expect(actions.saveError.value).toBe('Disk full');
        expect(actions.hasUnsavedChanges.value).toBe(true);
        expect(store.selectedGroupUuid).toBe('restored-root');
        expect(toasts.value).toHaveLength(0);
        expect(page.modal.props.busy).toBe(false);
        handlers.save_database = async () => 20;
        expect(await actions.saveDatabaseChanges()).toBe(true);
        expect([...commandCalls('save_database')[1].args[0]]).toEqual([
            4, 5, 6,
        ]);
        expect(actions.hasUnsavedChanges.value).toBe(false);
    });

    test('does not reopen restore while a requested lock is still flushing', async () => {
        const page = await mountPage();
        await page.open();
        window.dispatchEvent(new CustomEvent('kivarion:before-lock'));
        await page.open();
        await page.restore();
        await nextTick();

        expect(commandCalls('list_backups')).toHaveLength(1);
        expect(commandCalls('read_database')).toHaveLength(0);
        expect(page.modal.props.show).toBe(false);
    });

    test('a cancelled request cannot clear a newer restore busy state', async () => {
        const reading = deferred();
        const writing = deferred();
        handlers.read_database = () => reading.promise;
        handlers.save_database = () => writing.promise;
        const page = await mountPage();
        await page.open();
        const oldRestore = page.restore();
        store.db = { credentials: { id: 'new-session' } };
        await page.open();
        const newRestore = page.restore();
        reading.resolve(new Uint8Array([1, 2, 3]).buffer);
        await oldRestore;
        await nextTick();
        expect(useDatabaseActions(store).isSaving.value).toBe(true);
        writing.resolve(20);
        await newRestore;
        await useDatabaseActions(store).flushPendingSave();
        expect(commandCalls('save_database')).toHaveLength(1);
    });

    test('suppresses an error from a cancelled restore', async () => {
        const loading = deferred();
        loadSpy.mockImplementation(() => loading.promise);
        const page = await mountPage();
        await page.open();
        const pending = page.restore();
        await waitFor(() => loadSpy.mock.calls.length > 0);
        window.dispatchEvent(new CustomEvent('kivarion:before-lock'));
        loading.reject(new Error('Old session load failed'));
        await pending;

        expect(commandCalls('save_database')).toHaveLength(0);
        expect(toasts.value).toHaveLength(0);
        expect(consoleErrorSpy).not.toHaveBeenCalled();
    });

    test('reports an active restore failure without replacing the current database', async () => {
        const original = store.db;
        loadSpy.mockRejectedValue(new Error('InvalidKey'));
        const page = await mountPage();
        await page.open();
        await page.restore();
        await nextTick();

        expect(store.db).toBe(original);
        expect(commandCalls('save_database')).toHaveLength(0);
        expect(toasts.value[0].message).toContain('Could not restore');
        expect(page.modal.props.show).toBe(true);
        expect(page.modal.props.busy).toBe(false);
    });

    test('does not start two restores while the first one is pending', async () => {
        const reading = deferred();
        handlers.read_database = () => reading.promise;
        const page = await mountPage();
        await page.open();
        const first = page.restore();
        await page.restore();
        expect(commandCalls('read_database')).toHaveLength(1);
        reading.resolve(new Uint8Array([1, 2, 3]).buffer);
        await first;
        await useDatabaseActions(store).flushPendingSave();
        expect(commandCalls('save_database')).toHaveLength(1);
    });

    test('ignores a selection not in the current backup list', async () => {
        const page = await mountPage();
        await page.open();
        await page.restore({ path: '/tmp/other.kdbx.bak' });
        expect(commandCalls('read_database')).toHaveLength(0);
        expect(commandCalls('save_database')).toHaveLength(0);
    });

    test('waits for an older write and post-save work before accepting the backup', async () => {
        const actions = useDatabaseActions(store);
        const writing = deferred();
        const postSave = deferred();
        let postSaveStarted = false;
        handlers.save_database = () => writing.promise;
        actions.runAfterSuccessfulSave(() => {
            postSaveStarted = true;
            return postSave.promise;
        });
        const original = store.db;
        store.touchDb();
        const oldSave = actions.saveDatabaseChanges();
        await waitFor(() => commandCalls('save_database').length === 1);
        const page = await mountPage();
        await page.open();
        const restoring = page.restore();
        await waitFor(() => loadSpy.mock.calls.length > 0);
        expect(store.db).toBe(original);
        expect(commandCalls('save_database')).toHaveLength(1);
        writing.resolve(20);
        await waitFor(() => postSaveStarted);
        expect(store.db).toBe(original);
        expect(commandCalls('save_database')).toHaveLength(1);
        postSave.resolve();
        await oldSave;
        await restoring;
        await actions.flushPendingSave();
        expect(store.db).toBe(restored);
        expect(
            commandCalls('save_database').map((call) => [...call.args[0]]),
        ).toEqual([
            [7, 8, 9],
            [4, 5, 6],
        ]);
        expect(actions.hasUnsavedChanges.value).toBe(false);
    });

    test('waits for all queued versions of the old graph before writing the backup', async () => {
        const actions = useDatabaseActions(store);
        const firstWrite = deferred();
        const secondWrite = deferred();
        let writeIndex = 0;
        handlers.save_database = () => {
            writeIndex++;
            if (writeIndex === 1) return firstWrite.promise;
            if (writeIndex === 2) return secondWrite.promise;
            return Promise.resolve(22);
        };
        const original = store.db;
        store.touchDb();
        const firstSave = actions.saveDatabaseChanges();
        await waitFor(() => commandCalls('save_database').length === 1);
        const page = await mountPage();
        await page.open();
        const restoring = page.restore();
        await waitFor(() => loadSpy.mock.calls.length > 0);
        original.save.mockResolvedValue(new Uint8Array([7, 7, 7]).buffer);
        store.touchDb();
        const secondSave = actions.saveDatabaseChanges();
        firstWrite.resolve(20);
        await waitFor(() => commandCalls('save_database').length === 2);
        expect(store.db).toBe(original);
        expect(actions.isSaving.value).toBe(true);
        secondWrite.resolve(21);
        expect(await firstSave).toBe(true);
        expect(await secondSave).toBe(true);
        await restoring;
        expect(await actions.flushPendingSave()).toBe(true);
        expect(store.db).toBe(restored);
        expect(
            commandCalls('save_database').map((call) => [...call.args[0]]),
        ).toEqual([
            [7, 8, 9],
            [7, 7, 7],
            [4, 5, 6],
        ]);
        expect(store.knownMtime).toBe(22);
        expect(actions.hasUnsavedChanges.value).toBe(false);
    });

    test('can restore after an older write fails without losing pending post-save work', async () => {
        const actions = useDatabaseActions(store);
        const writing = deferred();
        const postSave = mock(() => {});
        let writeIndex = 0;
        handlers.save_database = () =>
            ++writeIndex === 1 ? writing.promise : Promise.resolve(20);
        actions.runAfterSuccessfulSave(postSave);
        store.touchDb();
        const oldSave = actions.saveDatabaseChanges();
        await waitFor(() => commandCalls('save_database').length === 1);
        const page = await mountPage();
        await page.open();
        const restoring = page.restore();
        await waitFor(() => loadSpy.mock.calls.length > 0);
        writing.reject(new Error('Previous write failed'));
        expect(await oldSave).toBe(false);
        await restoring;
        expect(await actions.flushPendingSave()).toBe(true);
        expect(store.db).toBe(restored);
        expect(
            commandCalls('save_database').map((call) => [...call.args[0]]),
        ).toEqual([
            [7, 8, 9],
            [4, 5, 6],
        ]);
        expect(postSave).toHaveBeenCalledTimes(1);
        expect(actions.saveError.value).toBe(null);
        expect(actions.hasUnsavedChanges.value).toBe(false);
    });

    for (const reason of ['unmount', 'lock', 'replacement']) {
        test(`cancels a restore waiting for an old save on ${reason}`, async () => {
            const actions = useDatabaseActions(store);
            const writing = deferred();
            handlers.save_database = () => writing.promise;
            store.touchDb();
            const oldSave = actions.saveDatabaseChanges();
            await waitFor(() => commandCalls('save_database').length === 1);
            const page = await mountPage();
            await page.open();
            const restoring = page.restore();
            await waitFor(() => loadSpy.mock.calls.length > 0);
            if (reason === 'unmount') page.unmount();
            if (reason === 'lock')
                window.dispatchEvent(new Event('kivarion:before-lock'));
            if (reason === 'replacement')
                invalidations['another database opens']();
            const expectedDb = store.db;
            writing.resolve(20);
            await oldSave;
            await restoring;
            expect(store.db).toBe(expectedDb);
            expect(commandCalls('save_database')).toHaveLength(1);
        });
    }

    test('discards an old debounce instead of letting it write after the restored database', async () => {
        const actions = useDatabaseActions(store);
        store.touchDb();
        actions.saveDatabaseChanges({ debounce: true });
        const page = await mountPage();
        await page.open();
        await page.restore();
        await actions.flushPendingSave();
        await new Promise((resolve) => setTimeout(resolve, 350));
        expect(commandCalls('save_database')).toHaveLength(1);
        expect([...commandCalls('save_database')[0].args[0]]).toEqual([
            4, 5, 6,
        ]);
    });

    test('keeps edits queued behind the restored version and never writes an older graph afterwards', async () => {
        const writing = deferred();
        let index = 0;
        handlers.save_database = () =>
            ++index === 1 ? writing.promise : Promise.resolve(21);
        const page = await mountPage();
        const actions = useDatabaseActions(store);
        await page.open();
        await page.restore();
        await waitFor(() => commandCalls('save_database').length === 1);
        restored.save.mockResolvedValue(new Uint8Array([9, 9, 9]).buffer);
        store.touchDb();
        const saving = actions.saveDatabaseChanges();
        writing.resolve(20);
        expect(await saving).toBe(true);
        expect(
            commandCalls('save_database').map((call) => [...call.args[0]]),
        ).toEqual([
            [4, 5, 6],
            [9, 9, 9],
        ]);
        expect(store.knownMtime).toBe(21);
    });

    test('retains the unsaved rekey bookkeeping until the restored data reaches disk', async () => {
        const actions = useDatabaseActions(store);
        const diskCredentials = { id: 'credentials-on-disk' };
        const afterSave = mock(() => {});
        actions.rememberCredentialsOnDisk(diskCredentials);
        actions.runAfterSuccessfulSave(afterSave);
        handlers.save_database = async () => {
            throw new Error('Disk full');
        };
        const page = await mountPage();
        await page.open();
        await page.restore();
        expect(await actions.flushPendingSave()).toBe(false);
        expect(afterSave).not.toHaveBeenCalled();
        handlers.save_database = async () => 20;
        expect(await actions.saveDatabaseChanges()).toBe(true);
        expect(afterSave).toHaveBeenCalledTimes(1);
    });

    test('a normal lock flushes an accepted restore before dropping the database', async () => {
        const { lockDatabase } =
            await import('../src/composables/useDatabaseLock.js');
        const writing = deferred();
        handlers.save_database = () => writing.promise;
        const page = await mountPage();
        await page.open();
        await page.restore();
        const locking = lockDatabase();
        await nextTick();
        expect(store.db).toBe(restored);
        writing.resolve(20);
        await locking;
        expect(store.db).toBe(null);
        expect([...commandCalls('save_database')[0].args[0]]).toEqual([
            4, 5, 6,
        ]);
    });

    test('discarding a failed restore can still load the file with the unsaved rekey fallback', async () => {
        const actions = useDatabaseActions(store);
        const diskCredentials = { id: 'old-file-credentials' };
        actions.rememberCredentialsOnDisk(diskCredentials);
        const postSave = mock(() => {});
        actions.runAfterSuccessfulSave(postSave);
        restored.credentials = store.db.credentials;
        handlers.save_database = async () => {
            throw new Error('Disk full');
        };
        const page = await mountPage();
        await page.open();
        await page.restore();
        await actions.flushPendingSave();
        const diskDb = {
            groups: [],
            meta: {},
            save: mock(async () => new Uint8Array([0]).buffer),
        };
        loadSpy.mockRejectedValueOnce(
            Object.assign(new Error('InvalidKey'), { code: 'InvalidKey' }),
        );
        loadSpy.mockResolvedValueOnce(diskDb);
        expect(await actions.reloadDatabaseFromDisk()).toBe(true);
        expect(loadSpy.mock.calls.at(-1)[1]).toBe(diskCredentials);
        expect(store.db).toBe(diskDb);
        expect(actions.hasUnsavedChanges.value).toBe(false);
        handlers.save_database = async () => 20;
        store.touchDb();
        await actions.saveDatabaseChanges();
        expect(postSave).not.toHaveBeenCalled();
    });

    test('a conflict on Retry is resolved with the restored version before a parked quit resumes', async () => {
        const actions = useDatabaseActions(store);
        handlers.save_database = async () => {
            throw new Error('Disk full');
        };
        const page = await mountPage();
        await page.open();
        await page.restore();
        await actions.flushPendingSave();
        handlers.save_database = async () => {
            throw new Error('EXTERNAL_CONFLICT: changed');
        };
        handlers.file_mtime = async () => 30;
        const native = await mountNativeGuard(page);
        await native.quit();
        await actions.flushPendingSave();
        await nextTick();
        expect(actions.saveConflict.value).toBe(true);
        expect(commandCalls('quit_app')).toHaveLength(0);
        handlers.save_database = async () => 31;
        await native.teardown.overwriteOnConflict();
        await waitFor(() => commandCalls('quit_app').length === 1);
        expect(commandCalls('quit_app')).toHaveLength(1);
        expect(
            commandCalls('save_database').every(
                (call) => [...call.args[0]].join() === '4,5,6',
            ),
        ).toBe(true);
        expect(
            commandCalls('save_database').at(-1).args[1].headers[
                'x-kivarion-expected-mtime'
            ],
        ).toBeUndefined();
        expect(actions.hasUnsavedChanges.value).toBe(false);
    });

    for (const mode of ['close', 'quit', 'hide']) {
        test(`native ${mode} waits for the restored data through the real teardown guard`, async () => {
            const writing = deferred();
            handlers.save_database = () => writing.promise;
            const page = await mountPage();
            const actions = useDatabaseActions(store);
            await page.open();
            await page.restore();
            const native = await mountNativeGuard(page, {
                isMac: mode === 'hide',
            });
            const saving = actions.flushPendingSave();
            if (mode === 'quit') await native.quit();
            else
                expect(
                    (await native.close()).preventDefault,
                ).toHaveBeenCalled();
            expect(native.teardown.showClosingSaveModal.value).toBe(true);
            expect(native.destroy).not.toHaveBeenCalled();
            expect(native.hide).not.toHaveBeenCalled();
            expect(commandCalls('quit_app')).toHaveLength(0);
            writing.resolve(20);
            await saving;
            await waitFor(() =>
                mode === 'quit'
                    ? commandCalls('quit_app').length === 1
                    : mode === 'hide'
                      ? native.hide.mock.calls.length === 1
                      : native.destroy.mock.calls.length === 1,
            );
            if (mode === 'quit')
                expect(commandCalls('quit_app')).toHaveLength(1);
            else if (mode === 'hide')
                expect(native.hide).toHaveBeenCalledTimes(1);
            else expect(native.destroy).toHaveBeenCalledTimes(1);
            expect(commandCalls('save_database')).toHaveLength(1);
        });
    }

    test('native quit stays parked after a restore error; keep-open and Retry preserve the restored data', async () => {
        const writing = deferred();
        handlers.save_database = () => writing.promise;
        const page = await mountPage();
        const actions = useDatabaseActions(store);
        await page.open();
        await page.restore();
        const native = await mountNativeGuard(page);
        await native.quit();
        const saving = actions.flushPendingSave();
        writing.reject(new Error('Disk full'));
        expect(await saving).toBe(false);
        await nextTick();
        expect(native.teardown.showCloseAfterSaveErrorConfirm.value).toBe(true);
        expect(commandCalls('quit_app')).toHaveLength(0);
        expect(actions.hasUnsavedChanges.value).toBe(true);
        native.teardown.cancelCloseAfterSaveError();
        handlers.save_database = async () => 20;
        expect(await actions.saveDatabaseChanges()).toBe(true);
        expect([...commandCalls('save_database')[1].args[0]]).toEqual([
            4, 5, 6,
        ]);
        await native.quit();
        expect(commandCalls('quit_app')).toHaveLength(1);
    });

    for (const closeAnyway of [false, true]) {
        test(`${closeAnyway ? 'Close anyway' : 'Keep open'} during a restore is not undone by a late save`, async () => {
            const writing = deferred();
            handlers.save_database = () => writing.promise;
            const page = await mountPage();
            const actions = useDatabaseActions(store);
            await page.open();
            await page.restore();
            const native = await mountNativeGuard(page);
            await native.quit();
            const saving = actions.flushPendingSave();
            if (closeAnyway) native.teardown.confirmCloseWithoutWaiting();
            else native.teardown.cancelClosingSave();
            if (closeAnyway)
                await waitFor(() => commandCalls('quit_app').length === 1);
            expect(commandCalls('quit_app')).toHaveLength(closeAnyway ? 1 : 0);
            writing.resolve(20);
            await saving;
            await nextTick();
            expect(commandCalls('quit_app')).toHaveLength(closeAnyway ? 1 : 0);
        });
    }

    for (const fail of [false, true]) {
        test(`discards a late backup list ${fail ? 'failure' : 'result'} after the session changes`, async () => {
            const listing = deferred();
            handlers.list_backups = () => listing.promise;
            const page = await mountPage();
            const opening = page.open();
            invalidations['another database opens']();
            if (fail) listing.reject(new Error('Old listing failed'));
            else listing.resolve([backup]);
            await opening;
            await nextTick();

            expect(page.modal.props.show).toBe(false);
            expect(page.modal.props.backups).toHaveLength(0);
            expect(toasts.value).toHaveLength(0);
        });
    }
});
