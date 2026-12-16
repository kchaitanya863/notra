# Desktop release gates

Notra is not a production release until the gates below are met on the exact
tagged revision. A successful local build or a green test job alone is not a
release qualification.

## Required gates

- Both Windows and macOS jobs in
  [`offline-desktop.yml`](../.github/workflows/offline-desktop.yml) pass, including the
  revision check, frontend tests, locked Rust workspace tests and native package
  build. Downloaded CI bundles include SHA-256 checksums and are tied to that
  run; they are for verification, not signed end-user distribution.
- Windows MSI/EXE installers are signed with a trusted code-signing certificate.
  The Store-bound MSIX is built unsigned with the reserved Notra Desktop identity
  and must be submitted through Partner Center for Microsoft Store signing.
  macOS applications and disk images are Developer ID signed and notarized.
  Do not advertise unsigned or ad-hoc-signed bundles as production releases.
- Install and upgrade each package on a clean supported OS account while
  disconnected from the network. Verify WebView prerequisites, app launch,
  backup/restore, notifications, uninstall behavior and that user data remains
  intact. Repeat on each supported OS version; compilation on one OS does not
  establish behavior on the other.
- Keep the live database on local storage. Before storing private content,
  require OS full-disk encryption (BitLocker or Device Encryption on Windows,
  FileVault on macOS) and protected account access. Notra currently does not
  detect or enforce this requirement. Its passphrase encryption protects
  desktop-exported backups only.
- Validate a separately saved backup before each upgrade. Exercise migration
  failure, interrupted restore, damaged input, low-disk-space behavior and
  recovery from the preserved pre-restore copy. Test backups with representative
  large attachment and history sizes.
- Review the desktop IPC and loopback HTTP boundary, supported CSP, external
  resource loading, dependency changes and package contents for each release.
  Keep the local-process trust assumption explicit.
- Publish no user data in diagnostics. Notra has no configured automatic
  analytics or crash-upload service; if support logs are requested, inspect and
  redact them before sharing.

## Upgrade and rollback

The application does not currently have an automatic updater. Distribute signed
installers through a trusted channel and provide release notes and checksums.
Users should save a new encrypted backup to a separate location before
upgrading, retain the previous installer, and verify that the new version opens
the workspace. Never promise that an older binary can read a database or backup
written by a newer schema. Test forward migration and restore compatibility
using versioned fixtures before changing the schema.

The per-run CI bundles are useful for validating a candidate revision but are
not a substitute for signed/notarized releases or clean-machine installation
tests. Release signing credentials and Apple notarization credentials must be
managed as protected CI secrets by the repository owner; never commit them.

At present, CI only builds unsigned verification bundles, no signing or
notarization secrets are configured, and the macOS installed-app smoke checks
have not been performed. Treat production distribution as blocked until these
gates are completed.
