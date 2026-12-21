// The chain checks against the vectors file the Rust checks write
// (`crates/ai6/tests/fixtures/secret_prompt_chain.json`): every case verifies or is refused as
// the Rust test says, and every certificate message is the same bytes.
import 'dart:io';

import 'package:coqui_acp/secret.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:outer_office/secret_prompts/chain.dart';

String hex(List<int> bytes) =>
    bytes.map((b) => b.toRadixString(16).padLeft(2, '0')).join();

void main() {
  final vectors = record(
    readWire(
      File('../../crates/ai6/tests/fixtures/secret_prompt_chain.json')
          .readAsStringSync(),
    ),
  );
  final roots = (vectors['roots'] as List).cast<String>();
  final cases = (vectors['cases'] as List).map(record).toList();

  PromptTrust pinned() {
    final trust = PromptTrust();
    for (final root in roots) {
      trust.entries[root] = TrustEntry(
        root,
        TrustReach.whatItSigns,
        DateTime.utc(2026),
        'Deployment',
      );
    }
    return trust;
  }

  test('the file has the cases the Rust test writes', () {
    expect(vectors['format'], 'ai6-secret-prompt-chain-v1');
    expect(cases.length, 14);
  });

  for (final item in cases) {
    test(item['name'] as String, () async {
      final trust = pinned();
      await trust.learnRevocations([
        for (final wire in item['revocations'] as List)
          Revocation.fromWire(record(wire)),
      ]);
      final chain = record(item['chain']);
      final now = (item['now'] as num).toDouble();
      final messages = (item['messages'] as List).cast<String>();
      if (item['kind'] == 'station') {
        expect(
          hex(Certificate.fromWire(record(chain['certificate'])).message()),
          messages[0],
        );
        if (chain['issuer'] != null) {
          expect(
            hex(Certificate.fromWire(record(chain['issuer'])).message()),
            messages[1],
          );
        }
      } else {
        expect(
          hex(
            DeviceCertificate.fromWire(record(chain['certificate'])).message(),
          ),
          messages[0],
        );
        expect(
          hex(Certificate.fromWire(record(chain['issuer'])).message()),
          messages[1],
        );
      }
      final expected = record(item['expect']);
      final check = item['kind'] == 'station'
          ? trust.station(chain, now)
          : trust.device(chain, now);
      if (expected['result'] == 'accepted') {
        final checked = await check;
        expect(b64url(checked.spki), expected['key']);
        expect(checked.id.toString(), expected['identity']);
        expect(
          checked.id,
          AcpIdentityId.of(unb64url(expected['key'] as String)),
        );
        expect(checked.number, serial(expected['serial']));
      } else {
        await expectLater(check, throwsA(isA<ChainRefused>()));
      }
    });
  }

  test('the device proof message is the vectors\' bytes', () {
    final proof = record(vectors['device_proof']);
    expect(
      hex(
        deviceProofMessage(
          proof['nonce'] as String,
          proof['person'] as String,
          proof['gateway'] as String,
          unb64url(proof['device'] as String),
        ),
      ),
      proof['message'],
    );
  });
}
