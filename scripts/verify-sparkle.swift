import CryptoKit
import Foundation

let args = CommandLine.arguments
guard args.count == 4, let signature = Data(base64Encoded: args[2]), let rawKey = Data(base64Encoded: args[3]) else {
    exit(1)
}
let archive = try Data(contentsOf: URL(fileURLWithPath: args[1]), options: .mappedIfSafe)
let key = try Curve25519.Signing.PublicKey(rawRepresentation: rawKey)
guard key.isValidSignature(signature, for: archive) else {
    FileHandle.standardError.write(Data("Sparkle signature does not match the bundled public key.\n".utf8))
    exit(1)
}
