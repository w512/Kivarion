import {
    afterEach,
    beforeEach,
    describe,
    expect,
    mock,
    spyOn,
    test,
} from 'bun:test';
import { nextTick, shallowReactive } from 'vue';
import * as kdbxweb from 'kdbxweb';
import {
    allText,
    findFirst,
    installDomGlobals,
    loadVueComponent,
    makeStubComponent,
    mount,
} from './helpers/vueSfc.js';
import { resetToasts, toasts } from '../src/toast.js';

let store;
let handlers;
let calls;
let restored;
let loadSpy;
let consoleErrorSpy;
let unmounts;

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
            useRouter: () => ({ back() {}, replace() {}, push() {} }),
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
    installDomGlobals();
    globalThis.localStorage = {
        getItem: () => null,
        setItem() {},
        removeItem() {},
    };
    store = shallowReactive({
        db: { credentials: { id: 'original-credentials' } },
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
    resetToasts();
});

afterEach(() => {
    for (const unmount of unmounts) unmount();
    loadSpy?.mockRestore();
    consoleErrorSpy.mockRestore();
    resetToasts();
});

describe('SettingsPage backup restore session', () => {
    test('restores the selected backup to its original path using captured credentials', async () => {
        const original = store.db;
        const page = await mountPage();
        await page.open();
        await nextTick();
        expect(page.modal.props.backups).toEqual([backup]);
        expect(page.modal.props.show).toBe(true);

        await page.restore();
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
            test(`cancels during ${stage} when ${reason}`, async () => {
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
                await nextTick();

                expect(commandCalls('save_database')).toHaveLength(0);
                if (stage === 'read') expect(loadSpy).not.toHaveBeenCalled();
                expect(store.db).toBe(expected.db);
                expect(store.filePath).toBe(expected.path);
                expect(store.knownMtime).toBe(expected.mtime);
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

        invalidations['another database opens']();
        const replacement = store.db;
        writing.resolve(20);
        await pending;

        const writes = commandCalls('save_database');
        expect(writes).toHaveLength(1);
        expect(
            decodeURIComponent(writes[0].args[1].headers['x-kivarion-path']),
        ).toBe('/tmp/vault.kdbx');
        expect(store.db).toBe(replacement);
        expect(store.knownMtime).toBe(99);
        expect(store.selectedGroupUuid).toBe('other-group');
        expect(store.dbVersion).toBe(0);
        expect(toasts.value).toHaveLength(0);
    });

    test('a cancelled write cannot overwrite the mtime of a reopened session of the same file', async () => {
        const writing = deferred();
        handlers.save_database = () => writing.promise;
        const page = await mountPage();
        await page.open();
        const pending = page.restore();
        await waitFor(() => commandCalls('save_database').length > 0);

        invalidations['same file reopens in a different session']();
        const replacement = store.db;
        store.knownMtime = 99;
        writing.resolve(20);
        await pending;

        expect(store.db).toBe(replacement);
        expect(store.knownMtime).toBe(99);
        expect(store.dbVersion).toBe(0);
    });

    test('keeps the previous database until the restore write succeeds', async () => {
        const original = store.db;
        const writing = deferred();
        handlers.save_database = () => writing.promise;
        const page = await mountPage();
        await page.open();
        const pending = page.restore();
        await waitFor(() => commandCalls('save_database').length > 0);
        expect(store.db).toBe(original);
        writing.reject(new Error('Disk full'));
        await pending;
        await nextTick();

        expect(store.db).toBe(original);
        expect(store.selectedGroupUuid).toBe('original-group');
        expect(store.dbVersion).toBe(0);
        expect(toasts.value[0].message).toContain('Could not restore');
        expect(page.modal.props.busy).toBe(false);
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
        expect(page.modal.props.busy).toBe(true);
        writing.resolve(20);
        await newRestore;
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
        expect(commandCalls('save_database')).toHaveLength(1);
    });

    test('ignores a selection not in the current backup list', async () => {
        const page = await mountPage();
        await page.open();
        await page.restore({ path: '/tmp/other.kdbx.bak' });
        expect(commandCalls('read_database')).toHaveLength(0);
        expect(commandCalls('save_database')).toHaveLength(0);
    });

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
