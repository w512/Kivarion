import { toRaw } from 'vue';

// Shared across every useEntryIcons instance and the manual icon picker. Weak
// keys do not keep entries from a locked/deleted database alive.
const versions = new WeakMap();

export function invalidateEntryIconRequest(entry) {
    if (!entry) return 0;
    const key = toRaw(entry);
    const version = (versions.get(key) || 0) + 1;
    versions.set(key, version);
    return version;
}

export function entryIconRequestIsCurrent(entry, version) {
    return versions.get(toRaw(entry)) === version;
}

// Deleting a group invalidates requests for its entire subtree, even if it is
// restored before the pending network request finishes.
export function invalidateGroupIconRequests(group) {
    const pending = [group];
    while (pending.length) {
        const current = pending.pop();
        for (const entry of current.entries || [])
            invalidateEntryIconRequest(entry);
        pending.push(...(current.groups || []));
    }
}
