import { isDeepStrictEqual } from 'node:util';

// Strict comparison in every mode. Return only schema categories, never UUIDs,
// field names or values supplied by the database.
export function compare(expected, actual) {
    return [
        ...new Set([...Object.keys(expected), ...Object.keys(actual)]),
    ].filter((key) => !isDeepStrictEqual(expected[key], actual[key]));
}
