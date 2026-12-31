// Generated from the enums of crates/ai6/src/wire; a test there fails when it differs.
// To write it: cargo run -p ai6 --features cli --example settings_reference
// dart format off

/// What a permission mode does with a request to use a tool.
enum PermissionVerdict {
  allow('allow'),
  refuse('refuse'),
  ask('ask');

  const PermissionVerdict(this.wire);

  /// The gateway's spelling.
  final String wire;

  /// The value the gateway spells [word], or null for none and for one this version
  /// does not know.
  static PermissionVerdict? named(Object? word) {
    for (final value in values) {
      if (value.wire == word) return value;
    }
    return null;
  }
}

/// How an own agent's requests to use a tool are answered.
enum PermissionMode {
  manual('manual', {}, PermissionVerdict.ask),
  plan('plan', {'read', 'search', 'think'}, PermissionVerdict.refuse),
  auto('auto', {'read', 'search', 'think', 'fetch', 'edit'}, PermissionVerdict.ask),
  fullAccess('full_access', {}, PermissionVerdict.allow);

  const PermissionMode(this.wire, this.letsThrough, this.otherwise);

  /// The gateway's spelling.
  final String wire;

  /// The kinds of tool, in ACP's words, let through without asking.
  final Set<String> letsThrough;

  /// What a request for any other kind gets.
  final PermissionVerdict otherwise;

  /// What a request for a tool of [kind] gets.
  PermissionVerdict answers(String? kind) =>
      letsThrough.contains(kind) ? PermissionVerdict.allow : otherwise;

  /// Every mode, the one that asks the most before the agent acts first.
  static const mostAskingFirst = [plan, manual, auto, fullAccess];

  /// The mode the gateway spells [word], or null for none and for one this version does not
  /// know.
  static PermissionMode? named(Object? word) {
    for (final value in values) {
      if (value.wire == word) return value;
    }
    return null;
  }
}

/// Whether an own agent can be reached, as the gateway says it.
enum LinkStatus {
  connected('connected'),
  lost('lost');

  const LinkStatus(this.wire);

  /// The gateway's spelling.
  final String wire;

  /// The value the gateway spells [word], or null for none and for one this version
  /// does not know.
  static LinkStatus? named(Object? word) {
    for (final value in values) {
      if (value.wire == word) return value;
    }
    return null;
  }
}

/// What an item or a Run is for the person: it waits for them, or it is worth their look.
enum Attention {
  needsPerson('needs_person'),
  worthALook('worth_a_look');

  const Attention(this.wire);

  /// The gateway's spelling.
  final String wire;

  /// The value the gateway spells [word]: null for none, [worthALook] for one this
  /// version does not know.
  static Attention? named(Object? word) {
    if (word == null) return null;
    for (final value in values) {
      if (value.wire == word) return value;
    }
    return worthALook;
  }
}

/// What a Confirm of an outside assistant's proposal came to.
enum ConfirmStatus {
  done('done'),
  held('held'),
  failed('failed'),
  changed('changed');

  const ConfirmStatus(this.wire);

  /// The gateway's spelling.
  final String wire;

  /// The value the gateway spells [word], or null for none and for one this version
  /// does not know.
  static ConfirmStatus? named(Object? word) {
    for (final value in values) {
      if (value.wire == word) return value;
    }
    return null;
  }
}
