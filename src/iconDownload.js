// What an icon download ended in, and what to tell the user about it.
//
// Its own module because both the download itself (`useEntryIcons`) and the
// dialog that offers it (`useIconPicker`) need the vocabulary, and the
// download must not depend on the dialog's module for it.

export const ICON_DOWNLOAD = {
    /** The entry now carries the icon that was fetched. */
    SET: 'set',
    /** The fetched icon is the one the entry already had. */
    UNCHANGED: 'unchanged',
    /** The download did not produce an icon. */
    FAILED: 'failed',
    /** The request was superseded or its database was locked. */
    CANCELLED: 'cancelled',
    /** Site icons are turned off in the settings. */
    OFF: 'off',
    /** The entry has no web address to take an icon from. */
    NO_URL: 'no-url',
};

/** The message for a download that did not produce an icon. */
export function iconDownloadMessage(status) {
    switch (status) {
        case ICON_DOWNLOAD.FAILED:
            return 'Could not download an icon for this site.';
        case ICON_DOWNLOAD.OFF:
            return 'Site icons are turned off in the settings.';
        case ICON_DOWNLOAD.NO_URL:
            return 'This entry has no web address to take an icon from.';
        default:
            return 'No icon could be downloaded for this entry.';
    }
}
