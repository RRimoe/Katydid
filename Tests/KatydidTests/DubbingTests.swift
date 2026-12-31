import Foundation
import Testing
@testable import Katydid

@Suite struct DubbingTests {
    @Test func linksAndFiles() throws {
        #expect(Dubbing.source("  https://www.youtube.com/watch?v=abc \n") == "https://www.youtube.com/watch?v=abc")
        #expect(Dubbing.source("youtu.be/abc") == "https://youtu.be/abc")
        for bad in ["", "ciao", "ftp://x.it/a", "https://nohost", "/no/such/file.mp4", "https://a.it/b c"] {
            #expect(Dubbing.source(bad) == nil, "\(bad)")
        }
        let file = FileManager.default.temporaryDirectory.appendingPathComponent("dub \(UUID().uuidString).mp4")
        try Data([0]).write(to: file)
        defer { try? FileManager.default.removeItem(at: file) }
        #expect(Dubbing.source("\"\(file.path)\"") == file.path)
        #expect(Dubbing.source(file.deletingLastPathComponent().path) == nil)
    }

    @Test func targetsFollowTheLanguage() {
        #expect(["it", "pt-BR", "ja"].map { Dubbing.target(for: $0) } == ["it", "pt", "en"])
        #expect(Dubbing.size(26_000_000) == "26 MB")
    }

    @Test func anOldEngineIsNoticed() {
        #expect(KatydidSidecar.isOld(Data(#"{"version":"0.6.3"}"#.utf8), app: "0.6.6"))
        #expect(!KatydidSidecar.isOld(Data(#"{"version":"0.6.6"}"#.utf8), app: "0.6.6"))
        #expect(!KatydidSidecar.isOld(Data("{}".utf8), app: "0.6.6"))
    }

    @Test func readsTheQueue() throws {
        let json = #"{"jobs":[{"id":"1","source":"a","target":"it","quality":"fast","title":"A","state":"running","stage":"voice","percent":61.5,"error":null,"detail":null,"speakers":2,"lines":9,"output":null}],"targets":["it"],"missing_bytes":{"it":{"fast":5}}}"#
        let list = try JSONDecoder().decode(DubList.self, from: Data(json.utf8))
        #expect(list.jobs[0].active)
        #expect(list.missing("it", "fast") == 5)
        #expect(list.missing("fr", "fast") == 0)
    }
}
