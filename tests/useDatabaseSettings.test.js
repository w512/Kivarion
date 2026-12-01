import {
    afterEach,
    beforeEach,
    describe,
    expect,
    mock,
    spyOn,
    test,
} from 'bun:test';
import { h, nextTick, shallowReactive } from 'vue';
import * as kdbxweb from 'kdbxweb';
import * as tauriCore from '@tauri-apps/api/core';
import { useDatabaseSettings } from '../src/composables/useDatabaseSettings.js';
import { biometricPreferenceKey } from '../src/databasePreferences.js';
import {
    allText,
    findFirst,
    installDomGlobals,
    loadVueComponent,
    makeStubComponent,
    renderer,
} from './helpers/vueSfc.js';

let store;
let actions;
let queuedAfterSave;
let invokeHandlers;
let invokeSpy;
let loadSpy;
let consoleErrorSpy;
let storage;

function deferred() {
    let resolve;
    const promise = new Promise((done) => {
        resolve = done;
    });
    return { promise, resolve };
}

async function tick() {
    await Promise.resolve();
    await nextTick();
    await Promise.resolve();
}

async function mountSettings() {
    let api;
    const app = renderer.createApp({
        setup() {
            api = useDatabaseSettings(store, { actions });
            return () => null;
        },
    });
    app.mount({});
    await tick();
    return { api, app };
}

beforeEach(async () => {
    storage = new Map();
    globalThis.localStorage = {
        getItem: (key) => storage.get(key) ?? null,
        setItem: (key, value) => storage.set(key, String(value)),
        removeItem: (key) => storage.delete(key),
    };

    const credentials = new kdbxweb.Credentials(
        kdbxweb.ProtectedValue.fromString('old password'),
        null,
    );
    await credentials.ready;
    store = shallowReactive({
        db: {
            credentials,
            meta: { name: 'Old name' },
        },
        filePath: '/vaults/main.kdbx',
        touchDb: mock(() => {}),
    });

    queuedAfterSave = [];
    actions = {
        rememberCredentialsOnDisk: mock(() => {}),
        runAfterSuccessfulSave: mock((run) => queuedAfterSave.push(run)),
        saveDatabaseChanges: mock(async () => true),
    };

    invokeHandlers = {
        remembered_key_file: async () => null,
        read_database: async () => new Uint8Array([1, 2, 3]),
        remember_key_file: async () => {},
        save_biometric_password: async () => {},
        delete_biometric_password: async () => {},
    };
    invokeSpy = spyOn(tauriCore, 'invoke').mockImplementation((cmd, args) => {
        const handler = invokeHandlers[cmd];
        return handler ? handler(args) : Promise.resolve();
    });
    loadSpy = spyOn(kdbxweb.Kdbx, 'load').mockResolvedValue({});
    consoleErrorSpy = spyOn(console, 'error').mockImplementation(() => {});
});

afterEach(() => {
    invokeSpy?.mockRestore();
    loadSpy?.mockRestore();
    consoleErrorSpy?.mockRestore();
});

// Use real encrypted bytes for the last-factor regression: refusing a change
// must leave both the live credentials and the file it would have rekeyed alone.
async function makeVaultWithKeyFile(password = null) {
    const keyPath = '/keys/original.key';
    const keyBytes = new Uint8Array(32).fill(7);
    const credentials = new kdbxweb.Credentials(
        password ? kdbxweb.ProtectedValue.fromString(password) : null,
        // kdbxweb takes ownership and obfuscates the buffer in place.
        keyBytes.slice(0),
    );
    await credentials.ready;
    const db = kdbxweb.Kdbx.create(credentials, 'Old name');
    db.setKdf(kdbxweb.Consts.KdfId.Aes);
    let fileBytes = await db.save();
    store.db = db;
    invokeHandlers.remembered_key_file = async () => keyPath;
    invokeHandlers.read_database = async ({ path }) => {
        if (path === keyPath) return keyBytes;
        if (path === '/keys/replacement.key') return new Uint8Array(32).fill(8);
        if (path === store.filePath) return fileBytes;
        throw new Error('Unexpected fixture path');
    };
    actions.saveDatabaseChanges.mockImplementation(async () => {
        fileBytes = await store.db.save();
        return true;
    });
    loadSpy.mockRestore();
    loadSpy = spyOn(kdbxweb.Kdbx, 'load');
    return {
        credentials,
        keyPath,
        get bytes() {
            return fileBytes;
        },
    };
}

describe('database settings', () => {
    test('renames the database and saves without replacing its credentials', async () => {
        const oldCredentials = store.db.credentials;
        const { api, app } = await mountSettings();
        api.openDatabaseSettings();

        await api.confirmDatabaseSettings({
            name: '  Personal vault  ',
            password: '',
            currentPassword: '',
            keyFilePath: null,
            keyFileChanged: false,
        });

        expect(store.db.meta.name).toBe('Personal vault');
        expect(store.db.credentials).toBe(oldCredentials);
        expect(actions.rememberCredentialsOnDisk).not.toHaveBeenCalled();
        expect(actions.runAfterSuccessfulSave).not.toHaveBeenCalled();
        expect(store.touchDb).toHaveBeenCalledTimes(1);
        expect(actions.saveDatabaseChanges).toHaveBeenCalledTimes(1);
        expect(api.showSettingsModal.value).toBe(false);
        app.unmount();
    });

    test('keeps the dialog and database untouched when current credentials are wrong', async () => {
        const oldCredentials = store.db.credentials;
        loadSpy.mockRejectedValueOnce(new Error('invalid key'));
        const { api, app } = await mountSettings();
        api.openDatabaseSettings();

        await api.confirmDatabaseSettings({
            name: 'Changed name',
            password: 'new password',
            currentPassword: 'wrong password',
            keyFilePath: null,
            keyFileChanged: false,
        });

        expect(api.settingsError.value).toBe(
            'Current password or key file is incorrect.',
        );
        expect(api.settingsBusy.value).toBe(false);
        expect(api.showSettingsModal.value).toBe(true);
        expect(store.db.meta.name).toBe('Old name');
        expect(store.db.credentials).toBe(oldCredentials);
        expect(store.touchDb).not.toHaveBeenCalled();
        expect(actions.saveDatabaseChanges).not.toHaveBeenCalled();
        app.unmount();
    });

    test('does not apply a password after the database locks during verification', async () => {
        const verification = deferred();
        loadSpy.mockImplementationOnce(() => verification.promise);
        const originalDb = store.db;
        const { api, app } = await mountSettings();
        api.openDatabaseSettings();

        const confirmation = api.confirmDatabaseSettings({
            name: 'Changed name',
            password: 'new password',
            currentPassword: 'old password',
            keyFilePath: null,
            keyFileChanged: false,
        });
        await tick();
        store.db = null;
        verification.resolve({});
        await confirmation;

        expect(originalDb.meta.name).toBe('Old name');
        expect(actions.rememberCredentialsOnDisk).not.toHaveBeenCalled();
        expect(store.touchDb).not.toHaveBeenCalled();
        expect(actions.saveDatabaseChanges).not.toHaveBeenCalled();
        expect(api.settingsBusy.value).toBe(false);
        app.unmount();
    });

    test('queues key-file and Touch ID records until a save succeeds', async () => {
        invokeHandlers.remembered_key_file = async () => '/keys/old.key';
        storage.set(biometricPreferenceKey(store.filePath), 'true');
        const oldCredentials = store.db.credentials;
        const { api, app } = await mountSettings();
        expect(api.currentKeyFilePath.value).toBe('/keys/old.key');
        api.openDatabaseSettings();

        await api.confirmDatabaseSettings({
            name: 'Updated vault',
            password: 'new password',
            currentPassword: 'old password',
            keyFilePath: '/keys/new.key',
            keyFileChanged: true,
        });

        expect(actions.rememberCredentialsOnDisk).toHaveBeenCalledWith(
            oldCredentials,
        );
        expect(store.db.credentials).not.toBe(oldCredentials);
        expect(queuedAfterSave).toHaveLength(2);
        expect(
            invokeSpy.mock.calls.some(([cmd]) => cmd === 'remember_key_file'),
        ).toBe(false);
        expect(
            invokeSpy.mock.calls.some(
                ([cmd]) => cmd === 'save_biometric_password',
            ),
        ).toBe(false);

        await queuedAfterSave[0]();
        await queuedAfterSave[1]();

        expect(invokeSpy).toHaveBeenCalledWith('remember_key_file', {
            dbPath: '/vaults/main.kdbx',
            keyPath: '/keys/new.key',
        });
        expect(invokeSpy).toHaveBeenCalledWith('save_biometric_password', {
            id: '/vaults/main.kdbx',
            pass: 'new password',
        });
        expect(api.currentKeyFilePath.value).toBe('/keys/new.key');
        app.unmount();
    });

    test('rejects removing the only key file without touching the database, file or saved associations', async () => {
        const vault = await makeVaultWithKeyFile();
        const originalBytes = vault.bytes;
        const originalDb = store.db;
        const preference = biometricPreferenceKey(store.filePath);
        storage.set(preference, 'true');
        const { api, app } = await mountSettings();
        api.openDatabaseSettings();

        await api.confirmDatabaseSettings({
            name: 'Must not be applied',
            password: '',
            currentPassword: '',
            keyFilePath: null,
            keyFileChanged: true,
        });

        expect(api.settingsError.value).toContain(
            'master password or a key file',
        );
        expect(api.settingsBusy.value).toBe(false);
        expect(api.showSettingsModal.value).toBe(true);
        expect(store.db).toBe(originalDb);
        expect(store.db.credentials).toBe(vault.credentials);
        expect(store.db.meta.name).toBe('Old name');
        expect(store.touchDb).not.toHaveBeenCalled();
        expect(actions.rememberCredentialsOnDisk).not.toHaveBeenCalled();
        expect(actions.runAfterSuccessfulSave).not.toHaveBeenCalled();
        expect(actions.saveDatabaseChanges).not.toHaveBeenCalled();
        expect(api.currentKeyFilePath.value).toBe(vault.keyPath);
        expect(queuedAfterSave).toHaveLength(0);
        expect(storage.get(preference)).toBe('true');
        expect(
            invokeSpy.mock.calls.some(([cmd]) => cmd === 'remember_key_file'),
        ).toBe(false);
        expect(vault.bytes).toBe(originalBytes);
        const reopened = await kdbxweb.Kdbx.load(
            vault.bytes,
            vault.credentials,
        );
        expect(reopened.meta.name).toBe('Old name');
        app.unmount();
    });

    test('allows replacing the only key file and saves a vault readable with the new key', async () => {
        const vault = await makeVaultWithKeyFile();
        const { api, app } = await mountSettings();
        api.openDatabaseSettings();

        await api.confirmDatabaseSettings({
            name: 'Updated vault',
            password: '',
            currentPassword: '',
            keyFilePath: '/keys/replacement.key',
            keyFileChanged: true,
        });

        expect(api.settingsError.value).toBe('');
        expect(api.showSettingsModal.value).toBe(false);
        expect(store.db.credentials.passwordHash).toBeUndefined();
        const next = new kdbxweb.Credentials(null, new Uint8Array(32).fill(8));
        await next.ready;
        const reopened = await kdbxweb.Kdbx.load(vault.bytes, next);
        expect(reopened.meta.name).toBe('Updated vault');
        expect(actions.saveDatabaseChanges).toHaveBeenCalledTimes(1);
        expect(queuedAfterSave).toHaveLength(1);
        await queuedAfterSave[0]();
        expect(api.currentKeyFilePath.value).toBe('/keys/replacement.key');
        app.unmount();
    });

    test('allows removing a key file when the existing password is retained', async () => {
        const vault = await makeVaultWithKeyFile('old password');
        const { api, app } = await mountSettings();
        api.openDatabaseSettings();

        await api.confirmDatabaseSettings({
            name: 'Updated vault',
            password: '',
            currentPassword: 'old password',
            keyFilePath: null,
            keyFileChanged: true,
        });

        expect(api.settingsError.value).toBe('');
        expect(store.db.credentials.passwordHash).toBe(
            vault.credentials.passwordHash,
        );
        expect(store.db.credentials.keyFileHash).toBeUndefined();
        const next = new kdbxweb.Credentials(
            kdbxweb.ProtectedValue.fromString('old password'),
        );
        await next.ready;
        expect((await kdbxweb.Kdbx.load(vault.bytes, next)).meta.name).toBe(
            'Updated vault',
        );
        expect(actions.saveDatabaseChanges).toHaveBeenCalledTimes(1);
        app.unmount();
    });

    test('allows renaming a key-file-only database without replacing its credentials', async () => {
        const vault = await makeVaultWithKeyFile();
        const { api, app } = await mountSettings();
        api.openDatabaseSettings();
        await api.confirmDatabaseSettings({
            name: 'Updated vault',
            password: '',
            currentPassword: '',
            keyFilePath: vault.keyPath,
            keyFileChanged: false,
        });

        expect(api.settingsError.value).toBe('');
        expect(store.db.credentials).toBe(vault.credentials);
        expect(
            (await kdbxweb.Kdbx.load(vault.bytes, vault.credentials)).meta.name,
        ).toBe('Updated vault');
        expect(actions.saveDatabaseChanges).toHaveBeenCalledTimes(1);
        app.unmount();
    });

    test('shows the last-factor error inline and lets the user correct it with a new password', async () => {
        installDomGlobals();
        const vault = await makeVaultWithKeyFile();
        const Modal = await loadVueComponent(
            'src/components/DatabaseSettingsModal.vue',
            {
                './BaseModal.vue': {
                    default: makeStubComponent('BaseModal', {
                        renderSlot: true,
                    }),
                },
                './PasswordStrength.vue': {
                    default: makeStubComponent('PasswordStrength'),
                },
            },
        );
        let api;
        let confirmation;
        const root = { type: 'root', children: [] };
        const app = renderer.createApp({
            setup() {
                api = useDatabaseSettings(store, { actions });
                return () =>
                    h(Modal, {
                        show: api.showSettingsModal.value,
                        busy: api.settingsBusy.value,
                        error: api.settingsError.value,
                        dbName: store.db.meta.name,
                        keyFilePath: api.currentKeyFilePath.value,
                        onConfirm: (payload) => {
                            confirmation = api.confirmDatabaseSettings(payload);
                        },
                        onClearError: () => {
                            api.settingsError.value = '';
                        },
                    });
            },
        });
        app.mount(root);
        await tick();
        api.openDatabaseSettings();
        await nextTick();
        const button = (label) =>
            findFirst(
                root,
                (node) => node.type === 'button' && allText(node) === label,
            );
        button('Remove').props.onClick();
        await nextTick();
        button('Save Changes').props.onClick();
        await confirmation;
        await nextTick();

        expect(allText(root)).toContain('master password or a key file');
        expect(api.showSettingsModal.value).toBe(true);
        expect(actions.saveDatabaseChanges).not.toHaveBeenCalled();
        const input = (placeholder) =>
            findFirst(
                root,
                (node) =>
                    node.type === 'input' &&
                    node.props.placeholder === placeholder,
            );
        input('New password').props['onUpdate:modelValue']('new password');
        await nextTick();
        input('Repeat new password').props['onUpdate:modelValue'](
            'new password',
        );
        await nextTick();
        button('Save Changes').props.onClick();
        await confirmation;
        await nextTick();

        expect(api.settingsError.value).toBe('');
        expect(api.showSettingsModal.value).toBe(false);
        expect(actions.saveDatabaseChanges).toHaveBeenCalledTimes(1);
        expect(store.db.credentials.keyFileHash).toBeUndefined();
        const next = new kdbxweb.Credentials(
            kdbxweb.ProtectedValue.fromString('new password'),
        );
        await next.ready;
        expect((await kdbxweb.Kdbx.load(vault.bytes, next)).meta.name).toBe(
            'Old name',
        );
        app.unmount();
    });

    test('drops a stale Touch ID preference if updating its secret fails', async () => {
        const preferenceKey = biometricPreferenceKey(store.filePath);
        storage.set(preferenceKey, 'true');
        invokeHandlers.save_biometric_password = async () => {
            throw new Error('keychain unavailable');
        };
        const { api, app } = await mountSettings();
        api.openDatabaseSettings();

        await api.confirmDatabaseSettings({
            name: 'Updated vault',
            password: 'new password',
            currentPassword: 'old password',
            keyFilePath: null,
            keyFileChanged: false,
        });
        expect(queuedAfterSave).toHaveLength(1);

        await queuedAfterSave[0]();

        expect(invokeSpy).toHaveBeenCalledWith('delete_biometric_password', {
            id: '/vaults/main.kdbx',
        });
        expect(storage.has(preferenceKey)).toBe(false);
        app.unmount();
    });
});
