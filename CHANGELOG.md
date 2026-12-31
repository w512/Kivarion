# Changelog

## Unreleased

- An entry that is being edited when the database locks by itself is no longer lost. Its changes are kept encrypted in memory and are back in the editor after the unlock. Kivarion asks before it quits with such changes.

## 2.0.3

- **History…** can delete one earlier version of an entry or all of them.
- The text of **Notes** begins at the top when the field opens at the height it was given before.
- The history says that the date of a version is when it was changed.

## 2.0.2

- The window opens where it was, with the same size, maximized or not.
- The columns of groups and entries keep their widths when the size of the window changes.
- **Settings… → Use the full width for entry details** lets an entry fill a large window.
- A click on the address of a site opens it. A part of it can still be selected with a drag.
- **Reload…** is offered after any failed write, not only when another program changed the file.
- On Windows and Linux Kivarion can look for new versions every day and tells when there is one. It is off until you turn it on in **Settings… → Updates**, and nothing is downloaded.
- A wrong password for a KDBX 3.1 file is no longer reported as a damaged database.

## 2.0.1

- An error message above the list can be closed.
- When icon.horse has no icon of a site, Kivarion can look for it on the site itself. If site icons were already on, it asks once.
- Icons in the `.ico` format are shown.

### Security

- An SVG icon or attachment can no longer make Kivarion open files or network folders named in it. Such pictures are not drawn.
- A damaged GIF no longer keeps the processor busy until the app quits, and a small file cannot unpack to a huge picture.
- A `.kdbx` file with a damaged header no longer ends the app.
- A file that asks for more than 4 GB of memory or for minutes of work to unlock is refused before the work begins.
- On Linux the automatic lock on sleep and screen lock survives a lost connection to D-Bus.
- On Windows a password is never copied without the marks that keep it out of the clipboard history.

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
