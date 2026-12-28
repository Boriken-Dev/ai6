// What a ticket is bound to, for certificates `openssl req -x509` made (their keys were never kept),
// against the hashes `openssl dgst` gives of them.
import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:outer_office/sso/binding.dart';

const _cases = {
  'ECDSA with SHA-256': (
    'MIIBgTCCASegAwIBAgIUV0eve2aVVoylb2bh62LfFHhXQGowCgYIKoZIzj0EAwIwFjEUMBIG'
        'A1UEAwwLYWk2LmV4YW1wbGUwHhcNMjYxMjI4MTAwMzE1WhcNMzYxMjI1MTAwMzE1WjAWMRQw'
        'EgYDVQQDDAthaTYuZXhhbXBsZTBZMBMGByqGSM49AgEGCCqGSM49AwEHA0IABK45luIYqKKC'
        'eJ0pX5v0EfSYyI/TwIGc3VE3KEVqB1fxaY1M6XySIgnAOc44t2thwTtCaRpJcUXRqRnx1jfg'
        'Mr+jUzBRMB0GA1UdDgQWBBT5bgbt8FlV8c7quthjIcto+DBtfzAfBgNVHSMEGDAWgBT5bgbt'
        '8FlV8c7quthjIcto+DBtfzAPBgNVHRMBAf8EBTADAQH/MAoGCCqGSM49BAMCA0gAMEUCIQDa'
        'ErhTLP5ZTFV7fumrTak00iuyGn/8H4L1BkEPDDGLaAIgYNJit0uhIOJSOAHf6dOBzW3r3vmT'
        '41YWp95Utco4z9A=',
    '11d00aac42bfef7d47ca4d46f679acdc5d49817f0ea4c1a9f50c37792726da0e',
  ),
  'ECDSA with SHA-384': (
    'MIIBvzCCAUSgAwIBAgIUJxUR8cKyfWtb9+QA/mDyATaP5XEwCgYIKoZIzj0EAwMwFjEUMBIG'
        'A1UEAwwLYWk2LmV4YW1wbGUwHhcNMjYxMjI4MTAwMzIyWhcNMzYxMjI1MTAwMzIyWjAWMRQw'
        'EgYDVQQDDAthaTYuZXhhbXBsZTB2MBAGByqGSM49AgEGBSuBBAAiA2IABJqzUyN/d64P/sDh'
        '6159QRSNtRANb0KwivkWt/NLj2TeqQEgOebuFvvAWAp2gMbBfCNtjbodib56MMsIRG9cT1Rr'
        'sTf22faSdFllEH51e60Fv4gQKjhEBWQlD2AFTyR7c6NTMFEwHQYDVR0OBBYEFFs2zLeMxaWT'
        'u5jj5L6Mb9VdwNU8MB8GA1UdIwQYMBaAFFs2zLeMxaWTu5jj5L6Mb9VdwNU8MA8GA1UdEwEB'
        '/wQFMAMBAf8wCgYIKoZIzj0EAwMDaQAwZgIxAJESJHIja6VY0hIZlHjtLGfEEqkxPfsHjRoW'
        'WjwKdJZ0MVmWkUmDGPV0N9a1ZOhLkgIxAM5MLCCG29Urlk5Oz0sAeW7fvWJmsVWlMadEOgNd'
        '9/PD/n2a5rnytA/t4z2NRQqQTg==',
    'c97a1a02a6b7155cd730432d86bda745aa4893baff820f106e9a4fdeb87bc701a379dd0f'
        '3e89722677282c5da756573b',
  ),
  'RSASSA-PSS with SHA-384': (
    'MIIDdTCCAimgAwIBAgIUAiiw0A5o0Zo2CwC0jcUBLEY0Sy0wQQYJKoZIhvcNAQEKMDSgDzAN'
        'BglghkgBZQMEAgIFAKEcMBoGCSqGSIb3DQEBCDANBglghkgBZQMEAgIFAKIDAgEwMBYxFDAS'
        'BgNVBAMMC2FpNi5leGFtcGxlMB4XDTI2MTIyODEwMDMzMloXDTM2MTIyNTEwMDMzMlowFjEU'
        'MBIGA1UEAwwLYWk2LmV4YW1wbGUwggEiMA0GCSqGSIb3DQEBAQUAA4IBDwAwggEKAoIBAQCe'
        'bV875XXLSs/REtmgctlJtzng0vLS0oBpC9cMub+DxHo5k04nlp8O7RRxtGcrsN7WQUSDKq2q'
        'BVO9dNcdZL/nwCaaWDjruS/NyCBo911KSSgiXOONl2E+/wyNZ+aYdncZw/gikxsOgbL5OUj5'
        'gpFLv07BKeMV0+C7lXUsA+oqv+gs7UBRucXm40E/iAtbOTAHSAfEyk784jsAfVKm6aAb5SmB'
        'E7nwgptGNnVAnW/+/TeJ1xIVNXinyg3rFwXTPP+SMC0MvwrxXknFaNXGdVCNIjUKW9azQo9u'
        'IjTLsE3K0FqemGkEs3/BHoTlGP9d2poB9rU2lgyN+O/Q0Rn03bPZAgMBAAGjUzBRMB0GA1Ud'
        'DgQWBBSbvpYNzo+0RCdxbHazrxoY6EYDIzAfBgNVHSMEGDAWgBSbvpYNzo+0RCdxbHazrxoY'
        '6EYDIzAPBgNVHRMBAf8EBTADAQH/MEEGCSqGSIb3DQEBCjA0oA8wDQYJYIZIAWUDBAICBQCh'
        'HDAaBgkqhkiG9w0BAQgwDQYJYIZIAWUDBAICBQCiAwIBMAOCAQEAARrAZ41ErzWrKyrZPte0'
        'vkOvMJvwf1U6DA+EFfsrqOP2krEEQSRTz3LdsS9uscCZIAafbRxkmAXuL3zKNSqnN3sgYnAV'
        'F0D1Qrt5Z0u91QjSaqds8BuD1TRUWX6nwQKjT4IU8/xsmEFkWW9NZvjl0+5FIyHf+GjBjX01'
        'VJiEjc8fDLr9JTN2dxG1rn+gfC9xu+4XjtcjidsZO6wCyeUkTHfTckBtdmPE8ZgFcn0Wileq'
        'UCCdTkycrYh3XEgJ6MNuQhDX/y2GafncEHS6Ug+AqtBIV1AqS/82VtXSkEJ5py2/hneNkkxQ'
        'pdZpUw5oFf9tkBKF9LuOZC1yFJut439Uog==',
    '0c5c6991822a69485fbecf0933ab490faf3a72cb63bca838e5002fcf52c9729b0797105c'
        'af26d46e023c4bc5ff50305d',
  ),
  'SHA-1, which is hashed with SHA-256': (
    'MIIBgDCCASagAwIBAgIUIry7MwD2jbp+wgy6yg4fKNFlCZkwCQYHKoZIzj0EATAWMRQwEgYD'
        'VQQDDAthaTYuZXhhbXBsZTAeFw0yNjEyMjgxMDAzMjdaFw0zNjEyMjUxMDAzMjdaMBYxFDAS'
        'BgNVBAMMC2FpNi5leGFtcGxlMFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEl7e8BhndGaDm'
        'x45O+wkpBU1x1LBV98o5dD6bnBTueR19uZeKT2VOe10pNUnyhlWQvn17cDDBV8aJKBQLwpU9'
        'wKNTMFEwHQYDVR0OBBYEFDSzgddQpXqbTVv3MwmnXlQkxOJ4MB8GA1UdIwQYMBaAFDSzgddQ'
        'pXqbTVv3MwmnXlQkxOJ4MA8GA1UdEwEB/wQFMAMBAf8wCQYHKoZIzj0EAQNJADBGAiEAvhUJ'
        'c3xJDfwIVtMGC/GY5NJrH2hWmGjPR5K65CXviUACIQDMobJ2m/uGAAIfdT24o65AyTZ/uWl6'
        'XPONZMH/N21Khw==',
    '6dce7cc913ba6474c57a4fc3be21363aa6acca36ec99d2e72548853f5c48e73b',
  ),
};

const _ed25519 =
    'MIIBQDCB86ADAgECAhR+SaDtYu5OTPaVu7gLTIuLyPvP3TAFBgMrZXAwFjEUMBIGA1UEAwwL'
    'YWk2LmV4YW1wbGUwHhcNMjYxMjI4MTAwMzM3WhcNMzYxMjI1MTAwMzM3WjAWMRQwEgYDVQQD'
    'DAthaTYuZXhhbXBsZTAqMAUGAytlcAMhAH8sKJQpoWl9JbeJz/KfFp+Z1JLUlYejSeb8Vhgw'
    '2z5ko1MwUTAdBgNVHQ4EFgQUYQNK7LzzTy+eajhst3p7gpZONYswHwYDVR0jBBgwFoAUYQNK'
    '7LzzTy+eajhst3p7gpZONYswDwYDVR0TAQH/BAUwAwEB/zAFBgMrZXADQQDCoio4o9U/Bkwk'
    'rQIpdHSwgqDd5WpuqRwKxNsea6WgHpzYpkXAbD+BbS78Qv9e0Lx7JJSWv4WEdAGf0N/MegkG';

String _hex(List<int> bytes) =>
    [for (final byte in bytes) byte.toRadixString(16).padLeft(2, '0')].join();

void main() {
  for (final MapEntry(key: name, value: (certificate, digest))
      in _cases.entries) {
    test('a certificate signed by $name', () async {
      final binding = await tlsServerEndPoint(base64Decode(certificate));
      const prefix = 'tls-server-end-point:';
      expect(ascii.decode(binding.sublist(0, prefix.length)), prefix);
      expect(_hex(binding.sublist(prefix.length)), digest);
    });
  }

  test('a signature that names no hash, and what is no certificate, have no '
      'binding', () async {
    final whole = base64Decode(_ed25519);
    for (final bytes in [
      whole,
      whole.sublist(0, whole.length ~/ 2),
      Uint8List(0),
      Uint8List.fromList([0x30, 0x84, 0xff, 0xff, 0xff, 0xff]),
    ]) {
      await expectLater(tlsServerEndPoint(bytes), throwsFormatException);
    }
  });

  test(
    'Windows is told the length and place of the binding, and no address',
    () {
      final bytes = channelBindings(Uint8List.fromList([7, 8, 9]));
      final fields = ByteData.sublistView(bytes);
      expect(
        [
          for (var at = 0; at < 32; at += 4)
            fields.getUint32(at, Endian.little),
        ],
        [0, 0, 0, 0, 0, 0, 3, 32],
      );
      expect(bytes.sublist(32), [7, 8, 9]);
    },
  );
}
