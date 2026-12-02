import { beforeEach, describe, expect, mock, test } from 'bun:test';
import { ref } from 'vue';
import { useEntryForm } from '../src/composables/useEntryForm.js';
import {
    invalidateEntryIconRequest,
    entryIconRequestIsCurrent,
} from '../src/iconRequests.js';
import { resetToasts, toasts } from '../src/toast.js';
import { initializeCreditCard, isCreditCard } from '../src/creditCard.js';

/** The messages currently on screen, newest last. */
function toastMessages() {
    return toasts.value.map((toast) => toast.message);
}

function makeEntry(fields = {}) {
    return {
        fields: new Map(Object.entries(fields)),
        times: { update: mock(() => {}) },
        pushHistory: mock(() => {}),
    };
}

function protectedValue(text) {
    return { getText: () => text };
}

describe('useEntryForm custom fields', () => {
    beforeEach(() => resetToasts());

    test('a new entry opens in edit mode and saves without creating history', () => {
        const entry = makeEntry();
        const emit = mock(() => {});
        const form = useEntryForm({ entry, isNew: true }, emit, ref([]));
        expect(form.isEditing.value).toBe(true);
        form.form.value.Title = 'First title';
        expect(form.saveEdit()).toBe(true);
        expect(entry.fields.get('Title')).toBe('First title');
        expect(entry.pushHistory).not.toHaveBeenCalled();
        expect(emit).toHaveBeenCalledWith('created');
    });

    test('saving a removed or changed URL invalidates outstanding favicon requests', () => {
        for (const nextUrl of ['', 'https://other.example']) {
            const entry = makeEntry({ URL: 'https://old.example' });
            const form = useEntryForm(
                { entry },
                mock(() => {}),
                ref([]),
            );
            const version = invalidateEntryIconRequest(entry);
            form.startEdit();
            form.form.value.URL = nextUrl;
            expect(form.saveEdit()).toBe(true);
            expect(entryIconRequestIsCurrent(entry, version)).toBe(false);
        }
    });

    test('tracks dirty edit state and resets after cancel/save', () => {
        const entry = makeEntry({ Title: 'Entry' });
        const emit = mock(() => {});
        const customFields = ref([]);
        const form = useEntryForm({ entry }, emit, customFields);

        expect(form.isDirty.value).toBe(false);
        form.startEdit();
        expect(form.isDirty.value).toBe(false);

        form.form.value.Title = 'Changed';
        expect(form.isDirty.value).toBe(true);

        form.cancelEdit();
        expect(form.isDirty.value).toBe(false);

        form.startEdit();
        form.form.value.Title = 'Saved';
        expect(form.isDirty.value).toBe(true);
        expect(form.saveEdit()).toBe(true);
        expect(form.isDirty.value).toBe(false);
    });

    test('keeps empty custom field values instead of deleting them', () => {
        const entry = makeEntry({
            Title: 'Entry',
            EmptyCustom: '',
        });
        const emit = mock(() => {});
        const customFields = ref([
            { key: 'EmptyCustom', value: '', protected: false },
        ]);
        const form = useEntryForm({ entry }, emit, customFields);

        form.startEdit();
        // Touch an unrelated field: a save with nothing changed is a no-op by
        // design, and this test is about what the write path does.
        form.form.value.Title = 'Renamed';
        const saved = form.saveEdit();

        expect(saved).toBe(true);
        expect(entry.fields.has('EmptyCustom')).toBe(true);
        expect(entry.fields.get('EmptyCustom')).toBe('');
        expect(emit).toHaveBeenCalledWith('updated');
    });

    test('a save with nothing changed leaves the entry and its history alone', () => {
        const entry = makeEntry({ Title: 'Entry', UserName: 'user' });
        const emit = mock(() => {});
        const customFields = ref([]);
        const form = useEntryForm({ entry }, emit, customFields);

        form.startEdit();
        const saved = form.saveEdit();

        // Exits edit mode and reports success, but writes nothing: pushing an
        // identical version into history would grow the vault on every stray
        // click and force a full re-encrypt.
        expect(saved).toBe(true);
        expect(form.isEditing.value).toBe(false);
        expect(entry.pushHistory).not.toHaveBeenCalled();
        expect(entry.times.update).not.toHaveBeenCalled();
        expect(emit).not.toHaveBeenCalled();
    });

    test('preserves protected custom fields as ProtectedValue on save', () => {
        const entry = makeEntry({
            Title: 'Entry',
            SecretCustom: protectedValue('hidden'),
        });
        const emit = mock(() => {});
        const customFields = ref([
            { key: 'SecretCustom', value: 'hidden', protected: true },
        ]);
        const form = useEntryForm({ entry }, emit, customFields);

        form.startEdit();
        form.form.value.CustomFields[0].value = 'new hidden';
        const saved = form.saveEdit();

        const savedValue = entry.fields.get('SecretCustom');
        expect(saved).toBe(true);
        expect(typeof savedValue.getText).toBe('function');
        expect(savedValue.getText()).toBe('new hidden');
    });

    test('edits card fields through the normal draft and history path with protection enforced', () => {
        const entry = makeEntry({ Title: 'Card' });
        initializeCreditCard(entry);
        // Simulate a foreign client writing a card secret as a plain string.
        entry.fields.set('PIN', '0123');
        const customFields = ref([
            { key: 'PIN', value: '0123', protected: false },
            { key: 'Bank', value: 'Example', protected: false },
            { key: 'Other', value: 'untouched', protected: true },
        ]);
        const emit = mock(() => {});
        const editor = useEntryForm({ entry }, emit, customFields);
        editor.startEdit();
        editor.form.value.CustomFields[0].value = '0007';
        expect(editor.isDirty.value).toBe(true);
        expect(editor.saveEdit()).toBe(true);
        expect(entry.fields.get('PIN').getText()).toBe('0007');
        expect(entry.fields.get('Other').getText()).toBe('untouched');
        expect(entry.fields.get('Bank')).toBe('Example');
        expect(isCreditCard(entry)).toBe(true);
        expect(entry.pushHistory).toHaveBeenCalledTimes(1);
        expect(emit).toHaveBeenCalledWith('updated');
    });

    test('flags the card rows of a card entry only, and protects only those', () => {
        const plain = makeEntry({ Title: 'Plain' });
        plain.fields.set('PIN', '1');
        const plainEditor = useEntryForm(
            { entry: plain },
            () => {},
            ref([{ key: 'PIN', value: '1', protected: false }]),
        );
        plainEditor.startEdit();
        expect(plainEditor.form.value.CustomFields[0].cardField).toBe(
            undefined,
        );

        const card = makeEntry({ Title: 'Card' });
        initializeCreditCard(card);
        card.fields.delete('PIN'); // removed by another client
        const editor = useEntryForm(
            { entry: card },
            () => {},
            ref([
                { key: 'Bank', value: '', protected: false },
                { key: 'Loyalty', value: '', protected: false },
            ]),
        );
        editor.startEdit();
        expect(
            editor.form.value.CustomFields.map((field) => !!field.cardField),
        ).toEqual([true, false]);
        // A generic row named "PIN" belongs to the generic editor, so its
        // own protection toggle decides, not the card template.
        editor.form.value.CustomFields.push({
            key: 'PIN',
            value: '7',
            protected: false,
        });
        expect(editor.saveEdit()).toBe(true);
        expect(card.fields.get('PIN')).toBe('7');
    });

    test('accepts only MM/YY for the expiry, rewriting a readable legacy one on load', () => {
        const card = makeEntry({ Title: 'Card' });
        initializeCreditCard(card);
        card.fields.set('Expiry Date', '12/2030');
        const customFields = ref([
            { key: 'Bank', value: '', protected: false },
            { key: 'Expiry Date', value: '12/2030', protected: false },
        ]);
        const editor = useEntryForm({ entry: card }, () => {}, customFields);

        // Rewritten before the input shows it, without counting as an edit…
        editor.startEdit();
        expect(editor.form.value.CustomFields[1].value).toBe('12/30');
        expect(editor.isDirty.value).toBe(false);
        // …and written together with the next real one.
        editor.form.value.CustomFields[0].value = 'Example';
        expect(editor.saveEdit()).toBe(true);
        expect(card.fields.get('Expiry Date')).toBe('12/30');

        customFields.value = [
            { key: 'Bank', value: 'Example', protected: false },
            { key: 'Expiry Date', value: '12/30', protected: false },
        ];
        editor.startEdit();
        editor.form.value.CustomFields[1].value = '13/30';
        expect(editor.saveEdit()).toBe(false);
        expect(toastMessages().at(-1)).toMatch(/Expiry Date: .*MM\/YY/);
        expect(card.fields.get('Expiry Date')).toBe('12/30');
    });

    test('an unreadable legacy expiry blocks the save until it is fixed', () => {
        const card = makeEntry({ Title: 'Card' });
        initializeCreditCard(card);
        card.fields.set('Expiry Date', 'Dec 30');
        const editor = useEntryForm(
            { entry: card },
            () => {},
            ref([
                { key: 'Bank', value: '', protected: false },
                { key: 'Expiry Date', value: 'Dec 30', protected: false },
            ]),
        );
        editor.startEdit();
        expect(editor.form.value.CustomFields[1].value).toBe('Dec 30');
        editor.form.value.CustomFields[0].value = 'Example';
        expect(editor.saveEdit()).toBe(false);
        editor.form.value.CustomFields[1].value = '12/30';
        expect(editor.saveEdit()).toBe(true);
        expect(card.fields.get('Expiry Date')).toBe('12/30');
    });

    test('a card number failing Luhn is saved anyway', () => {
        const card = makeEntry({ Title: 'Card' });
        initializeCreditCard(card);
        const editor = useEntryForm(
            { entry: card },
            () => {},
            ref([{ key: 'Card Number', value: '', protected: true }]),
        );
        editor.startEdit();
        editor.form.value.CustomFields[0].value = '4111 1111 1111 1112';
        expect(editor.saveEdit()).toBe(true);
        expect(card.fields.get('Card Number').getText()).toBe(
            '4111 1111 1111 1112',
        );
    });

    test('rejects custom fields that collide with standard field names', () => {
        const entry = makeEntry({
            Title: 'Entry',
            Password: protectedValue('secret'),
        });
        const emit = mock(() => {});
        const customFields = ref([
            { key: ' password ', value: 'plain leak', protected: false },
        ]);
        const form = useEntryForm({ entry }, emit, customFields);

        form.startEdit();
        const saved = form.saveEdit();

        expect(saved).toBe(false);
        expect(toastMessages().join()).toContain('standard field');
        expect(entry.pushHistory).not.toHaveBeenCalled();
        expect(entry.fields.get('Password').getText()).toBe('secret');
        expect(emit).not.toHaveBeenCalled();
    });

    test('rejects duplicate custom field names', () => {
        const entry = makeEntry({ Title: 'Entry' });
        const emit = mock(() => {});
        const customFields = ref([
            { key: 'ApiKey', value: 'one', protected: false },
            { key: ' apikey ', value: 'two', protected: true },
        ]);
        const form = useEntryForm({ entry }, emit, customFields);

        form.startEdit();
        const saved = form.saveEdit();

        expect(saved).toBe(false);
        expect(toastMessages().join()).toContain('duplicated');
        expect(entry.pushHistory).not.toHaveBeenCalled();
        expect(emit).not.toHaveBeenCalled();
    });
});
