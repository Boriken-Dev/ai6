// The desktop's exchange with the gateway, over real connections to 127.0.0.1, with a stand-in for
// Windows' tickets and for the certificate that plain HTTP does not have.
@TestOn('vm')
library;

import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:outer_office/sso/binding.dart';
import 'package:outer_office/sso/negotiator.dart';
import 'package:outer_office/sso/negotiator_io.dart' hide platformNegotiator;
import 'package:outer_office/sso/sspi.dart';

/// `SEQUENCE { SEQUENCE {}, SEQUENCE { OID ecdsa-with-SHA256 } }`: as much of a certificate as a
/// binding reads.
final _certificate = Uint8List.fromList([
  ...[0x30, 0x0e, 0x30, 0x00, 0x30, 0x0a, 0x06, 0x08],
  ...[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02],
]);

class _Login implements TicketLogin {
  _Login(this.tickets, {this.proven = true});

  final List<String?> tickets;
  final bool proven;
  final given = <String?>[];
  String? proof;
  var closed = 0;

  @override
  Future<Uint8List?> next(Uint8List? token) async {
    given.add(token == null ? null : utf8.decode(token));
    final ticket = tickets.removeAt(0);
    return ticket == null ? null : utf8.encode(ticket);
  }

  @override
  Future<bool> proves(Uint8List token) async {
    proof = utf8.decode(token);
    return proven;
  }

  @override
  void close() => closed++;
}

String _line(String token) => 'Negotiate ${base64Encode(utf8.encode(token))}';

typedef _Asked = ({
  String path,
  String? authorization,
  String? cookie,
  String body,
});

/// Answers as `POST /v1/auth/negotiate` does: `alice` signs in, `first` takes another round that
/// `second` ends with its cookie, `waits` needs another step, and any other ticket is refused.
class _Gateway {
  final asked = <_Asked>[];
  bool proves = true;
  late final HttpServer _server;

  Uri get origin => Uri.parse('http://127.0.0.1:${_server.port}');

  Future<void> start() async {
    _server = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
    addTearDown(() => _server.close(force: true));
    _server.listen(_answer);
  }

  Future<void> _answer(HttpRequest request) async {
    final headers = request.headers;
    final ticket = headers.value('authorization');
    final cookie = headers.value('cookie');
    asked.add((
      path: request.uri.path,
      authorization: ticket,
      cookie: cookie,
      body: await utf8.decodeStream(request),
    ));
    final response = request.response..statusCode = 401;
    void says(String line) => response.headers.set('www-authenticate', line);
    if (request.uri.path != '/v1/auth/negotiate') {
      response.statusCode = 204;
    } else if (ticket == null) {
      says('Negotiate');
    } else if (ticket == _line('alice') ||
        (ticket == _line('second') && (cookie ?? '').contains('round=one'))) {
      response.statusCode = 201;
      if (proves) says(_line('mutual'));
      response.write(jsonEncode({'token': 'a-token'}));
    } else if (ticket == _line('first')) {
      says(_line('more'));
      response.headers.add('set-cookie', 'round=one; Secure; HttpOnly');
    } else if (ticket == _line('waits')) {
      response.statusCode = 202;
      says(_line('mutual'));
      response.write('{}');
    } else {
      response.headers.set('retry-after', '7');
      response.write('{"reason":"failed"}');
    }
    await response.close();
  }
}

void main() {
  late _Gateway gateway;
  late List<(String, String)> opened;

  setUp(() async {
    gateway = _Gateway();
    await gateway.start();
    opened = [];
  });

  WindowsNegotiator negotiator(_Login login, {String? spn}) =>
      WindowsNegotiator(
        spn: spn,
        open: (service, binding) {
          opened.add((service, latin1.decode(binding)));
          return login;
        },
        certificate: (_) => _certificate,
      );

  Future<http.Response> signIn(_Login login, {String? spn, String? pending}) =>
      negotiator(
        login,
        spn: spn,
      ).signIn(http.Client(), gateway.origin, pending: pending);

  test('a ticket for the host, bound to its certificate, signs in', () async {
    final login = _Login(['alice']);
    final response = await signIn(login);
    expect(response.statusCode, 201);
    expect(jsonDecode(response.body), {'token': 'a-token'});
    expect(gateway.asked.map((one) => one.authorization), [
      null,
      _line('alice'),
    ], reason: 'asked first, and one ticket sent');
    expect(opened, [
      ('HTTP/127.0.0.1', latin1.decode(await tlsServerEndPoint(_certificate))),
    ]);
    expect(login.proof, 'mutual');
    expect(login.closed, 1);
  });

  test('the service named in the settings is the one asked for', () async {
    await signIn(_Login(['alice']), spn: 'HTTP/front.example');
    expect(opened.single.$1, 'HTTP/front.example');
  });

  test('another round brings the server\'s token to Windows and its cookie '
      'back, and a waiting sign-in is named', () async {
    final login = _Login(['first', 'second']);
    final response = await signIn(login, pending: 'waiting-1');
    expect(response.statusCode, 201);
    expect(login.given, [null, 'more']);
    expect(gateway.asked[1].cookie, isNull);
    expect(gateway.asked[2].cookie, 'round=one');
    expect(jsonDecode(gateway.asked[2].body), {'pending': 'waiting-1'});
  });

  test('a refused ticket is not sent again', () async {
    final login = _Login(['nobody', 'alice']);
    final response = await signIn(login);
    expect(response.statusCode, 401);
    expect(response.headers['retry-after'], '7');
    expect(gateway.asked, hasLength(2));
    expect(login.closed, 1);
  });

  test('NTLM is never sent', () async {
    final login = _Login(['`spnego`NTLMSSP\u0000\u0001']);
    await expectLater(signIn(login), throwsA(NegotiateFailure.noTicket));
    expect(gateway.asked.single.authorization, isNull);
    expect(login.closed, 1);
  });

  for (final (what, login, proves) in [
    ('that fails to prove itself', _Login(['alice'], proven: false), true),
    ('that gives no proof', _Login(['alice']), false),
  ]) {
    test('the token of a server $what is revoked and not used', () async {
      gateway.proves = proves;
      await expectLater(signIn(login), throwsA(NegotiateFailure.unproven));
      expect(gateway.asked.last.path, '/v1/auth/logout');
      expect(gateway.asked.last.authorization, 'Bearer a-token');
      expect(login.closed, 1);
    });
  }

  test('another step after the ticket needs the server\'s proof too', () async {
    expect((await signIn(_Login(['waits']))).statusCode, 202);
    await expectLater(
      signIn(_Login(['waits'], proven: false)),
      throwsA(NegotiateFailure.unproven),
    );
  });

  test('only a name over https has a ticket, or an address with a service', () {
    final plain = WindowsNegotiator();
    expect(plain.usable(Uri.parse('https://ai6.example')), isTrue);
    expect(plain.usable(Uri.parse('http://ai6.example')), isFalse);
    expect(plain.usable(Uri.parse('https://10.0.0.1')), isFalse);
    final named = WindowsNegotiator(spn: 'HTTP/ai6.example');
    expect(named.usable(Uri.parse('https://10.0.0.1')), isTrue);
    expect(named.usable(Uri.parse('http://10.0.0.1')), isFalse);
  });

  test('a desktop elsewhere than Windows sends no ticket', () {
    expect(
      platformNegotiator().usable(Uri.parse('https://ai6.example')),
      Platform.isWindows,
    );
  });
}
