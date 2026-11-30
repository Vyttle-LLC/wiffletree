// Checks the test vectors of Face ID for Control with CryptoKit, making each value again from the
// inputs its contract names and putting each message together from its fields.
import CryptoKit
import Foundation

func bytes(_ hex: String) -> Data {
    var data = Data(); var i = hex.startIndex
    while i < hex.endIndex { let j = hex.index(i, offsetBy: 2); data.append(UInt8(hex[i..<j], radix: 16)!); i = j }
    return data
}
func hex(_ d: some Sequence<UInt8>) -> String { d.map { String(format: "%02x", $0) }.joined() }
func sha(_ text: String) -> Data { Data(SHA256.hash(data: Data(text.utf8))) }
func framed(_ label: String, _ fields: [Data]) -> Data {
    fields.reduce(Data(label.utf8)) { $0 + withUnsafeBytes(of: UInt32($1.count).bigEndian) { Data($0) } + $1 }
}
func mac(_ key: Data, _ message: Data) -> Data {
    Data(HMAC<SHA256>.authenticationCode(for: message, using: SymmetricKey(data: key)))
}
func number(_ n: UInt64) -> Data { withUnsafeBytes(of: n.bigEndian) { Data($0) } }

let url = URL(fileURLWithPath: CommandLine.arguments[1])
let v = try JSONSerialization.jsonObject(with: Data(contentsOf: url)) as! [String: [String: Any]]
var ok = true, seen = Set<String>()
func check(_ name: String, _ holds: Bool) { print(name, holds ? "holds" : "FAILS"); ok = ok && holds }
/// The value at a path such as `store.key.tag`.
func value(_ path: String) -> String {
    seen.insert(path)
    let parts = path.split(separator: ".").map(String.init)
    let section = v[parts[0]]!
    return (parts.count == 2 ? section[parts[1]] : (section[parts[1]] as! [String: Any])[parts[2]]) as! String
}
func equal(_ path: String, _ expected: Data) { check(path, value(path) == hex(expected)) }

// Keys.
var secret: [String: P256.Signing.PrivateKey] = [:], publics: [String: Data] = [:], ids: [String: Data] = [:]
for (name, input) in [("host", "host"), ("device", "device"), ("control", "control"),
                      ("second_control", "second control"), ("terminal", "terminal")] {
    let raw = sha("wiffletree \(input) key")
    let key = try P256.Signing.PrivateKey(rawRepresentation: raw)
    (secret[name], publics[name]) = (key, key.publicKey.x963Representation)
    ids[name] = Data(SHA256.hash(data: publics[name]!))
    equal("keys.\(name)_secret", raw)
    equal("keys.\(name)_public", publics[name]!)
    equal("keys.\(name)_id", ids[name]!)
}
let host = ids["host"]!, device = ids["device"]!, control = publics["control"]!

// Setup.
let scanned = sha("wiffletree control secret").prefix(16)
func setup(_ label: String, _ key: String) -> Data { framed(label, [publics[key]!, host, device]) }
equal("setup.secret", scanned)
equal("setup.message", setup("wiffletree-control-enroll-v1", "control"))
equal("setup.proof", mac(scanned, setup("wiffletree-control-enroll-v1", "control")))
equal("setup.second_key_message", setup("wiffletree-control-enroll-v1", "second_control"))
equal("setup.second_key_proof", mac(scanned, setup("wiffletree-control-enroll-v1", "second_control")))
equal("setup.wrong_proof_under_the_terminal_label", mac(scanned, setup("wiffletree-terminal-enroll-v1", "control")))
let qr = "{\"control_secret\":\"\(Data(scanned).base64EncodedString())\",\"host_id\":\"\(hex(host))\",\"device_id\":\"\(hex(device))\"}"
check("setup.qr", value("setup.qr") == qr)

// The check. CryptoKit's own signatures are random, so these are verified and not made again.
let nonce = sha("wiffletree check nonce")
func message(_ label: String, _ action: String, _ nonce: Data, _ host: Data, _ device: Data) -> Data {
    framed(label, [Data(action.utf8), nonce, host, device, Data()])
}
func verifies(_ key: String, _ message: Data, _ signature: String) throws -> Bool {
    let signer = try P256.Signing.PublicKey(x963Representation: publics[key]!)
    return signer.isValidSignature(try .init(rawRepresentation: bytes(signature)), for: message)
}
let checked = message("wiffletree-control-v1", "check", nonce, host, device)
check("the check's length", checked.count == 142)
equal("check.nonce", nonce)
equal("check.message", checked)
check("check.signature", try verifies("control", checked, value("check.signature")))
check("check.signature_with_the_other_s", try verifies("control", checked, value("check.signature_with_the_other_s"))
    && value("check.signature").prefix(64) == value("check.signature_with_the_other_s").prefix(64)
    && value("check.signature") != value("check.signature_with_the_other_s"))
for (name, signer, made) in [
    ("another_host", "control", message("wiffletree-control-v1", "check", nonce, sha("another host"), device)),
    ("another_device", "control", message("wiffletree-control-v1", "check", nonce, host, sha("another device"))),
    ("another_nonce", "control", message("wiffletree-control-v1", "check", sha("wiffletree another nonce"), host, device)),
    ("signed_by_the_pairing_key", "device", checked),
    ("signed_by_the_terminal_key", "terminal", checked),
    ("terminal_label_with_the_action_check", "control", message("wiffletree-terminal-v1", "check", nonce, host, device)),
    ("terminal_open_signed_by_the_control_key", "control", message("wiffletree-terminal-v1", "open", nonce, host, device)),
] {
    let path = "signatures_that_must_not_check.\(name)"
    equal("\(path).message", made)
    check("\(path).signature", try verifies(signer, made, value("\(path).signature"))
        && !verifies("control", checked, value("\(path).signature")))
}

// The store. The framing's lengths are written out by hand.
func derived(_ key: String, _ label: String) -> Data {
    let info = Data("wiffletree-\(label)-store-v1".utf8)
    let ikm = SymmetricKey(data: secret[key]!.rawRepresentation)
    let out = HKDF<SHA256>.deriveKey(inputKeyMaterial: ikm, info: info, outputByteCount: 32)
    return out.withUnsafeBytes { Data($0) }
}
let sealing = derived("host", "control"), terminals = derived("host", "terminal")
equal("store.derived_key", sealing)
equal("store.terminal_derived_key", terminals)
let paired = publics["device"]!, id = Data(hex(device).utf8)
let code = Data(sha("wiffletree control code").prefix(16))
let key = bytes("00000003") + Data("key".utf8) + bytes("00000040") + id + bytes("00000041") + paired + bytes("00000041") + control
let exempt = bytes("00000006") + Data("exempt".utf8) + bytes("00000040") + id + bytes("00000041") + paired
let recovery = bytes("00000004") + Data("code".utf8) + bytes("00000040") + id + bytes("00000041") + paired
    + bytes("00000041") + control + bytes("00000010") + code
for (name, made, length) in [("key", key, 213), ("exempt", exempt, 147), ("code", recovery, 234)] {
    check("the \(name)'s length", made.count == length)
    equal("store.\(name).message", made)
    equal("store.\(name).tag", mac(sealing, made))
}
equal("store.wrong_key_tag_under_the_terminal_label", mac(terminals, key))

// The switch's row.
let change = Data(sha("wiffletree switch change").prefix(16)), earlier = Data(sha("wiffletree earlier switch change").prefix(16))
func sealed(_ first: String, _ state: String, _ n: Data?, _ change: Data?) -> Data {
    let state = state == "required" ? bytes("00000008") + Data("required".utf8) : bytes("0000000c") + Data("not_required".utf8)
    return bytes("00000006") + Data(first.utf8) + state
        + (n.map { bytes(String(format: "%08x", $0.count)) + $0 } ?? Data())
        + (change.map { bytes("00000010") + $0 } ?? Data())
}
let row = sealed("switch", "required", number(7), change), before = sealed("switch", "not_required", number(6), earlier)
check("the rows' lengths", row.count == 54 && before.count == 58)
equal("switch.number", number(7))
equal("switch.earlier_number", number(6))
equal("switch.change", change)
equal("switch.earlier_change", earlier)
equal("switch.required.message", row)
equal("switch.required.tag", mac(sealing, row))
equal("switch.not_required.message", before)
equal("switch.not_required.tag", mac(sealing, before))
let unframed = Data("switch".utf8) + Data("required".utf8) + number(7) + change
for (name, tag) in [
    ("under_the_terminal_label", mac(terminals, row)),
    ("of_another_host", mac(derived("second_control", "control"), row)),
    ("of_the_other_state", mac(sealing, sealed("switch", "not_required", number(7), change))),
    ("of_another_number", mac(sealing, sealed("switch", "required", number(6), change))),
    ("of_another_change", mac(sealing, sealed("switch", "required", number(7), earlier))),
    ("of_an_exemption", mac(sealing, sealed("exempt", "required", number(7), change))),
    ("without_the_number", mac(sealing, sealed("switch", "required", nil, change))),
    ("without_the_change", mac(sealing, sealed("switch", "required", number(7), nil))),
    ("with_the_number_as_text", mac(sealing, sealed("switch", "required", Data("7".utf8), change))),
    ("with_lengths_left_out", mac(sealing, unframed)),
] {
    let path = "switch.tags_that_must_not_count"
    equal("\(path).\(name)", tag)
    check("\(name) is not the row's tag", tag != mac(sealing, row))
}

// The recovery code, by its bits as text.
let letters = Array("0123456789ABCDEFGHJKMNPQRSTVWXYZ")
func shown(_ code: Data) -> String {
    let bits = code.map { String(String(Int($0) + 256, radix: 2).dropFirst()) }.joined() + "00"
    let all = stride(from: 0, to: 130, by: 5).map { at -> String in
        let start = bits.index(bits.startIndex, offsetBy: at)
        return String(letters[Int(bits[start..<bits.index(start, offsetBy: 5)], radix: 2)!])
    }
    return stride(from: 0, to: 26, by: 4).map { all[$0..<min($0 + 4, 26)].joined() }.joined(separator: "-")
}
func typed(_ text: String) -> Data? {
    var bits = ""
    for character in text.uppercased() where character != " " && character != "-" {
        let read: Character = character == "O" ? "0" : character == "I" || character == "L" ? "1" : character
        guard let at = letters.firstIndex(of: read) else { return nil }
        bits += String(String(at + 32, radix: 2).dropFirst())
    }
    guard bits.count == 130, bits.hasSuffix("00") else { return nil }
    return Data(stride(from: 0, to: 128, by: 8).map { at -> UInt8 in
        let start = bits.index(bits.startIndex, offsetBy: at)
        return UInt8(bits[start..<bits.index(start, offsetBy: 8)], radix: 2)!
    })
}
let ones = Data((0..<16).map { [0x08, 0x42, 0x10, 0x84, 0x21][$0 % 5] as UInt8 })
equal("recovery_code.bytes", code)
equal("recovery_code.ones_bytes", ones)
check("recovery_code.base64", value("recovery_code.base64") == code.base64EncodedString())
for (name, made) in [("shown", code), ("ones_shown", ones), ("all_zero_shown", Data(count: 16)),
                     ("all_ones_shown", Data(repeating: 255, count: 16))] {
    check("recovery_code.\(name)", value("recovery_code.\(name)") == shown(made) && typed(shown(made)) == made)
}
for name in v["recovery_code"]!.keys.sorted() where !seen.contains("recovery_code.\(name)") {
    let read = typed(value("recovery_code.\(name)"))
    let expected = name == "typed_the_same" ? code : name.hasPrefix("ones_typed_") ? ones : nil
    let refused = name.hasPrefix("refused_") || name == "wrong_last_bits"
    check("recovery_code.\(name)", refused ? read == nil : expected != nil && read == expected)
}
// Each form as the contract says it was made, so that a changed one is seen.
let plain = shown(code)
let rest = String(plain.dropFirst()), start = String(plain.dropLast())
var forms: [String: String] = [:]
forms["typed_the_same"] = plain.replacingOccurrences(of: "-", with: " ").replacingOccurrences(of: "0", with: "o").lowercased()
forms["ones_typed_with_i"] = shown(ones).replacingOccurrences(of: "1", with: "I")
forms["ones_typed_with_l"] = shown(ones).replacingOccurrences(of: "1", with: "L")
forms["ones_typed_lower"] = String(repeating: "l", count: 13) + String(repeating: "i", count: 12) + "0"
forms["refused_letter_u"] = "U" + rest
forms["refused_punctuation"] = "!" + rest
forms["refused_not_ascii"] = "é" + rest
forms["refused_25_characters"] = start
forms["refused_27_characters"] = plain + "0"
forms["refused_26_with_one_dropped_letter"] = start + "U"
forms["wrong_last_bits"] = start + "S"
for (name, made) in forms {
    check("recovery_code.\(name), as it was made", value("recovery_code.\(name)") == made)
}

// No value of the fixture is left unlooked at.
for (section, values) in v {
    for (name, found) in values {
        let paths = (found as? [String: Any]).map { $0.keys.map { "\(section).\(name).\($0)" } } ?? ["\(section).\(name)"]
        for path in paths { if !seen.contains(path) { check("\(path) is checked", false) } }
    }
}
exit(ok ? 0 : 1)
