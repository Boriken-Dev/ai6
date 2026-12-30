/// What is in no address: a space of any kind, a control, a backslash.
final oddAddress = RegExp(r'[\s\\\p{Cc}]', unicode: true);
