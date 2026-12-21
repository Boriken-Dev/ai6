// `[oo.secret_prompts] roots`: the keys a deployment trusts to certify secret-prompt identities.
import 'package:flutter_test/flutter_test.dart';
import 'package:outer_office/settings/oo_config.dart';

final _key = 'ed25519:${'ab' * 32}';

void main() {
  test('the roots a deployment names are read', () {
    final config = OoConfig.fromDocument({
      'oo': {
        'secret_prompts': {
          'roots': [_key],
        },
      },
    });
    expect(config.limits.secretPromptRoots, [_key]);
  });

  test('no roots is the default', () {
    expect(OoConfig.fromDocument({'oo': {}}).limits.secretPromptRoots, isEmpty);
  });

  test('a root that is not an Ed25519 key is refused', () {
    for (final bad in ['ed25519:abcd', 'p256:${'ab' * 32}', 7]) {
      expect(
        () => OoConfig.fromDocument({
          'oo': {
            'secret_prompts': {
              'roots': [bad],
            },
          },
        }),
        throwsFormatException,
        reason: '$bad',
      );
    }
  });
}
