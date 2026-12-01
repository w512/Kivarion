import { invoke } from '@tauri-apps/api/core';
import * as kdbxweb from 'kdbxweb';
import { invokeWithBytes } from './ipc.js';
import { SETTING_LIMITS, clampNumberSetting, useStore } from './store.js';
import { toExactArrayBuffer } from './utils.js';

/**
 * Repair the optional fields kdbxweb cannot round-trip safely.
 *
 * When the source file omits an optional element (some KeePass ports do),
 * kdbxweb reads the field as `undefined` — and on save writes it back as an
 * *empty* element. KeePass 2.x and kdbxweb itself shrug that off, but
 * KeePassXC's strict parser rejects the whole file ("Invalid EnableSearching
 * value", "Invalid number value"), locking the user out of their own vault in
 * other software. So right after load every such field is pinned to the value
 * KeePass would default it to, and every later save/XML export serializes
 * something all readers accept:
 *
 * - `EnableSearching` / `EnableAutoType` (tri-state: true/false/`null` =
 *   inherit) → `null`;
 * - `IsExpanded` / `Expires` (plain booleans) → kdbxweb's own creation
 *   defaults (`true` / `false`);
 * - `IconID` on groups → Folder, `UsageCount` in every Times block and the
 *   history-policy numbers in Meta → their KeePass defaults. (Entry `IconID`
 *   and AutoType obfuscation are already defaulted by kdbxweb's writer.)
 *
 * Kivarion never sets these fields to `undefined` itself; running this once
 * per load is enough.
 *
 * @param {kdbxweb.Kdbx} db
 * @returns {kdbxweb.Kdbx} the same instance, for call-site convenience
 */
export function normalizeDatabase(db) {
    for (const topLevelGroup of db?.groups ?? []) {
        for (const group of topLevelGroup.allGroups()) {
            if (group.enableSearching === undefined) {
                group.enableSearching = null;
            }
            if (group.enableAutoType === undefined) {
                group.enableAutoType = null;
            }
            if (group.expanded === undefined) {
                group.expanded = true;
            }
            if (!Number.isFinite(group.icon)) {
                group.icon = kdbxweb.Consts.Icons.Folder;
            }
            normalizeTimes(group.times);
            for (const entry of group.entries) {
                normalizeTimes(entry.times);
                for (const historyEntry of entry.history) {
                    normalizeTimes(historyEntry.times);
                }
            }
        }
    }
    if (db?.meta) {
        const { Defaults } = kdbxweb.Consts;
        const meta = db.meta;
        if (!Number.isFinite(meta.mntncHistoryDays)) {
            meta.mntncHistoryDays = Defaults.MntncHistoryDays;
        }
        // -1 is KeePass's "no recommendation / not forced".
        if (!Number.isFinite(meta.keyChangeRec)) meta.keyChangeRec = -1;
        if (!Number.isFinite(meta.keyChangeForce)) meta.keyChangeForce = -1;
        if (!Number.isFinite(meta.historyMaxItems)) {
            meta.historyMaxItems = Defaults.HistoryMaxItems;
        }
        if (!Number.isFinite(meta.historyMaxSize)) {
            meta.historyMaxSize = Defaults.HistoryMaxSize;
        }
    }
    return db;
}

/** @param {import('kdbxweb').KdbxTimes} [times] */
function normalizeTimes(times) {
    if (!times) return;
    if (!Number.isFinite(times.usageCount)) times.usageCount = 0;
    if (times.expires === undefined) times.expires = false;
}

/**
 * Re-read a database from disk with the given credentials.
 *
 * Used to resolve an external-modification conflict by taking the version that
 * is on disk. Every unsaved in-memory change is dropped by design, so callers
 * must confirm with the user first.
 *
 * `fallbackCredentials` covers the one case where the open database's
 * credentials are expected not to fit the file: a master password or key file
 * changed here but not yet written. The file is still encrypted with the
 * previous credentials, and discarding local changes has to discard that rekey
 * along with them. Only `InvalidKey` falls back — a corrupt file must still be
 * reported as corrupt — and the bytes are read once for both attempts.
 *
 * @param {string} path
 * @param {kdbxweb.Credentials} credentials - normally `store.db.credentials`
 * @param {kdbxweb.Credentials} [fallbackCredentials]
 * @param {{ isCurrent?: () => boolean }} [options] - checks the owning session
 *   after every read/KDF, including before trying fallback credentials.
 * @returns {Promise<kdbxweb.Kdbx|null>} null when the load was cancelled.
 */
export async function loadDatabaseFromDisk(
    path,
    credentials,
    fallbackCredentials = null,
    { isCurrent = () => true } = {},
) {
    if (!isCurrent()) return null;
    const bytes = await invoke('read_database', { path });
    if (!isCurrent()) return null;
    const buffer = toExactArrayBuffer(bytes);

    try {
        const db = await kdbxweb.Kdbx.load(buffer, credentials);
        return isCurrent() ? normalizeDatabase(db) : null;
    } catch (error) {
        if (!isCurrent()) return null;
        if (!fallbackCredentials || error?.code !== 'InvalidKey') throw error;
        const db = await kdbxweb.Kdbx.load(buffer, fallbackCredentials);
        return isCurrent() ? normalizeDatabase(db) : null;
    }
}

/**
 * Build the credentials that a master-password / key-file change results in.
 *
 * Both halves are prepared and validated here so the caller can swap the result
 * in with a single assignment. Calling `setPassword` on the live credentials and
 * then having `setKeyFile` reject — a key file of an unsupported version does
 * that — used to leave the open database rekeyed halfway, encrypted under a
 * password nobody had asked for. Rejects instead, leaving `current` untouched.
 *
 * Whichever half the user did not touch is carried over from `current`; its
 * hashes are all we have (the plaintext password is not kept), which is exactly
 * what the new credentials need. The result must keep at least one of the two
 * factors Kivarion supports: a password or key file. Otherwise the file would
 * be encrypted with a key computed from no secret and could not be reopened
 * through our unlock form. Rejects with `NO_CREDENTIALS` before any live change.
 *
 * @param {kdbxweb.Credentials} current
 * @param {{ password?: string, keyFileBuffer?: ArrayBuffer|null, keyFileChanged?: boolean }} change
 * @returns {Promise<kdbxweb.Credentials>}
 */
export async function buildUpdatedCredentials(
    current,
    { password = '', keyFileBuffer = null, keyFileChanged = false } = {},
) {
    const updated = new kdbxweb.Credentials(
        password ? kdbxweb.ProtectedValue.fromString(password) : null,
        keyFileChanged ? keyFileBuffer : null,
    );
    await updated.ready;

    if (!password) updated.passwordHash = current.passwordHash;
    if (!keyFileChanged) updated.keyFileHash = current.keyFileHash;
    if (!updated.passwordHash && !updated.keyFileHash) {
        const error = new Error(
            'A database must have a master password or a key file. Set a new password before removing the key file.',
        );
        error.code = 'NO_CREDENTIALS';
        throw error;
    }
    return updated;
}

/**
 * Modification time of a file in ms since the epoch, or `null` when it cannot
 * be read. Never rejects — callers use it for tracking and for display.
 */
export async function readFileMtime(path) {
    try {
        return await invoke('file_mtime', { path });
    } catch (error) {
        console.error('Failed to read the file modification time:', error);
        return null;
    }
}

/**
 * Save the database to disk.
 *
 * The actual write happens in the Rust backend (`save_database` command), which
 * performs an atomic temp-write → `.bak` backup → rename. The webview never has
 * direct filesystem access; it only hands the serialized bytes and target path
 * to the backend. A crash or I/O error mid-write leaves the original `.kdbx`
 * intact.
 *
 * Credentials are taken from the db itself (`db.save()` uses `db.credentials`),
 * so they are not passed separately.
 *
 * Passing `{ force: true }` skips the optimistic-concurrency check, used when
 * the user has chosen to overwrite an externally-modified file.
 *
 * Everything that describes *this* save — the target path, the mtime the
 * concurrency check compares against, the backup policy — is read **before**
 * `db.save()`, not after. Serializing a large vault is a full KDF plus the
 * encryption of every byte, i.e. seconds, and `store.filePath` can point at a
 * different file by the time that finishes: auto-lock drops `store.db` without
 * cancelling a save already in progress, and the user is then free to open
 * another database. Read afterwards, the bytes of one vault would be written
 * over another — and with the second vault's `knownMtime` already in the store,
 * even the conflict check would wave it through.
 *
 * `path` pins an operation's target before any earlier read/load awaits (backup
 * restore). `isCurrent` cancels that operation before writing if its session
 * ended during serialization, and keeps a late result out of a new session's
 * mtime. Ordinary queued saves omit it: they must still finish after a lock.
 * Once the IPC write has started it cannot be cancelled, but its path is fixed.
 *
 * @param {kdbxweb.Kdbx} db - The database instance
 * @param {string} fileName - Name of the open file; only checked for presence,
 *   as a database without one is not in a state that can be saved.
 * @param {{ force?: boolean, path?: string, isCurrent?: () => boolean }} [options]
 * @returns {Promise<void>} Resolves without writing when `isCurrent` is false.
 *   Rejects if the database could not be saved. On an external-modification
 *   conflict the rejection has `.code === 'EXTERNAL_CONFLICT'`.
 */
export async function saveDatabase(
    db,
    fileName,
    { force = false, path: targetPath, isCurrent = () => true } = {},
) {
    const store = useStore();

    if (!db || !fileName) {
        throw new Error('Cannot save: missing database or file name');
    }

    // A path exists before any save can happen — it is what the user picked to
    // open or create the database, and it is what grants access to the file.
    // This used to fall back to a browser download instead, which in a desktop
    // webview writes nothing and yet returned as though the save had succeeded:
    // the caller cleared its unsaved-changes state over a file that was never
    // written. Refusing loudly is the only safe reading of "nowhere to save to".
    const path = targetPath === undefined ? store.filePath : targetPath;
    if (!path) {
        throw new Error('Cannot save: the database has no file path');
    }
    if (!isCurrent()) return;

    const expectedMtime = force ? null : (store.knownMtime ?? null);
    const backup = store.backupEnabled !== false;
    const backupDepth = clampNumberSetting(
        store.backupDepth,
        SETTING_LIMITS.backupDepth,
    );

    // Serialize only once there is somewhere to put the result.
    const arrayBuffer = await db.save();
    if (!isCurrent()) return;
    const bytes = new Uint8Array(arrayBuffer);

    try {
        // The vault bytes go over as the raw IPC body; everything else rides
        // along in headers (see `invokeWithBytes`). Omitting `expected-mtime`
        // is what tells the backend to skip the concurrency check.
        const newMtime = await invokeWithBytes('save_database', bytes, {
            path,
            'expected-mtime': expectedMtime,
            backup,
            'backup-depth': backupDepth,
        });
        // Only the file the store is still tracking may have its timestamp
        // updated: recording this one against a database opened meanwhile
        // would make the next save of *that* file skip its conflict check.
        if (store.filePath === path && isCurrent()) {
            store.knownMtime = newMtime;
        }
    } catch (error) {
        const message = error?.message || String(error);
        if (message.includes('EXTERNAL_CONFLICT')) {
            const conflict = new Error(message);
            conflict.code = 'EXTERNAL_CONFLICT';
            throw conflict;
        }
        throw error;
    }
}
