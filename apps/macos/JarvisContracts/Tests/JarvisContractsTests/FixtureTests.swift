import Foundation
import Testing

@testable import JarvisContracts

/// macOS-side consumer of the shared contract fixtures (REQ-TEC-002).
/// Scope: decodes the fixtures and checks their error vocabulary against the spec.
/// It does NOT yet exercise protobuf bindings or any SwiftUI/Metal code (M03).
struct FixtureTests {
    static let fixtures: URL = {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<6 { url.deleteLastPathComponent() }  // file, test dir, Tests, package, macos, apps -> repo root
        return url.appendingPathComponent("contracts/fixtures")
    }()

    static let specErrorClasses: Set<String> = [
        "ERROR_CLASS_INVALID_ARGUMENT", "ERROR_CLASS_UNAUTHENTICATED", "ERROR_CLASS_PERMISSION_DENIED",
        "ERROR_CLASS_CONFLICT", "ERROR_CLASS_RESOURCE_EXHAUSTED", "ERROR_CLASS_UNAVAILABLE",
        "ERROR_CLASS_DEADLINE_EXCEEDED", "ERROR_CLASS_INTERNAL", "ERROR_CLASS_UNKNOWN_EFFECT",
    ]

    @Test(arguments: ["command_envelope.cases.json", "event_envelope.cases.json"])
    func decodesAndUsesSpecErrorVocabulary(file: String) throws {
        let data = try Data(contentsOf: Self.fixtures.appendingPathComponent(file))
        let parsed = try JSONDecoder().decode(FixtureFile.self, from: data)
        #expect(parsed.fixtureVersion == 1)
        #expect(!parsed.cases.isEmpty)
        for c in parsed.cases {
            if c.expect.ok == true {
                #expect(c.expect.errorClass == nil, "case \(c.name)")
            } else {
                let cls = try #require(c.expect.errorClass, "case \(c.name)")
                #expect(Self.specErrorClasses.contains(cls), "case \(c.name)")
                #expect(c.expect.code?.isEmpty == false, "case \(c.name)")
            }
        }
    }
}
