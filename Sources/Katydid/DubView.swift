import AppKit
import SwiftUI
import UniformTypeIdentifiers

struct DubView: View {
    @ObservedObject var center: DubCenter
    let meetingOn: () -> Bool
    @State private var typed = ""
    @State private var problem: String?
    @State private var starting = false
    @State private var removing: DubJob?
    @State private var lost: String?
    @FocusState private var typing: Bool

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                VStack(alignment: .leading, spacing: 6) {
                    Text("给视频配音").font(.system(size: 22, weight: .bold)).foregroundStyle(Palette.ink)
                    Text("Katydid 会翻译台词，用每个人原来的嗓音说出来，保留配乐和音效。全部在这台电脑上完成。")
                        .font(.system(size: 13)).foregroundStyle(Palette.secondary).fixedSize(horizontal: false, vertical: true)
                }
                form
                ForEach(center.jobs) { card($0) }
            }
            .padding(.horizontal, 28).padding(.top, 44).padding(.bottom, 28)
        }
        .frame(minWidth: 600, minHeight: 460)
        .background(Palette.ground)
        .ignoresSafeArea()
        .dropDestination(for: URL.self) { urls, _ in
            guard let url = urls.first else { return false }
            typed = url.isFileURL ? url.path : url.absoluteString
            return true
        }
        .task { await center.open() }
        .confirmationDialog("移除这次配音？", isPresented: Binding(get: { removing != nil }, set: { if !$0 { removing = nil } }),
                            presenting: removing) { job in
            Button("移除", role: .destructive) { Task { await center.remove(job.id) } }
            Button("取消", role: .cancel) {}
        } message: { _ in Text("已经做好的部分会删掉，原视频不受影响。") }
        .alert("找不到视频", isPresented: Binding(get: { lost != nil }, set: { if !$0 { lost = nil } }), presenting: lost) { _ in
            Button("好") {}
        } message: { path in Text("\(path) 已被移动或删除。") }
    }

    private var form: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 8) {
                TextField("粘贴视频链接，或拖入一个文件", text: $typed)
                    .textFieldStyle(.plain).font(.system(size: 13)).foregroundStyle(Palette.ink)
                    .focused($typing)
                    .padding(.horizontal, 12).frame(height: 36)
                    .background(RoundedRectangle(cornerRadius: 9).fill(Palette.raised))
                    .overlay(RoundedRectangle(cornerRadius: 9).stroke(typing ? Palette.primary : Palette.line, lineWidth: 1))
                    .onSubmit(begin)
                    .onChange(of: typed) { problem = nil }
                SoftButton(L("选择文件…")) { chooseFile() }
            }
            SettingsCard {
                SettingsRow(title: L("配成")) {
                    PillMenu(value: Dubbing.targetName(center.target), options: Dubbing.targets.map { ($0, Dubbing.targetName($0)) }) {
                        center.target = $0
                    }
                }
                SettingsRow(title: L("质量"), detail: Dubbing.qualityHint(center.quality)) {
                    Segments(options: Dubbing.qualities.map { ($0, Dubbing.qualityName($0)) }, value: center.quality) { center.quality = $0 }
                }
                SettingsRow(title: L("格式"), detail: Dubbing.formatHint(center.format)) {
                    Segments(options: Dubbing.formats.map { ($0, $0.uppercased()) }, value: center.format) { center.format = $0 }
                }
                SettingsRow(title: L("存到"), detail: FolderExporter.shortPath(center.folder), divider: false) {
                    SoftButton(L("更改…")) { chooseFolder() }
                }
            }
            if let bytes = center.list?.missing(center.target, center.quality), bytes > 0 {
                Text(L("第一次会下载 \(Dubbing.size(bytes)) 的配音组件。")).font(.system(size: 12)).foregroundStyle(Palette.secondary)
            }
            if let problem {
                Text(problem).font(.system(size: 12)).foregroundStyle(Palette.error).fixedSize(horizontal: false, vertical: true)
            }
            Button(action: begin) {
                Text("开始配音").font(.system(size: 14, weight: .semibold)).foregroundStyle(Palette.primaryInk)
                    .frame(maxWidth: .infinity).frame(height: 38)
                    .background(RoundedRectangle(cornerRadius: 9).fill(Palette.primary.opacity(starting ? 0.5 : 1)))
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain).disabled(starting)
            Text("只给你有权使用的视频配音，也不要冒用别人的嗓音。结果会标明由 AI 配音。")
                .font(.system(size: 11)).foregroundStyle(Palette.tertiary).fixedSize(horizontal: false, vertical: true)
        }
    }

    private func card(_ job: DubJob) -> some View {
        SettingsCard {
            VStack(spacing: 10) {
                HStack(spacing: 8) {
                    VStack(alignment: .leading, spacing: 3) {
                        Text(job.title).font(.system(size: 14, weight: .semibold)).foregroundStyle(Palette.ink)
                            .lineLimit(1).truncationMode(.middle).help(job.title)
                        Text(describe(job)).font(.system(size: 12))
                            .foregroundStyle(job.state == "failed" ? Palette.error : Palette.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    Spacer(minLength: 8)
                    if job.state == "done", let output = job.output {
                        SoftButton(L("播放"), dark: true) { play(output) }
                        iconButton("folder", L("在访达中显示")) { reveal(output) }
                    }
                    if job.active { iconButton("pause.fill", L("暂停")) { Task { await center.pause(job.id) } } }
                    if job.state == "paused" { SoftButton(L("继续")) { Task { await center.resume(job.id) } } }
                    if job.state == "failed" { SoftButton(L("重试")) { Task { await center.resume(job.id) } } }
                    iconButton("trash", L("移除")) {
                        if job.state == "done" { Task { await center.remove(job.id) } } else { removing = job }
                    }
                }
                if job.state != "done" && job.state != "failed" {
                    ProgressView(value: max(0, min(1, job.percent / 100))).tint(Palette.primary)
                }
            }
            .padding(.horizontal, 16).padding(.vertical, 14)
        }
    }

    private func iconButton(_ symbol: String, _ name: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: symbol).font(.system(size: 13)).foregroundStyle(Palette.secondary)
                .frame(width: 28, height: 28).contentShape(Rectangle())
        }
        .buttonStyle(.plain).help(name).accessibilityLabel(name)
    }

    private func describe(_ job: DubJob) -> String {
        let percent = "\(Int(job.percent.rounded()))%"
        switch job.state {
        case "done": return Dubbing.targetName(job.target) + " · " + L("配音完成")
        case "failed": return Dubbing.problem(job.error)
        case "paused": return center.held.contains(job.id) ? L("会议期间暂停，结束后自动继续") : L("已暂停") + " · " + percent
        case "queued": return L("排队中")
        default: return Dubbing.stageName(job.stage) + " · " + percent
        }
    }

    private func begin() {
        guard !starting else { return }
        guard let source = Dubbing.source(typed) else {
            problem = L("这不是视频链接，也不是这台电脑上的文件。")
            return
        }
        starting = true
        Task {
            let error = await center.start(source)
            if error == nil { typed = "" }
            switch error {
            case nil: problem = nil
            case "bad_source": problem = L("这不是视频链接，也不是这台电脑上的文件。")
            case "bad_output_dir": problem = Dubbing.problem("output_failed")
            default: problem = L("本地 AI 没有回应，过一会儿再试。")
            }
            if error == nil, meetingOn() { await center.hold() }
            starting = false
        }
    }

    private func chooseFile() {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = [.movie, .audio]
        panel.allowsOtherFileTypes = true
        if panel.runModal() == .OK, let url = panel.url { typed = url.path }
    }

    private func chooseFolder() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.canCreateDirectories = true
        panel.message = L("配好音的视频存到哪里")
        if FileManager.default.fileExists(atPath: center.folder.path) { panel.directoryURL = center.folder }
        if panel.runModal() == .OK, let url = panel.url { center.folder = url }
    }

    private func play(_ path: String) {
        guard FileManager.default.fileExists(atPath: path) else { lost = path; return }
        if !NSWorkspace.shared.open(URL(fileURLWithPath: path)) { reveal(path) }
    }

    private func reveal(_ path: String) {
        NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: path)])
    }
}
