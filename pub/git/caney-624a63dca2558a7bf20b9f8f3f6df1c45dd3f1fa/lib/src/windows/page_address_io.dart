import 'page_address.dart';

// Off the web the platform gives the first route, and Flutter's own provider keeps it.

/// Whether Flutter's engine keeps the page's address: always, where there is no page.
bool get engineKeepsAddress => true;

/// Never asked where [engineKeepsAddress] is true.
PageAddress? pageAddress() => null;
