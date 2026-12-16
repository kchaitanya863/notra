# Notra Privacy Notice

Notra Desktop is an offline-first application. Your workspace content is stored on your device by default. Notra does not operate a user account service or a cloud-sync service, and does not send workspace content to its developer, analytics, or crash-reporting services.

## Information Notra processes

Notra processes the content you choose to create or import, which may include personal information: pages, attachments, comments, workspace history, and reminders. The desktop app stores this data in a local SQLite database:

- Windows: `%LOCALAPPDATA%\Notra\notra.db`
- macOS: `~/Library/Application Support/Notra/notra.db`

Notra does not encrypt this live database. Use your operating system's device-encryption feature to protect data stored on your device.

## Optional transfers you control

- **Backups:** When you choose **Save backup**, Notra writes a backup to the location you select. The desktop app encrypts saved backups by default, but you can turn that off. If you choose a folder synchronized by OneDrive, iCloud, or another provider, that provider handles the upload and its own processing of the backup. Notra does not provide live cross-device synchronization.
- **Webhooks:** If you explicitly configure and enable a webhook, Notra sends event metadata to the HTTPS endpoint you choose. This metadata includes event, workspace, entity, and operation identifiers; it does not include page bodies or credentials. Webhook signing keys are stored in the operating system's credential store.
- **Reminders:** When a reminder is due, Notra passes its reminder text to Windows or macOS so the operating system can display a notification. Closed-app reminders are installed only when you enable them.

These features can send or expose information to services or software outside Notra. Review the recipient's privacy practices and only include information you intend to share.

## Retention and deletion

Workspace data and history remain in the local database until you delete them. Backup files are separate copies; remove them from each location where you saved or synchronized them. Restoring a backup replaces the current workspaces and creates an unencrypted local recovery copy before replacement.

## Third-party services

Notra does not control how Windows, macOS, Microsoft Store, OneDrive, iCloud, or a webhook recipient handles information. Their privacy notices and settings apply when you use those services.

## Contact

For privacy questions or requests, use the [Notra GitHub issue tracker](https://github.com/kchaitanya863/notra/issues).
