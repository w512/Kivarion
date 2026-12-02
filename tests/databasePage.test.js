import { beforeEach, describe, expect, test } from 'bun:test';
import { nextTick, reactive } from 'vue';
import { makeFakeDatabase } from './helpers/fakeDatabase.js';
import {
    allText,
    findFirst,
    installDomGlobals,
    loadVueComponent,
    renderer,
} from './helpers/vueSfc.js';
import { resetDatabaseActions } from '../src/composables/useDatabaseActions.js';

// `DatabasePage` is now composition and little else: it builds the view model
// and hands it, plus one shared selection object, to the composables that hold
// the actual state. What is left to get wrong is the wiring, so this mounts the
// real page against stubbed children and checks that what each column is given
// follows what the user did — and that a forced lock takes everything down.

let store;
let db;
let rendered;
let root;
/** Whether the open entry reports an unsaved edit. */
let entryHasUnsavedChanges = false;
/** Every route the page pushed to. */
let routerPushes = [];

/** Records every mount of a stubbed child, with live `props` and `attrs`. */
function captureStub(name, props = [], exposed = null) {
    return {
        default: {
            name,
            props,
            inheritAttrs: false,
            setup(componentProps, { attrs, expose }) {
                (rendered[name] ||= []).push({ props: componentProps, attrs });
                if (exposed) expose(exposed);
                return () => null;
            },
        },
    };
}

const memory = new Map();

async function mountPage() {
    const stubs = {
        '../store.js': { useStore: () => store },
        'vue-router': {
            useRouter: () => ({
                replace() {},
                push: async (route) => {
                    routerPushes.push(route);
                },
            }),
        },
        '@tauri-apps/api/path': { homeDir: async () => '/Users/tester' },
        '../composables/useClipboard.js': {
            useClipboard: () => ({ copy: () => {} }),
        },
        '../components/GroupTree.vue': captureStub('GroupTree', [
            'groups',
            'selectedGroupUuid',
            'allEntriesCount',
            'collapsedGroups',
        ]),
        '../components/EntryList.vue': captureStub('EntryList', [
            'entries',
            'selectedEntryUuid',
            'canRestore',
        ]),
        '../components/EntryDetail.vue': captureStub(
            'EntryDetail',
            ['entry', 'isNew'],
            {
                // The draft guard asks the open entry whether it has unsaved
                // changes, and answers "save it" when the user chooses to keep
                // it.
                hasUnsavedChanges: () => entryHasUnsavedChanges,
                savePendingEdit: () => true,
                discardPendingEdit: () => {
                    entryHasUnsavedChanges = false;
                },
            },
        ),
        '../components/DatabaseHeader.vue': captureStub('DatabaseHeader', [
            'dbName',
            'filePath',
            'search',
            'saveState',
        ]),
        '../components/ConfirmModal.vue': captureStub('ConfirmModal', [
            'show',
            'title',
            'message',
        ]),
        '../components/InputModal.vue': captureStub('InputModal', [
            'show',
            'title',
            'modelValue',
        ]),
        '../components/DatabaseSettingsModal.vue': captureStub(
            'DatabaseSettingsModal',
            ['show', 'dbName', 'keyFilePath', 'busy', 'error'],
        ),
        '../components/IconPickerModal.vue': captureStub('IconPickerModal', [
            'show',
            'targetName',
            'customIcons',
            'selectedIconId',
            'selectedCustomIconId',
            'canDownloadFavicon',
        ]),
        // The real one registers a module-level `kivarion:before-lock` listener
        // against whatever `window` existed when it was first imported, which
        // would leak into `useEntryIcons.test.js` through the shared registry.
        '../composables/useEntryIcons.js': {
            useEntryIcons: () => ({ downloadIcon: async () => false }),
        },
    };

    const component = await loadVueComponent(
        'src/pages/DatabasePage.vue',
        stubs,
    );
    root = { type: 'root', props: {}, children: [] };
    renderer.createApp(component).mount(root);
    return root;
}

const last = (name) => rendered[name]?.at(-1);
const confirmModalTitled = (fragment) =>
    rendered.ConfirmModal.find((modal) =>
        modal.props.title?.includes(fragment),
    );

beforeEach(() => {
    installDomGlobals();
    // The key-file association is read from the backend as the page mounts.
    window.__TAURI_INTERNALS__ = { invoke: async () => null };
    memory.clear();
    globalThis.localStorage = {
        getItem: (key) => (memory.has(key) ? memory.get(key) : null),
        setItem: (key, value) => memory.set(key, String(value)),
        removeItem: (key) => memory.delete(key),
        get length() {
            return memory.size;
        },
        key: (index) => [...memory.keys()][index] ?? null,
    };

    // The save state is a module-level singleton that outlives any one page.
    resetDatabaseActions();
    rendered = {};
    routerPushes = [];
    entryHasUnsavedChanges = false;
    db = makeFakeDatabase();
    db.meta.memoryProtection = {};
    store = reactive({
        db,
        dbVersion: 0,
        filePath: '/tmp/test.kdbx',
        selectedGroupUuid: null,
        knownMtime: null,
        touchDb() {
            store.dbVersion++;
        },
    });
});

describe('DatabasePage', () => {
    test('a new entry is an unsaved draft and closing it leaves the database unchanged', async () => {
        await mountPage();
        last('EntryList').attrs.onAdd();
        await nextTick();
        expect(last('EntryDetail').props.isNew).toBe(true);
        expect(db.root.entries).toHaveLength(1);
        expect(store.dbVersion).toBe(0);
        last('EntryDetail').attrs.onClose();
        await nextTick();
        expect(db.root.entries).toHaveLength(1);
        expect(last('EntryList').props.entries).toHaveLength(1);
    });
    test('opens on the root group with the tree and its entries', async () => {
        await mountPage();

        expect(store.selectedGroupUuid).toBe('root');
        expect(last('DatabaseHeader').props.dbName).toBe('Test Vault');
        expect(last('GroupTree').props.groups[0].name).toBe('Root');
        // The bin is excluded from the count, and from "All Entries".
        expect(last('GroupTree').props.allEntriesCount).toBe(2);
        expect(last('EntryList').props.entries.map((row) => row.title)).toEqual(
            ['Root Entry'],
        );
        // Nothing selected yet, so there is no detail column.
        expect(rendered.EntryDetail).toBe(undefined);
    });

    test('selecting a group and an entry moves both columns', async () => {
        await mountPage();

        last('GroupTree').attrs.onSelect('child');
        await nextTick();
        expect(last('EntryList').props.entries.map((row) => row.title)).toEqual(
            ['Child Entry'],
        );

        last('EntryList').attrs.onSelect('entry-child');
        await nextTick();
        expect(last('EntryDetail').props.entry).toBe(db.childEntry);
    });

    test('the entry list offers Restore only inside the Recycle Bin', async () => {
        await mountPage();

        expect(last('EntryList').props.canRestore).toBe(false);

        last('GroupTree').attrs.onSelect('recycle');
        await nextTick();
        expect(last('EntryList').props.canRestore).toBe(true);
    });

    test('deleting the open entry raises the confirmation for it', async () => {
        await mountPage();

        last('GroupTree').attrs.onSelect('child');
        await nextTick();
        last('EntryList').attrs.onSelect('entry-child');
        await nextTick();
        last('EntryDetail').attrs.onDelete();
        await nextTick();

        const confirm = confirmModalTitled('entry');
        expect(confirm.props.show).toBe(true);
        expect(confirm.props.message).toContain('“Child Entry”');
        expect(confirm.props.message).toContain('Recycle Bin');
    });

    test('opens one icon picker for both the tree and the detail column', async () => {
        await mountPage();

        last('GroupTree').attrs.onChangeIcon('child');
        await nextTick();
        expect(last('IconPickerModal').props.show).toBe(true);
        expect(last('IconPickerModal').props.targetName).toBe('Child');
        // A group has no URL to derive a favicon domain from.
        expect(last('IconPickerModal').props.canDownloadFavicon).toBe(false);

        last('EntryList').attrs.onSelect('entry-child');
        await nextTick();
        last('EntryDetail').attrs.onChangeIcon();
        await nextTick();
        expect(last('IconPickerModal').props.targetName).toBe('Child Entry');
    });

    test('shows whether the last change has reached the file', async () => {
        await mountPage();
        expect(last('DatabaseHeader').props.saveState).toBe('saved');

        // A change that has not been written to the file yet. The header says
        // so: a pending write the user cannot see is a write they cannot wait
        // for.
        store.touchDb();
        await nextTick();
        expect(last('DatabaseHeader').props.saveState).toBe('unsaved');
    });

    test('leaving for the app settings asks about an unsaved entry edit first', async () => {
        await mountPage();

        last('EntryList').attrs.onSelect('entry-child');
        await nextTick();

        // The user is halfway through an edit. Leaving for the app settings
        // unmounts this page — and with it the draft, which lives in the
        // detail column — so the navigation has to ask first.
        entryHasUnsavedChanges = true;
        last('DatabaseHeader').attrs.onSettings();
        await nextTick();

        // Parked behind the question, not carried out.
        expect(routerPushes).toEqual([]);
        expect(allText(root)).toContain('Unsaved changes');

        // Answering "Save and continue" keeps the edit and goes on.
        const save = findFirst(
            root,
            (node) =>
                node.type === 'button' &&
                node.props?.class === 'confirm-btn' &&
                allText(node).includes('Save and continue'),
        );
        expect(save).not.toBeNull();
        save.props.onClick();
        await nextTick();
        await nextTick();

        expect(routerPushes).toEqual([{ name: 'settings' }]);
    });

    test('leaving for the app settings goes straight through without a draft', async () => {
        await mountPage();

        last('DatabaseHeader').attrs.onSettings();
        await nextTick();

        expect(routerPushes).toEqual([{ name: 'settings' }]);
        expect(allText(root)).not.toContain('Unsaved changes');
    });

    test('a forced lock closes every dialog and drops the selection', async () => {
        await mountPage();

        last('GroupTree').attrs.onSelect('child');
        await nextTick();
        last('EntryList').attrs.onSelect('entry-child');
        await nextTick();
        last('EntryDetail').attrs.onDelete();
        last('GroupTree').attrs.onRenameGroup('child');
        last('GroupTree').attrs.onChangeIcon('child');
        await nextTick();
        expect(last('IconPickerModal').props.show).toBe(true);
        expect(confirmModalTitled('entry').props.show).toBe(true);
        expect(last('InputModal').props.show).toBe(true);

        // What `useAutoLock` dispatches while the database is still open. The
        // page's handler has to reach into every composable it split into.
        window.dispatchEvent(new Event('kivarion:before-lock'));
        await nextTick();

        expect(confirmModalTitled('entry').props.show).toBe(false);
        expect(last('InputModal').props.show).toBe(false);
        expect(last('DatabaseSettingsModal').props.show).toBe(false);
        expect(last('IconPickerModal').props.show).toBe(false);
        expect(last('EntryList').props.selectedEntryUuid).toBe(null);
    });
});
