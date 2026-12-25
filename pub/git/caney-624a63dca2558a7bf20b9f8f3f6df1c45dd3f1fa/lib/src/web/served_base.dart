/// The folder a document's base address names: the address without its query and fragment, ending in `/`.
Uri servedBaseOf(Uri base) {
  final path = base.path.substring(0, base.path.lastIndexOf('/') + 1);
  return Uri(
    scheme: base.scheme,
    userInfo: base.userInfo,
    host: base.hasAuthority ? base.host : null,
    port: base.hasPort ? base.port : null,
    path: path.isEmpty ? '/' : path,
  );
}
