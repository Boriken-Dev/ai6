import 'dart:convert';
import 'dart:typed_data';

import 'package:coqui_acp/secret.dart';
import 'package:cryptography/cryptography.dart';
import 'package:guatiao_serde/guatiao_serde.dart' as serde;

typedef Record = Map<String, Object?>;

Record record(Object? value) => (value as Map).cast<String, Object?>();

Object? readWire(String text) => serde.parse(text, format: serde.Format.json);
String writeWire(Object? value) =>
    serde.render(value, format: serde.Format.json);

BigInt serial(Object? value) => switch (value) {
  BigInt n => n,
  int n => BigInt.from(n),
  _ => throw const FormatException('A certificate serial is not an integer'),
};

Uint8List unhex(String text) {
  if (text.length.isOdd || !RegExp(r'^[0-9a-fA-F]*$').hasMatch(text)) {
    throw const FormatException('A signature or key is not hex');
  }
  return Uint8List.fromList([
    for (var i = 0; i < text.length; i += 2)
      int.parse(text.substring(i, i + 2), radix: 16),
  ]);
}

String b64url(List<int> bytes) => base64Url.encode(bytes).replaceAll('=', '');
Uint8List unb64url(String text) => base64Url.decode(base64Url.normalize(text));

/// The signed AI6 statements have a protocol-defined binary representation. All lengths,
/// serials and IEEE-754 date bits are written in network order, including on dart2js.
class Statement {
  Statement(String tag) {
    _bytes.add(utf8.encode(tag));
  }
  final _bytes = BytesBuilder();

  void byte(int value) => _bytes.addByte(value);
  void field(List<int> value) {
    _bytes.add((ByteData(4)..setUint32(0, value.length)).buffer.asUint8List());
    _bytes.add(value);
  }

  void text(String value) => field(utf8.encode(value));
  void u64(BigInt value) => _bytes.add(uint64(value));
  void time(double value) =>
      _bytes.add((ByteData(8)..setFloat64(0, value)).buffer.asUint8List());
  Uint8List finish() => _bytes.takeBytes();
}

Uint8List uint64(BigInt value) {
  if (value.isNegative || value.bitLength > 64) {
    throw const FormatException(
      'A serial is outside the unsigned 64-bit range',
    );
  }
  return Uint8List.fromList([
    for (var i = 7; i >= 0; i--)
      ((value >> (8 * i)) & BigInt.from(255)).toInt(),
  ]);
}

Uint8List deviceProofMessage(
  String nonce,
  String person,
  String gateway,
  List<int> spki,
) =>
    (Statement('ai6-device-proof-v1')
          ..text(nonce)
          ..text(person)
          ..text(gateway)
          ..field(spki))
        .finish();

Future<Uint8List> answerMessage(
  String run,
  String request,
  BigInt generation,
  String answer,
) async =>
    (Statement('ai6-prompt-answer-v1')
          ..text(run)
          ..text(request)
          ..field(uint64(generation))
          ..field((await Sha256().hash(utf8.encode(answer))).bytes))
        .finish();

// Purpose's Rust declaration order, also the order used by its BTreeSet in Certificate.message.
const _purposes = [
  'scope-key-records',
  'secret-requests',
  'station-sealing',
  'secret-answers',
  'headquarters',
  'secret-prompts',
  'secret-frontends',
  'host-grants',
];

class Certificate {
  Certificate.fromWire(Record wire)
    : subject = wire['subject'] as String,
      key = wire['key'] as String,
      purposes = (wire['purposes'] as List).cast<String>().toSet(),
      sealing = wire['sealing'] as String?,
      prompt = wire['prompt'] as String?,
      number = serial(wire['serial']),
      notBefore = (wire['not_before'] as num).toDouble(),
      notAfter = (wire['not_after'] as num).toDouble(),
      issuer = wire['issuer'] as String,
      signature = wire['signature'] as String {
    if (!purposes.every(_purposes.contains)) {
      throw const FormatException('A certificate names an unknown purpose');
    }
  }

  final String subject, key, issuer, signature;
  final Set<String> purposes;
  final String? sealing, prompt;
  final BigInt number;
  final double notBefore, notAfter;

  String get floorKey => prompt == null ? key : '$key|$prompt';

  Uint8List message() {
    final out = Statement('ai6-certificate-v1')
      ..text(subject)
      ..text(key)
      ..u64(BigInt.from(purposes.length));
    for (final purpose in _purposes.where(purposes.contains)) {
      out.text(purpose);
    }
    out.byte(sealing == null ? 0 : 1);
    if (sealing case final value?) out.text(value);
    out
      ..u64(number)
      ..time(notBefore)
      ..time(notAfter)
      ..text(issuer);
    if (prompt case final value?) {
      out
        ..byte(1)
        ..text(value);
    }
    return out.finish();
  }
}

class DeviceCertificate {
  DeviceCertificate.fromWire(Record wire)
    : person = wire['person'] as String,
      device = wire['device'] as String,
      number = serial(wire['serial']),
      notBefore = (wire['not_before'] as num).toDouble(),
      notAfter = (wire['not_after'] as num).toDouble(),
      issuer = wire['issuer'] as String,
      issuerNumber = serial(wire['issuer_serial']),
      signature = wire['signature'] as String;

  final String person, device, issuer, signature;
  final BigInt number, issuerNumber;
  final double notBefore, notAfter;

  Uint8List message() =>
      (Statement('ai6-device-certificate-v1')
            ..text(person)
            ..text(device)
            ..u64(number)
            ..time(notBefore)
            ..time(notAfter)
            ..text(issuer)
            ..u64(issuerNumber))
          .finish();
}

class Revocation {
  Revocation.fromWire(this.wire)
    : subject = wire['subject'] as String,
      number = serial(wire['serial']),
      at = (wire['revoked_at'] as num).toDouble(),
      issuer = wire['issuer'] as String,
      signature = wire['signature'] as String;
  final Record wire;
  final String subject, issuer, signature;
  final BigInt number;
  final double at;

  Uint8List message() =>
      (Statement('ai6-revocation-v1')
            ..text(subject)
            ..u64(number)
            ..time(at)
            ..text(issuer))
          .finish();
}

enum TrustReach { onlyThisKey, whatItSigns }

class TrustEntry {
  const TrustEntry(this.key, this.reach, this.added, this.by);
  TrustEntry.fromWire(Record wire)
    : key = wire['key'] as String,
      reach = switch (wire['reach']) {
        'only-this-key' => TrustReach.onlyThisKey,
        'what-it-signs' => TrustReach.whatItSigns,
        _ => throw const FormatException('Unknown trust reach'),
      },
      added = DateTime.parse(wire['added'] as String),
      by = wire['by'] as String;
  final String key, by;
  final TrustReach reach;
  final DateTime added;

  Record toWire() => {
    'key': key,
    'reach': reach == TrustReach.onlyThisKey
        ? 'only-this-key'
        : 'what-it-signs',
    'added': added.toUtc().toIso8601String(),
    'by': by,
  };
}

/// A key the person may explicitly pin. A Station's leaf is its actual P-256 prompt key;
/// a certificate's Ed25519 key alone cannot authenticate a substituted prompt key.
class TrustChoice {
  const TrustChoice(this.key, this.subject, {required this.canSign});
  final String key, subject;
  final bool canSign;
}

class TrustRequired implements Exception {
  const TrustRequired(this.choices);
  final List<TrustChoice> choices;
}

class ChainRefused implements Exception {
  const ChainRefused(this.reason);
  final String reason;
  @override
  String toString() => reason;
}

class CheckedIdentity {
  CheckedIdentity(this.spki, this.chain, this.number)
    : id = AcpIdentityId.of(spki);
  final Uint8List spki;
  final AcpIdentityId id;
  final List<TrustChoice> chain;
  final BigInt number;
}

/// Accepted certificate floors and signed revocations belong to the device, and are saved with
/// its trust entries. A refused or untrusted chain never advances a floor (including its issuer).
class PromptTrust {
  PromptTrust({this.skew = 120, this.deviceLifetime = 28800});
  final double skew, deviceLifetime;
  final entries = <String, TrustEntry>{};
  final floors = <String, (BigInt, String)>{};
  final revocations = <Revocation>[];

  static Future<bool> signed(
    String key,
    Uint8List message,
    String proof,
  ) async {
    try {
      if (!key.startsWith('ed25519:')) return false;
      final bytes = unhex(key.substring(8));
      if (bytes.length != 32) return false;
      return await Ed25519().verify(
        message,
        signature: Signature(
          unhex(proof),
          publicKey: SimplePublicKey(bytes, type: KeyPairType.ed25519),
        ),
      );
    } on Object {
      return false;
    }
  }

  bool _allows(String key, {required bool signs}) =>
      entries[key] != null &&
      (!signs || entries[key]!.reach == TrustReach.whatItSigns);

  void _trusted(List<TrustChoice> chain) {
    if (!_allows(chain.first.key, signs: false) &&
        !chain.skip(1).any((choice) => _allows(choice.key, signs: true))) {
      throw TrustRequired(chain);
    }
  }

  Future<void> learnRevocations(Iterable<Revocation> held) async {
    for (final revocation in held) {
      if (revocations.any((old) => old.signature == revocation.signature)) {
        continue;
      }
      if (await signed(
        revocation.issuer,
        revocation.message(),
        revocation.signature,
      )) {
        revocations.add(revocation);
      }
    }
  }

  bool _revoked(String subject, BigInt number, String root) => revocations.any(
    (item) =>
        item.subject == subject &&
        item.number == number &&
        (item.issuer == root || _allows(item.issuer, signs: true)),
  );

  void _current(Certificate cert, String root, double now) {
    if (_revoked(cert.subject, cert.number, root)) {
      throw const ChainRefused('its certificate is revoked');
    }
    if (!cert.notBefore.isFinite ||
        !cert.notAfter.isFinite ||
        cert.notBefore >= cert.notAfter) {
      throw const ChainRefused('its certificate has invalid dates');
    }
    if (now + skew < cert.notBefore) {
      throw const ChainRefused('its certificate is not valid yet');
    }
    if (now - skew >= cert.notAfter) {
      throw const ChainRefused('its certificate has expired');
    }
    if (!_edKey(cert.key)) {
      throw const ChainRefused('its certified key is no key');
    }
  }

  static bool _edKey(String key) =>
      RegExp(r'^ed25519:[0-9a-f]{64}$').hasMatch(key);

  Future<void> _rootCertificate(
    Certificate cert,
    String purpose,
    double now,
  ) async {
    if (!await signed(cert.issuer, cert.message(), cert.signature)) {
      throw const ChainRefused(
        'its certificate is not signed by a root this device pins',
      );
    }
    if (_revoked(cert.subject, cert.number, cert.issuer)) {
      throw const ChainRefused('its certificate is revoked');
    }
    if (!cert.purposes.contains(purpose)) {
      throw ChainRefused('its certificate does not allow $purpose');
    }
    _current(cert, cert.issuer, now);
  }

  void _accept(Map<String, (BigInt, String)> checked) {
    for (final MapEntry(key: subject, value: (number, key))
        in checked.entries) {
      final old = floors[subject];
      if (old != null &&
          (number < old.$1 || (number == old.$1 && key != old.$2))) {
        throw ChainRefused(
          'its certificate (serial $number) is older than one this device accepted of $subject',
        );
      }
    }
    floors.addAll(checked);
  }

  static Uint8List _promptKey(String key, String error) {
    try {
      final spki = unb64url(key);
      AcpSecretProver.signing(
        spki: spki,
        sign: (_) => throw StateError('Verification only'),
      );
      return spki;
    } on Object {
      throw ChainRefused(error);
    }
  }

  Future<CheckedIdentity> station(
    Record chain,
    double now, {
    String? expectedStation,
  }) async {
    final cert = Certificate.fromWire(record(chain['certificate']));
    final issuer = chain['issuer'] == null
        ? null
        : Certificate.fromWire(record(chain['issuer']));
    if (!cert.subject.startsWith('station:') ||
        cert.subject.length == 8 ||
        (expectedStation != null &&
            cert.subject != 'station:$expectedStation')) {
      throw const ChainRefused('its certificate names no matching Station');
    }
    final root = issuer?.issuer ?? cert.issuer;
    if (issuer != null) {
      if (cert.issuer == root ||
          _allows(cert.issuer, signs: true) && cert.issuer != issuer.key) {
        throw const ChainRefused(
          'its certificate is signed by a root and carries an issuer',
        );
      }
      try {
        await _rootCertificate(issuer, 'station-sealing', now);
      } on ChainRefused catch (error) {
        throw ChainRefused('its issuer is refused: ${error.reason}');
      }
      if (cert.issuer != issuer.key ||
          !await signed(issuer.key, cert.message(), cert.signature)) {
        throw const ChainRefused(
          'its certificate is not signed by the issuer it names',
        );
      }
      if (!cert.purposes.every(
        const {'secret-answers', 'headquarters', 'secret-prompts'}.contains,
      )) {
        throw const ChainRefused(
          'its certificate claims more than M may certify',
        );
      }
    } else if (!await signed(root, cert.message(), cert.signature)) {
      throw const ChainRefused('its certificate\'s signature does not hold');
    }
    if (_revoked(cert.subject, cert.number, root)) {
      throw const ChainRefused('its certificate is revoked');
    }
    if (!cert.purposes.contains('secret-answers')) {
      throw const ChainRefused('its certificate is no Station\'s');
    }
    _current(cert, root, now);
    try {
      if (base64.decode(cert.sealing ?? '').length != 32) {
        throw const FormatException();
      }
    } on Object {
      throw const ChainRefused('its certificate names no sealing key');
    }
    final prompt = cert.prompt;
    if (prompt == null) {
      throw ChainRefused(
        cert.purposes.contains('secret-prompts')
            ? 'its certificate allows secret-prompts and names no prompt key'
            : 'its certificate names no prompt key',
      );
    }
    if (!cert.purposes.contains('secret-prompts')) {
      throw const ChainRefused(
        'its certificate names a prompt key without secret-prompts',
      );
    }
    final spki = _promptKey(
      prompt,
      'its certificate\'s prompt key is no P-256 key',
    );
    final choices = [
      TrustChoice('p256:$prompt', cert.subject, canSign: false),
      if (issuer != null)
        TrustChoice(issuer.key, issuer.subject, canSign: true),
      TrustChoice(root, 'Root', canSign: true),
    ];
    _trusted(choices);
    _accept({
      cert.subject: (cert.number, cert.floorKey),
      if (issuer != null) issuer.subject: (issuer.number, issuer.floorKey),
    });
    return CheckedIdentity(spki, choices, cert.number);
  }

  Future<List<TrustChoice>> gateway(Certificate cert, double now) async {
    await _rootCertificate(cert, 'secret-frontends', now);
    final choices = [
      TrustChoice(cert.key, cert.subject, canSign: true),
      TrustChoice(cert.issuer, 'Root', canSign: true),
    ];
    _trusted(choices);
    _accept({cert.subject: (cert.number, cert.floorKey)});
    return choices;
  }

  Future<CheckedIdentity> device(
    Record chain,
    double now, {
    String? person,
    String? device,
  }) async {
    final cert = DeviceCertificate.fromWire(record(chain['certificate']));
    final issuer = Certificate.fromWire(record(chain['issuer']));
    try {
      await _rootCertificate(issuer, 'secret-frontends', now);
    } on ChainRefused catch (error) {
      throw ChainRefused('the device\'s issuer is refused: ${error.reason}');
    }
    if (issuer.key != cert.issuer) {
      throw const ChainRefused(
        'the device certificate is not signed by the issuer it carries',
      );
    }
    if (!await signed(issuer.key, cert.message(), cert.signature)) {
      throw const ChainRefused(
        'the device certificate\'s signature does not hold',
      );
    }
    if (cert.person.isEmpty) {
      throw const ChainRefused('the device certificate names no person');
    }
    if (person != null && person != cert.person ||
        device != null && device != cert.device) {
      throw const ChainRefused(
        'the device certificate names another person or key',
      );
    }
    final subject = 'person:${cert.person}';
    if (_revoked(subject, cert.number, issuer.issuer)) {
      throw const ChainRefused('the device certificate is revoked');
    }
    if (!cert.notBefore.isFinite ||
        !cert.notAfter.isFinite ||
        cert.notBefore >= cert.notAfter) {
      throw const ChainRefused('the device certificate\'s times are no time');
    }
    if (now + skew < cert.notBefore) {
      throw const ChainRefused('the device certificate is not valid yet');
    }
    if (now - skew >= cert.notAfter) {
      throw const ChainRefused('the device certificate has expired');
    }
    if (cert.issuerNumber != issuer.number) {
      throw const ChainRefused(
        'the device certificate was signed under another certificate of the gateway',
      );
    }
    if (cert.notBefore < issuer.notBefore || cert.notAfter > issuer.notAfter) {
      throw const ChainRefused(
        'the device certificate outlives the gateway certificate it was signed under',
      );
    }
    if (cert.notAfter - cert.notBefore > deviceLifetime + skew) {
      throw ChainRefused(
        'the device certificate is valid for longer than this device takes ($deviceLifetime seconds)',
      );
    }
    final spki = _promptKey(
      cert.device,
      'the device certificate\'s key is no P-256 key',
    );
    final id = AcpIdentityId.of(spki);
    if (_revoked('device:$id', BigInt.zero, issuer.issuer)) {
      throw const ChainRefused('the device key is revoked');
    }
    final choices = [
      TrustChoice('p256:${cert.device}', subject, canSign: false),
      TrustChoice(issuer.key, issuer.subject, canSign: true),
      TrustChoice(issuer.issuer, 'Root', canSign: true),
    ];
    // Enrollment additionally checks that this is the key in our own signer. A direct pin of the
    // gateway authenticates its statement about that key, but does not authorize another device.
    if (device != null && person != null && _allows(issuer.key, signs: false)) {
      // The device proof was made only after verifying this gateway certificate.
    } else {
      _trusted(choices);
    }
    _accept({
      issuer.subject: (issuer.number, issuer.floorKey),
      '$subject/$id': (cert.number, cert.device),
    });
    return CheckedIdentity(spki, choices, cert.number);
  }
}
