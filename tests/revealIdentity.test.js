import { beforeEach, expect, test } from 'bun:test';
import { markRaw, nextTick, reactive, ref } from 'vue';
import {
    allText,
    findFirst,
    installDomGlobals,
    loadVueComponent,
    makeStubComponent,
    mount,
} from './helpers/vueSfc.js';

beforeEach(() => installDomGlobals());
const clipboard = {
    useClipboard: () => ({ activeCopyField: ref(null), copy() {} }),
};
const stubs = {
    '../../composables/useClipboard': clipboard,
    '../../composables/useClipboard.js': clipboard,
};
const show = (root) =>
    findFirst(
        root,
        (node) => node.type === 'button' && node.props.title === 'Show',
    ).props.onClick();
const entry = (id, password) =>
    markRaw({ uuid: { id }, fields: new Map([['Password', password]]) });

for (const kind of ['password', 'custom']) {
    test(`${kind} reveal resets on entry identity, mode and history revision`, async () => {
        const component = await loadVueComponent(
            `src/components/entry-detail/${kind === 'password' ? 'EntryViewFields' : 'EntryCustomFields'}.vue`,
            stubs,
        );
        const selected = ref(entry('first', 'first-secret'));
        const revision = ref(0);
        const editing = ref(false);
        const fields = ref([
            { key: 'API Key', value: 'first-secret', protected: true },
        ]);
        const { root, unmount } = mount(component, () => ({
            entry: selected.value,
            fields: fields.value,
            isEditing: editing.value,
            revealRevision: revision.value,
        }));
        show(root);
        await nextTick();
        expect(allText(root)).toContain('first-secret');
        selected.value = entry('second', 'second-secret');
        fields.value = [
            { key: 'API Key', value: 'second-secret', protected: true },
        ];
        await nextTick();
        expect(allText(root)).not.toContain('second-secret');
        show(root);
        await nextTick();
        expect(allText(root)).toContain('second-secret');
        revision.value++;
        await nextTick();
        expect(allText(root)).not.toContain('second-secret');
        if (kind === 'custom') {
            show(root);
            await nextTick();
            editing.value = true;
            await nextTick();
            editing.value = false;
            await nextTick();
            expect(allText(root)).not.toContain('second-secret');
        }
        unmount();
    });
}

for (const key of ['constructor', 'toString', '__proto__']) {
    test(`protected custom field ${key} is masked, toggles, and resets across entries`, async () => {
        const component = await loadVueComponent(
            'src/components/entry-detail/EntryCustomFields.vue',
            stubs,
        );
        const selected = ref(entry('first', 'unused'));
        const fields = ref([
            { key, value: 'first-fixture-secret', protected: true },
        ]);
        const { root, unmount } = mount(component, () => ({
            entry: selected.value,
            fields: fields.value,
        }));
        const button = (title) =>
            findFirst(
                root,
                (node) => node.type === 'button' && node.props.title === title,
            );
        expect(allText(root)).not.toContain('first-fixture-secret');
        expect(button('Show')).toBeTruthy();
        button('Show').props.onClick();
        await nextTick();
        expect(allText(root)).toContain('first-fixture-secret');
        button('Hide').props.onClick();
        await nextTick();
        expect(allText(root)).not.toContain('first-fixture-secret');
        button('Show').props.onClick();
        await nextTick();
        expect(allText(root)).toContain('first-fixture-secret');
        selected.value = entry('second', 'unused');
        fields.value = [
            { key, value: 'second-fixture-secret', protected: true },
        ];
        await nextTick();
        expect(allText(root)).not.toContain('second-fixture-secret');
        expect(button('Show')).toBeTruthy();
        button('Show').props.onClick();
        await nextTick();
        expect(allText(root)).toContain('second-fixture-secret');
        unmount();
    });
}

test('raw standard fields refresh when the database version changes, including empty notes', async () => {
    const component = await loadVueComponent(
        'src/components/entry-detail/EntryViewFields.vue',
        stubs,
    );
    const current = entry('same', 'before');
    const revision = ref(0);
    const { root, unmount } = mount(component, () => ({
        entry: current,
        refreshKey: revision.value,
    }));
    expect(allText(root)).not.toContain('new note');
    current.fields.set('UserName', 'updated-user');
    current.fields.set('Password', 'updated-secret');
    current.fields.set('Notes', 'new note');
    revision.value++;
    await nextTick();
    expect(allText(root)).toContain('updated-user');
    expect(allText(root)).toContain('new note');
    expect(allText(root)).not.toContain('updated-secret');
    show(root);
    await nextTick();
    expect(allText(root)).toContain('updated-secret');
    current.fields.set('Notes', '');
    revision.value++;
    await nextTick();
    expect(allText(root)).not.toContain('new note');
    unmount();
});

test('EntryDetail propagates history restoration to real password and custom fields', async () => {
    const store = reactive({ dbVersion: 0 });
    let restore;
    const copies = [];
    const opened = [];
    const viewClipboard = {
        useClipboard: () => ({
            activeCopyField: ref(null),
            copy: (value, id, options) => copies.push({ value, id, options }),
        }),
    };
    const view = await loadVueComponent(
        'src/components/entry-detail/EntryViewFields.vue',
        {
            ...stubs,
            '../../composables/useClipboard': viewClipboard,
            '@tauri-apps/plugin-opener': {
                openUrl: async (url) => opened.push(url),
            },
        },
    );
    const custom = await loadVueComponent(
        'src/components/entry-detail/EntryCustomFields.vue',
        stubs,
    );
    const nullChild = (name) => ({ default: makeStubComponent(name) });
    const component = await loadVueComponent('src/components/EntryDetail.vue', {
        ...stubs,
        '../store': { useStore: () => store },
        '../composables/usePlatform': {
            usePlatform: () => ({ isMac: ref(false) }),
        },
        '../composables/useClipboard': clipboard,
        '../composables/useEntryIcons': {
            useEntryIcons: () => ({ downloadIcon() {} }),
        },
        '../composables/useEntryForm': {
            useEntryForm: () => ({
                isEditing: ref(false),
                isDirty: ref(false),
                form: ref({ CustomFields: [] }),
                startEdit() {},
                cancelEdit() {},
                saveEdit() {},
            }),
        },
        '../composables/useEntryAttachments': {
            useEntryAttachments: () => ({
                attachments: ref([]),
                attachmentThumbnails: ref(new Map()),
                totalAttachmentsSize: ref(0),
                pendingLargeAttachment: ref(null),
                showPreview: ref(false),
                previewUrl: ref(null),
                previewName: ref(''),
            }),
        },
        './entry-detail/EntryViewFields.vue': { default: view },
        './entry-detail/EntryCustomFields.vue': { default: custom },
        './entry-detail/EntryEditFields.vue': nullChild('EditFields'),
        './entry-detail/EntryAttachments.vue': nullChild('Attachments'),
        './entry-detail/EntryMetadata.vue': nullChild('Metadata'),
        './entry-detail/AttachmentPreviewModal.vue': nullChild('Preview'),
        './InputModal.vue': nullChild('InputModal'),
        './ConfirmModal.vue': nullChild('ConfirmModal'),
        './entry-detail/EntryHistory.vue': {
            default: {
                setup(_, { emit }) {
                    restore = (index) => emit('restore', index);
                    return () => null;
                },
            },
        },
    });
    const { ProtectedValue } = await import('kdbxweb');
    const field = ProtectedValue.fromString('custom-secret');
    const old = {
        fields: new Map([
            ['UserName', 'historical-user'],
            ['Password', 'historical-secret'],
            ['URL', 'https://historical.example'],
            ['Notes', 'historical-notes'],
            ['API Key', field],
        ]),
    };
    const current = markRaw({
        uuid: { id: 'one' },
        fields: new Map([
            ['UserName', 'current-user'],
            ['Password', 'current-secret'],
            ['URL', 'https://current.example'],
            ['Notes', 'current-notes'],
            ['API Key', field],
        ]),
        history: [old],
        times: { update() {} },
        pushHistory() {
            this.history.push({ fields: new Map(this.fields) });
        },
        copyFrom(other) {
            this.fields = new Map(other.fields);
        },
    });
    const { root, unmount } = mount(component, () => ({
        entry: current,
        onUpdated: () => store.dbVersion++,
    }));
    show(root);
    await nextTick();
    show(root);
    await nextTick();
    expect(allText(root)).toContain('current-secret');
    expect(allText(root)).toContain('custom-secret');
    store.dbVersion++;
    await nextTick();
    expect(allText(root)).toContain('current-secret');
    expect(allText(root)).toContain('custom-secret');
    restore(0);
    await nextTick();
    expect(allText(root)).not.toContain('current-secret');
    expect(allText(root)).not.toContain('historical-secret');
    expect(allText(root)).not.toContain('custom-secret');
    expect(allText(root)).toContain('historical-user');
    expect(allText(root)).toContain('historical-notes');
    expect(allText(root)).toContain('https://historical.example');
    for (const oldValue of [
        'current-user',
        'current-notes',
        'https://current.example',
    ]) {
        expect(allText(root)).not.toContain(oldValue);
    }
    const link = findFirst(
        root,
        (node) =>
            node.type === 'a' &&
            node.props.href === 'https://historical.example/',
    );
    expect(link).toBeTruthy();
    await link.props.onClick({ preventDefault() {} });
    expect(opened).toEqual(['https://historical.example/']);
    for (const label of ['username', 'password', 'url', 'notes']) {
        findFirst(
            root,
            (node) =>
                node.type === 'button' && node.props.title === `Copy ${label}`,
        ).props.onClick();
    }
    expect(copies).toEqual([
        {
            value: 'historical-user',
            id: 'UserName',
            options: { autoClear: false },
        },
        {
            value: 'historical-secret',
            id: 'Password',
            options: { autoClear: true },
        },
        {
            value: 'https://historical.example',
            id: 'URL',
            options: { autoClear: false },
        },
        {
            value: 'historical-notes',
            id: 'Notes',
            options: { autoClear: false },
        },
    ]);
    show(root);
    await nextTick();
    expect(allText(root)).toContain('historical-secret');
    unmount();
});
