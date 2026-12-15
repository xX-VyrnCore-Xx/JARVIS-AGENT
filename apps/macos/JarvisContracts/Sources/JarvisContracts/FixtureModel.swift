import Foundation

/// Expected outcome of a shared contract fixture case (see `contracts/fixtures`).
public struct FixtureExpectation: Codable, Sendable, Equatable {
    public let ok: Bool?
    public let errorClass: String?
    public let code: String?

    enum CodingKeys: String, CodingKey {
        case ok
        case errorClass = "error_class"
        case code
    }
}

/// One named fixture case; the envelope is kept as raw JSON until M03 binds protobuf types.
public struct FixtureCase: Codable, Sendable {
    public let name: String
    public let expect: FixtureExpectation
}

/// A fixture file (`*.cases.json`).
public struct FixtureFile: Codable, Sendable {
    public let fixture: String
    public let fixtureVersion: Int
    public let cases: [FixtureCase]

    enum CodingKeys: String, CodingKey {
        case fixture
        case fixtureVersion = "fixture_version"
        case cases
    }
}
