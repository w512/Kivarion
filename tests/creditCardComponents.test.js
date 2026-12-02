import { afterEach, beforeEach, expect, test } from 'bun:test';
import { nextTick, ref } from 'vue';
import {
    allText,
    findFirst,
    installDomGlobals,
    loadVueComponent,
    makeStubComponent,
    mount,
} from './helpers/vueSfc.js';

let originalStorage;
let unmounts;
beforeEach(() => {
    installDomGlobals();
    unmounts = [];
    originalStorage = Object.getOwnPropertyDescriptor(
        globalThis,
        'localStorage',
    );
    const storage = new Map();
    Object.defineProperty(globalThis, 'localStorage', {
        configurable: true,
        value: {
            getItem: (key) => storage.get(key) ?? null,
            setItem: (key, value) => storage.set(key, String(value)),
        },
    });
});
afterEach(() => {
    for (const unmount of unmounts) unmount();
    if (originalStorage)
        Object.defineProperty(globalThis, 'localStorage', originalStorage);
    else delete globalThis.localStorage;
});
function mountComponent(component, props) {
    const mounted = mount(component, props);
    unmounts.push(mounted.unmount);
    return mounted;
}

async function mountCard(props) {
    const copies = [];
    const component = await loadVueComponent(
        'src/components/entry-detail/CreditCardFields.vue',
        {
            '../../composables/useClipboard.js': {
                useClipboard: () => ({
                    activeCopyField: ref(null),
                    copy: (...args) => copies.push(args),
                }),
            },
        },
    );
    return { ...mountComponent(component, () => ({ ...props })), copies };
}

test('card view masks secrets, reveals independently and copies with auto-clear', async () => {
    const fields = [
        { key: 'Card Number', value: '4111 1111 1111 1111', protected: true },
        { key: 'PIN', value: '0007', protected: false },
        { key: 'Cardholder', value: 'Test Person', protected: false },
    ];
    const { root, copies } = await mountCard({ fields, entryId: 'card-1' });
    expect(allText(root)).not.toContain('4111');
    expect(allText(root)).not.toContain('0007');
    const button = (label) =>
        findFirst(root, (node) => node.props?.['aria-label'] === label);
    button('Show card number').props.onClick();
    await nextTick();
    expect(allText(root)).toContain('4111 1111 1111 1111');
    expect(allText(root)).not.toContain('0007');
    button('Copy card number').props.onClick();
    button('Copy cardholder').props.onClick();
    // Digits only: a payment form's maxlength would truncate the spaced form.
    expect(copies).toEqual([
        ['4111111111111111', 'Card Number', { autoClear: true }],
        ['Test Person', 'Cardholder', { autoClear: false }],
    ]);
});

test('card number is shown in groups of four, and masked without giving away its length', async () => {
    const fields = [
        { key: 'Card Number', value: '4111111111111111111', protected: true },
    ];
    const { root } = await mountCard({ fields, entryId: 'card-1' });
    expect(allText(root)).toContain('•••• •••• •••• ••••');
    findFirst(
        root,
        (node) => node.props?.['aria-label'] === 'Show card number',
    ).props.onClick();
    await nextTick();
    expect(allText(root)).toContain('4111 1111 1111 1111 111');
});

test('card number input regroups as it is typed and keeps the caret beside its digit', async () => {
    const modelValue = [
        {
            key: 'Card Number',
            value: '41111111',
            protected: true,
            cardField: true,
        },
    ];
    let updated;
    const { root } = await mountCard({
        modelValue,
        isEditing: true,
        'onUpdate:modelValue': (value) => (updated = value),
    });
    const input = findFirst(
        root,
        (node) =>
            node.type === 'input' &&
            node.props.placeholder === '1234 5678 9012 3456',
    );
    // A number stored without spaces (another client) is shown grouped.
    expect(input.props.value).toBe('4111 1111');

    // "5" typed after the first digit: "45111 1111", caret at 2.
    const target = { value: '45111 1111', selectionEnd: 2, selection: null };
    target.setSelectionRange = (start, end) =>
        (target.selection = [start, end]);
    input.props.onInput({ target, inputType: 'insertText' });
    expect(target.value).toBe('4511 1111 1');
    expect(target.selection).toEqual([2, 2]);
    expect(updated[0].value).toBe('4511 1111 1');
});

test('a Luhn failure is a warning shown once the focus leaves the number', async () => {
    const modelValue = [
        {
            key: 'Card Number',
            value: '4111 1111 1111 1112',
            protected: true,
            cardField: true,
        },
    ];
    const { root } = await mountCard({ modelValue, isEditing: true });
    const input = () =>
        findFirst(
            root,
            (node) =>
                node.type === 'input' &&
                node.props.placeholder === '1234 5678 9012 3456',
        );
    expect(allText(root)).toMatch(/fails the Luhn check/);
    // A warning, not an error: the input is not marked invalid.
    expect(input().props['aria-invalid']).toBeUndefined();
    expect(input().props['aria-describedby']).toBeTruthy();

    input().props.onFocus();
    await nextTick();
    expect(allText(root)).not.toMatch(/Luhn/);
    input().props.onBlur();
    await nextTick();
    expect(allText(root)).toMatch(/Luhn/);
});

test('an expiry that is not MM/YY is an error while editing and a warning in the view', async () => {
    const editing = await mountCard({
        modelValue: [
            {
                key: 'Expiry Date',
                value: 'Dec 30',
                protected: false,
                cardField: true,
            },
        ],
        isEditing: true,
    });
    const input = findFirst(
        editing.root,
        (node) => node.type === 'input' && node.props.placeholder === 'MM/YY',
    );
    expect(input.props['aria-invalid']).toBe(true);
    expect(allText(editing.root)).toMatch(/MM\/YY format/);

    const viewing = await mountCard({
        fields: [{ key: 'Expiry Date', value: 'Dec 30', protected: false }],
        entryId: 'card-1',
    });
    expect(allText(viewing.root)).toMatch(/MM\/YY format/);
});

test('the view shows a readable legacy expiry as MM/YY', async () => {
    const { root } = await mountCard({
        fields: [{ key: 'Expiry Date', value: '12/2099', protected: false }],
        entryId: 'card-1',
    });
    expect(allText(root)).toContain('12/99');
    expect(allText(root)).not.toContain('2099');
    expect(allText(root)).not.toMatch(/MM\/YY format/);
});

test('expiry input inserts the slash as the month completes', async () => {
    let updated;
    const { root } = await mountCard({
        modelValue: [],
        isEditing: true,
        'onUpdate:modelValue': (value) => (updated = value),
    });
    const input = findFirst(
        root,
        (node) => node.type === 'input' && node.props.placeholder === 'MM/YY',
    );
    const target = { value: '12', selectionEnd: 2 };
    target.setSelectionRange = (start) => (target.caret = start);
    input.props.onInput({ target, inputType: 'insertText' });
    expect(target.value).toBe('12/');
    expect(target.caret).toBe(3);
    expect(updated).toEqual([
        { key: 'Expiry Date', value: '12/', protected: false, cardField: true },
    ]);
});

test('an expired card says so in the view', async () => {
    const { root } = await mountCard({
        fields: [{ key: 'Expiry Date', value: '01/20', protected: false }],
        entryId: 'card-1',
    });
    expect(allText(root)).toMatch(/has expired/);
});

test('card reveal state resets when another entry with identical field keys is selected', async () => {
    const entryId = ref('first');
    const fields = [{ key: 'PIN', value: '0123', protected: true }];
    const { root } = await mountCard({
        fields,
        get entryId() {
            return entryId.value;
        },
    });
    findFirst(
        root,
        (node) => node.props?.['aria-label'] === 'Show pin',
    ).props.onClick();
    await nextTick();
    expect(allText(root)).toContain('0123');
    entryId.value = 'second';
    await nextTick();
    expect(allText(root)).not.toContain('0123');
});

test('card reveal resets on history restoration even with the same fields', async () => {
    const revision = ref(0);
    const fields = [{ key: 'PIN', value: '0123', protected: true }];
    const { root } = await mountCard({
        fields,
        get revealRevision() {
            return revision.value;
        },
    });
    findFirst(
        root,
        (node) => node.props?.['aria-label'] === 'Show pin',
    ).props.onClick();
    await nextTick();
    expect(allText(root)).toContain('0123');
    revision.value++;
    await nextTick();
    expect(allText(root)).not.toContain('0123');
});

test('card editor keeps PIN a string and adds a missing field as a card row', async () => {
    // The editor is handed only the rows it owns; a missing field (deleted by
    // another client) comes back flagged, so it stays in this section.
    const modelValue = [
        { key: 'Bank', value: 'keep', protected: false, cardField: true },
    ];
    let updated;
    const { root } = await mountCard({
        modelValue,
        isEditing: true,
        'onUpdate:modelValue': (value) => (updated = value),
    });
    const pin = findFirst(
        root,
        (node) => node.type === 'input' && node.props.placeholder === 'PIN',
    );
    expect(pin.props.type).toBe('password');
    pin.props.onInput({ target: { value: '0012' } });
    expect(updated).toEqual([
        modelValue[0],
        { key: 'PIN', value: '0012', protected: true, cardField: true },
    ]);
});

test('entry list offers the card template without changing the ordinary plus action', async () => {
    const added = [];
    const component = await loadVueComponent('src/components/EntryList.vue', {
        './entry-list/EntryItem.vue': {
            default: makeStubComponent('EntryItem'),
        },
        './entry-list/EntrySort.vue': {
            default: makeStubComponent('EntrySort'),
        },
        './entry-list/EntryListEmpty.vue': {
            default: makeStubComponent('EntryListEmpty'),
        },
    });
    const { root } = mountComponent(component, () => ({
        entries: [],
        onAdd: (...args) => added.push(args),
    }));
    findFirst(
        root,
        (node) => node.props?.['aria-label'] === 'New entry',
    ).props.onClick();
    expect(added).toEqual([[]]);
    findFirst(
        root,
        (node) => node.props?.['aria-label'] === 'New entry from template',
    ).props.onClick();
    await nextTick();
    const card = findFirst(
        root,
        (node) =>
            node.props?.role === 'menuitem' &&
            allText(node).includes('Credit Card'),
    );
    expect(card).not.toBeNull();
    card.props.onClick();
    expect(added[1]).toEqual(['credit-card']);
});

test('entry list lets Escape through unless its add menu is open', async () => {
    const component = await loadVueComponent('src/components/EntryList.vue', {
        './entry-list/EntryListEmpty.vue': {
            default: makeStubComponent('EntryListEmpty'),
        },
    });
    const { root } = mountComponent(component, () => ({ entries: [] }));
    const actions = () =>
        findFirst(root, (node) => node.props?.class === 'add-entry-actions');
    const escape = () => {
        let stopped = false;
        actions().props.onKeydown({
            key: 'Escape',
            stopPropagation: () => (stopped = true),
        });
        return stopped;
    };
    const menuOpen = () =>
        !!findFirst(root, (node) => node.props?.role === 'menu');

    // With the menu closed, Escape belongs to the page (clear search, close
    // the entry) even though the focus sits on the arrow after a pick.
    expect(escape()).toBe(false);

    findFirst(
        root,
        (node) => node.props?.['aria-label'] === 'New entry from template',
    ).props.onClick();
    await nextTick();
    expect(menuOpen()).toBe(true);
    expect(escape()).toBe(true);
    await nextTick();
    expect(menuOpen()).toBe(false);
});

test('entry list closes its add menu when the focus leaves it, not on a bare blur', async () => {
    const component = await loadVueComponent('src/components/EntryList.vue', {
        './entry-list/EntryListEmpty.vue': {
            default: makeStubComponent('EntryListEmpty'),
        },
    });
    const { root } = mountComponent(component, () => ({ entries: [] }));
    const actions = () =>
        findFirst(root, (node) => node.props?.class === 'add-entry-actions');
    const menuOpen = () =>
        !!findFirst(root, (node) => node.props?.role === 'menu');
    findFirst(
        root,
        (node) => node.props?.['aria-label'] === 'New entry from template',
    ).props.onClick();
    await nextTick();

    // WebKit blurs with no related target on mousedown over a menu item;
    // closing then would swallow the click that follows.
    actions().props.onFocusout({ relatedTarget: null });
    await nextTick();
    expect(menuOpen()).toBe(true);

    actions().props.onFocusout({ relatedTarget: { outside: true } });
    await nextTick();
    expect(menuOpen()).toBe(false);
});

test('entry list hides creation actions in the recycle bin', async () => {
    const component = await loadVueComponent('src/components/EntryList.vue', {
        './entry-list/EntryListEmpty.vue': {
            default: makeStubComponent('EntryListEmpty'),
        },
    });
    const { root } = mountComponent(component, () => ({ canRestore: true }));
    expect(
        findFirst(
            root,
            (node) => node.props?.['aria-label'] === 'New entry from template',
        ),
    ).toBeNull();
});
