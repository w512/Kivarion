import { computed, ref, watch } from 'vue';
import * as kdbxweb from 'kdbxweb';
import {
    getField,
    isStandardFieldName,
    normalizeFieldName,
    STANDARD_FIELDS,
} from '../utils';
import { pushEntryHistory } from '../entryHistory';
import { invalidateEntryIconRequest } from '../iconRequests.js';
import { showErrorToast } from '../toast';
import {
    cardFieldError,
    isCreditCard,
    isCreditCardField,
    isCreditCardSecret,
    normalizeExpiry,
} from '../creditCard.js';

export function useEntryForm(props, emit, customFields, downloadIconCallback) {
    const isEditing = ref(false);
    const form = ref({
        Title: '',
        UserName: '',
        Password: '',
        URL: '',
        Notes: '',
        CustomFields: [],
    });
    const initialFormSnapshot = ref('');
    const isDirty = computed(
        () =>
            isEditing.value &&
            snapshotForm(form.value) !== initialFormSnapshot.value,
    );

    function loadForm() {
        const card = isCreditCard(props.entry);
        form.value = {
            Title: getField(props.entry, 'Title'),
            UserName: getField(props.entry, 'UserName'),
            Password: getField(props.entry, 'Password'),
            URL: getField(props.entry, 'URL'),
            Notes: getField(props.entry, 'Notes'),
            CustomFields: customFields.value.map((f) => ({
                key: f.key,
                value: cardDraftValue(card, f.key, f.value ?? ''),
                protected: !!f.protected,
                // Which section edits a row is decided once, here, and not by
                // its name: a generic row the user types "PIN" into must stay
                // in the generic editor, where it is being typed.
                ...(card && isCreditCardField(f.key)
                    ? { cardField: true }
                    : {}),
            })),
        };
        initialFormSnapshot.value = snapshotForm(form.value);
    }

    // The card editor accepts MM/YY alone, so an expiry another client wrote
    // as "12/2030" is rewritten before the input ever shows it — its first
    // keystroke would otherwise cut it to "12/20". The snapshot is taken after
    // this, so the rewrite alone is not an edit; it is written with the next
    // real one. A shape that cannot be read stays and blocks the save.
    function cardDraftValue(card, key, value) {
        if (!card || key !== 'Expiry Date') return value;
        return normalizeExpiry(value) ?? value;
    }

    function snapshotForm(value) {
        return JSON.stringify(value);
    }

    watch(
        () => props.entry?.uuid?.id,
        () => {
            isEditing.value = !!props.isNew;
            loadForm();
        },
        { immediate: true },
    );

    function startEdit() {
        loadForm();
        isEditing.value = true;
    }

    function cancelEdit() {
        isEditing.value = false;
        loadForm();
    }

    function saveEdit() {
        const entry = props.entry;
        const normalizedCustomFields = validateCustomFields();
        if (!normalizedCustomFields) return false;

        // Nothing was edited: leave edit mode without touching the entry.
        // Writing anyway would push a duplicate version into the entry's
        // history and rewrite the whole database (full KDF + re-encrypt of a
        // vault that can be tens of megabytes) for no change at all.
        // Validation still runs above, so a genuinely broken form is reported
        // rather than quietly dismissed.
        if (!isDirty.value && !props.isNew) {
            isEditing.value = false;
            return true;
        }

        const needsIcon =
            form.value.URL &&
            (!entry.customIcon || getField(entry, 'URL') !== form.value.URL);

        if (getField(entry, 'URL') !== form.value.URL)
            invalidateEntryIconRequest(entry);
        if (!props.isNew) pushEntryHistory(entry);
        entry.fields.set('Title', form.value.Title);
        entry.fields.set('UserName', form.value.UserName);
        entry.fields.set(
            'Password',
            kdbxweb.ProtectedValue.fromString(form.value.Password),
        );
        entry.fields.set('URL', form.value.URL);
        entry.fields.set('Notes', form.value.Notes);

        const newKeys = new Set(normalizedCustomFields.map((f) => f.key));

        // Remove old custom fields not present in form
        for (const [key] of entry.fields) {
            if (!STANDARD_FIELDS.includes(key) && !newKeys.has(key)) {
                entry.fields.delete(key);
            }
        }

        // Add/Update fields from form
        for (const field of normalizedCustomFields) {
            entry.fields.set(
                field.key,
                field.protected
                    ? kdbxweb.ProtectedValue.fromString(field.value)
                    : field.value,
            );
        }

        entry.times.update();
        initialFormSnapshot.value = snapshotForm(form.value);
        isEditing.value = false;
        emit(props.isNew ? 'created' : 'updated');

        if (needsIcon && downloadIconCallback) {
            downloadIconCallback(entry);
        }
        return true;
    }

    function validateCustomFields() {
        const normalized = [];
        const seenKeys = new Map();

        for (const field of form.value.CustomFields) {
            const key = (field.key || '').trim();
            if (!key) continue;

            if (isStandardFieldName(key)) {
                showErrorToast(
                    `“${key}” is a standard field and cannot be used as a custom field name.`,
                );
                return null;
            }

            const normalizedKey = normalizeFieldName(key);
            if (seenKeys.has(normalizedKey)) {
                const cardDuplicate =
                    field.cardField || seenKeys.get(normalizedKey).cardField;
                showErrorToast(
                    cardDuplicate
                        ? `“${key}” is already a Credit Card field.`
                        : `Custom field “${key}” is duplicated.`,
                );
                return null;
            }

            const cardError =
                field.cardField && cardFieldError(key, field.value);
            if (cardError) {
                showErrorToast(`${key}: ${cardError}`);
                return null;
            }

            seenKeys.set(normalizedKey, field);
            normalized.push({
                key,
                value: field.value ?? '',
                // A foreign client may have made a card secret plain text.
                // The next save of this entry restores its protection (an
                // edit with no changes writes nothing, so not that one).
                protected:
                    !!field.protected ||
                    (!!field.cardField && isCreditCardSecret(key)),
            });
        }

        return normalized;
    }

    return {
        isEditing,
        isDirty,
        form,
        startEdit,
        cancelEdit,
        saveEdit,
    };
}
