// The signed-in person, what they may do and the settings they may change.
part of '../main.dart';

// ignore_for_file: invalid_use_of_protected_member, invalid_use_of_visible_for_testing_member

class UserSessionSummary {
  const UserSessionSummary({
    required this.personId,
    required this.name,
    required this.displayName,
    required this.groups,
    required this.operations,
    this.expiresAt,
    this.initials,
    this.stations = const [],
    this.roster = const [],
    this.config = const {},
    this.globalActions = const [],
    this.reports = const [],
    this.moneypenny = false,
  });

  final String personId;
  final String name;
  final String? displayName;

  /// The avatar's letters when the directory gave a given name and surname (the gateway
  /// sends them then); otherwise the app derives them from the name.
  final String? initials;
  final List<String> groups;

  /// When the sign-in ends, Unix seconds; null for an API key that does not.
  final double? expiresAt;
  final List<UserOperationAccess> operations;
  final List<UserStationAccess> stations;

  /// The person's actions on the roster every Station reads (`roster.read`, `roster.manage`).
  final List<String> roster;

  /// The person's actions on each configuration family the Roster page edits beyond the
  /// roster (`config.read`, `config.manage`), by route kind; a family with none is absent.
  final Map<String, List<String>> config;

  /// The person's actions on the global access policy and the accounts.
  final List<String> globalActions;

  /// The person's actions on M's own Reports (`station.read` reads them, `station.configure`
  /// assesses them).
  final List<String> reports;

  /// Whether this gateway serves Moneypenny; the app offers her only when it does.
  final bool moneypenny;

  factory UserSessionSummary.fromJson(Map<String, dynamic> json) =>
      UserSessionSummary(
        personId: json['person_id'] as String,
        name: json['name'] as String,
        displayName: json['display_name'] as String?,
        initials: json['initials'] as String?,
        groups: (json['groups'] as List<dynamic>).cast<String>(),
        expiresAt: (json['expires_at'] as num?)?.toDouble(),
        operations: (json['operations'] as List<dynamic>)
            .map(
              (operation) => UserOperationAccess.fromJson(
                operation as Map<String, dynamic>,
              ),
            )
            .toList(growable: false),
        stations: (json['stations'] as List<dynamic>? ?? const [])
            .map(
              (station) =>
                  UserStationAccess.fromJson(station as Map<String, dynamic>),
            )
            .toList(growable: false),
        roster: (json['roster'] as List<dynamic>? ?? const []).cast<String>(),
        config: {
          for (final MapEntry(:key, :value)
              in (json['config'] as Map<String, dynamic>? ?? const {}).entries)
            key: (value as List<dynamic>).cast<String>(),
        },
        reports: (json['reports'] as List<dynamic>? ?? const []).cast<String>(),
        globalActions: (json['global_actions'] as List<dynamic>? ?? const [])
            .cast<String>(),
        moneypenny: json['moneypenny'] as bool? ?? false,
      );
}

class UserOperationAccess {
  const UserOperationAccess({
    required this.operationId,
    required this.actions,
    this.name,
    this.parent,
    this.compartments = const [],
  });

  final String operationId;

  /// What the Operation is called; `null` when it has no name.
  final String? name;
  final List<String> actions;

  /// The nearest Operation above it the person may read; `null` for a root, or when every
  /// ancestor is hidden from the person.
  final String? parent;

  /// The compartments that give the person something here.
  final List<String> compartments;

  factory UserOperationAccess.fromJson(Map<String, dynamic> json) =>
      UserOperationAccess(
        operationId: json['operation_id'] as String,
        actions: (json['actions'] as List<dynamic>).cast<String>(),
        name: json['name'] as String?,
        parent: json['parent'] as String?,
        compartments: (json['compartments'] as List<dynamic>? ?? const [])
            .cast<String>(),
      );
}

class UserStationAccess {
  const UserStationAccess({required this.stationId, required this.actions});

  final String stationId;
  final List<String> actions;

  factory UserStationAccess.fromJson(Map<String, dynamic> json) =>
      UserStationAccess(
        stationId: json['station_id'] as String,
        actions: (json['actions'] as List<dynamic>).cast<String>(),
      );
}

class AgentRoleSummary {
  const AgentRoleSummary({
    required this.id,
    required this.purpose,
    required this.policy,
    this.operationOverride = false,
    this._fields = const {},
  });

  final String id;
  final String purpose;
  final String policy;
  final bool operationOverride;
  final Map<String, Object?> _fields;

  factory AgentRoleSummary.fromJson(Map<String, dynamic> json) =>
      AgentRoleSummary(
        id: json['id'] as String,
        purpose: json['purpose'] as String,
        policy: json['policy'] as String,
        operationOverride: json['operation_override'] as bool? ?? false,
        fields: {...json}..remove('operation_override'),
      );

  Map<String, Object?> toJson() => {
    ..._fields,
    'id': id,
    'purpose': purpose,
    'policy': policy,
  };
}
