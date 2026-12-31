import Foundation
#if !KATYDID_IOS
import SwiftUI
#endif

struct SidecarHardware: Decodable, Equatable {
    let os: String
    let arch: String
    let cpuCores: Int
    let totalRamMb: Int64
    let freeRamMb: Int64
    let gpuName: String?
    let totalVramMb: Int64
    let freeVramMb: Int64
    let accelerator: String
    let recommendedProfile: String

    enum CodingKeys: String, CodingKey {
        case os, arch, accelerator
        case cpuCores = "cpu_cores"
        case totalRamMb = "total_ram_mb"
        case freeRamMb = "free_ram_mb"
        case gpuName = "gpu_name"
        case totalVramMb = "total_vram_mb"
        case freeVramMb = "free_vram_mb"
        case recommendedProfile = "recommended_profile"
    }
}

struct SidecarProfile: Decodable, Identifiable, Equatable {
    let id: String
    let name: String
    let nameEn: String
    let hardwareHint: String
    let hardwareHintEn: String
    let description: String
    let descriptionEn: String
    let sttModel: String
    let llmModel: String
    let estimatedRamMb: Int64
    let installed: Bool
    let recommended: Bool
    let selected: Bool
    let loaded: Bool

    enum CodingKeys: String, CodingKey {
        case id, name, description, installed, recommended, selected, loaded
        case nameEn = "name_en"
        case hardwareHint = "hardware_hint"
        case hardwareHintEn = "hardware_hint_en"
        case descriptionEn = "description_en"
        case sttModel = "stt_model"
        case llmModel = "llm_model"
        case estimatedRamMb = "estimated_ram_mb"
    }
}

struct SidecarDownload: Decodable, Equatable {
    let stage: String
    let profileId: String?
    let currentItem: String?
    let itemIndex: Int
    let itemCount: Int
    let percent: Double
    let error: String?

    enum CodingKeys: String, CodingKey {
        case stage, percent, error
        case profileId = "profile_id"
        case currentItem = "current_item"
        case itemIndex = "item_index"
        case itemCount = "item_count"
    }
}

struct SidecarGuard: Decodable, Equatable {
    let downgraded: Bool
    let reason: String?
}

struct SidecarStatus: Decodable, Equatable {
    let hardware: SidecarHardware
    let selectedProfile: String
    let loadedProfile: String?
    let workersRunning: Bool
    let antiSwap: SidecarGuard?
    let download: SidecarDownload?
    let profiles: [SidecarProfile]

    enum CodingKeys: String, CodingKey {
        case hardware, download, profiles
        case selectedProfile = "selected_profile"
        case loadedProfile = "loaded_profile"
        case workersRunning = "workers_running"
        case antiSwap = "anti_swap"
    }
}

enum KatydidSidecar {
    static let defaultPort = 18765

    static func baseURL(port: Int = defaultPort) -> URL {
        URL(string: "http://127.0.0.1:\(port > 0 ? port : defaultPort)/v1/")!
    }

    static func profileModels(_ profile: String) -> (stt: String, llm: String) {
        switch profile {
        case "light": return ("parakeet-tdt-0.6b-v3", "gemma-4-e2b-q4_k_m")
        case "high": return ("whisper-large-v3-turbo-q8_0", "qwen3.5-9b-q4_k_m")
        default: return ("whisper-large-v3-turbo-q5_0", "qwen3.5-4b-q4_k_m")
        }
    }

    static func endpoint(_ path: String, port: Int = defaultPort) -> URL {
        URL(string: "http://127.0.0.1:\(port > 0 ? port : defaultPort)\(path)")!
    }

    static var dataDirectory: URL {
        if let dir = ProcessInfo.processInfo.environment["KATYDID_DATA_DIR"], !dir.isEmpty {
            return URL(fileURLWithPath: dir, isDirectory: true)
        }
        let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? URL(fileURLWithPath: NSHomeDirectory()).appendingPathComponent("Library/Application Support")
        return support.appendingPathComponent("Katydid/sidecar", isDirectory: true)
    }

    static var tokenURL: URL { dataDirectory.appendingPathComponent("sidecar.token") }

    static func token() -> String? {
        guard let raw = try? String(contentsOf: tokenURL, encoding: .utf8) else { return nil }
        let t = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        return t.isEmpty ? nil : t
    }

    static func authorize(_ req: inout URLRequest) {
        if let t = token() { req.setValue("Bearer \(t)", forHTTPHeaderField: "Authorization") }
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
        authorize(&req)
        guard let (data, resp) = try? await URLSession.shared.data(for: req),
              let http = resp as? HTTPURLResponse, http.statusCode < 400 else { return nil }
        return data
    }

    static func status(port: Int = defaultPort) async -> SidecarStatus? {
        var req = URLRequest(url: endpoint("/v1/katydid/status", port: port))
        req.timeoutInterval = 2.0
        authorize(&req)
        guard let (data, resp) = try? await URLSession.shared.data(for: req),
              let http = resp as? HTTPURLResponse, http.statusCode == 200 else { return nil }
        return try? JSONDecoder().decode(SidecarStatus.self, from: data)
    }

    static func selectProfile(_ profile: String, port: Int = defaultPort) async -> Bool {
        await post("/v1/katydid/profile", body: ["profile": profile], port: port) != nil
    }

    static func startDownload(_ profile: String, port: Int = defaultPort) async -> Bool {
        await post("/v1/katydid/download", body: ["profile": profile], port: port) != nil
    }

    static func loadForMeeting(profile: String = "auto", port: Int = defaultPort) async -> Bool {
        await post("/v1/katydid/load", body: ["profile": profile], port: port) != nil
    }

    static func unloadAfterMeeting(port: Int = defaultPort) async {
        _ = await post("/v1/katydid/unload", body: [:], port: port)
    }

    #if !KATYDID_IOS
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

    private nonisolated(unsafe) static var checkedVersion = false

    static func isOld(_ status: Data, app: String) -> Bool {
        guard let running = (try? JSONSerialization.jsonObject(with: status) as? [String: Any])?["version"] as? String else { return false }
        return !app.isEmpty && running != app
    }

    private static func stoppedOld(port: Int) async -> Bool {
        if checkedVersion { return false }
        checkedVersion = true
        var req = URLRequest(url: endpoint("/v1/katydid/status", port: port))
        req.timeoutInterval = 2
        authorize(&req)
        let app = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? ""
        guard let (data, _) = try? await URLSession.shared.data(for: req), isOld(data, app: app) else { return false }
        await shutdown(port: port)
        for _ in 0..<50 {
            if await !ping(port: port) { return true }
            try? await Task.sleep(for: .milliseconds(200))
        }
        return false
    }

    static func ensureRunning(port: Int = defaultPort) async -> Bool {
        if await ping(port: port), await !stoppedOld(port: port) { return true }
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

#if !KATYDID_IOS
struct LocalAISettingsView: View {
    @ObservedObject var model: AppModel
    @ObservedObject var settings: AppSettings
    @State private var status: SidecarStatus?
    @State private var busy = false

    private var isEnglish: Bool { Locale.preferredLanguages.first?.hasPrefix("en") ?? false }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            hardwareCard
            if let profiles = status?.profiles, !profiles.isEmpty {
                VStack(spacing: 8) {
                    ForEach(profiles) { profile in profileCard(profile) }
                }
            }
            if let dl = status?.download, ["resolving", "downloading", "verifying", "extracting", "failed"].contains(dl.stage) {
                downloadCard(dl)
            }
            memoryCard
            Text(L("无需 API Key、无需安装 Ollama 或 LM Studio。模型清单会自动从远端同步并保留离线缓存。"))
                .font(.system(size: 12)).foregroundStyle(Palette.tertiary)
                .fixedSize(horizontal: false, vertical: true)
        }
        .task { await refreshLoop() }
    }

    private var hardwareCard: some View {
        SettingsCard {
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 3) {
                    Text(hardwareTitle).font(.system(size: 13, weight: .semibold)).foregroundStyle(Palette.ink)
                    Text(hardwareSubtitle).font(.system(size: 11)).foregroundStyle(Palette.tertiary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 8)
                if status == nil {
                    SoftButton(L("启动引擎"), dark: true) {
                        Task {
                            busy = true
                            _ = await KatydidSidecar.ensureRunning(port: settings.sidecarPort)
                            status = await KatydidSidecar.status(port: settings.sidecarPort)
                            busy = false
                        }
                    }
                    .disabled(busy)
                }
            }
            .padding(14)
        }
    }

    private var hardwareTitle: String {
        guard let hw = status?.hardware else { return L("本机 AI 引擎未运行") }
        let accel = hw.accelerator.uppercased()
        let ramGB = max(1, hw.totalRamMb / 1024)
        if let gpu = hw.gpuName, !gpu.isEmpty, hw.totalVramMb > 0 {
            return "\(accel) · \(gpu) (\(hw.totalVramMb / 1024) GB VRAM) · \(ramGB) GB RAM"
        }
        return "\(accel) · \(hw.cpuCores) cores · \(ramGB) GB RAM"
    }

    private var hardwareSubtitle: String {
        guard let st = status else { return L("点击“启动引擎”自动检测硬件并配置离线模型。") }
        if let g = st.antiSwap, g.downgraded, let reason = g.reason, !reason.isEmpty { return reason }
        return st.workersRunning ? L("模型已加载并就绪") : L("引擎待命中 · 开会时自动按需加载")
    }

    private func profileCard(_ p: SidecarProfile) -> some View {
        let title = isEnglish ? p.nameEn : p.name
        let hint = isEnglish ? p.hardwareHintEn : p.hardwareHint
        let desc = isEnglish ? p.descriptionEn : p.description
        return HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 6) {
                    Text("\(title) · \(hint)").font(.system(size: 13, weight: .semibold)).foregroundStyle(Palette.ink)
                    if p.recommended {
                        Text(L("推荐")).font(.system(size: 10, weight: .semibold)).foregroundStyle(Palette.ok)
                            .padding(.horizontal, 6).padding(.vertical, 2)
                            .background(RoundedRectangle(cornerRadius: 5).fill(Palette.okPale))
                    }
                    if p.installed {
                        Text(L("已下载")).font(.system(size: 10)).foregroundStyle(Palette.secondary)
                            .padding(.horizontal, 6).padding(.vertical, 2)
                            .background(RoundedRectangle(cornerRadius: 5).fill(Palette.fill))
                    }
                }
                Text(desc).font(.system(size: 11)).foregroundStyle(Palette.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Spacer(minLength: 8)
            SoftButton(p.selected && p.installed ? L("已选用") : (p.installed ? L("使用") : L("下载并使用")), dark: !p.selected) {
                Task {
                    settings.localProfile = p.id
                    _ = await KatydidSidecar.ensureRunning(port: settings.sidecarPort)
                    _ = await KatydidSidecar.selectProfile(p.id, port: settings.sidecarPort)
                    if !p.installed {
                        _ = await KatydidSidecar.startDownload(p.id, port: settings.sidecarPort)
                    }
                    model.applyAIService()
                    status = await KatydidSidecar.status(port: settings.sidecarPort)
                }
            }
        }
        .padding(14)
        .background(RoundedRectangle(cornerRadius: 12).fill(p.selected ? Palette.accentWash : Palette.surface))
        .overlay(RoundedRectangle(cornerRadius: 12).stroke(p.selected ? Palette.primary : Palette.line, lineWidth: p.selected ? 1.5 : 1))
    }

    private func downloadCard(_ dl: SidecarDownload) -> some View {
        SettingsCard {
            VStack(alignment: .leading, spacing: 8) {
                if dl.stage == "failed", let err = dl.error {
                    Text(err).font(.system(size: 12)).foregroundStyle(Palette.error)
                } else {
                    Text(String(format: L("正在下载 %@（%lld/%lld · %lld%%）"), dl.currentItem ?? "", dl.itemIndex, max(1, dl.itemCount), Int(dl.percent.rounded())))
                        .font(.system(size: 12)).foregroundStyle(Palette.secondary)
                    ProgressView(value: max(0, min(1, dl.percent / 100.0)))
                        .tint(Palette.primary)
                }
            }
            .padding(14)
        }
    }

    private var memoryCard: some View {
        SettingsCard {
            SettingsRow(title: L("动态内存管理（防交换）"), detail: L("开会时自动加载模型，结束后立即释放全部 RAM 和 VRAM。")) {
                HStack(spacing: 8) {
                    SoftButton(L("预热加载")) {
                        Task {
                            _ = await KatydidSidecar.ensureRunning(port: settings.sidecarPort)
                            _ = await KatydidSidecar.loadForMeeting(profile: settings.localProfile, port: settings.sidecarPort)
                            status = await KatydidSidecar.status(port: settings.sidecarPort)
                        }
                    }
                    SoftButton(L("立即释放内存")) {
                        Task {
                            await KatydidSidecar.unloadAfterMeeting(port: settings.sidecarPort)
                            status = await KatydidSidecar.status(port: settings.sidecarPort)
                        }
                    }
                }
            }
            SettingsRow(title: L("100% 本机离线运行"), detail: L("不经过 Google 或外部云端，所有声音和字幕只留在这台电脑上"), divider: false) {
                Toggle("100% 本机离线运行", isOn: Binding(get: { settings.aiLocalOnly }, set: {
                    settings.aiLocalOnly = $0
                    model.applyAIService()
                }))
                    .toggleStyle(.switch).labelsHidden().controlSize(.small).tint(Palette.primary)
            }
        }
    }

    private func refreshLoop() async {
        _ = await KatydidSidecar.ensureRunning(port: settings.sidecarPort)
        while !Task.isCancelled {
            status = await KatydidSidecar.status(port: settings.sidecarPort)
            let active = ["resolving", "downloading", "verifying", "extracting"].contains(status?.download?.stage ?? "")
            try? await Task.sleep(for: .milliseconds(active ? 800 : 3000))
        }
    }
}
#endif
