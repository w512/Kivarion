import { ref, onUnmounted } from 'vue';
import { useStore } from '../store';

let clearTimer = null;
let managedClipboardText = null;
let clipboardVersion = 0;
let pendingWrite = null;

// Start immediately when idle (clipboard writes may require user activation).
// When an app write is already pending, serialize the next write behind it so
// an old clear cannot finish after and erase a newer copy.
function writeClipboard(text, isCurrent = () => true) {
    const run = () =>
        isCurrent() ? navigator.clipboard.writeText(text) : undefined;
    let operation;
    try {
        operation = pendingWrite
            ? pendingWrite.then(run, run)
            : Promise.resolve(run());
    } catch (error) {
        operation = Promise.reject(error);
    }
    const settled = operation.catch(() => {});
    pendingWrite = settled;
    void settled.then(() => {
        if (pendingWrite === settled) pendingWrite = null;
    });
    return operation;
}

async function clearClipboardIfStillManaged(version, text) {
    if (text === null || version !== clipboardVersion) return;

    let holdsOurSecret;
    try {
        holdsOurSecret = (await navigator.clipboard.readText()) === text;
    } catch (err) {
        console.error(
            'Could not read the clipboard; leaving it unchanged',
            err,
        );
        return;
    }
    if (version !== clipboardVersion) return;
    if (!holdsOurSecret) {
        managedClipboardText = null;
        return;
    }

    try {
        await writeClipboard('', () => version === clipboardVersion);
        if (version === clipboardVersion) managedClipboardText = null;
    } catch (err) {
        console.error('Failed to clear clipboard', err);
    }
}

function scheduleClear(version, text, timeout) {
    cancelClearTimer();
    if (timeout > 0) {
        clearTimer = setTimeout(async () => {
            if (version !== clipboardVersion) return;
            clearTimer = null;
            await clearClipboardIfStillManaged(version, text);
        }, timeout * 1000);
    }
}

function cancelClearTimer() {
    if (clearTimer) {
        clearTimeout(clearTimer);
        clearTimer = null;
    }
}

export async function clearManagedClipboard() {
    // Wait for pending app copies, then clear the latest managed value. A copy
    // arriving during a read or write invalidates that attempt and is handled
    // by the next iteration, including during lock and application exit.
    let version;
    do {
        cancelClearTimer();
        if (pendingWrite) await pendingWrite;
        version = clipboardVersion;
        await clearClipboardIfStillManaged(version, managedClipboardText);
    } while (version !== clipboardVersion);
}

// Shared clipboard helper: copies text, drives the "Copied!" mini-toast, and
// optionally auto-clears the clipboard after `store.clipboardTimeout` seconds.
// The clear timer is module-level so it survives component unmounts (switching
// entries or locking the database must not leave copied passwords forever).
export function useClipboard() {
    const store = useStore();
    const activeCopyField = ref(null);
    let toastTimer = null;

    // copy(text, fieldId?, { autoClear }) — fieldId drives the toast; pass
    // autoClear: true to wipe the clipboard after the configured timeout
    // (used for passwords and protected fields). Returns true on success.
    async function copy(text, fieldId = null, { autoClear = false } = {}) {
        if (!text) return false;
        const version = ++clipboardVersion;
        try {
            await writeClipboard(text);
            if (version !== clipboardVersion) return true;

            if (fieldId !== null) {
                activeCopyField.value = fieldId;
                if (toastTimer) clearTimeout(toastTimer);
                toastTimer = setTimeout(() => {
                    activeCopyField.value = null;
                    toastTimer = null;
                }, 1500);
            }

            const timeout = autoClear ? store.clipboardTimeout : 0;
            if (autoClear) {
                managedClipboardText = text;
                scheduleClear(version, text, timeout);
            } else {
                cancelClearTimer();
                managedClipboardText = null;
            }
            return true;
        } catch (err) {
            if (version === clipboardVersion && managedClipboardText !== null) {
                scheduleClear(
                    version,
                    managedClipboardText,
                    store.clipboardTimeout,
                );
            }
            console.error('Failed to copy', err);
            return false;
        }
    }

    function cancelToastTimer() {
        if (toastTimer) {
            clearTimeout(toastTimer);
            toastTimer = null;
        }
    }

    onUnmounted(cancelToastTimer);

    return { activeCopyField, copy };
}
