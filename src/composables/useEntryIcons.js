import { toRaw } from 'vue';
import {
    invalidateEntryIconRequest,
    entryIconRequestIsCurrent,
} from '../iconRequests.js';
import { isRecycleBinGroup } from '../kdbxView.js';
import { fetch as tauriFetch } from '@tauri-apps/plugin-http';
import {
    addCustomIcon,
    arrayBuffersEqual,
    getIconId,
    MAX_CUSTOM_ICON_BYTES,
    removeUnusedCustomIcon,
} from '../customIcons.js';
import { getField, normalizeHttpUrl, sniffImageMimeType } from '../utils';
import { useStore } from '../store';
import { showErrorToast } from '../toast';
import { ICON_DOWNLOAD, iconDownloadMessage } from '../iconDownload.js';

const ICON_ENDPOINT = 'https://icon.horse/icon/';
// The same cap a hand-picked file gets: this path ends in the same
// `Meta/CustomIcons` list, and the lower one it used to carry refused site
// icons a user could then add by hand from a downloaded file.
const MAX_ICON_BYTES = MAX_CUSTOM_ICON_BYTES;
const ICON_FETCH_TIMEOUT_MS = 8000;
const ICON_FORMATS = 'PNG, JPEG, GIF, WebP, BMP, ICO or SVG';
const ICON_DEBOUNCE_MS = globalThis.__KIVARION_ICON_DEBOUNCE_MS__ ?? 300;
const MAX_ICON_CACHE_ENTRIES =
    globalThis.__KIVARION_ICON_CACHE_MAX_ENTRIES__ ?? 100;

const iconCache = new Map();
const inFlightFetches = new Map();
const pendingDownloads = new Map();
let cacheGeneration = 0;
let cacheListenerRegistered = false;

export function clearEntryIconCaches() {
    cacheGeneration++;
    iconCache.clear();
    inFlightFetches.clear();

    for (const pending of pendingDownloads.values()) {
        clearTimeout(pending.timer);
        pending.resolve(ICON_DOWNLOAD.CANCELLED);
    }
    pendingDownloads.clear();
}

function registerCacheCleanup() {
    if (cacheListenerRegistered || typeof window === 'undefined') return;
    window.addEventListener('kivarion:before-lock', clearEntryIconCaches);
    cacheListenerRegistered = true;
}

export function useEntryIcons(emit) {
    const store = useStore();
    registerCacheCleanup();

    /**
     * Fetch the site's icon and store it on the entry.
     *
     * @returns {Promise<string>} one of `ICON_DOWNLOAD` — see there.
     */
    function downloadIcon(entry, { reportUnavailable = false } = {}) {
        if (!entry) {
            if (reportUnavailable)
                showErrorToast(iconDownloadMessage(ICON_DOWNLOAD.NO_URL));
            return Promise.resolve(ICON_DOWNLOAD.NO_URL);
        }

        entry = toRaw(entry);
        const version = invalidateEntryIconRequest(entry);
        const db = store.db;
        const generation = cacheGeneration;
        const pending = pendingDownloads.get(entry);
        if (pending) {
            clearTimeout(pending.timer);
            pending.resolve(ICON_DOWNLOAD.CANCELLED);
            pendingDownloads.delete(entry);
        }

        if (store.downloadSiteIcons === false) {
            if (reportUnavailable)
                showErrorToast(iconDownloadMessage(ICON_DOWNLOAD.OFF));
            return Promise.resolve(ICON_DOWNLOAD.OFF);
        }

        return new Promise((resolve) => {
            const timer = setTimeout(async () => {
                pendingDownloads.delete(entry);
                // A late result after before-lock must neither mutate the
                // database nor raise a toast on the Home page.
                const url = normalizeHttpUrl(getField(entry, 'URL'));
                const isCurrent = () =>
                    store.db === db &&
                    cacheGeneration === generation &&
                    entryIconRequestIsCurrent(entry, version) &&
                    (!url ||
                        normalizeHttpUrl(getField(entry, 'URL')) === url) &&
                    entryIsLive(db, entry);
                let status;
                try {
                    status = isCurrent()
                        ? await applyIcon(entry, store, emit, isCurrent, url)
                        : ICON_DOWNLOAD.CANCELLED;
                } catch (e) {
                    if (isCurrent()) {
                        console.error('Failed to fetch icon', e);
                        status = ICON_DOWNLOAD.FAILED;
                    }
                }
                if (!isCurrent()) {
                    status = ICON_DOWNLOAD.CANCELLED;
                }
                if (
                    status === ICON_DOWNLOAD.FAILED ||
                    (reportUnavailable &&
                        (status === ICON_DOWNLOAD.OFF ||
                            status === ICON_DOWNLOAD.NO_URL))
                ) {
                    showErrorToast(iconDownloadMessage(status));
                }
                resolve(status);
            }, ICON_DEBOUNCE_MS);

            pendingDownloads.set(entry, { timer, resolve });
        });
    }

    return {
        downloadIcon,
    };
}

// Do not mutate an entry deleted, replaced or moved into the recycle bin
// while a request was in flight. Compare raw objects to tolerate Vue proxies.
function entryIsLive(db, entry) {
    const root = db?.getDefaultGroup?.();
    if (!root) return false;
    const pending = [root];
    while (pending.length) {
        const group = pending.pop();
        if (isRecycleBinGroup(db, group)) continue;
        if (
            (group.entries || []).some(
                (candidate) => toRaw(candidate) === toRaw(entry),
            )
        )
            return true;
        pending.push(...(group.groups || []));
    }
    return false;
}

async function applyIcon(entry, store, emit, isCurrent, url) {
    if (store.downloadSiteIcons === false) return ICON_DOWNLOAD.OFF;

    const db = store.db;
    if (!url || !db) return ICON_DOWNLOAD.NO_URL;

    const domain = new URL(url).hostname.toLowerCase();
    const buffer = await fetchIconForDomain(domain);
    if (!isCurrent() || normalizeHttpUrl(getField(entry, 'URL')) !== url) {
        return ICON_DOWNLOAD.CANCELLED;
    }
    if (store.downloadSiteIcons === false) return ICON_DOWNLOAD.OFF;
    if (!buffer?.byteLength) return ICON_DOWNLOAD.FAILED;

    const oldIconId = getIconId(entry.customIcon);
    const oldIcon = oldIconId ? db.meta.customIcons.get(oldIconId) : null;

    if (oldIcon?.data && arrayBuffersEqual(oldIcon.data, buffer)) {
        return ICON_DOWNLOAD.UNCHANGED;
    }

    const nextIcon = addCustomIcon(db, buffer, domain);
    if (oldIconId === nextIcon.id) return ICON_DOWNLOAD.UNCHANGED;

    entry.customIcon = nextIcon;
    entry.times.update();
    removeUnusedCustomIcon(db, oldIconId);
    emit('updated');
    return ICON_DOWNLOAD.SET;
}

async function fetchIconForDomain(domain) {
    if (iconCache.has(domain)) {
        const cached = iconCache.get(domain);
        iconCache.delete(domain);
        iconCache.set(domain, cached);
        return cached.slice(0);
    }
    if (inFlightFetches.has(domain))
        return (await inFlightFetches.get(domain)).slice(0);

    const generation = cacheGeneration;
    let promise;
    promise = fetchIcon(domain)
        .then((buffer) => {
            if (generation === cacheGeneration) cacheIcon(domain, buffer);
            return buffer;
        })
        .finally(() => {
            if (inFlightFetches.get(domain) === promise) {
                inFlightFetches.delete(domain);
            }
        });

    inFlightFetches.set(domain, promise);
    return (await promise).slice(0);
}

function cacheIcon(domain, buffer) {
    iconCache.delete(domain);
    iconCache.set(domain, buffer.slice(0));

    while (iconCache.size > MAX_ICON_CACHE_ENTRIES) {
        iconCache.delete(iconCache.keys().next().value);
    }
}

async function fetchIcon(domain) {
    const controller = new AbortController();
    const timeout = setTimeout(() => controller.abort(), ICON_FETCH_TIMEOUT_MS);

    try {
        const res = await tauriFetch(
            `${ICON_ENDPOINT}${encodeURIComponent(domain)}`,
            {
                signal: controller.signal,
                connectTimeout: ICON_FETCH_TIMEOUT_MS,
            },
        );

        if (!res.ok)
            throw new Error(`Icon fetch failed with status ${res.status}`);

        const contentLength = Number(res.headers.get('content-length') || 0);
        if (contentLength > MAX_ICON_BYTES) {
            throw new Error(`Icon is too large: ${contentLength} bytes`);
        }

        const buffer = await readLimitedBody(res, controller);

        // The gate is the bytes, not the `Content-Type` header. A favicon is
        // whatever the site publishes — icon.horse passes ICO, SVG and JPEG
        // through unchanged, and a strict `image/png` allowlist rejected most
        // real sites' icons. Sniffing is also the stricter check of the two: a
        // server can label an HTML error page `image/png`, and the header said
        // nothing about what would actually be stored in the vault. This is the
        // same rule the icon picker applies to a local file.
        const mime = sniffImageMimeType(new Uint8Array(buffer));
        if (!mime) {
            throw new Error(
                `Downloaded icon is not a supported image (${ICON_FORMATS})`,
            );
        }

        return buffer;
    } finally {
        clearTimeout(timeout);
    }
}

async function readLimitedBody(res, controller) {
    if (!res.body?.getReader) {
        const buffer = await res.arrayBuffer();
        if (buffer.byteLength > MAX_ICON_BYTES) {
            throw new Error(`Icon is too large: ${buffer.byteLength} bytes`);
        }
        return buffer;
    }

    const reader = res.body.getReader();
    const chunks = [];
    let total = 0;

    try {
        while (true) {
            const { done, value } = await reader.read();
            if (done) break;

            const chunk =
                value instanceof Uint8Array ? value : new Uint8Array(value);
            total += chunk.byteLength;
            if (total > MAX_ICON_BYTES) {
                controller.abort();
                throw new Error(`Icon is too large: ${total} bytes`);
            }
            chunks.push(chunk);
        }
    } finally {
        reader.releaseLock();
    }

    const out = new Uint8Array(total);
    let offset = 0;
    for (const chunk of chunks) {
        out.set(chunk, offset);
        offset += chunk.byteLength;
    }
    return out.buffer;
}
