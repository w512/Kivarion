import {
    afterAll,
    afterEach,
    beforeEach,
    describe,
    expect,
    mock,
    spyOn,
    test,
} from 'bun:test';
import { computed, reactive } from 'vue';
import { useIconPicker } from '../src/composables/useIconPicker.js';
import { buildDatabaseView } from '../src/kdbxView.js';
import * as kdbxweb from 'kdbxweb';

globalThis.__KIVARION_ICON_DEBOUNCE_MS__ = 0;
globalThis.__KIVARION_ICON_CACHE_MAX_ENTRIES__ = 2;

const originalWindowDescriptor = Object.getOwnPropertyDescriptor(
    globalThis,
    'window',
);
const iconEventListeners = new Map();
Object.defineProperty(globalThis, 'window', {
    configurable: true,
    value: {
        addEventListener(type, listener) {
            iconEventListeners.set(type, listener);
        },
        dispatchEvent(event) {
            iconEventListeners.get(event.type)?.(event);
        },
    },
});

let currentStore;
let fetchMock;
let consoleErrorSpy;

mock.module('../src/store.js', () => ({
    useStore: () => currentStore,
}));

mock.module('@tauri-apps/plugin-http', () => ({
    fetch: (...args) => fetchMock(...args),
}));

const { clearEntryIconCaches, useEntryIcons } =
    await import('../src/composables/useEntryIcons.js');
const { ICON_DOWNLOAD } = await import('../src/iconDownload.js');
const { resetToasts, toasts } = await import('../src/toast.js');

// The fetched bytes are sniffed, so a fixture has to be a recognizable image:
// three arbitrary bytes are what the download path now rejects.
const PNG_SIGNATURE = [0x89, 0x50, 0x4e, 0x47];
const ICO_SIGNATURE = [0x00, 0x00, 0x01, 0x00];

function png(...tail) {
    return [...PNG_SIGNATURE, ...tail];
}

function response({
    ok = true,
    status = 200,
    type = 'image/png',
    length,
    bytes = png(1, 2, 3),
} = {}) {
    const data = new Uint8Array(bytes).buffer;
    return {
        ok,
        status,
        headers: {
            get(name) {
                const key = name.toLowerCase();
                if (key === 'content-type') return type;
                if (key === 'content-length')
                    return length ?? String(data.byteLength);
                return null;
            },
        },
        arrayBuffer: async () => data,
    };
}

function makeEntry(url = 'https://example.com') {
    return {
        uuid: kdbxweb.KdbxUuid.random(),
        fields: new Map([['URL', url]]),
        times: { update: mock(() => {}) },
    };
}

function makeStore(entries) {
    const root = { entries, groups: [] };
    currentStore = reactive({
        downloadSiteIcons: true,
        db: {
            meta: { customIcons: new Map() },
            getDefaultGroup: () => root,
        },
    });
    return currentStore;
}

async function tick() {
    await new Promise((resolve) => setTimeout(resolve, 0));
    await Promise.resolve();
}

beforeEach(() => {
    clearEntryIconCaches();
    resetToasts();
    fetchMock = mock(async () => response());
    currentStore = null;
    consoleErrorSpy = spyOn(console, 'error').mockImplementation(() => {});
});

afterEach(() => {
    consoleErrorSpy?.mockRestore();
});

afterAll(() => {
    if (originalWindowDescriptor) {
        Object.defineProperty(globalThis, 'window', originalWindowDescriptor);
    } else {
        delete globalThis.window;
    }
    delete globalThis.__KIVARION_ICON_CACHE_MAX_ENTRIES__;
});

describe('useEntryIcons', () => {
    test('manual selection through the real picker prevents a pending favicon from replacing it', async () => {
        let resolveFetch;
        fetchMock = mock(
            () =>
                new Promise((resolve) => {
                    resolveFetch = resolve;
                }),
        );
        const entry = makeEntry();
        const store = makeStore([entry]);
        store.dbVersion = 0;
        store.touchDb = () => {
            store.dbVersion++;
        };
        const emit = mock(() => {});
        const { downloadIcon } = useEntryIcons(emit);
        const databaseView = computed(() => {
            store.dbVersion;
            return buildDatabaseView(store.db);
        });
        const picker = useIconPicker(store, {
            databaseView,
            actions: { saveDatabaseChanges: mock(() => {}) },
            iconDataUrls: new Map(),
            downloadIcon,
        });
        const pending = downloadIcon(entry);
        await tick();
        picker.openEntryIconPicker(entry);
        picker.chooseStandardIcon(61);
        resolveFetch(response());
        expect(await pending).toBe(ICON_DOWNLOAD.CANCELLED);
        expect(entry.icon).toBe(61);
        expect(entry.customIcon).toBeUndefined();
        expect(store.db.meta.customIcons.size).toBe(0);
        expect(emit).not.toHaveBeenCalled();
        expect(toasts.value).toEqual([]);
    });

    test('the newer URL wins when the old fetch finishes last', async () => {
        const entry = makeEntry('https://old.example');
        const store = makeStore([entry]);
        const requests = new Map();
        fetchMock = mock(
            (url) => new Promise((resolve) => requests.set(url, resolve)),
        );
        const emit = mock(() => {});
        const { downloadIcon } = useEntryIcons(emit);
        const first = downloadIcon(entry);
        await tick();
        entry.fields.set('URL', 'https://new.example');
        const second = downloadIcon(entry);
        await tick();
        requests.get('https://icon.horse/icon/new.example')(
            response({ bytes: png(2) }),
        );
        expect(await second).toBe(ICON_DOWNLOAD.SET);
        const icon = entry.customIcon.id;
        requests.get('https://icon.horse/icon/old.example')(
            response({ bytes: png(1) }),
        );
        expect(await first).toBe(ICON_DOWNLOAD.CANCELLED);
        expect(entry.customIcon.id).toBe(icon);
        expect(store.db.meta.customIcons.get(icon).name).toBe('new.example');
        expect(store.db.meta.customIcons.size).toBe(1);
        expect(emit).toHaveBeenCalledTimes(1);
        expect(toasts.value).toEqual([]);
    });

    for (const change of [
        'changed URL',
        'removed URL',
        'deleted entry',
        'replacement entry',
        'recycle bin',
        'database replacement',
    ]) {
        test(`cancels a fetch after ${change}`, async () => {
            let resolveFetch;
            fetchMock = mock(
                () =>
                    new Promise((resolve) => {
                        resolveFetch = resolve;
                    }),
            );
            const entry = makeEntry('https://old.example');
            const store = makeStore([entry]);
            const db = store.db;
            const root = db.getDefaultGroup();
            const emit = mock(() => {});
            const { downloadIcon } = useEntryIcons(emit);
            const pending = downloadIcon(entry);
            await tick();
            if (change === 'changed URL')
                entry.fields.set('URL', 'https://new.example');
            if (change === 'removed URL') entry.fields.delete('URL');
            if (change === 'deleted entry') root.entries.splice(0, 1);
            if (change === 'replacement entry')
                root.entries.splice(0, 1, { ...entry });
            if (change === 'recycle bin') {
                root.entries.splice(0, 1);
                const id = kdbxweb.KdbxUuid.random();
                db.meta.recycleBinUuid = id;
                root.groups.push({ uuid: id, entries: [entry], groups: [] });
            }
            if (change === 'database replacement')
                store.db = {
                    meta: { customIcons: new Map() },
                    getDefaultGroup: () => ({ entries: [entry], groups: [] }),
                };
            resolveFetch(response());
            expect(await pending).toBe(ICON_DOWNLOAD.CANCELLED);
            expect(entry.customIcon).toBeUndefined();
            expect(db.meta.customIcons.size).toBe(0);
            expect(emit).not.toHaveBeenCalled();
            expect(toasts.value).toEqual([]);
        });
    }

    test('a failed stale request does not report an error', async () => {
        let rejectFetch;
        fetchMock = mock(
            () =>
                new Promise((_, reject) => {
                    rejectFetch = reject;
                }),
        );
        const entry = makeEntry('https://old.example');
        makeStore([entry]);
        const { downloadIcon } = useEntryIcons(mock(() => {}));
        const pending = downloadIcon(entry);
        await tick();
        entry.fields.set('URL', 'https://new.example');
        rejectFetch(new Error('old network failure'));
        expect(await pending).toBe(ICON_DOWNLOAD.CANCELLED);
        expect(toasts.value).toEqual([]);
    });

    test('fetches png icons, assigns a custom icon and emits an update', async () => {
        const entry = makeEntry();
        const store = makeStore([entry]);
        const emit = mock(() => {});

        const { downloadIcon } = useEntryIcons(emit);
        const changed = await downloadIcon(entry);
        await tick();

        expect(changed).toBe(ICON_DOWNLOAD.SET);
        expect(fetchMock).toHaveBeenCalledTimes(1);
        expect(entry.customIcon).toBeTruthy();
        expect(store.db.meta.customIcons.size).toBe(1);
        expect(entry.times.update).toHaveBeenCalledTimes(1);
        expect(emit).toHaveBeenCalledWith('updated');
    });

    test('does not contact icon.horse when website icons are disabled', async () => {
        const entry = makeEntry();
        const store = makeStore([entry]);
        store.downloadSiteIcons = false;

        const { downloadIcon } = useEntryIcons(mock(() => {}));
        expect(await downloadIcon(entry)).toBe(ICON_DOWNLOAD.OFF);
        expect(fetchMock).not.toHaveBeenCalled();
        expect(entry.customIcon).toBeUndefined();
    });

    // A favicon is whatever the site publishes, and ICO is still the common
    // case; the old `image/png` content-type allowlist turned most real sites
    // into "Unexpected icon content-type: image/x-icon".
    test('accepts an icon the server labels image/x-icon', async () => {
        fetchMock = mock(async () =>
            response({ type: 'image/x-icon', bytes: [...ICO_SIGNATURE, 9] }),
        );
        const entry = makeEntry('https://ico.example');
        const store = makeStore([entry]);
        const emit = mock(() => {});

        const { downloadIcon } = useEntryIcons(emit);
        const changed = await downloadIcon(entry);
        await tick();

        expect(changed).toBe(ICON_DOWNLOAD.SET);
        expect(store.db.meta.customIcons.size).toBe(1);
        expect(emit).toHaveBeenCalled();
    });

    // The header is the server's claim; the bytes are what gets stored in the
    // vault and rendered. Sniffing rejects an HTML error page even when it is
    // labelled as an image, which the old header check did not.
    test('rejects a response whose bytes are not an image', async () => {
        fetchMock = mock(async () =>
            response({ type: 'image/png', bytes: [60, 33] }),
        );
        const entry = makeEntry('https://bad.example');
        const store = makeStore([entry]);
        const emit = mock(() => {});

        const { downloadIcon } = useEntryIcons(emit);
        const changed = await downloadIcon(entry);
        await tick();

        expect(changed).toBe(ICON_DOWNLOAD.FAILED);
        expect(entry.customIcon).toBeUndefined();
        expect(store.db.meta.customIcons.size).toBe(0);
        expect(emit).not.toHaveBeenCalled();
    });

    test('does not emit or add a new icon when fetched bytes are unchanged', async () => {
        const entry = makeEntry('https://same.example');
        const store = makeStore([entry]);
        const icon = kdbxweb.KdbxUuid.random();
        store.db.meta.customIcons.set(icon.id, {
            data: new Uint8Array(png(1, 2, 3)).buffer,
        });
        entry.customIcon = icon;
        const emit = mock(() => {});

        const { downloadIcon } = useEntryIcons(emit);
        const changed = await downloadIcon(entry);
        await tick();

        expect(changed).toBe(ICON_DOWNLOAD.UNCHANGED);
        expect(store.db.meta.customIcons.size).toBe(1);
        expect(entry.customIcon.id).toBe(icon.id);
        expect(emit).not.toHaveBeenCalled();
    });

    test('removes the previous custom icon when it becomes unused', async () => {
        fetchMock = mock(async () => response({ bytes: png(9, 8, 7) }));
        const entry = makeEntry('https://replace.example');
        const store = makeStore([entry]);
        const oldIcon = kdbxweb.KdbxUuid.random();
        store.db.meta.customIcons.set(oldIcon.id, {
            data: new Uint8Array([1, 1, 1]).buffer,
        });
        entry.customIcon = oldIcon;

        const { downloadIcon } = useEntryIcons(mock(() => {}));
        const changed = await downloadIcon(entry);
        await tick();

        expect(changed).toBe(ICON_DOWNLOAD.SET);
        expect(store.db.meta.customIcons.has(oldIcon.id)).toBe(false);
        expect(store.db.meta.customIcons.size).toBe(1);
    });

    test('keeps the previous custom icon when another entry still uses it', async () => {
        fetchMock = mock(async () => response({ bytes: png(7, 7, 7) }));
        const entry = makeEntry('https://shared.example');
        const otherEntry = makeEntry('https://other.example');
        const store = makeStore([entry, otherEntry]);
        const oldIcon = kdbxweb.KdbxUuid.random();
        store.db.meta.customIcons.set(oldIcon.id, {
            data: new Uint8Array([1, 1, 1]).buffer,
        });
        entry.customIcon = oldIcon;
        otherEntry.customIcon = oldIcon;

        const { downloadIcon } = useEntryIcons(mock(() => {}));
        const changed = await downloadIcon(entry);
        await tick();

        expect(changed).toBe(ICON_DOWNLOAD.SET);
        expect(store.db.meta.customIcons.has(oldIcon.id)).toBe(true);
        expect(store.db.meta.customIcons.size).toBe(2);
    });

    test('clears the icon cache before the database locks', async () => {
        const entries = [
            makeEntry('https://clear.example/a'),
            makeEntry('https://clear.example/b'),
            makeEntry('https://clear.example/c'),
        ];
        makeStore(entries);
        const { downloadIcon } = useEntryIcons(mock(() => {}));

        await downloadIcon(entries[0]);
        await downloadIcon(entries[1]);
        expect(fetchMock).toHaveBeenCalledTimes(1);

        window.dispatchEvent({ type: 'kivarion:before-lock' });
        await downloadIcon(entries[2]);
        expect(fetchMock).toHaveBeenCalledTimes(2);
    });

    test('evicts the least recently used icon when the cache is full', async () => {
        const entries = [
            makeEntry('https://first-cache.example/a'),
            makeEntry('https://second-cache.example'),
            makeEntry('https://third-cache.example'),
            makeEntry('https://first-cache.example/b'),
        ];
        makeStore(entries);
        const { downloadIcon } = useEntryIcons(mock(() => {}));

        for (const entry of entries) await downloadIcon(entry);

        expect(fetchMock).toHaveBeenCalledTimes(4);
    });

    test('coalesces concurrent fetches for the same domain', async () => {
        let resolveFetch;
        fetchMock = mock(
            () =>
                new Promise((resolve) => {
                    resolveFetch = () =>
                        resolve(response({ bytes: png(4, 5, 6) }));
                }),
        );
        const entryA = makeEntry('https://cache.example/a');
        const entryB = makeEntry('https://cache.example/b');
        makeStore([entryA, entryB]);
        const { downloadIcon } = useEntryIcons(mock(() => {}));

        const first = downloadIcon(entryA);
        const second = downloadIcon(entryB);
        await tick();
        resolveFetch();

        expect(await first).toBe(ICON_DOWNLOAD.SET);
        expect(await second).toBe(ICON_DOWNLOAD.SET);
        expect(fetchMock).toHaveBeenCalledTimes(1);
    });

    test('tells the user when the download failed', async () => {
        // The button that asked for the icon must say that nothing came of
        // it: the entry menu, the picker and the automatic download after a
        // URL change all go through here.
        fetchMock = mock(async () => {
            throw new Error('the network is down');
        });
        const entry = makeEntry();
        makeStore([entry]);

        const { downloadIcon } = useEntryIcons(mock(() => {}));
        const status = await downloadIcon(entry);
        await tick();

        expect(status).toBe(ICON_DOWNLOAD.FAILED);
        expect(toasts.value.map((toast) => toast.message)).toContain(
            'Could not download an icon for this site.',
        );
    });

    test('reports an unavailable URL only for an explicit request', async () => {
        const entry = makeEntry('');
        makeStore([entry]);
        const { downloadIcon } = useEntryIcons(mock(() => {}));

        expect(await downloadIcon(entry)).toBe(ICON_DOWNLOAD.NO_URL);
        expect(toasts.value).toEqual([]);
        expect(await downloadIcon(entry, { reportUnavailable: true })).toBe(
            ICON_DOWNLOAD.NO_URL,
        );
        expect(toasts.value.map((toast) => toast.message)).toContain(
            'This entry has no web address to take an icon from.',
        );
        expect(fetchMock).not.toHaveBeenCalled();
    });

    test('does not report an icon fetch that completes after the database locks', async () => {
        let resolveFetch;
        fetchMock = mock(
            () =>
                new Promise((resolve) => {
                    resolveFetch = () => resolve(response());
                }),
        );
        const entry = makeEntry();
        const store = makeStore([entry]);
        const emit = mock(() => {});
        const { downloadIcon } = useEntryIcons(emit);

        const pending = downloadIcon(entry);
        await tick();
        window.dispatchEvent({ type: 'kivarion:before-lock' });
        // The save queue may still be flushing: store.db is not null yet.
        expect(store.db).not.toBeNull();
        resolveFetch();

        expect(await pending).toBe(ICON_DOWNLOAD.CANCELLED);
        expect(entry.customIcon).toBeUndefined();
        expect(emit).not.toHaveBeenCalled();
        expect(toasts.value).toEqual([]);
    });

    test('does not report a failed icon fetch after the database locks', async () => {
        let rejectFetch;
        fetchMock = mock(
            () =>
                new Promise((_, reject) => {
                    rejectFetch = () => reject(new Error('network went away'));
                }),
        );
        const entry = makeEntry();
        const store = makeStore([entry]);
        const { downloadIcon } = useEntryIcons(mock(() => {}));

        const pending = downloadIcon(entry);
        await tick();
        window.dispatchEvent({ type: 'kivarion:before-lock' });
        store.db = null;
        rejectFetch();

        expect(await pending).toBe(ICON_DOWNLOAD.CANCELLED);
        expect(toasts.value).toEqual([]);
    });

    test('superseding a pending request does not pretend its icon was unchanged', async () => {
        const entry = makeEntry();
        makeStore([entry]);
        const { downloadIcon } = useEntryIcons(mock(() => {}));

        const first = downloadIcon(entry);
        const second = downloadIcon(entry);
        expect(await first).toBe(ICON_DOWNLOAD.CANCELLED);
        expect(await second).toBe(ICON_DOWNLOAD.SET);
        expect(toasts.value).toEqual([]);
    });

    test('says nothing when the site served the icon the entry already had', async () => {
        const entry = makeEntry('https://same.example');
        const store = makeStore([entry]);
        const icon = kdbxweb.KdbxUuid.random();
        store.db.meta.customIcons.set(icon.id, {
            data: new Uint8Array(png(1, 2, 3)).buffer,
        });
        entry.customIcon = icon;

        const { downloadIcon } = useEntryIcons(mock(() => {}));
        const status = await downloadIcon(entry);
        await tick();

        expect(status).toBe(ICON_DOWNLOAD.UNCHANGED);
        expect(toasts.value).toEqual([]);
    });
});
