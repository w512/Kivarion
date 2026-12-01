import { describe, expect, test } from 'bun:test';
import * as kdbxweb from 'kdbxweb';
import {
    CREDIT_CARD_FIELDS,
    ENTRY_TEMPLATE_KEY,
    initializeCreditCard,
    isCreditCard,
    cardFieldError,
    cardFieldWarning,
    cardNumberForCopy,
    formatCardNumber,
    formatExpiryInput,
    isExpired,
    isValidExpiry,
    normalizeExpiry,
    passesLuhn,
    formatCardNumberInput,
    replaceCardDraftRows,
} from '../src/creditCard.js';
import { normalizeDatabase } from '../src/dbHelper.js';
import { buildDatabaseView } from '../src/kdbxView.js';
import { getField } from '../src/utils.js';
import {
    pushEntryHistory,
    buildEntryHistoryChanges,
} from '../src/entryHistory.js';

async function makeCard() {
    const credentials = new kdbxweb.Credentials(
        kdbxweb.ProtectedValue.fromString('test'),
    );
    await credentials.ready;
    const db = kdbxweb.Kdbx.create(credentials, 'Cards');
    db.setKdf(kdbxweb.Consts.KdfId.Aes);
    const entry = db.createEntry(db.getDefaultGroup());
    initializeCreditCard(entry);
    return { db, entry };
}

const values = {
    Cardholder: 'Test Person',
    'Card Number': '4111 1111 1111 1111',
    'Expiry Date': '12/30',
    'CVV/CVC': '007',
    PIN: '0123',
    Bank: 'Example Bank',
};
function fillCard(entry) {
    for (const field of CREDIT_CARD_FIELDS) {
        entry.fields.set(
            field.key,
            field.secret
                ? kdbxweb.ProtectedValue.fromString(values[field.key])
                : values[field.key],
        );
    }
}

describe('credit card template', () => {
    test('uses ordinary fields and protects the number, CVV and PIN', async () => {
        const { entry } = await makeCard();
        expect(isCreditCard(entry)).toBe(true);
        expect(getField(entry, 'Title')).toBe('New credit card');
        expect(getField(entry, 'UserName')).toBe('');
        expect(entry.icon).toBe(66);
        expect(entry.autoType.enabled).toBe(false);
        for (const field of CREDIT_CARD_FIELDS) {
            expect(entry.fields.has(field.key)).toBe(true);
            expect(
                entry.fields.get(field.key) instanceof kdbxweb.ProtectedValue,
            ).toBe(!!field.secret);
        }
    });

    test('round trips real KDBX 4 bytes including leading zeros and the optional hint', async () => {
        const { db, entry } = await makeCard();
        fillCard(entry);
        normalizeDatabase(db);
        const bytes = await db.save();
        const loaded = await kdbxweb.Kdbx.load(bytes, db.credentials);
        const card = loaded.getDefaultGroup().entries[0];
        expect(loaded.header.versionMajor).toBe(4);
        expect(isCreditCard(card)).toBe(true);
        for (const field of CREDIT_CARD_FIELDS) {
            expect(getField(card, field.key)).toBe(values[field.key]);
            expect(
                card.fields.get(field.key) instanceof kdbxweb.ProtectedValue,
            ).toBe(!!field.secret);
        }
    });

    test('losing the hint leaves all fields readable and protected by a generic client', async () => {
        const { db, entry } = await makeCard();
        fillCard(entry);
        entry.customData.delete(ENTRY_TEMPLATE_KEY);
        normalizeDatabase(db);
        const loaded = await kdbxweb.Kdbx.load(await db.save(), db.credentials);
        const card = loaded.getDefaultGroup().entries[0];
        expect(isCreditCard(card)).toBe(false);
        for (const field of CREDIT_CARD_FIELDS) {
            expect(getField(card, field.key)).toBe(values[field.key]);
            expect(
                card.fields.get(field.key) instanceof kdbxweb.ProtectedValue,
            ).toBe(!!field.secret);
        }
    });

    test('entry history remains restorable without exposing card secrets in its preview', async () => {
        const { db, entry } = await makeCard();
        fillCard(entry);
        pushEntryHistory(entry);
        entry.fields.set('PIN', kdbxweb.ProtectedValue.fromString('9999'));
        const changes = buildEntryHistoryChanges(entry.history[0], entry);
        expect(changes.find((change) => change.label === 'PIN')).toMatchObject({
            historicalValue: '••••••••',
            currentValue: '••••••••',
            protected: true,
        });
        normalizeDatabase(db);
        const loaded = await kdbxweb.Kdbx.load(await db.save(), db.credentials);
        const card = loaded.getDefaultGroup().entries[0];
        card.copyFrom(card.history[0]);
        expect(isCreditCard(card)).toBe(true);
        expect(card.fields.get('PIN').getText()).toBe('0123');
    });

    test('indexes the bank and cardholder but never card secrets for search', async () => {
        const { db, entry } = await makeCard();
        fillCard(entry);
        const text = buildDatabaseView(db).searchIndex[0].text;
        expect(text).toContain('example bank');
        expect(text).toContain('test person');
        for (const key of ['Card Number', 'CVV/CVC', 'PIN']) {
            expect(text).not.toContain(values[key]);
        }
    });

    test('indexes nothing of a card secret another client saved unprotected', async () => {
        const { db, entry } = await makeCard();
        fillCard(entry);
        entry.fields.set('Card Number', values['Card Number']);
        entry.fields.set('PIN', values.PIN);
        const text = buildDatabaseView(db).searchIndex[0].text;
        expect(text).toContain('example bank');
        expect(text).not.toContain('4111');
        expect(text).not.toContain(values.PIN);
    });

    test('history preview masks a card secret that an older version stored plain', async () => {
        const { entry } = await makeCard();
        fillCard(entry);
        entry.fields.set('PIN', '1111');
        pushEntryHistory(entry);
        entry.fields.set('PIN', kdbxweb.ProtectedValue.fromString('2222'));
        const pin = buildEntryHistoryChanges(entry.history[0], entry).find(
            (change) => change.label === 'PIN',
        );
        expect(pin).toMatchObject({
            historicalValue: '••••••••',
            currentValue: '••••••••',
            protected: true,
        });
    });
});

describe('replaceCardDraftRows', () => {
    const a = { key: 'Bank', value: '', cardField: true };
    const x = { key: 'Loyalty', value: '' };
    const b = { key: 'PIN', value: '', cardField: true };
    const y = { key: 'Other', value: '' };
    const rows = [a, x, b, y];

    test('adding then removing a generic row restores the draft exactly', () => {
        const added = replaceCardDraftRows(rows, false, [x, y, { key: '' }]);
        expect(replaceCardDraftRows(added, false, [x, y])).toEqual(rows);
    });

    test('replaces the card rows in their own slots and leaves the rest', () => {
        const b2 = { ...b, value: '1' };
        expect(replaceCardDraftRows(rows, true, [a, b2])).toEqual([
            a,
            x,
            b2,
            y,
        ]);
    });

    test('appends a new row of either section and drops a removed one', () => {
        const c = { key: 'CVV/CVC', value: '', cardField: true };
        expect(replaceCardDraftRows(rows, true, [a, b, c])).toEqual([
            a,
            x,
            b,
            y,
            c,
        ]);
        // Removing a generic row moves the next one up into its slot.
        expect(replaceCardDraftRows(rows, false, [y])).toEqual([a, y, b]);
    });
});

describe('card number formatting', () => {
    test('groups digits by four whatever separators they came with', () => {
        expect(formatCardNumber('4111111111111111')).toBe(
            '4111 1111 1111 1111',
        );
        expect(formatCardNumber('4111-1111-1111-1111')).toBe(
            '4111 1111 1111 1111',
        );
        expect(formatCardNumber('378282246310005')).toBe('3782 8224 6310 005');
        expect(formatCardNumber('')).toBe('');
        expect(formatCardNumber(undefined)).toBe('');
    });

    test('leaves a value that is not a card number exactly as stored', () => {
        expect(formatCardNumber('see notes')).toBe('see notes');
        expect(cardNumberForCopy('see notes')).toBe('see notes');
    });

    test('copies the digits alone', () => {
        expect(cardNumberForCopy('4111 1111-1111 1111')).toBe(
            '4111111111111111',
        );
    });

    test('typing at the end moves the caret past the inserted space', () => {
        expect(formatCardNumberInput('12345', 5, '1234', 'insertText')).toEqual(
            { value: '1234 5', caret: 6 },
        );
        expect(formatCardNumberInput('1234', 4, '123', 'insertText')).toEqual({
            value: '1234',
            caret: 4,
        });
    });

    test('typing in the middle keeps the caret after the typed digit', () => {
        // "9" typed between "1234 " and "5678": raw "1234 95678", caret 6.
        expect(
            formatCardNumberInput('1234 95678', 6, '1234 5678', 'insertText'),
        ).toEqual({ value: '1234 9567 8', caret: 6 });
    });

    test('Backspace over a group space deletes the digit before it', () => {
        // Caret after the space in "1234 5678", Backspace removes the space.
        expect(
            formatCardNumberInput(
                '12345678',
                4,
                '1234 5678',
                'deleteContentBackward',
            ),
        ).toEqual({ value: '1235 678', caret: 3 });
    });

    test('Delete over a group space deletes the digit after it', () => {
        expect(
            formatCardNumberInput(
                '12345678',
                4,
                '1234 5678',
                'deleteContentForward',
            ),
        ).toEqual({ value: '1234 678', caret: 4 });
    });

    test('a pasted number is regrouped and capped at 19 digits', () => {
        expect(
            formatCardNumberInput(
                '4111-1111-1111-1111-2222',
                24,
                '',
                'insertFromPaste',
            ),
        ).toEqual({ value: '4111 1111 1111 1111 222', caret: 23 });
    });

    test('a value with letters is left alone while typing', () => {
        expect(formatCardNumberInput('ab1', 3, 'ab', 'insertText')).toEqual({
            value: 'ab1',
            caret: 3,
        });
    });
});

describe('card validation', () => {
    test('Luhn accepts real test numbers and rejects a single typo', () => {
        expect(passesLuhn('4111111111111111')).toBe(true);
        expect(passesLuhn('378282246310005')).toBe(true);
        expect(passesLuhn('5555555555554444')).toBe(true);
        expect(passesLuhn('4111111111111112')).toBe(false);
        expect(passesLuhn('')).toBe(false);
    });

    test('a card number that fails Luhn or is too short is a warning, never an error', () => {
        expect(cardFieldWarning('Card Number', '4111 1111 1111 1111')).toBe(
            null,
        );
        expect(cardFieldWarning('Card Number', '4111 1111 1111 1112')).toMatch(
            /Luhn/,
        );
        expect(cardFieldWarning('Card Number', '4111 1111')).toMatch(
            /too short/,
        );
        expect(cardFieldWarning('Card Number', '')).toBe(null);
        // Not a number at all: shown as stored, nothing to check.
        expect(cardFieldWarning('Card Number', 'see notes')).toBe(null);
        expect(cardFieldError('Card Number', '4111 1111 1111 1112')).toBe(null);
    });

    test('expiry must be MM/YY with a real month', () => {
        for (const ok of ['01/29', '12/30', '08/00']) {
            expect(isValidExpiry(ok)).toBe(true);
            expect(cardFieldError('Expiry Date', ok)).toBe(null);
        }
        for (const bad of [
            '13/29',
            '00/29',
            '1/29',
            '12/2030',
            '12-30',
            '12/3',
        ]) {
            expect(isValidExpiry(bad)).toBe(false);
            expect(cardFieldError('Expiry Date', bad)).toMatch(/MM\/YY/);
        }
        expect(cardFieldError('Expiry Date', '')).toBe(null);
    });

    test('a card is valid through the end of its expiry month', () => {
        const now = new Date(2026, 9, 22); // 22 Oct 2026
        expect(isExpired('10/26', now)).toBe(false);
        expect(isExpired('09/26', now)).toBe(true);
        expect(isExpired('01/27', now)).toBe(false);
        expect(isExpired('12/25', now)).toBe(true);
        expect(cardFieldWarning('Expiry Date', '09/26', now)).toMatch(
            /expired/,
        );
        expect(cardFieldWarning('Expiry Date', '13/99', now)).toBe(null);
    });

    test('expiry input inserts the slash and pads a single-digit month', () => {
        expect(formatExpiryInput('1', 'insertText')).toBe('1');
        expect(formatExpiryInput('12', 'insertText')).toBe('12/');
        expect(formatExpiryInput('3', 'insertText')).toBe('03/');
        expect(formatExpiryInput('12/3', 'insertText')).toBe('12/3');
        expect(formatExpiryInput('1230', 'insertFromPaste')).toBe('12/30');
    });

    test('deleting in the expiry input never puts the slash back', () => {
        expect(formatExpiryInput('12', 'deleteContentBackward')).toBe('12');
        expect(formatExpiryInput('1', 'deleteContentBackward')).toBe('1');
        expect(formatExpiryInput('12/', 'deleteContentBackward')).toBe('12');
    });

    test('expiry input lets nothing but MM/YY through', () => {
        expect(formatExpiryInput('ab', 'insertText')).toBe('');
        expect(formatExpiryInput('12/3x', 'insertText')).toBe('12/3');
        expect(formatExpiryInput('12/301', 'insertText')).toBe('12/30');
        // A month 00 or 13+ cannot be typed: the second digit is refused.
        expect(formatExpiryInput('13', 'insertText')).toBe('1');
        expect(formatExpiryInput('00', 'insertText')).toBe('0');
        // Typing the slash after a one-digit month pads it.
        expect(formatExpiryInput('1/', 'insertText')).toBe('01/');
    });

    test('a pasted expiry in another shape is converted, not cut to four digits', () => {
        expect(formatExpiryInput('12/2030', 'insertFromPaste')).toBe('12/30');
        expect(formatExpiryInput('1/30', 'insertFromPaste')).toBe('01/30');
        expect(formatExpiryInput('12-30', 'insertFromPaste')).toBe('12/30');
    });

    test('normalizeExpiry reads common shapes and refuses ambiguous ones', () => {
        expect(normalizeExpiry('12/30')).toBe('12/30');
        expect(normalizeExpiry('12/2030')).toBe('12/30');
        expect(normalizeExpiry('1/30')).toBe('01/30');
        expect(normalizeExpiry(' 12 - 30 ')).toBe('12/30');
        expect(normalizeExpiry('12.2030')).toBe('12/30');
        expect(normalizeExpiry('1230')).toBe('12/30');
        expect(normalizeExpiry('122030')).toBe('12/30');
        for (const bad of ['Dec 30', '13/30', '0/30', '12/1999', '12/3', '']) {
            expect(normalizeExpiry(bad)).toBe(null);
        }
    });

    test('a legacy expiry still counts toward "expired"', () => {
        const now = new Date(2026, 9, 22);
        expect(isExpired('09/2026', now)).toBe(true);
        expect(isExpired('10/2026', now)).toBe(false);
    });
});
