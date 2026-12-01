import { ProtectedValue } from 'kdbxweb';

// Optional KDBX CustomData, never the only place a card's data lives. Clients
// that drop this hint still see six ordinary, human-readable custom fields.
export const ENTRY_TEMPLATE_KEY = 'Kivarion.EntryTemplate';
export const CREDIT_CARD_TEMPLATE = 'credit-card:v1';
export const CREDIT_CARD_FIELDS = [
    { key: 'Cardholder', label: 'Cardholder' },
    {
        key: 'Card Number',
        label: 'Card number',
        secret: true,
        inputmode: 'numeric',
        placeholder: '1234 5678 9012 3456',
        grouped: true,
    },
    {
        key: 'Expiry Date',
        label: 'Expiry date',
        placeholder: 'MM/YY',
        inputmode: 'numeric',
        expiry: true,
    },
    { key: 'CVV/CVC', label: 'CVV/CVC', secret: true, inputmode: 'numeric' },
    { key: 'PIN', label: 'PIN', secret: true, inputmode: 'numeric' },
    { key: 'Bank', label: 'Bank' },
];

export function isCreditCard(entry) {
    return (
        entry?.customData?.get(ENTRY_TEMPLATE_KEY)?.value ===
        CREDIT_CARD_TEMPLATE
    );
}

export function isCreditCardField(key) {
    return CREDIT_CARD_FIELDS.some((field) => field.key === key);
}

export function isCreditCardSecret(key) {
    return CREDIT_CARD_FIELDS.some(
        (field) => field.key === key && field.secret,
    );
}

// The longest PAN ISO/IEC 7812 allows.
const MAX_CARD_NUMBER_DIGITS = 19;
// Only a value made of digits and the usual separators is treated as a card
// number. Anything else (another client wrote "see notes" there) is shown and
// edited exactly as stored rather than having its letters thrown away.
const CARD_NUMBER_PATTERN = /^[\d\s-]*$/;

function groupDigits(digits) {
    return digits.replace(/(\d{4})(?=\d)/g, '$1 ');
}

/** "4111111111111111" / "4111-1111-…" → "4111 1111 1111 1111". */
export function formatCardNumber(value) {
    const text = value ?? '';
    if (!CARD_NUMBER_PATTERN.test(text)) return text;
    return groupDigits(text.replace(/\D/g, ''));
}

/**
 * What the clipboard gets: the digits alone. A payment form with
 * `maxlength="16"` truncates a pasted "4111 1111 1111 1111" to 13 digits.
 */
export function cardNumberForCopy(value) {
    const text = value ?? '';
    return CARD_NUMBER_PATTERN.test(text) ? text.replace(/\D/g, '') : text;
}

/**
 * Reformat the card-number input after an edit and say where the caret goes.
 * `raw`/`caret` are the input's value and selection end after the browser
 * applied the edit; `previous` is the value before it. The caret is tracked
 * by how many digits precede it, so it stays put while spaces come and go —
 * and deleting a space (which the regrouping would only put back) deletes
 * the digit beside it instead, or Backspace would look dead at a group edge.
 */
export function formatCardNumberInput(
    raw,
    caret,
    previous = '',
    inputType = '',
) {
    if (!CARD_NUMBER_PATTERN.test(raw)) return { value: raw, caret };

    const digitCount = (text) => text.replace(/\D/g, '').length;
    let digits = raw.replace(/\D/g, '');
    let digitsBeforeCaret = digitCount(raw.slice(0, caret));
    const onlySeparatorRemoved =
        raw.length < previous.length && digits.length === digitCount(previous);
    if (onlySeparatorRemoved && inputType === 'deleteContentBackward') {
        if (digitsBeforeCaret > 0) {
            digits =
                digits.slice(0, digitsBeforeCaret - 1) +
                digits.slice(digitsBeforeCaret);
            digitsBeforeCaret--;
        }
    } else if (onlySeparatorRemoved && inputType === 'deleteContentForward') {
        digits =
            digits.slice(0, digitsBeforeCaret) +
            digits.slice(digitsBeforeCaret + 1);
    }
    digits = digits.slice(0, MAX_CARD_NUMBER_DIGITS);
    digitsBeforeCaret = Math.min(digitsBeforeCaret, digits.length);

    const value = groupDigits(digits);
    // Right after the n-th digit: n digits plus one space per full group
    // before it, except that a caret ending a group stays before the space.
    const position =
        digitsBeforeCaret +
        Math.max(0, Math.floor((digitsBeforeCaret - 1) / 4));
    return { value, caret: position };
}

/** The Luhn (mod 10) checksum every payment card number carries. */
export function passesLuhn(digits) {
    let sum = 0;
    for (let i = 0; i < digits.length; i++) {
        let digit = Number(digits[digits.length - 1 - i]);
        if (i % 2 === 1) {
            digit *= 2;
            if (digit > 9) digit -= 9;
        }
        sum += digit;
    }
    return digits.length > 0 && sum % 10 === 0;
}

// Shorter than any card number in use (ISO/IEC 7812 allows 8, but no
// payment card issued today has fewer than 12 digits).
const MIN_CARD_NUMBER_DIGITS = 12;

const EXPIRY_PATTERN = /^(0[1-9]|1[0-2])\/(\d{2})$/;

export function isValidExpiry(value) {
    return EXPIRY_PATTERN.test(value ?? '');
}

/**
 * Rewrite an expiry another client stored in a common shape — "1/30",
 * "12/2030", "12-30", "12.2030", "1230", "122030" — as MM/YY, or null when it
 * cannot be read unambiguously ("Dec 30", a month 13, a year outside 20xx).
 * This is what lets the editor accept MM/YY alone without turning an old
 * "12/2030" into "12/20" on the first keystroke.
 */
export function normalizeExpiry(value) {
    const text = (value ?? '').trim();
    const match =
        /^(\d{1,2})\s*[/.-]\s*(\d{2}|\d{4})$/.exec(text) ||
        /^(\d{2})(\d{2}|\d{4})$/.exec(text);
    if (!match) return null;
    const month = Number(match[1]);
    let year = match[2];
    if (month < 1 || month > 12) return null;
    if (year.length === 4) {
        if (!year.startsWith('20')) return null;
        year = year.slice(2);
    }
    return `${String(month).padStart(2, '0')}/${year}`;
}

/** A card is valid through the last day of its expiry month. */
export function isExpired(value, now = new Date()) {
    const match = EXPIRY_PATTERN.exec(normalizeExpiry(value) ?? '');
    if (!match) return false;
    const year = 2000 + Number(match[2]);
    const month = Number(match[1]);
    return (
        year < now.getFullYear() ||
        (year === now.getFullYear() && month < now.getMonth() + 1)
    );
}

/**
 * Reformat the expiry input after an edit. Only MM/YY can come out: a whole
 * expiry in another shape (pasted "12/2030") is converted by
 * `normalizeExpiry` rather than cut to its first four digits; otherwise
 * anything but digits is dropped, at most four digits are kept, the slash
 * appears as soon as the month is complete ("12" → "12/", "3" → "03/", and
 * "1/" → "01/" for a user typing the slash), and a second digit that would
 * make the month 00 or 13+ is refused. Deleting never re-adds the slash, or
 * Backspace could not get past it. (No `maxlength` on the input: the browser
 * would truncate a paste before this ever saw it.)
 */
export function formatExpiryInput(raw, inputType = '') {
    const text = raw ?? '';
    const deleting = inputType.startsWith('delete');
    if (!deleting) {
        const whole = normalizeExpiry(text);
        if (whole) return whole;
        if (/^[1-9]\s*\/$/.test(text.trim())) return `0${text.trim()[0]}/`;
    }
    let digits = text.replace(/\D/g, '').slice(0, 4);
    if (digits.length >= 2) {
        const month = Number(digits.slice(0, 2));
        if (month < 1 || month > 12) digits = digits.slice(0, 1);
    }
    if (deleting) {
        return digits.length > 2
            ? `${digits.slice(0, 2)}/${digits.slice(2)}`
            : digits;
    }
    if (digits.length === 1 && digits > '1') return `0${digits}/`;
    if (digits.length === 2) return `${digits}/`;
    if (digits.length > 2) return `${digits.slice(0, 2)}/${digits.slice(2)}`;
    return digits;
}

/** A problem that stops the entry from being saved, or null. Empty is fine. */
export function cardFieldError(key, value) {
    if (key === 'Expiry Date' && value && !isValidExpiry(value)) {
        return 'Use the MM/YY format, e.g. 08/29.';
    }
    return null;
}

/** Something worth pointing out that does not stop the save, or null. */
export function cardFieldWarning(key, value, now = new Date()) {
    if (key === 'Card Number' && value && CARD_NUMBER_PATTERN.test(value)) {
        const digits = value.replace(/\D/g, '');
        if (digits.length < MIN_CARD_NUMBER_DIGITS) {
            return 'This card number looks too short. You can still save it.';
        }
        if (!passesLuhn(digits)) {
            return 'This card number fails the Luhn check — look for a typo. You can still save it.';
        }
    }
    if (key === 'Expiry Date' && isExpired(value, now)) {
        return 'This card has expired.';
    }
    return null;
}

/**
 * Replace one section's rows of the edit draft (`cardField` set for the card
 * section, unset for the generic one) and leave every row of the other section
 * in its slot. Rows go back into the slots they came from, so adding a row and
 * removing it again restores the draft exactly and does not read as an edit.
 */
export function replaceCardDraftRows(rows, cardSection, replacement) {
    const queue = [...replacement];
    const result = [];
    for (const row of rows) {
        if (!!row.cardField !== cardSection) result.push(row);
        else if (queue.length) result.push(queue.shift());
    }
    return [...result, ...queue];
}

/** Initialize a freshly created entry only; never overwrite an existing one. */
export function initializeCreditCard(entry) {
    entry.fields.set('Title', 'New credit card');
    entry.fields.set('UserName', '');
    entry.icon = 66; // Standard KeePass Money icon, portable to other clients.
    entry.customData ??= new Map();
    entry.customData.set(ENTRY_TEMPLATE_KEY, { value: CREDIT_CARD_TEMPLATE });
    for (const field of CREDIT_CARD_FIELDS) {
        entry.fields.set(
            field.key,
            field.secret ? ProtectedValue.fromString('') : '',
        );
    }
    if (entry.autoType) entry.autoType.enabled = false;
}
