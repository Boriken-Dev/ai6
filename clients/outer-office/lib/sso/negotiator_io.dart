import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:http/http.dart' as http;

import 'binding.dart';
import 'negotiator.dart';
import 'sspi.dart';

Negotiator platformNegotiator(String? spn) =>
    Platform.isWindows ? WindowsNegotiator(spn: spn) : const NoNegotiator();

SignOutMark platformSignOutMark() => MemoryMark();

/// Windows': the ticket of the person's logon session, from SSPI, bound to the certificate the
/// gateway's connection shows. It is asked for `HTTP/` and the host as it is written, or [spn].
class WindowsNegotiator extends Negotiator {
  WindowsNegotiator({
    this.spn,
    TicketLogin Function(String service, Uint8List binding)? open,
    Uint8List? Function(HttpClientResponse response)? certificate,
  }) : _open = open ?? SspiLogin.open,
       _certificate = certificate ?? _presented;

  final String? spn;
  final TicketLogin Function(String service, Uint8List binding) _open;
  final Uint8List? Function(HttpClientResponse response) _certificate;

  static Uint8List? _presented(HttpClientResponse response) =>
      response.certificate?.der;

  /// Only a name has a service in the domain, and only TLS has a certificate to bind to.
  @override
  bool usable(Uri api) =>
      api.scheme == 'https' &&
      (spn != null || InternetAddress.tryParse(api.host) == null);

  @override
  bool get mayPrompt => false;

  /// It asks over a connection of its own: [client] does not show the server's certificate.
  @override
  Future<http.Response> signIn(
    http.Client client,
    Uri api, {
    String? pending,
  }) async {
    final body = jsonEncode({'pending': ?pending});
    final connection = HttpClient();
    TicketLogin? login;
    try {
      Future<_Answer> send([
        Uint8List? ticket,
        List<Cookie> cookies = const [],
      ]) => _post(
        connection,
        api.resolve('/v1/auth/negotiate'),
        body: body,
        authorization: ticket == null
            ? null
            : 'Negotiate ${base64Encode(ticket)}',
        cookies: cookies,
      );
      var answer = await send();
      while (answer.response.statusCode == 401 && answer.asks) {
        // A bare challenge after a ticket is no next round.
        if (login != null && answer.token == null) break;
        final certificate = answer.certificate;
        if (certificate == null) throw NegotiateFailure.noTicket;
        login ??= _open(
          spn ?? 'HTTP/${api.host}',
          await tlsServerEndPoint(certificate),
        );
        final ticket = await login.next(answer.token);
        if (ticket == null) break;
        // NTLM, which Windows falls back to by itself, can be passed on to another server.
        if (_isNtlm(ticket)) throw NegotiateFailure.noTicket;
        answer = await send(ticket, answer.cookies);
      }
      final response = answer.response;
      if (response.statusCode == 201 || response.statusCode == 202) {
        final proof = answer.token;
        if (login == null || proof == null || !await login.proves(proof)) {
          if (response.statusCode == 201) {
            await _revoke(connection, api, response);
          }
          throw NegotiateFailure.unproven;
        }
      }
      return response;
    } finally {
      login?.close();
      connection.close();
    }
  }

  static bool _isNtlm(Uint8List ticket) =>
      latin1.decode(ticket).contains('NTLMSSP\u0000');

  /// Ends the token of an answer that is not taken, as far as the server can be told.
  Future<void> _revoke(
    HttpClient connection,
    Uri api,
    http.Response issued,
  ) async {
    try {
      final token = (jsonDecode(issued.body) as Map)['token'] as String;
      await _post(
        connection,
        api.resolve('/v1/auth/logout'),
        authorization: 'Bearer $token',
      );
    } on Object {
      // The server is not trusted anyway; the token ends by itself.
    }
  }

  Future<_Answer> _post(
    HttpClient connection,
    Uri url, {
    String body = '',
    String? authorization,
    List<Cookie> cookies = const [],
  }) async {
    final request = await connection.postUrl(url);
    request.headers.contentType = ContentType.json;
    if (authorization != null) {
      request.headers.set(HttpHeaders.authorizationHeader, authorization);
    }
    request.cookies.addAll([
      for (final cookie in cookies) Cookie(cookie.name, cookie.value),
    ]);
    request.write(body);
    final response = await request.close();
    final bytes = BytesBuilder(copy: false);
    await response.forEach(bytes.add);
    return _Answer(response, _certificate(response), bytes.takeBytes());
  }
}

/// One answer of the gateway, and what its `WWW-Authenticate` says of the exchange.
class _Answer {
  _Answer(HttpClientResponse from, this.certificate, Uint8List body)
    : cookies = from.cookies {
    final headers = <String, String>{};
    from.headers.forEach((name, values) {
      if (name != HttpHeaders.wwwAuthenticateHeader) {
        headers[name] = values.join(', ');
      }
    });
    response = http.Response.bytes(body, from.statusCode, headers: headers);
    for (final line in from.headers[HttpHeaders.wwwAuthenticateHeader] ?? []) {
      final words = (line as String).trim().split(RegExp(r'\s+'));
      if (words.first.toLowerCase() != 'negotiate') continue;
      asks = true;
      try {
        if (words.length > 1) token = base64Decode(words[1]);
      } on FormatException {
        // What cannot be read proves nothing and goes on with nothing.
      }
    }
  }

  final Uint8List? certificate;
  final List<Cookie> cookies;
  late final http.Response response;
  var asks = false;
  Uint8List? token;
}
