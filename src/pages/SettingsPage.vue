<script setup>
import { ref, computed, onBeforeUnmount, onMounted, watch } from 'vue';
import { useRouter } from 'vue-router';
import * as kdbxweb from 'kdbxweb';
import { invoke } from '@tauri-apps/api/core';
import { useStore } from '../store.js';
import { normalizeDatabase } from '../dbHelper.js';
import { useDatabaseActions } from '../composables/useDatabaseActions.js';
import { toExactArrayBuffer } from '../utils.js';
import RestoreBackupModal from '../components/RestoreBackupModal.vue';
import ConfirmModal from '../components/ConfirmModal.vue';
import AboutModal from '../components/AboutModal.vue';
import { clearDatabasePreferences } from '../databasePreferences.js';
import { showErrorToast } from '../toast.js';

const router = useRouter();
const store = useStore();
const actions = useDatabaseActions(store);

function goBack() {
    // A window opened/reloaded directly on #/settings has no in-app history.
    // In that case return to the useful route rather than leaving the app.
    if (window.history.state?.back) {
        router.back();
    } else {
        router.replace({ name: store.db ? 'database' : 'home' });
    }
}

// Restore is only possible with a database open (we reuse its credentials to
// load the chosen backup without re-prompting for the master password).
const lockRequested = ref(false);
const canRestore = computed(
    () =>
        !!store.db &&
        !!store.filePath &&
        !lockRequested.value &&
        !actions.isReloading.value,
);

const showRestore = ref(false);
const backups = ref([]);
const restoreBusy = ref(false);
const showAbout = ref(false);
const showForgetDatabaseData = ref(false);
const forgetDatabaseDataBusy = ref(false);
const forgetDatabaseDataSuccess = ref('');

let restoreGeneration = 0;
let pageActive = true;

function cancelRestore() {
    restoreGeneration++;
    showRestore.value = false;
    restoreBusy.value = false;
    backups.value = [];
}

// A lock starts before it drops store.db: it may still be flushing a save.
// Cancel immediately, not only once the database object has disappeared.
function beforeLock() {
    lockRequested.value = true;
    cancelRestore();
}
onMounted(() => window.addEventListener('kivarion:before-lock', beforeLock));
onBeforeUnmount(() => {
    pageActive = false;
    cancelRestore();
    window.removeEventListener('kivarion:before-lock', beforeLock);
});
watch(
    [() => store.db, () => store.filePath],
    () => {
        lockRequested.value = false;
        cancelRestore();
    },
    { flush: 'sync' },
);

function captureRestoreSession() {
    const db = store.db;
    const path = store.filePath;
    const generation = ++restoreGeneration;
    return {
        path,
        credentials: db.credentials,
        isCurrent: () =>
            pageActive &&
            generation === restoreGeneration &&
            store.db === db &&
            store.filePath === path,
    };
}

async function openRestore() {
    if (!pageActive || !canRestore.value || restoreBusy.value) return;
    const { path, isCurrent } = captureRestoreSession();
    try {
        const listed = await invoke('list_backups', { path });
        if (!isCurrent()) return;
        backups.value = listed;
    } catch (e) {
        if (!isCurrent()) return;
        backups.value = [];
        showErrorToast('Could not list backups: ' + (e?.message || e));
    }
    showRestore.value = true;
}

async function forgetSavedDatabaseData() {
    if (forgetDatabaseDataBusy.value) return;

    showForgetDatabaseData.value = false;
    forgetDatabaseDataBusy.value = true;
    forgetDatabaseDataSuccess.value = '';
    try {
        const result = await invoke('forget_saved_database_data');
        const localPreferences = clearDatabasePreferences();
        const keyFiles = result?.keyFileAssociations || 0;
        forgetDatabaseDataSuccess.value = `Removed all saved Touch ID passwords. Cleared ${keyFiles} key-file association${keyFiles === 1 ? '' : 's'} and ${localPreferences} local database preference${localPreferences === 1 ? '' : 's'}.`;
        showForgetDatabaseData.value = false;
    } catch (error) {
        console.error('Could not forget saved database data:', error);
        // Local path-keyed state is safe to clear even if the system keychain
        // operation failed; a retry can still find secrets by Keychain service.
        clearDatabasePreferences();
        showErrorToast(
            'Could not remove all saved credentials from the system. Please try again.',
        );
        showForgetDatabaseData.value = false;
    } finally {
        forgetDatabaseDataBusy.value = false;
    }
}

async function restoreBackup(backup) {
    if (
        !pageActive ||
        !canRestore.value ||
        !showRestore.value ||
        restoreBusy.value ||
        !backups.value.some((item) => item.path === backup?.path)
    ) {
        return;
    }
    const { path, credentials, isCurrent } = captureRestoreSession();
    restoreBusy.value = true;
    try {
        const bytes = await invoke('read_database', { path: backup.path });
        if (!isCurrent()) return;
        const buffer = toExactArrayBuffer(bytes);
        // Credentials belong to the session that selected the backup, not to
        // whatever database may have opened while the read/KDF was running.
        const loaded = await kdbxweb.Kdbx.load(buffer, credentials);
        if (!isCurrent()) return;
        const restored = normalizeDatabase(loaded);

        // The coordinator waits for older saves, then accepts this as a dirty
        // database mutation. From that point its queue (not this page) owns the
        // write, Retry and teardown. Unmount still cancels private read/load or
        // a replacement waiting for an older save, never an accepted mutation.
        const accepted = await actions.restoreDatabase(restored, { isCurrent });
        if (
            accepted &&
            pageActive &&
            !lockRequested.value &&
            store.db === restored &&
            store.filePath === path
        ) {
            // Show the shared Saving/error/Retry controls immediately; a failed
            // restore must not leave the user in Settings with no save banner.
            void router.push({ name: 'database' });
        }
    } catch (e) {
        if (!isCurrent()) return;
        console.error('Restore failed:', e);
        showErrorToast(
            'Could not restore this backup. It may use a different master password.',
        );
    } finally {
        // An older request must not clear a newer session's busy state.
        if (isCurrent()) restoreBusy.value = false;
    }
}
</script>

<template>
    <div class="settings-page">
        <header class="settings-header">
            <button class="back-btn" title="Go back" @click="goBack">
                <svg
                    width="20"
                    height="20"
                    viewBox="0 0 24 24"
                    fill="none"
                    stroke="currentColor"
                    stroke-width="2"
                    stroke-linecap="round"
                    stroke-linejoin="round"
                >
                    <line x1="19" y1="12" x2="5" y2="12"></line>
                    <polyline points="12 19 5 12 12 5"></polyline>
                </svg>
            </button>
            <h1>Settings</h1>
        </header>
        <div class="settings-content">
            <div class="setting-item">
                <div class="setting-info">
                    <h3>Theme</h3>
                    <p>Select your interface appearance preference</p>
                </div>
                <div class="setting-action">
                    <select v-model="store.theme" class="select-input">
                        <option value="system">System</option>
                        <option value="light">Light</option>
                        <option value="dark">Dark</option>
                    </select>
                </div>
            </div>

            <div class="setting-item">
                <div class="setting-info">
                    <h3>Clipboard Timeout</h3>
                    <p>
                        Automatically clear clipboard after (seconds, 0 to
                        disable)
                    </p>
                </div>
                <div class="setting-action">
                    <input
                        v-model.number="store.clipboardTimeout"
                        type="number"
                        min="0"
                        max="600"
                        class="number-input"
                    />
                </div>
            </div>

            <div class="setting-item">
                <div class="setting-info">
                    <h3>Auto-Lock Timeout</h3>
                    <p>
                        Lock database after inactivity (minutes, 0 to disable)
                    </p>
                </div>
                <div class="setting-action">
                    <input
                        v-model.number="store.autoLockTimeout"
                        type="number"
                        min="0"
                        max="1440"
                        class="number-input"
                    />
                </div>
            </div>

            <div class="setting-item">
                <div class="setting-info">
                    <h3>Lock on focus loss</h3>
                    <p>
                        Lock the open database when Kivarion is hidden or loses
                        focus
                    </p>
                </div>
                <div class="setting-action">
                    <label class="switch">
                        <input
                            v-model="store.lockOnFocusLoss"
                            type="checkbox"
                        />
                        <span class="switch-track"></span>
                    </label>
                </div>
            </div>

            <div class="setting-item">
                <div class="setting-info">
                    <h3>Download website icons</h3>
                    <p>
                        Send website domains to icon.horse to download favicons
                    </p>
                </div>
                <div class="setting-action">
                    <label class="switch">
                        <input
                            v-model="store.downloadSiteIcons"
                            type="checkbox"
                        />
                        <span class="switch-track"></span>
                    </label>
                </div>
            </div>

            <div class="setting-item">
                <div class="setting-info">
                    <h3>Backups</h3>
                    <p>
                        Keep rotating <code>.bak</code> copies of the database
                        on each save
                    </p>
                </div>
                <div class="setting-action">
                    <label class="switch">
                        <input v-model="store.backupEnabled" type="checkbox" />
                        <span class="switch-track"></span>
                    </label>
                </div>
            </div>

            <div v-if="store.backupEnabled" class="setting-item">
                <div class="setting-info">
                    <h3>Backups to keep</h3>
                    <p>Number of rotating backups retained (1–20)</p>
                </div>
                <div class="setting-action">
                    <input
                        v-model.number="store.backupDepth"
                        type="number"
                        min="1"
                        max="20"
                        class="number-input"
                    />
                </div>
            </div>

            <div class="setting-item">
                <div class="setting-info">
                    <h3>Restore from backup</h3>
                    <p v-if="canRestore">
                        Replace the open database with an earlier backup
                    </p>
                    <p v-else>
                        Open a database first to restore one of its backups
                    </p>
                </div>
                <div class="setting-action">
                    <button
                        class="action-button"
                        :disabled="!canRestore"
                        @click="openRestore"
                    >
                        Restore…
                    </button>
                </div>
            </div>

            <div class="setting-item">
                <div class="setting-info">
                    <h3>Saved database data</h3>
                    <p>
                        Remove all Touch ID passwords, remembered key files and
                        database-specific interface state. Vault and key files
                        are not deleted.
                    </p>
                    <p
                        v-if="forgetDatabaseDataSuccess"
                        class="setting-status setting-status--success"
                        role="status"
                    >
                        {{ forgetDatabaseDataSuccess }}
                    </p>
                </div>
                <div class="setting-action">
                    <button
                        class="action-button danger-button"
                        :disabled="forgetDatabaseDataBusy"
                        @click="showForgetDatabaseData = true"
                    >
                        {{ forgetDatabaseDataBusy ? 'Forgetting…' : 'Forget…' }}
                    </button>
                </div>
            </div>

            <div class="setting-item">
                <div class="setting-info">
                    <h3>About Kivarion</h3>
                    <p>
                        Version, and the open-source projects Kivarion is built
                        with.
                    </p>
                </div>
                <div class="setting-action">
                    <button class="action-button" @click="showAbout = true">
                        About…
                    </button>
                </div>
            </div>
        </div>

        <AboutModal :show="showAbout" @close="showAbout = false" />

        <RestoreBackupModal
            :show="showRestore"
            :backups="backups"
            :busy="restoreBusy"
            @close="showRestore = false"
            @restore="restoreBackup"
        />

        <ConfirmModal
            :show="showForgetDatabaseData"
            title="Forget all saved database data?"
            message="Kivarion will remove every saved Touch ID password, all database-to-key-file associations, and database-specific interface preferences. Your vault and key files will not be deleted."
            confirm-text="Forget data"
            confirm-variant="danger"
            @confirm="forgetSavedDatabaseData"
            @cancel="showForgetDatabaseData = false"
        />
    </div>
</template>

<style scoped>
.settings-page {
    display: flex;
    flex-direction: column;
    height: 100vh;
    background: var(--bg-color, #0f1117);
    color: var(--text-primary, #e4e4e7);
}

.settings-header {
    display: flex;
    align-items: center;
    gap: 1rem;
    padding: 1rem 1.5rem;
    border-bottom: 1px solid var(--border-color, #2a2b35);
    background: var(--card-bg, #1a1b23);
}

.settings-header h1 {
    font-size: 1.25rem;
    font-weight: 600;
    margin: 0;
}

.back-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    padding: 0.5rem;
    border-radius: 6px;
    border: none;
    background: transparent;
    color: var(--text-secondary, #71717a);
    cursor: pointer;
    transition: all 0.2s;
}

.back-btn:hover {
    background: var(--border-color);
    color: var(--text-primary);
}

.settings-content {
    padding: 2rem 1.5rem;
    flex: 1;
    overflow-y: auto;
}

.setting-item {
    display: flex;
    justify-content: space-between;
    align-items: center;
    padding: 1.5rem;
    background: var(--card-bg);
    border: 1px solid var(--border-color);
    border-radius: 8px;
    margin-bottom: 1rem;
}

.setting-info h3 {
    margin: 0 0 0.25rem 0;
    font-size: 1rem;
    font-weight: 500;
    color: var(--text-primary);
}

.setting-info p {
    margin: 0;
    font-size: 0.875rem;
    color: var(--text-secondary);
}

.select-input,
.number-input {
    padding: 0.5rem 1rem;
    font-size: 0.875rem;
    background-color: var(--input-bg);
    color: var(--text-primary);
    border: 1px solid var(--border-color);
    border-radius: 6px;
    outline: none;
    transition: border-color 0.2s;
}

.select-input {
    padding-right: 2rem;
    cursor: pointer;
    appearance: none;
    background-image: url("data:image/svg+xml;charset=UTF-8,%3csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='none' stroke='currentColor' stroke-width='2' stroke-linecap='round' stroke-linejoin='round'%3e%3cpolyline points='6 9 12 15 18 9'%3e%3c/polyline%3e%3c/svg%3e");
    background-repeat: no-repeat;
    background-position: right 0.5rem center;
    background-size: 1em;
}

.number-input {
    width: 80px;
    text-align: center;
}

.select-input:focus,
.number-input:focus {
    border-color: var(--accent-color);
}

.action-button {
    padding: 0.5rem 1.25rem;
    font-size: 0.85rem;
    font-weight: 600;
    background: var(--accent-color);
    color: #fff;
    border: none;
    border-radius: 6px;
    cursor: pointer;
    transition:
        background 0.15s,
        opacity 0.15s;
}

.action-button:hover:not(:disabled) {
    background: var(--accent-hover);
}

.action-button:disabled {
    opacity: 0.5;
    cursor: not-allowed;
}

.danger-button {
    background: var(--error-color);
}

.danger-button:hover:not(:disabled) {
    background: var(--error-color);
    filter: brightness(0.9);
}

.setting-status {
    margin-top: 0.5rem !important;
    font-size: 0.78rem !important;
}

.setting-status--success {
    color: var(--accent-color) !important;
}

code {
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
    font-size: 0.8em;
    background: var(--badge-bg);
    padding: 0.05rem 0.3rem;
    border-radius: 4px;
}

/* Toggle switch */
.switch {
    position: relative;
    display: inline-flex;
    cursor: pointer;
}

.switch input {
    position: absolute;
    opacity: 0;
    width: 0;
    height: 0;
}

.switch-track {
    width: 42px;
    height: 24px;
    background: var(--border-color);
    border-radius: 999px;
    transition: background 0.2s;
    position: relative;
}

.switch-track::after {
    content: '';
    position: absolute;
    top: 3px;
    left: 3px;
    width: 18px;
    height: 18px;
    background: #fff;
    border-radius: 50%;
    transition: transform 0.2s;
}

.switch input:checked + .switch-track {
    background: var(--accent-color);
}

.switch input:checked + .switch-track::after {
    transform: translateX(18px);
}
</style>
