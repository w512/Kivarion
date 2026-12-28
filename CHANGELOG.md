# Changelog

## Unreleased

- An error message above the list can be closed.
- When icon.horse has no icon of a site, Kivarion can look for it on the site itself. If site icons were already on, it asks once.

## 2.0.0

Kivarion is now written entirely in Rust, with one native client for macOS, Windows and Linux instead of Tauri.

### Databases

- KDBX 4.1 is the only format written. A KDBX 4.0 file is converted with the first change, after a question, and its old version stays beside it as `.bak`.
- Files with elements Kivarion does not know open read-only, so saving cannot drop them.

### Entries

- Add and delete attachments while editing an entry.
- Clear the selection with Esc, a click below the list or a click with Command.

### Security

- On macOS a window in the Dock shows the icon of the app instead of the entries.
- The database locks when the screen locks or the computer goes to sleep.
- When an automatic lock or the end of the app cannot save the changes, they go to an encrypted recovery copy.
- Downloading site icons is off until you turn it on.
- Touch ID has to be turned on again after upgrading from 1.8.

### Window

- On macOS closing the window still hides it and keeps the database open. Settings can make it quit instead.

### Updates

- On macOS, check for new versions with Kivarion → Check for Updates…. Automatic checks are off until you turn them on in Settings. On Windows and Linux, Settings has a link to the releases.

### Packages

- The Windows installer and the Debian package replace 1.8. A copy installed from the `.msi` has to be removed by hand.
- There are no `.msi` and `.rpm` packages any more. The Linux packages need glibc 2.39, as in Ubuntu 24.04 and Debian 13.
