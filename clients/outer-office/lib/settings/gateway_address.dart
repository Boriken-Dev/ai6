import '../held/held_briefs_page.dart' show revealInvisible;
import '../platform/oo_platform.dart';
import 'platform_trust.dart';

/// What a person typed as the gateway's address: its [origin], or the [problem] with it.
({Uri? origin, String? problem}) parseGatewayAddress(String typed) {
  ({Uri? origin, String? problem}) no(String problem) =>
      (origin: null, problem: problem);
  final text = typed.trim();
  if (text.isEmpty) return no('Enter the address of your gateway.');
  // A name, or a name and a port, is taken for https.
  final uri = Uri.tryParse(text.contains('://') ? text : 'https://$text');
  if (uri == null || uri.host.isEmpty || uri.host.contains('%')) {
    return no('That is not an address.');
  }
  if (uri.scheme != 'https' && uri.scheme != 'http') {
    return no('The address starts with https:// or http://.');
  }
  if (uri.userInfo.isNotEmpty) {
    return no('Leave the account out of the address.');
  }
  if ((uri.path.isNotEmpty && uri.path != '/') ||
      uri.hasQuery ||
      uri.hasFragment) {
    return no('Enter the address alone, with nothing after the port.');
  }
  return (origin: Uri.parse(uri.origin), problem: null);
}

/// Asks who issued the certificate [refusedOrigin] shows; a test replaces it.
Future<String?> Function(Uri refusedOrigin) certificateIssuer = refusedIssuer;

/// What a refused certificate is said as, naming its [issuer] (a certificate's `/C=…/CN=…` line)
/// when that could be asked.
String certificateRefusedWords([String? issuer]) {
  final line = issuer ?? '';
  final named = RegExp(r'(?:^|/)CN=([^/]+)').firstMatch(line)?.group(1) ?? line;
  final name = revealInvisible(
    named.length > 120 ? '${named.substring(0, 120)}…' : named,
  );
  return "This device does not trust the gateway's certificate, so nothing was sent. "
      '${name.isEmpty ? '' : 'It was issued by "$name". '}'
      'To trust that authority, ${OoPlatform.current.addingAnAuthority} '
      'The certificate may also be for another address, or have run out.';
}

/// Whether [error] is the refusal of a server's certificate. Told by its words, so that this
/// compiles for the web too.
bool isCertificateRefusal(Object error) =>
    '$error'.contains('CERTIFICATE_VERIFY_FAILED');
