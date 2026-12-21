import 'dart:convert';

import 'chain.dart';
import 'device.dart';

typedef PromptExchange = Future<Object?> Function(
  String method,
  String path, {
  String? body,
});
typedef ApproveTrust = Future<TrustEntry?> Function(List<TrustChoice> choices);

class PromptHttpRefused implements Exception {
  const PromptHttpRefused(this.status, this.reason);
  final int status;
  final String reason;
  @override
  String toString() => reason;
}

const _path = '/v1/user/secret-prompts';

class PromptClaim {
  PromptClaim.fromWire(Record wire)
    : person = wire['person'] as String,
      device = wire['device'] as String,
      yours = wire['yours'] as bool,
      generation = serial(wire['generation']),
      expiry = (wire['not_after'] as num).toDouble();
  final String person, device;
  final bool yours;
  final BigInt generation;
  final double expiry;
}

enum PromptKind { request, showOpen, showDeliver }

class PendingPrompt {
  PendingPrompt.fromWire(Record wire)
    : id = wire['request_id'] as String,
      station = wire['station'] as String,
      generation = serial(wire['generation']),
      kind = switch (wire['kind']) {
        'request' => PromptKind.request,
        'show_open' => PromptKind.showOpen,
        'show_deliver' => PromptKind.showDeliver,
        _ => throw const FormatException('Unknown secret prompt'),
      },
      certificate = record(wire['certificate']),
      message = record(wire['message']),
      until = (wire['until'] as num).toDouble();

  final String id, station;
  final BigInt generation;
  final PromptKind kind;
  final Record certificate, message;
  final double until;
}

class RunPrompts {
  RunPrompts.fromWire(Record wire)
    : run = wire['run_id'] as String,
      generation = serial(wire['generation']),
      claim = wire['claim'] == null
          ? null
          : PromptClaim.fromWire(record(wire['claim'])),
      wanted = wire['wanted'] != null,
      ended = wire['ended'] == null
          ? null
          : record(wire['ended'])['reason'] as String,
      pending = wire['pending'] as int,
      prompts = [
        for (final item in wire['prompts'] as List)
          PendingPrompt.fromWire(record(item)),
      ];
  final String run;
  final BigInt generation;
  final PromptClaim? claim;
  final bool wanted;
  final String? ended;
  final int pending;
  final List<PendingPrompt> prompts;
}

class PromptTrustStore {
  PromptTrustStore(this.device, this.roots);
  final PromptDeviceStore device;
  final List<String> roots;

  Future<({String? original, PromptTrust trust, Set<String> seeded})>
  _load() async {
    final text = await device.readTrust();
    final trust = PromptTrust();
    final document = text == null
        ? <String, Object?>{}
        : record(readWire(text));
    final seeded = (document['seeded'] as List? ?? const [])
        .cast<String>()
        .toSet();
    for (final item in document['entries'] as List? ?? const []) {
      final entry = TrustEntry.fromWire(record(item));
      trust.entries[entry.key] = entry;
    }
    for (final item in document['floors'] as List? ?? const []) {
      final floor = record(item);
      trust.floors[floor['subject'] as String] = (
        serial(floor['serial']),
        floor['key'] as String,
      );
    }
    await trust.learnRevocations([
      for (final item in document['revocations'] as List? ?? const [])
        Revocation.fromWire(record(item)),
    ]);
    for (final key in roots) {
      if (!RegExp(r'^ed25519:[0-9a-f]{64}$').hasMatch(key)) {
        throw const ChainRefused('A deployment root is not an Ed25519 key.');
      }
      if (seeded.add(key)) {
        trust.entries.putIfAbsent(
          key,
          () => TrustEntry(
            key,
            TrustReach.whatItSigns,
            DateTime.now(),
            'Deployment',
          ),
        );
      }
    }
    return (original: text, trust: trust, seeded: seeded);
  }

  Future<T> update<T>(Future<T> Function(PromptTrust trust) action) async {
    final state = await _load();
    final trust = state.trust;
    final result = await action(trust);
    final next = writeWire({
      'entries': trust.entries.values.map((entry) => entry.toWire()).toList(),
      'seeded': state.seeded.toList(),
      'floors': [
        for (final MapEntry(key: subject, value: (number, key))
            in trust.floors.entries)
          {'subject': subject, 'serial': number, 'key': key},
      ],
      'revocations': trust.revocations.map((item) => item.wire).toList(),
    });
    if (next != state.original &&
        !await device.saveTrust(state.original, next)) {
      throw const ChainRefused(
        'Trust changed on this device. Check the certificates again.',
      );
    }
    return result;
  }

  Future<List<TrustEntry>> entries() =>
      update((trust) async => trust.entries.values.toList());

  Future<void> put(TrustEntry entry) => update((trust) async {
    trust.entries[entry.key] = entry;
  });
  Future<void> remove(String key) => update((trust) async {
    trust.entries.remove(key);
  });
}

class PromptService {
  PromptService({
    required this.exchange,
    required this.store,
    required this.person,
    double Function()? clock,
  }) : _clock = clock ?? now;

  final PromptExchange exchange;
  final PromptTrustStore store;
  final String Function() person;
  final double Function() _clock;
  DeviceSigner? _signer;
  Record? _deviceChain;
  String? _devicePerson;

  static double now() => DateTime.now().millisecondsSinceEpoch / 1000;

  /// The clock the service checks certificates against, in whole Unix seconds.
  int seconds() => _clock().floor();

  Future<DeviceSigner> signer() async =>
      _signer ??= await store.device.signer();

  String _runPath(String run) =>
      '/v1/user/runs/${Uri.encodeComponent(run)}/secret-prompts';

  Future<Set<String>> wanted() async => {
    for (final item in (await exchange('GET', _path)) as List)
      record(item)['run_id'] as String,
  };

  Future<RunPrompts> view(String run) async =>
      RunPrompts.fromWire(record(await exchange('GET', _runPath(run))));

  Future<RunPrompts> release(String run) async => RunPrompts.fromWire(
    record(await exchange('POST', '${_runPath(run)}/release')),
  );

  Future<Record> _statements() async =>
      record(await exchange('GET', '$_path/trust'));

  Future<void> _revocations(Record statements) => store.update((trust) async {
    await trust.learnRevocations([
      for (final item in statements['revocations'] as List)
        Revocation.fromWire(record(item)),
    ]);
  });

  Future<T> _checked<T>(
    Future<T> Function(PromptTrust trust) check,
    ApproveTrust? approve,
  ) async {
    try {
      return await store.update(check);
    } on TrustRequired catch (needed) {
      if (approve == null) rethrow;
      final allowed = await approve(needed.choices);
      if (allowed == null) throw const ChainRefused('Trust was not granted.');
      await store.put(allowed);
      return store.update(check);
    }
  }

  Future<void> refreshTrust() async => _revocations(await _statements());

  Future<CheckedIdentity> station(
    PendingPrompt prompt, {
    ApproveTrust? approve,
    bool refresh = true,
  }) async {
    if (refresh) await refreshTrust();
    if (prompt.until <= _clock()) {
      throw const ChainRefused('This prompt has expired.');
    }
    return _checked(
      (trust) => trust.station(
        prompt.certificate,
        _clock(),
        expectedStation: prompt.station,
      ),
      approve,
    );
  }

  /// Verify the gateway that will certify our key before signing any nonce. The same device key
  /// is kept across sign-ins; the certificate is specific to the signed-in person.
  Future<Record> _enrol(ApproveTrust approve) async {
    final held = await signer();
    final who = person();
    final statements = await _statements();
    await _revocations(statements);
    if (statements['gateway'] == null) {
      throw const ChainRefused(
        'The gateway has no device signing certificate.',
      );
    }
    final gateway = Certificate.fromWire(record(statements['gateway']));
    await _checked((trust) => trust.gateway(gateway, _clock()), approve);
    final nonce =
        record(await exchange('GET', '$_path/device'))['nonce'] as String;
    final proof = await held.sign(
      deviceProofMessage(nonce, who, gateway.key, held.spki),
    );
    if (person() != who) throw const ChainRefused('The sign-in changed.');
    final chain = record(
      await exchange(
        'POST',
        '$_path/device',
        body: jsonEncode({
          'nonce': nonce,
          'device': b64url(held.spki),
          'proof': b64url(proof),
        }),
      ),
    );
    final issuer = Certificate.fromWire(record(chain['issuer']));
    if (issuer.key != gateway.key) {
      throw const ChainRefused(
        'The certificate came from a different gateway.',
      );
    }
    await store.update(
      (trust) =>
          trust.device(chain, _clock(), person: who, device: b64url(held.spki)),
    );
    if (person() != who) throw const ChainRefused('The sign-in changed.');
    _devicePerson = who;
    _deviceChain = chain;
    return chain;
  }

  Future<RunPrompts> claim(
    String run,
    BigInt generation,
    ApproveTrust approve, {
    bool renew = false,
  }) async {
    final held = await signer();
    final who = person();
    var chain = _devicePerson == who && !renew ? _deviceChain : null;
    if (chain != null) {
      try {
        await _revocations(await _statements());
        await store.update(
          (trust) => trust.device(
            chain!,
            _clock(),
            person: who,
            device: b64url(held.spki),
          ),
        );
        if (DeviceCertificate.fromWire(record(chain['certificate'])).notAfter <=
            _clock()) {
          chain = null;
        }
      } on ChainRefused {
        chain = null;
      }
    }
    chain ??= await _enrol(approve);
    if (person() != who) throw const ChainRefused('The sign-in changed.');
    Future<RunPrompts> post(Record certificate) async => RunPrompts.fromWire(
      record(
        await exchange(
          'POST',
          '${_runPath(run)}/claim',
          body: writeWire({'chain': certificate, 'generation': generation}),
        ),
      ),
    );
    try {
      return await post(chain);
    } on PromptHttpRefused catch (error) {
      if (error.status != 403 ||
          !error.reason.startsWith('the device certificate is refused:')) {
        rethrow;
      }
      // A renewed gateway certificate retires a previous issuer serial. Obtain a fresh device
      // certificate once, preserving the generation the person agreed to claim.
      return post(await _enrol(approve));
    }
  }

  Future<void> answer(String run, PendingPrompt prompt, Record reply) async {
    final who = person();
    // Check revocation, dates and the device claim again at the point of delivery. No refused
    // chain or stale claim can send a sealed answer, even if it changed while the form was open.
    await station(prompt);
    final held = await signer();
    final current = await view(run);
    if (current.claim?.device != held.id.toString() ||
        current.claim?.yours != true ||
        current.generation != prompt.generation ||
        !current.prompts.any(
          (item) => item.id == prompt.id && item.kind == prompt.kind,
        )) {
      throw const ChainRefused('The device no longer holds this prompt.');
    }
    final text = jsonEncode(reply);
    final signature = await held.sign(
      await answerMessage(run, prompt.id, prompt.generation, text),
    );
    if (person() != who) throw const ChainRefused('The sign-in changed.');
    // The gateway keeps the raw JSON answer. The same JSON encoder writes the same (external
    // coqui-acp) reply in the signed message and the envelope, byte for byte.
    await exchange(
      'POST',
      '${_runPath(run)}/${Uri.encodeComponent(prompt.id)}/answer',
      body: jsonEncode({'answer': reply, 'signature': b64url(signature)}),
    );
  }

  void signOut() {
    _deviceChain = null;
    _devicePerson = null;
  }
}
