<template>
    <section class="credit-card-fields" aria-label="Credit Card">
        <h3><CreditCard :size="17" aria-hidden="true" /> Credit Card</h3>
        <p
            v-if="!isEditing && !rows.some((field) => field.value)"
            class="empty-card"
        >
            Edit this entry to add your card details.
        </p>
        <div
            v-for="field in rows"
            v-show="isEditing || field.value"
            :key="field.key"
            class="card-field"
        >
            <label :for="isEditing ? inputId(field.key) : undefined">{{
                field.label
            }}</label>
            <div class="card-field-value">
                <input
                    v-if="isEditing"
                    :id="inputId(field.key)"
                    :value="
                        field.grouped
                            ? formatCardNumber(field.value)
                            : field.value
                    "
                    :type="
                        field.protected && !visible[field.key]
                            ? 'password'
                            : 'text'
                    "
                    :inputmode="field.inputmode"
                    :placeholder="field.placeholder || field.label"
                    autocomplete="off"
                    autocapitalize="off"
                    :spellcheck="false"
                    :aria-invalid="field.message?.kind === 'error' || undefined"
                    :aria-describedby="
                        field.message ? messageId(field.key) : undefined
                    "
                    @input="onInput(field, $event)"
                    @focus="focusedKey = field.key"
                    @blur="focusedKey = null"
                />
                <span v-else class="card-value">{{ displayValue(field) }}</span>
                <button
                    v-if="field.protected"
                    type="button"
                    class="card-action"
                    :title="`${visible[field.key] ? 'Hide' : 'Show'} ${field.label.toLowerCase()}`"
                    :aria-label="`${visible[field.key] ? 'Hide' : 'Show'} ${field.label.toLowerCase()}`"
                    :aria-pressed="!!visible[field.key]"
                    @click="visible[field.key] = !visible[field.key]"
                >
                    <EyeOff v-if="visible[field.key]" :size="15" />
                    <Eye v-else :size="15" />
                </button>
                <button
                    v-if="!isEditing"
                    type="button"
                    class="card-action"
                    :title="
                        activeCopyField === field.key
                            ? 'Copied!'
                            : `Copy ${field.label.toLowerCase()}`
                    "
                    :aria-label="`Copy ${field.label.toLowerCase()}`"
                    @click="
                        copy(
                            field.grouped
                                ? cardNumberForCopy(field.value)
                                : shownValue(field),
                            field.key,
                            { autoClear: field.protected },
                        )
                    "
                >
                    <Check v-if="activeCopyField === field.key" :size="15" />
                    <Copy v-else :size="15" />
                </button>
            </div>
            <p
                v-if="field.message"
                :id="messageId(field.key)"
                class="card-field-message"
                :class="`card-field-message--${field.message.kind}`"
                :role="field.message.kind === 'error' ? 'alert' : undefined"
            >
                <TriangleAlert :size="13" aria-hidden="true" />
                {{ field.message.text }}
            </p>
        </div>
    </section>
</template>

<script setup>
import { computed, ref, useId, watch } from 'vue';
import {
    Check,
    Copy,
    CreditCard,
    Eye,
    EyeOff,
    TriangleAlert,
} from 'lucide-vue-next';
import {
    cardFieldError,
    cardFieldWarning,
    cardNumberForCopy,
    CREDIT_CARD_FIELDS,
    formatCardNumber,
    formatCardNumberInput,
    formatExpiryInput,
    normalizeExpiry,
} from '../../creditCard.js';
import { useClipboard } from '../../composables/useClipboard.js';

const props = defineProps({
    fields: { type: Array, default: () => [] },
    modelValue: { type: Array, default: () => [] },
    isEditing: { type: Boolean, default: false },
    entryId: { type: String, default: '' },
    revealRevision: { type: Number, default: 0 },
});
const emit = defineEmits(['update:modelValue']);
const { activeCopyField, copy } = useClipboard();
const visible = ref({});
// Nothing is reported about the field being typed into: "12/3" is not wrong,
// only unfinished. The message appears once the focus leaves it.
const focusedKey = ref(null);
const id = useId();
const inputId = (key) => `${id}-${key.replaceAll(' ', '-')}`;
const messageId = (key) => `${inputId(key)}-message`;
const rows = computed(() => {
    const fields = props.isEditing ? props.modelValue : props.fields;
    return CREDIT_CARD_FIELDS.map((definition) => {
        const field = fields.find((item) => item.key === definition.key);
        const row = {
            ...definition,
            value: field?.value ?? '',
            protected: !!definition.secret || !!field?.protected,
        };
        row.message = fieldMessage(row);
        return row;
    });
});

// An expiry that is not MM/YY is an error while editing (the save refuses it)
// and a warning in the view. The view shows a legacy shape it can read in
// MM/YY already — the edit form rewrites it the same way.
function fieldMessage(row) {
    if (props.isEditing && focusedKey.value === row.key) return null;
    const value = props.isEditing ? row.value : shownValue(row);
    const error = cardFieldError(row.key, value);
    if (error)
        return { text: error, kind: props.isEditing ? 'error' : 'warning' };
    const warning = cardFieldWarning(row.key, value);
    return warning ? { text: warning, kind: 'warning' } : null;
}

function shownValue(row) {
    if (row.grouped) return formatCardNumber(row.value);
    if (row.expiry) return normalizeExpiry(row.value) ?? row.value;
    return row.value;
}

// Never carry revealed card details into the next entry, edit session or
// restored history version (including another entry with the same field keys).
watch(
    () => [props.entryId, props.isEditing, props.fields, props.revealRevision],
    () => (visible.value = {}),
);

// A masked card number keeps the shape of one but never its length: how many
// digits a card has is part of what the mask hides.
function displayValue(field) {
    if (field.protected && !visible.value[field.key]) {
        return field.grouped ? '•••• •••• •••• ••••' : '••••••••';
    }
    return shownValue(field);
}

// The card number is regrouped as it is typed, so the input's own value is
// set here, caret included: when the regrouped text equals the model (a 20th
// digit, dropped) Vue has nothing to patch and the raw text would stay.
function onInput(field, event) {
    const input = event.target;
    if (field.expiry) {
        const caret = input.selectionEnd ?? input.value.length;
        const atEnd = caret === input.value.length;
        const value = formatExpiryInput(input.value, event.inputType);
        if (value !== input.value) {
            input.value = value;
            const position = atEnd
                ? value.length
                : Math.min(caret, value.length);
            input.setSelectionRange?.(position, position);
        }
        updateField(field, value);
        return;
    }
    if (!field.grouped) {
        updateField(field, input.value);
        return;
    }
    const { value, caret } = formatCardNumberInput(
        input.value,
        input.selectionEnd ?? input.value.length,
        formatCardNumber(field.value),
        event.inputType,
    );
    input.value = value;
    input.setSelectionRange?.(caret, caret);
    updateField(field, value);
}

// `modelValue` holds only the rows this section owns; a field missing from the
// entry (deleted by another client) is added back as one of them.
function updateField(field, value) {
    const fields = [...props.modelValue];
    const index = fields.findIndex((item) => item.key === field.key);
    const updated = {
        key: field.key,
        value,
        protected: field.protected,
        cardField: true,
    };
    if (index < 0) fields.push(updated);
    else fields[index] = updated;
    emit('update:modelValue', fields);
}
</script>

<style scoped>
.credit-card-fields {
    border: 1px solid var(--border-color);
    border-radius: 10px;
    background: var(--card-bg);
    overflow: hidden;
}
h3 {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    margin: 0;
    padding: 0.75rem;
    font-size: 0.85rem;
    color: var(--text-secondary);
}
.empty-card {
    margin: 0;
    padding: 0 0.75rem 0.75rem;
    font-size: 0.85rem;
    color: var(--text-secondary);
}
.card-field {
    display: grid;
    grid-template-columns: minmax(6rem, 32%) minmax(0, 1fr);
    align-items: center;
    gap: 0.5rem;
    padding: 0.4rem 0.6rem;
    border-top: 1px solid var(--border-color);
}
label {
    color: var(--text-secondary);
    font-size: 0.85rem;
    text-align: right;
    padding-right: 0.5rem;
}
.card-field-value {
    display: flex;
    align-items: center;
    gap: 0.25rem;
    min-width: 0;
}
.card-field-message {
    grid-column: 2;
    display: flex;
    align-items: flex-start;
    gap: 0.3rem;
    margin: -0.15rem 0 0.1rem;
    font-size: 0.78rem;
    line-height: 1.3;
}
.card-field-message svg {
    flex-shrink: 0;
    margin-top: 0.1rem;
}
.card-field-message--warning {
    color: var(--warning-color);
}
.card-field-message--error {
    color: var(--error-color);
}
input[aria-invalid='true'] {
    border-color: var(--error-color);
}
.card-value,
input {
    flex: 1;
    min-width: 0;
    font-size: 0.9rem;
    color: var(--text-primary);
}
.card-value {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    font-variant-numeric: tabular-nums;
}
input {
    width: 100%;
    padding: 0.5rem;
    border: 1px solid var(--border-color);
    border-radius: 6px;
    background: var(--input-bg);
    font-family: inherit;
}
input:focus-visible,
.card-action:focus-visible {
    outline: 2px solid var(--accent-color);
    outline-offset: 1px;
}
.card-action {
    display: flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
    width: 28px;
    height: 28px;
    border: 0;
    border-radius: 5px;
    background: transparent;
    color: var(--text-secondary);
    cursor: pointer;
}
.card-action:hover {
    color: var(--accent-color);
    background: var(--badge-bg);
}
</style>
