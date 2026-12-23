import CryptoKit
import Foundation
// make <file>: a Secure Enclave key usable only while the keybag is open. use <file>: sign with it.
let a = CommandLine.arguments, f = URL(fileURLWithPath: a[2])
do {
  if a[1] == "make" {
    let ac = SecAccessControlCreateWithFlags(nil, kSecAttrAccessibleWhenUnlockedThisDeviceOnly, .privateKeyUsage, nil)!
    try SecureEnclave.P256.Signing.PrivateKey(accessControl: ac).dataRepresentation.write(to: f); print("made")
  } else {
    let k = try SecureEnclave.P256.Signing.PrivateKey(dataRepresentation: Data(contentsOf: f))
    _ = try k.signature(for: Data("x".utf8)); print("usable")
  }
} catch { print("FAILED: \(error)") }
