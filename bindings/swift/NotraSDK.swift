// NotraSDK.swift — Drop-in Swift wrapper for macOS & iOS native apps built on libnotra_ffi.
// Link libnotra_ffi.a (XCFramework) and include `crates/notra-ffi/include/notra.h` in your bridging header.

import Foundation
import Combine

public final class NotraClient: ObservableObject {
    private var handle: OpaquePointer?
    public let events = PassthroughSubject<String, Never>()

    public init(dbPath: String, deviceId: String? = nil) throws {
        let h = dbPath.withCString { pathPtr -> OpaquePointer? in
            if let dev = deviceId {
                return dev.withCString { devPtr in notra_open(pathPtr, devPtr) }
            }
            return notra_open(pathPtr, nil)
        }
        guard let valid = h else {
            throw NSError(domain: "NotraSDK", code: 1, userInfo: [NSLocalizedDescriptionKey: "Failed to open Notra SQLite store"])
        }
        self.handle = valid
    }

    deinit {
        if let h = handle {
            notra_close(h)
        }
    }

    @available(*, deprecated, message: "Cloud sync was removed. Use local workspace backups.")
    public func configureNeon(connectionString: String?, mode: String = "postgres_wire") -> String {
        guard let h = handle else { return "{\"ok\":false,\"error\":\"closed\"}" }
        let resPtr: UnsafeMutablePointer<CChar>? = (connectionString ?? "").withCString { urlPtr in
            mode.withCString { modePtr in
                notra_configure_neon(h, urlPtr, modePtr)
            }
        }
        defer { notra_free_string(resPtr) }
        return resPtr.map { String(cString: $0) } ?? "{\"ok\":false}"
    }

    public func dispatch(commandJSON: String) -> String {
        guard let h = handle else { return "{\"ok\":false,\"error\":\"closed\"}" }
        let resPtr = commandJSON.withCString { cmdPtr in
            notra_dispatch_json(h, cmdPtr)
        }
        defer { notra_free_string(resPtr) }
        return resPtr.map { String(cString: $0) } ?? "{\"ok\":false}"
    }

    public func syncNow() -> String {
        dispatch(commandJSON: #"{"cmd":"sync_now"}"#)
    }

    public func setOfflineMode(_ offline: Bool) -> String {
        dispatch(commandJSON: "{\"cmd\":\"set_offline_mode\",\"args\":{\"offline\":\(offline ? "true" : "false")}}")
    }
}
