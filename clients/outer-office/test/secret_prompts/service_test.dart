// The trust store and the service over the vectors' chains: a root is asked once and kept,
// "only this key" trusts nothing it signs, a chain that fails is refused before anything is
// sealed or sent, and a claim carries the generation the person saw.
import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:outer_office/secret_prompts/chain.dart';
import 'package:outer_office/secret_prompts/service.dart';

import 'prompt_harness.dart';

const schema =
    '{"type":"object","title":"Login","properties":{'
    '"user":{"type":"string","title":"User"},'
    '"password":{"type":"string","title":"Password","writeOnly":true}},'
    '"required":["user","password"]}';

Future<PendingPrompt> prompt(FakeGateway gateway) async {
  final request = await asked(schema);
  gateway.post('p1', request.wire);
  return PendingPrompt.fromWire(gateway.prompts.single);
}

void main() {
  test('a root nobody pinned is asked once and kept', () async {
    final gateway = FakeGateway();
    final device = MemoryDevice();
    final item = await prompt(gateway);
    var asks = 0;
    Future<TrustEntry?> approve(List<TrustChoice> choices) async {
      asks += 1;
      expect(
        choices.first.key,
        startsWith('p256:'),
        reason: 'only this key comes first',
      );
      return TrustEntry(
        root,
        TrustReach.whatItSigns,
        DateTime.utc(2026),
        'alice',
      );
    }

    final first = await serviceOver(
      gateway,
      device,
    ).station(item, approve: approve);
    expect(first.chain.last.key, root);
    expect(asks, 1);
    // A new service over the same device (a restart) asks nothing.
    await serviceOver(
      gateway,
      device,
    ).station(item, approve: (_) async => throw StateError('asked again'));
    expect(asks, 1);
    expect(device.trust, contains(root));
  });

  test(
    'refusing the question refuses the chain, and nothing is kept',
    () async {
      final gateway = FakeGateway();
      final device = MemoryDevice();
      final item = await prompt(gateway);
      await expectLater(
        serviceOver(gateway, device).station(item, approve: (_) async => null),
        throwsA(isA<ChainRefused>()),
      );
      expect(device.trust ?? '', isNot(contains(root)));
    },
  );

  test('"only this key" does not trust what that key signs', () async {
    final gateway = FakeGateway();
    final device = MemoryDevice();
    final item = await prompt(gateway);
    // The person pins the root for itself alone: the Station it signed is still not trusted.
    await expectLater(
      serviceOver(gateway, device).station(
        item,
        approve: (_) async => TrustEntry(
          root,
          TrustReach.onlyThisKey,
          DateTime.utc(2026),
          'alice',
        ),
      ),
      throwsA(isA<TrustRequired>()),
    );
  });

  test(
    '"only this key" on the Station\'s own key trusts that Station',
    () async {
      final gateway = FakeGateway();
      final device = MemoryDevice();
      final item = await prompt(gateway);
      final checked = await serviceOver(gateway, device).station(
        item,
        approve: (choices) async => TrustEntry(
          choices.first.key,
          TrustReach.onlyThisKey,
          DateTime.utc(2026),
          'alice',
        ),
      );
      expect(checked.chain.first.canSign, isFalse);
      await serviceOver(
        gateway,
        device,
      ).station(item, approve: (_) async => throw StateError('asked again'));
    },
  );

  test('a root the deployment names is in from the start', () async {
    final gateway = FakeGateway();
    final item = await prompt(gateway);
    final checked = await serviceOver(
      gateway,
      MemoryDevice(),
      roots: [root],
    ).station(item);
    expect(checked.number, BigInt.from(3));
  });

  test('a chain that fails is refused before anything is sent', () async {
    final gateway = FakeGateway();
    final item = await prompt(gateway);
    gateway.holder = 'device';
    final late = serviceOver(
      gateway,
      MemoryDevice(),
      roots: [root],
      at: now + 86400 + 500,
    );
    await expectLater(late.station(item), throwsA(isA<ChainRefused>()));
    final sealed = {'action': 'decline'};
    await expectLater(
      late.answer('r1', item, sealed),
      throwsA(isA<ChainRefused>()),
    );
    expect(gateway.answers(), isEmpty);
  });

  test('a revocation the gateway serves refuses the chain', () async {
    final gateway = FakeGateway(station: 'station certificate revoked');
    final item = await prompt(gateway);
    await expectLater(
      serviceOver(gateway, MemoryDevice(), roots: [root]).station(item),
      throwsA(
        isA<ChainRefused>().having(
          (e) => e.reason,
          'reason',
          contains('revoked'),
        ),
      ),
    );
    expect(gateway.calls, contains('GET /v1/user/secret-prompts/trust'));
  });

  test(
    'a certificate is refused when the station it names is not the prompt\'s',
    () async {
      final gateway = FakeGateway();
      final item = await prompt(gateway);
      final other = PendingPrompt.fromWire({
        ...gateway.prompts.single,
        'station': 'beta',
      });
      await expectLater(
        serviceOver(gateway, MemoryDevice(), roots: [root]).station(other),
        throwsA(isA<ChainRefused>()),
      );
      expect(item.station, 'alpha');
    },
  );

  test('a claim proves the device to a gateway it checked, and keeps the generation the person saw', () async {
    final gateway = FakeGateway();
    final device = MemoryDevice();
    final service = serviceOver(gateway, device, roots: [root]);
    final view = await service.claim('r1', BigInt.zero, (_) async => null);
    expect(view.claim?.yours, isTrue);
    final claim = jsonDecode(
      gateway.bodies['POST /v1/user/runs/r1/secret-prompts/claim']!,
    ) as Map;
    expect(claim['generation'], 0);
    expect((claim['chain'] as Map)['certificate'], isNotNull);
    final proof = jsonDecode(
      gateway.bodies['POST /v1/user/secret-prompts/device']!,
    ) as Map;
    expect(proof['device'], record(vectors['device_proof'])['device']);
    // The gateway is checked before the nonce is signed.
    final order = gateway.calls;
    expect(
      order.indexOf('GET /v1/user/secret-prompts/trust'),
      lessThan(order.indexOf('POST /v1/user/secret-prompts/device')),
    );
  });

  test(
    'a gateway whose certificate no pinned root signed gets no proof',
    () async {
      final gateway = FakeGateway();
      final device = MemoryDevice();
      await expectLater(
        serviceOver(
          gateway,
          device,
        ).claim('r1', BigInt.zero, (_) async => null),
        throwsA(isA<ChainRefused>()),
      );
      expect(
        gateway.calls,
        isNot(contains('POST /v1/user/secret-prompts/device')),
      );
    },
  );
}
