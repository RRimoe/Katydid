import Foundation

enum KatydidSidecar {
    static let defaultPort = 18765

    static func baseURL(port: Int = defaultPort) -> URL {
        URL(string: "http://127.0.0.1:\(port > 0 ? port : defaultPort)/v1/")!
    }

    static func profileModels(_ profile: String) -> (stt: String, llm: String) {
        switch profile {
        case "light": return ("parakeet-tdt-0.6b-v3", "ministral-3-3b-q4_k_m")
        case "high": return ("whisper-large-v3-turbo-q8_0", "qwen3.5-9b-q4_k_m")
        default: return ("whisper-large-v3-turbo-q5_0", "qwen3.5-4b-q4_k_m")
        }
    }

    static func endpoint(_ path: String, port: Int = defaultPort) -> URL {
        URL(string: "http://127.0.0.1:\(port > 0 ? port : defaultPort)\(path)")!
    }

    static func ping(port: Int = defaultPort) async -> Bool {
        var req = URLRequest(url: endpoint("/v1/katydid/health", port: port))
        req.timeoutInterval = 1.5
        guard let (_, resp) = try? await URLSession.shared.data(for: req),
              let http = resp as? HTTPURLResponse else { return false }
        return http.statusCode == 200
    }

    static func post(_ path: String, body: [String: Any], port: Int = defaultPort) async -> Data? {
        var req = URLRequest(url: endpoint(path, port: port))
        req.httpMethod = "POST"
        req.timeoutInterval = 30
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.httpBody = try? JSONSerialization.data(withJSONObject: body)
        guard let (data, resp) = try? await URLSession.shared.data(for: req),
              let http = resp as? HTTPURLResponse, http.statusCode < 400 else { return nil }
        return data
    }

    static func loadForMeeting(profile: String = "auto", port: Int = defaultPort) async -> Bool {
        await post("/v1/katydid/load", body: ["profile": profile], port: port) != nil
    }

    static func unloadAfterMeeting(port: Int = defaultPort) async {
        _ = await post("/v1/katydid/unload", body: [:], port: port)
    }

    #if !CICADA_IOS
    private nonisolated(unsafe) static var child: Process?

    static func findBinary() -> String? {
        let fm = FileManager.default
        var candidates: [String] = []
        if let res = Bundle.main.resourcePath {
            candidates.append((res as NSString).appendingPathComponent("katydid-sidecar"))
        }
        if let exec = Bundle.main.executablePath {
            candidates.append(((exec as NSString).deletingLastPathComponent as NSString).appendingPathComponent("katydid-sidecar"))
        }
        candidates.append((NSHomeDirectory() as NSString).appendingPathComponent(".local/bin/katydid-sidecar"))
        candidates.append("/usr/local/bin/katydid-sidecar")
        return candidates.first { fm.isExecutableFile(atPath: $0) }
    }

    static func ensureRunning(port: Int = defaultPort) async -> Bool {
        if await ping(port: port) { return true }
        guard let bin = findBinary() else { return false }
        let p = Process()
        p.executableURL = URL(fileURLWithPath: bin)
        p.arguments = ["--port", "\(port)"]
        p.standardOutput = FileHandle.nullDevice
        p.standardError = FileHandle.nullDevice
        guard (try? p.run()) != nil else { return false }
        child = p
        for _ in 0..<20 {
            try? await Task.sleep(for: .milliseconds(150))
            if await ping(port: port) { return true }
        }
        return false
    }

    static func shutdown(port: Int = defaultPort) async {
        _ = await post("/v1/katydid/shutdown", body: [:], port: port)
        child?.terminate()
        child = nil
    }
    #endif
}
