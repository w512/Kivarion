import { invoke } from '@tauri-apps/api/core';
import { useStore } from '../store.js';
import { clearManagedClipboard } from './useClipboard.js';
import { useDatabaseActions } from './useDatabaseActions.js';

/**
 * Close the currently-unlocked database without asking UI questions.
 *
 * Auto-lock must be unconditional: it must not be blocked by unsaved-edit or
 * save-error modals. Components can listen to `kivarion:before-lock` to discard
 * transient UI-only drafts before the database object is dropped.
 */
export async function lockDatabase(
    router = null,
    { forgetFile = false, waitForSave = true } = {},
) {
    const store = useStore();
    const db = store.db;

    if (typeof window !== 'undefined') {
        window.dispatchEvent(new CustomEvent('kivarion:before-lock'));
    }

    void clearManagedClipboard();

    // The queue needs `store.db` until its write lands. A new edit can arrive
    // while we await a write or post-save work: its debounce timer may not fire
    // before that flush resolves. Re-check the dirty state *after* every await
    // and write that version immediately rather than dropping the database with
    // a timer still waiting. A failed save or conflict remains the user's
    // decision (auto-lock itself is unconditional); never retry it silently.
    // `waitForSave: false` is the explicit "Close anyway" choice.
    if (waitForSave && db) {
        const actions = useDatabaseActions(store);
        while (store.db === db) {
            await actions.flushPendingSave();
            if (
                store.db !== db ||
                !actions.hasUnsavedChanges.value ||
                actions.saveError.value ||
                actions.saveConflict.value
            ) {
                break;
            }
            // The edit may have scheduled a *new* debounce timer after the
            // first flush began. An immediate save cancels it and persists the
            // version before the next check.
            await actions.saveDatabaseChanges();
        }
    }

    // An unlock/reload might have replaced the database during an await. This
    // lock request must not close the replacement.
    if (store.db !== db) return;
    store.db = null;
    store.fileName = '';
    store.selectedGroupUuid = null;

    if (forgetFile) {
        // Closing sends the user back to the file picker, so the backend drops
        // both the remembered path and the filesystem access it granted for it.
        const path = store.filePath;
        try {
            await invoke('forget_database', { path });
        } catch (err) {
            console.error('Failed to forget the database path:', err);
        }
        store.filePath = null;
        store.knownMtime = null;
    }

    if (router?.replace) {
        await router.replace({ name: 'home' }).catch(() => {});
    }
}
