import { test, expect } from 'bun:test';
import { compare } from './compare';

test('no tolerance for a missing fallback ID, including zero and history', () => {
    for (const icon of [0, 66]) {
        const input = { entries: [{ history: [{ icon, customIcon: 'img' }] }] };
        const output = structuredClone(input);
        output.entries[0].history[0].icon = undefined;
        expect(compare(input, output)).toEqual(['entries']);
        expect(compare(input, structuredClone(input))).toEqual([]);
    }
});
test('absent and empty names differ', () => {
    expect(compare({ icons: [undefined] }, { icons: [''] })).toEqual(['icons']);
});
test('report only categories when a protected field changes', () => {
    expect(
        compare(
            { entries: { PIN: [true, '0123'] } },
            { entries: { PIN: [false, '0123'] } },
        ),
    ).toEqual(['entries']);
});
