// Example C Native App demonstrating embedding libnotra_ffi directly.
// Compile & run:
//   cargo build -p notra-ffi
//   gcc examples/c_native_app/main.c -Icrates/notra-ffi/include -Ltarget/debug -lnotra_ffi -Wl,-rpath,target/debug -o /tmp/notra_c_demo
//   /tmp/notra_c_demo

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "notra.h"

static int g_event_count = 0;

static void on_notra_event(const char* event_json, void* user_data) {
    (void)user_data;
    g_event_count++;
    printf("[Native Event #%d] %s\n", g_event_count, event_json);
}

int main(void) {
    printf("libnotra_ffi version: %s\n", notra_version());

    NotraHandle* h = notra_open(":memory:", "c-native-demo");
    if (!h) {
        fprintf(stderr, "Failed to open NotraHandle\n");
        return 1;
    }

    notra_register_event_callback(h, on_notra_event, NULL);

    char* seed_resp = notra_dispatch_json(h, "{\"cmd\":\"ensure_seeded\"}");
    printf("Seed response ok=%s\n", strstr(seed_resp, "\"ok\":true") ? "true" : "false");
    if (!strstr(seed_resp, "\"ok\":true")) {
        fprintf(stderr, "Seed failed: %s\n", seed_resp);
        notra_free_string(seed_resp);
        notra_close(h);
        return 1;
    }
    notra_free_string(seed_resp);

    char* status_resp = notra_dispatch_json(h, "{\"cmd\":\"sync_status\"}");
    printf("Sync status: %s\n", status_resp);
    if (!strstr(status_resp, "\"device_id\":\"c-native-demo\"")) {
        fprintf(stderr, "Unexpected status: %s\n", status_resp);
        notra_free_string(status_resp);
        notra_close(h);
        return 1;
    }
    notra_free_string(status_resp);

    notra_close(h);
    printf("C Native FFI demo completed cleanly!\n");
    return 0;
}
