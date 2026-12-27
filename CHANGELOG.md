# Changelog

## 2.0.0

Kivarion is now a native macOS app written in Swift and Rust instead of Tauri. Windows and Linux builds end with 1.8.1.

### Databases

- KDBX 4.1 is the only format written. A KDBX 4.0 file is converted with the first change, after a question, and its old version stays beside it as `.bak`.
- Files with elements Kivarion does not know open read-only, so saving cannot drop them.

### Entries

- Add and delete attachments while editing an entry.
- Clear the selection with Esc, a click below the list or a click with Command.

### Security

- The database locks when the Mac locks or goes to sleep.
- When an automatic lock cannot save the changes, they go to an encrypted recovery copy.
- Downloading site icons is off until you turn it on.
- Touch ID has to be turned on again after upgrading from 1.8.

### Updates

- Check for new versions with Kivarion → Check for Updates…. Automatic checks are off until you turn them on in Settings.
