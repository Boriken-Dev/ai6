// What the secret-prompt tests share: the Rust vectors file's keys and chains, a device that keeps
// its key and trust in memory, a stand-in gateway, and a Station that asks.
import 'dart:convert';
import 'dart:io';

import 'package:coqui_acp/secret.dart';
import 'package:coqui_acp/secret_unprotected.dart';
import 'package:outer_office/secret_prompts/chain.dart';
import 'package:outer_office/secret_prompts/device.dart';
import 'package:outer_office/secret_prompts/service.dart';

/// The vectors file's throwaway keys (`signing/tests.rs`): the Station's prompt key and the
/// person's device key.
const stationScalar =
    'b69065f5115c04bbf61cff35fb10edaf2ef3a4b8a32674713ec813e82add4f9a';
const deviceScalar =
    '619389a10d8dc17e3a69c47ae54f1c5ded7c7942376233645e81165a8d381629';

List<int> scalar(String hex) => [
  for (var i = 0; i < hex.length; i += 2)
    int.parse(hex.substring(i, i + 2), radix: 16),
];

final vectors = record(
  readWire(
    File('../../crates/ai6/tests/fixtures/secret_prompt_chain.json')
        .readAsStringSync(),
  ),
);
final now = (vectors['now'] as num).toDouble();
final root = (vectors['roots'] as List).cast<String>().single;

Record vectorCase(String name) => (vectors['cases'] as List)
    .map(record)
    .singleWhere((item) => item['name'] == name);

/// A device that keeps its key and its trust in memory.
class MemoryDevice implements PromptDeviceStore {
  String? trust;
  final _signer = DeviceSigner(
    ecdsaP256Spki(scalar(deviceScalar)),
    ecdsaP256Signer(scalar(deviceScalar)),
  );

  @override
  Future<DeviceSigner> signer() async => _signer;

  @override
  Future<String?> readTrust() async => trust;

  @override
  Future<bool> saveTrust(String? expected, String value) async {
    if (trust != expected) return false;
    trust = value;
    return true;
  }
}

final stationProver = ecdsaP256Prover(scalar(stationScalar));
final deviceId = AcpIdentityId.of(ecdsaP256Spki(scalar(deviceScalar)));

/// A request the Station asks, with the receiver that will open the answer.
Future<
  ({Record wire, AcpSecretReceiver receiver, AcpSecretRequestParams params})
>
asked(String schema, {String id = 'ask-1'}) async {
  final context = AcpSecretContext(
    sessionId: 's1',
    requestId: id,
    message: 'The deploy needs a login',
    schema: schema,
  );
  final receiver = await AcpSecretReceiver.create(
    AcpSecretMethod.request,
    context,
    stationProver,
    deviceId,
    now.toInt(),
  );
  final params = AcpSecretRequestParams(
    context: context,
    recipient: receiver.recipient,
  );
  return (
    wire: record(jsonDecode(jsonEncode(params.toJson()))),
    receiver: receiver,
    params: params,
  );
}

/// The Station verifies what the device sends: it knows the device and is the Station itself.
AcpSecretVerifier stationChecks() =>
    AcpSecretVerifier(own: stationProver.id, known: [deviceId]);

/// A gateway that serves the vectors' chains and keeps what it is sent.
class FakeGateway {
  FakeGateway({String station = 'station certified by the root'})
    : stationChain = record(vectorCase(station)['chain']),
      revocations = [
        for (final wire in vectorCase(station)['revocations'] as List)
          record(wire),
      ];

  final Record stationChain;
  final List<Record> revocations;
  final Record deviceChain = record(
    vectorCase('device certified by the gateway')['chain'],
  );
  final calls = <String>[];
  final bodies = <String, String>{};
  final prompts = <Record>[];
  int generation = 0;
  String? holder;
  bool wanted = false;

  void post(String id, Record message, {String kind = 'request', int? at}) =>
      prompts.add({
        'request_id': id,
        'kind': kind,
        'station': 'alpha',
        'certificate': stationChain,
        'generation': at ?? generation,
        'message': message,
        'posted': now,
        'until': now + 300,
      });

  Record view() => {
    'run_id': 'r1',
    'operation': 'op',
    'generation': generation,
    if (holder != null)
      'claim': {
        'generation': generation,
        'person': holder == 'device' ? 'alice' : holder,
        'device': holder == 'device'
            ? deviceId.toString()
            : 'sha256:${'0' * 64}',
        'since': now,
        'seen': now,
        'not_after': now + 1000,
        'capability': {'request': true, 'show': true},
        'yours': holder == 'device',
      },
    if (wanted && holder == null) 'wanted': {'at': now, 'message': {}},
    'pending': prompts.length,
    'prompts': holder == 'device' ? prompts : [],
  };

  Future<Object?> exchange(String method, String path, {String? body}) async {
    calls.add('$method $path');
    if (body != null) bodies['$method $path'] = body;
    switch ((method, path)) {
      case ('GET', '/v1/user/secret-prompts/trust'):
        return {'gateway': deviceChain['issuer'], 'revocations': revocations};
      case ('GET', '/v1/user/secret-prompts/device'):
        return {
          'nonce': vectors['device_proof'] == null
              ? 'n'
              : record(vectors['device_proof'])['nonce'],
        };
      case ('POST', '/v1/user/secret-prompts/device'):
        return deviceChain;
      case ('GET', '/v1/user/runs/r1/secret-prompts'):
        return view();
      case ('POST', '/v1/user/runs/r1/secret-prompts/claim'):
        generation += 1;
        holder = 'device';
        for (final prompt in prompts) {
          prompt['generation'] = generation;
        }
        return view();
      case ('POST', '/v1/user/runs/r1/secret-prompts/release'):
        holder = null;
        return view();
    }
    if (method == 'POST' && path.endsWith('/answer')) {
      final id = path.split('/').reversed.elementAt(1);
      prompts.removeWhere((prompt) => prompt['request_id'] == id);
      return null;
    }
    throw PromptHttpRefused(
      404,
      'no such route in the stand-in: $method $path',
    );
  }

  List<String> answers() => [
    for (final call in calls)
      if (call.endsWith('/answer')) call,
  ];
}

PromptService serviceOver(
  FakeGateway gateway,
  MemoryDevice device, {
  List<String> roots = const [],
  double? at,
}) => PromptService(
  exchange: gateway.exchange,
  store: PromptTrustStore(device, roots),
  person: () => 'alice',
  clock: () => at ?? now,
);
