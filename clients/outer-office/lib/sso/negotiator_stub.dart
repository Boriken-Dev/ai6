import 'negotiator.dart';

Negotiator platformNegotiator(String? spn) => const NoNegotiator();

SignOutMark platformSignOutMark() => MemoryMark();
