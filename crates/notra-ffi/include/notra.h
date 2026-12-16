#ifndef NOTRA_H
#define NOTRA_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/** Opaque handle to a running Notra local-first engine + async runtime. */
typedef struct NotraHandle NotraHandle;

/** Callback invoked on background thread whenever a NotraEvent JSON is emitted. */
typedef void (*NotraEventCallback)(const char* event_json, void* user_data);

/** Returns static version string of libnotra_ffi (do not free). */
const char* notra_version(void);

/**
 * Opens or creates a local offline-first SQLite database at `db_path`.
 * Pass ":memory:" for an ephemeral in-memory database.
 * `device_id` may be NULL to auto-generate and persist a stable device ID.
 * Returns NULL on failure.
 */
NotraHandle* notra_open(const char* db_path, const char* device_id);

/**
 * Deprecated compatibility ABI. Cloud sync has been removed.
 * A nonempty `neon_url` returns an explicit error. NULL or "" reads local status.
 * `mode` is ignored. Prefer local workspace backups.
 * Returns a JSON NotraResponse string; caller must free with `notra_free_string`.
 */
char* notra_configure_neon(
    NotraHandle* handle,
    const char* neon_url,
    const char* mode
);

/**
 * Dispatches any JSON-encoded `NotraCommand` (pages, blocks, databases, formulas,
 * search, templates, snapshots, comments, export/import, local settings) and returns a
 * JSON-encoded `NotraResponse`.
 * Caller must free the returned string with `notra_free_string`.
 */
char* notra_dispatch_json(NotraHandle* handle, const char* command_json);

/**
 * Registers a native callback to receive real-time `NotraEvent` JSON updates.
 * Pass NULL callback to stop listening.
 */
int32_t notra_register_event_callback(
    NotraHandle* handle,
    NotraEventCallback callback,
    void* user_data
);

/** Frees any string returned by `notra_*` functions. Safe to call with NULL. */
void notra_free_string(char* ptr);

/** Closes the Notra engine, flushes SQLite WAL, and frees all resources. */
void notra_close(NotraHandle* handle);

#ifdef __cplusplus
}
#endif

#endif /* NOTRA_H */
