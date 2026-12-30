// A browser keeps its own trust, and says nothing of a certificate it refused.
Future<void> trustPlatformCertificates({
  void Function(List<int> pem)? add,
}) async {}

Future<String?> refusedIssuer(Uri origin) async => null;
