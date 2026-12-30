import AppKit
import SwiftUI
import UserNotifications

struct DubJob: Decodable, Identifiable, Equatable {
    let id: String
    let source: String
    let target: String
    let quality: String
    let title: String
    let state: String
    let stage: String
    let percent: Double
    let error: String?
    let output: String?

    var active: Bool { state == "queued" || state == "running" }
}

struct DubList: Decodable, Equatable {
    let jobs: [DubJob]
    let missingBytes: [String: [String: Int64]]

    enum CodingKeys: String, CodingKey {
        case jobs
        case missingBytes = "missing_bytes"
    }

    func missing(_ target: String, _ quality: String) -> Int64 { missingBytes[target]?[quality] ?? 0 }
}

enum Dubbing {
    static let targets = ["it", "en", "es", "fr", "de", "pt"]
    static let qualities = ["fast", "balanced", "cinema"]
    static let formats = ["mp4", "mkv"]

    static var defaultFolder: URL {
        let movies = FileManager.default.urls(for: .moviesDirectory, in: .userDomainMask).first
            ?? URL(fileURLWithPath: NSHomeDirectory()).appendingPathComponent("Movies")
        return movies.appendingPathComponent("Katydid", isDirectory: true)
    }

    static func source(_ typed: String) -> String? {
        var text = typed.trimmingCharacters(in: .whitespacesAndNewlines).trimmingCharacters(in: CharacterSet(charactersIn: "\""))
        if text.isEmpty { return nil }
        if text.hasPrefix("file://"), let url = URL(string: text) { text = url.path }
        if text.hasPrefix("~/") { text = (text as NSString).expandingTildeInPath }
        if text.hasPrefix("/") {
            var folder: ObjCBool = false
            return FileManager.default.fileExists(atPath: text, isDirectory: &folder) && !folder.boolValue ? text : nil
        }
        if text.contains(where: \.isWhitespace) { return nil }
        if !text.contains("://"), text.contains("."), text.contains("/") { text = "https://" + text }
        guard let url = URL(string: text), let scheme = url.scheme?.lowercased(), scheme == "http" || scheme == "https",
              url.host?.contains(".") == true else { return nil }
        return text
    }

    static func target(for language: String) -> String {
        let code = String(language.prefix { $0 != "-" })
        return targets.contains(code) ? code : "en"
    }

    static func targetName(_ code: String) -> String {
        switch code {
        case "it": return L("意大利语")
        case "es": return L("西班牙语")
        case "fr": return L("法语")
        case "de": return L("德语")
        case "pt": return L("葡萄牙语")
        default: return L("英语")
        }
    }

    static func qualityName(_ quality: String) -> String {
        switch quality {
        case "fast": return L("快速")
        case "cinema": return L("影院")
        default: return L("均衡")
        }
    }

    static func qualityHint(_ quality: String) -> String {
        switch quality {
        case "fast": return L("每句只译一版，最快完成。")
        case "cinema": return L("人声和配乐分得最干净，每句最多配六遍音，留下最像原声的；最慢。")
        default: return L("每句试几版译文、最多配三遍音，留下最像原声又合拍的。")
        }
    }

    static func formatHint(_ format: String) -> String {
        format == "mkv"
            ? L("画面和原声原样保留；iPhone 和 iPad 上要用 VLC 之类的播放器。")
            : L("iPhone、电视和大多数设备都能直接播放。少见的画面格式会先转换，保存会慢一些。")
    }

    static func stageName(_ stage: String) -> String {
        switch stage {
        case "setup": return L("下载配音所需的组件")
        case "download": return L("下载视频")
        case "extract": return L("提取声音")
        case "separate": return L("分开人声和配乐")
        case "listen": return L("听写并区分说话人")
        case "translate": return L("翻译台词")
        case "voice": return L("用原来的嗓音配音")
        case "check": return L("检查配音")
        case "mix": return L("混音")
        case "export": return L("保存视频")
        default: return L("排队中")
        }
    }

    static func problem(_ code: String?) -> String {
        switch code {
        case "download_failed": return L("组件没下载完，检查网络后再试。")
        case "models_missing": return L("本地模型没能加载，请在设置里检查 Katydid 本地 AI。")
        case "unsupported_system": return L("这台电脑还不支持配音。")
        case "no_audio": return L("这个视频没有声音。")
        case "bad_media": return L("读不了这个文件。")
        case "link_login": return L("这个视频要登录才能看，Katydid 下载不了。")
        case "link_drm": return L("这个视频有版权保护，下载不了。")
        case "link_unsupported": return L("这个链接里没找到视频。")
        case "link_unavailable": return L("这个视频已删除、不公开，或在你的地区看不了。")
        case "link_failed": return L("视频没下载下来，过一会儿再试。")
        case "no_speech": return L("没听到有人说话。")
        case "same_language": return L("视频说的已经是这种语言。")
        case "separation_failed": return L("人声没能分离出来。")
        case "translation_failed": return L("台词没能翻译。")
        case "voice_failed": return L("配音没能生成。")
        case "mix_failed": return L("配音没能混进视频。")
        case "output_failed": return L("没能保存到这个文件夹，检查权限和剩余空间。")
        default: return L("配音出错了，可以再试一次。")
        }
    }

    static func size(_ bytes: Int64) -> String {
        bytes >= 1_000_000_000 ? String(format: "%.1f GB", Double(bytes) / 1e9) : "\(max(1, bytes / 1_000_000)) MB"
    }
}

extension KatydidSidecar {
    static func dubs(port: Int) async -> DubList? {
        var req = URLRequest(url: endpoint("/v1/katydid/dub", port: port))
        req.timeoutInterval = 10
        authorize(&req)
        guard let (data, resp) = try? await URLSession.shared.data(for: req),
              (resp as? HTTPURLResponse)?.statusCode == 200 else { return nil }
        return try? JSONDecoder().decode(DubList.self, from: data)
    }

    static func dub(_ action: String, _ body: [String: String], port: Int) async -> String? {
        var req = URLRequest(url: endpoint("/v1/katydid/dub" + action, port: port))
        req.httpMethod = "POST"
        req.timeoutInterval = 30
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.httpBody = try? JSONEncoder().encode(body)
        authorize(&req)
        guard let (data, resp) = try? await URLSession.shared.data(for: req), let http = resp as? HTTPURLResponse else { return "internal" }
        if http.statusCode < 400 { return nil }
        let reply = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
        if let error = reply?["error"] as? String { return error }
        return (reply?["error"] as? [String: Any])?["message"] as? String ?? "internal"
    }
}

@MainActor
final class DubCenter: ObservableObject {
    @Published private(set) var list: DubList?
    @Published private(set) var held: Set<String> = []
    @Published var target: String { didSet { defaults.set(target, forKey: "dubTarget") } }
    @Published var quality: String { didSet { defaults.set(quality, forKey: "dubQuality") } }
    @Published var format: String { didSet { defaults.set(format, forKey: "dubFormat") } }
    @Published var folder: URL { didSet { defaults.set(folder.path, forKey: "dubFolder") } }
    var windowActive: () -> Bool = { false }
    private let defaults = UserDefaults.standard
    private let settings: AppSettings
    private var followed: Set<String> = []
    private var polling: Task<Void, Never>?

    init(settings: AppSettings) {
        self.settings = settings
        let saved = defaults.string(forKey: "dubTarget") ?? ""
        target = Dubbing.targets.contains(saved) ? saved : Dubbing.target(for: Bundle.main.preferredLocalizations.first ?? "en")
        let quality = defaults.string(forKey: "dubQuality") ?? ""
        self.quality = Dubbing.qualities.contains(quality) ? quality : "balanced"
        format = defaults.string(forKey: "dubFormat") == "mkv" ? "mkv" : "mp4"
        folder = defaults.string(forKey: "dubFolder").map { URL(fileURLWithPath: $0, isDirectory: true) } ?? Dubbing.defaultFolder
    }

    var jobs: [DubJob] { list?.jobs ?? [] }
    var busy: Bool { jobs.contains(where: \.active) }

    func open() async {
        guard await KatydidSidecar.ensureRunning(port: settings.sidecarPort) else { return }
        await refresh()
    }

    func refresh() async {
        guard let fresh = await KatydidSidecar.dubs(port: settings.sidecarPort) else { return }
        if fresh != list { list = fresh }
        for job in fresh.jobs {
            if job.active { followed.insert(job.id) } else if followed.remove(job.id) != nil { tell(job) }
        }
        if busy { poll() }
    }

    private func poll() {
        guard polling == nil else { return }
        polling = Task { [weak self] in
            while !Task.isCancelled, self?.busy == true {
                try? await Task.sleep(for: .seconds(1))
                await self?.refresh()
            }
            self?.polling = nil
        }
    }

    func start(_ source: String) async -> String? {
        guard await KatydidSidecar.ensureRunning(port: settings.sidecarPort) else { return "internal" }
        askToNotify()
        let body = ["source": source, "target": target, "quality": quality, "format": format, "output_dir": folder.path]
        let error = await KatydidSidecar.dub("", body, port: settings.sidecarPort)
        await refresh()
        return error
    }

    private func askToNotify() {
        UNUserNotificationCenter.current().requestAuthorization(options: [.alert]) { _, _ in }
    }

    func pause(_ id: String) async { await act("/pause", id) }

    func resume(_ id: String) async {
        held.remove(id)
        await act("/resume", id)
    }

    func remove(_ id: String) async {
        held.remove(id)
        followed.remove(id)
        await act("/remove", id)
    }

    private func act(_ action: String, _ id: String) async {
        _ = await KatydidSidecar.dub(action, ["id": id], port: settings.sidecarPort)
        await refresh()
    }

    func hold() async {
        for job in jobs where job.active {
            held.insert(job.id)
            _ = await KatydidSidecar.dub("/pause", ["id": job.id], port: settings.sidecarPort)
        }
        if !held.isEmpty { await refresh() }
    }

    func release() async {
        guard !held.isEmpty else { return }
        for id in held.sorted() { _ = await KatydidSidecar.dub("/resume", ["id": id], port: settings.sidecarPort) }
        held.removeAll()
        await refresh()
    }

    private func tell(_ job: DubJob) {
        guard job.state == "done" || job.state == "failed", !windowActive() else { return }
        let content = UNMutableNotificationContent()
        content.title = job.state == "done" ? L("视频配音好了") : L("视频没能配音")
        content.body = job.state == "done" ? job.title : Dubbing.problem(job.error)
        content.userInfo = ["dub": job.id]
        UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: "dub-\(job.id)", content: content, trigger: nil)) { error in
            if let error { debugLog("dub: notification not shown: \(error)") }
        }
    }
}
