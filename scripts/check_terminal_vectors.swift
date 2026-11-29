// Checks the terminal test vectors with CryptoKit, putting each message together from its fields.
import CryptoKit
import Foundation

func bytes(_ hex: String) -> Data {
    var data = Data(); var i = hex.startIndex
    while i < hex.endIndex { let j = hex.index(i, offsetBy: 2); data.append(UInt8(hex[i..<j], radix: 16)!); i = j }
    return data
}
func hex(_ d: some Sequence<UInt8>) -> String { d.map { String(format: "%02x", $0) }.joined() }
func framed(_ label: String, _ fields: [Data]) -> Data {
    fields.reduce(Data(label.utf8)) { $0 + withUnsafeBytes(of: UInt32($1.count).bigEndian) { Data($0) } + $1 }
}
let url = URL(fileURLWithPath: CommandLine.arguments[1])
let v = try JSONSerialization.jsonObject(with: Data(contentsOf: url)) as! [String: [String: String]]
let keys = v["keys"]!, setup = v["setup"]!
let host = bytes(keys["host_id"]!), device = bytes(keys["device_id"]!), key = bytes(keys["terminal_public"]!)
var ok = true
func check(_ name: String, _ holds: Bool) { print(name, holds ? "holds" : "FAILS"); ok = ok && holds }

for name in ["host", "device"] {
    check("\(name)_id", hex(SHA256.hash(data: bytes(keys["\(name)_public"]!))) == keys["\(name)_id"]!)
}
check("terminal_key_id", hex(SHA256.hash(data: key)) == keys["terminal_key_id"]!)
let message = framed("wiffletree-terminal-enroll-v1", [key, host, device])
check("setup message", hex(message) == setup["message"]!)
let proof = HMAC<SHA256>.authenticationCode(for: message, using: SymmetricKey(data: bytes(setup["secret"]!)))
check("setup proof", hex(proof) == setup["proof"]!)
let qr = try JSONSerialization.jsonObject(with: Data(setup["qr"]!.utf8)) as! [String: String]
check("setup qr", Data(base64Encoded: qr["terminal_secret"]!) == bytes(setup["secret"]!)
    && qr["host_id"] == keys["host_id"] && qr["device_id"] == keys["device_id"])
let signer = try P256.Signing.PublicKey(x963Representation: key)
for action in ["open", "attach"] {
    let vector = v[action]!
    let fields = [Data(action.utf8), bytes(vector["nonce"]!), host, device, Data(vector["terminal_id"]!.utf8)]
    let message = framed("wiffletree-terminal-v1", fields)
    check("\(action) message", hex(message) == vector["message"]!)
    let signature = try P256.Signing.ECDSASignature(rawRepresentation: bytes(vector["signature"]!))
    check("\(action) signature", signer.isValidSignature(signature, for: message))
}
exit(ok ? 0 : 1)
