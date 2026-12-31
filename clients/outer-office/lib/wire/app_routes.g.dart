// Generated from crates/ai6/src/wire/app_routes.rs; a test there fails when it differs.
// To write it: cargo run -p ai6 --features cli --example settings_reference
// dart format off

/// What a route's field holds.
enum RouteKind { identifier, text, states, list, oneOf }

/// One field of a page's route.
class RouteField {
  const RouteField(this.name, this.kind, [this.words = const []]);

  final String name;
  final RouteKind kind;

  /// The words a [RouteKind.oneOf] or [RouteKind.states] field takes.
  final List<String> words;
}

/// The states of a Mission or Run on the board, in the board's order.
const boardStates = ['queued', 'working', 'blocked', 'stalled', 'parked', 'quarantined', 'held', 'verifying', 'done', 'failed', 'abandoned'];

/// The tabs of a Station's hub, in order.
const stationHubTabWords = ['overview', 'theaters', 'charge', 'settings', 'overrides', 'placement', 'pairing', 'host', 'audit'];

/// The Agents page's two lists, then the tabs of an Agent's hub.
const agentHubTabWords = ['agents', 'roles', 'standing', 'routes', 'scorecard', 'loadout', 'missions', 'configuration'];

/// The tabs of a Mission's page, in order.
const missionHubTabWords = ['brief', 'live', 'runs', 'verification', 'review', 'issues', 'timeline'];

/// The tabs of an Operation's hub, in order.
const operationHubTabWords = ['overview', 'missions', 'reports', 'agents', 'charge', 'access', 'memory', 'timeline', 'configuration'];

/// The tabs of a person's page, in order.
const profileTabWords = ['overview', 'permissions', 'keys', 'compartments', 'memory', 'preferences', 'audit'];

/// The sections of the System settings page, in order.
const systemSettingsSections = ['unex', 'registry', 'cache', 'tls', 'cables', 'plugins', 'assistant', 'reviews', 'covers', 'charges', 'roster'];

/// Each page's fields, in link order, by the page's name.
const routeTable = <String, List<RouteField>>{
  'overview': [
  ],
  'operations': [
    RouteField('operation_id', RouteKind.identifier),
    RouteField('tab', RouteKind.oneOf, ['overview', 'missions', 'reports', 'agents', 'charge', 'access', 'memory', 'timeline', 'configuration']),
    RouteField('section', RouteKind.oneOf, ['configuration']),
    RouteField('key', RouteKind.identifier),
  ],
  'missions': [
    RouteField('operation_id', RouteKind.identifier),
    RouteField('state', RouteKind.states, ['queued', 'working', 'blocked', 'stalled', 'parked', 'quarantined', 'held', 'verifying', 'done', 'failed', 'abandoned']),
    RouteField('station_id', RouteKind.identifier),
    RouteField('agent', RouteKind.identifier),
    RouteField('text', RouteKind.text),
    RouteField('sort', RouteKind.oneOf, ['updated', 'created', 'state', 'operation', 'mission']),
    RouteField('order', RouteKind.oneOf, ['asc', 'desc']),
    RouteField('mission_id', RouteKind.identifier),
    RouteField('subtree', RouteKind.oneOf, ['true']),
    RouteField('compartment', RouteKind.identifier),
    RouteField('reviews', RouteKind.oneOf, ['show']),
    RouteField('tab', RouteKind.oneOf, ['brief', 'live', 'runs', 'verification', 'review', 'issues', 'timeline']),
    RouteField('mine', RouteKind.oneOf, ['true']),
    RouteField('via', RouteKind.oneOf, ['moneypenny', 'assistant']),
  ],
  'runs': [
    RouteField('operation_id', RouteKind.identifier),
    RouteField('state', RouteKind.oneOf, ['queued', 'working', 'blocked', 'stalled', 'parked', 'quarantined', 'held', 'verifying', 'done', 'failed', 'abandoned']),
    RouteField('station_id', RouteKind.identifier),
    RouteField('agent', RouteKind.identifier),
    RouteField('sort', RouteKind.oneOf, ['updated', 'created', 'state', 'operation', 'mission', 'run']),
    RouteField('order', RouteKind.oneOf, ['asc', 'desc']),
    RouteField('run_id', RouteKind.identifier),
    RouteField('text', RouteKind.text),
  ],
  'stations': [
    RouteField('station_id', RouteKind.identifier),
    RouteField('tab', RouteKind.oneOf, ['overview', 'theaters', 'charge', 'settings', 'overrides', 'placement', 'pairing', 'host', 'audit']),
    RouteField('theater_id', RouteKind.identifier),
    RouteField('section', RouteKind.oneOf, ['configuration']),
    RouteField('key', RouteKind.identifier),
  ],
  'agents': [
    RouteField('tab', RouteKind.oneOf, ['agents', 'roles', 'standing', 'routes', 'scorecard', 'loadout', 'missions', 'configuration']),
    RouteField('operation_id', RouteKind.identifier),
    RouteField('agent', RouteKind.identifier),
    RouteField('role', RouteKind.identifier),
    RouteField('mission_id', RouteKind.identifier),
    RouteField('handler', RouteKind.list),
    RouteField('text', RouteKind.text),
    RouteField('sort', RouteKind.oneOf, ['agent', 'handler', 'model', 'done']),
    RouteField('order', RouteKind.oneOf, ['asc', 'desc']),
    RouteField('section', RouteKind.oneOf, ['configuration', 'role_configuration']),
    RouteField('key', RouteKind.identifier),
  ],
  'green_ink': [
    RouteField('tab', RouteKind.oneOf, ['inbox', 'expired', 'classes']),
    RouteField('operation_id', RouteKind.identifier),
    RouteField('request_id', RouteKind.identifier),
    RouteField('agent', RouteKind.identifier),
    RouteField('mission_id', RouteKind.identifier),
  ],
  'briefings': [
    RouteField('tab', RouteKind.oneOf, ['proposals', 'held']),
    RouteField('operation_id', RouteKind.identifier),
    RouteField('item_id', RouteKind.identifier),
  ],
  'reports': [
    RouteField('report_id', RouteKind.identifier),
    RouteField('operation', RouteKind.list),
    RouteField('state', RouteKind.list),
    RouteField('origin', RouteKind.list),
    RouteField('classification', RouteKind.list),
    RouteField('report_kind', RouteKind.list),
    RouteField('topic', RouteKind.list),
    RouteField('priority', RouteKind.list),
    RouteField('text', RouteKind.text),
    RouteField('sort', RouteKind.oneOf, ['priority', 'operation', 'state', 'title', 'source', 'updated']),
    RouteField('order', RouteKind.oneOf, ['asc', 'desc']),
  ],
  'roster': [
    RouteField('kind', RouteKind.oneOf, ['operation', 'agent', 'role', 'cover', 'review', 'assistant', 'roster', 'charge', 'theater', 'loadout', 'sandbox', 'mcp', 'overlay', 'secret', 'secret_provider', 'pool', 'plugin', 'tls', 'cables', 'station', 'unex', 'registry', 'cache']),
    RouteField('key', RouteKind.identifier),
    RouteField('station_id', RouteKind.identifier),
  ],
  'pools': [
    RouteField('operation_id', RouteKind.identifier),
    RouteField('tab', RouteKind.oneOf, ['logins', 'pools', 'usage']),
    RouteField('pool', RouteKind.identifier),
    RouteField('mission_id', RouteKind.identifier),
    RouteField('handler', RouteKind.list),
    RouteField('text', RouteKind.text),
    RouteField('sort', RouteKind.oneOf, ['pool', 'handler', 'kind', 'login', 'service', 'state', 'left', 'checked', 'logins']),
    RouteField('order', RouteKind.oneOf, ['asc', 'desc']),
    RouteField('section', RouteKind.oneOf, ['configuration']),
    RouteField('key', RouteKind.identifier),
    RouteField('station_id', RouteKind.identifier),
  ],
  'timeline': [
    RouteField('operation_id', RouteKind.identifier),
    RouteField('mission_id', RouteKind.identifier),
    RouteField('event', RouteKind.list),
    RouteField('text', RouteKind.text),
    RouteField('sort', RouteKind.oneOf, ['when', 'operation', 'event', 'action']),
    RouteField('order', RouteKind.oneOf, ['asc', 'desc']),
  ],
  'audit': [
    RouteField('operation_id', RouteKind.identifier),
    RouteField('station_id', RouteKind.identifier),
    RouteField('actor', RouteKind.list),
    RouteField('action', RouteKind.list),
    RouteField('text', RouteKind.text),
    RouteField('sort', RouteKind.oneOf, ['when', 'actor', 'action', 'scope']),
    RouteField('order', RouteKind.oneOf, ['asc', 'desc']),
  ],
  'access': [
    RouteField('tab', RouteKind.oneOf, ['roles', 'rules', 'accounts', 'check']),
    RouteField('operation_id', RouteKind.identifier),
    RouteField('subject', RouteKind.list),
    RouteField('text', RouteKind.text),
    RouteField('sort', RouteKind.oneOf, ['priority', 'subject', 'scope', 'role', 'name', 'groups', 'status']),
    RouteField('order', RouteKind.oneOf, ['asc', 'desc']),
  ],
  'compartments': [
    RouteField('compartment_id', RouteKind.identifier),
  ],
  'pages': [
    RouteField('page_id', RouteKind.identifier),
  ],
  'charges': [
    RouteField('charge', RouteKind.oneOf, ['m']),
    RouteField('operation_id', RouteKind.identifier),
    RouteField('station_id', RouteKind.identifier),
    RouteField('tab', RouteKind.oneOf, ['live', 'decisions', 'logbook']),
  ],
  'sleepers': [
    RouteField('operation_id', RouteKind.identifier),
    RouteField('sleeper', RouteKind.identifier),
  ],
  'loadouts': [
    RouteField('section', RouteKind.oneOf, ['configuration']),
    RouteField('key', RouteKind.identifier),
    RouteField('station_id', RouteKind.identifier),
  ],
  'overlays': [
    RouteField('section', RouteKind.oneOf, ['configuration']),
    RouteField('key', RouteKind.identifier),
    RouteField('station_id', RouteKind.identifier),
  ],
  'mcp_servers': [
    RouteField('section', RouteKind.oneOf, ['configuration']),
    RouteField('key', RouteKind.identifier),
    RouteField('station_id', RouteKind.identifier),
  ],
  'sandboxes': [
    RouteField('key', RouteKind.identifier),
    RouteField('station_id', RouteKind.identifier),
  ],
  'secrets': [
    RouteField('section', RouteKind.oneOf, ['secrets', 'secret_providers']),
    RouteField('key', RouteKind.identifier),
    RouteField('station_id', RouteKind.identifier),
  ],
  'theaters': [
    RouteField('section', RouteKind.oneOf, ['configuration']),
    RouteField('key', RouteKind.identifier),
    RouteField('station_id', RouteKind.identifier),
  ],
  'system_settings': [
    RouteField('section', RouteKind.oneOf, ['unex', 'registry', 'cache', 'tls', 'cables', 'plugins', 'assistant', 'reviews', 'covers', 'charges', 'roster']),
    RouteField('key', RouteKind.identifier),
    RouteField('station_id', RouteKind.identifier),
  ],
  'new_mission': [
    RouteField('operation_id', RouteKind.identifier),
  ],
  'profile': [
    RouteField('tab', RouteKind.oneOf, ['overview', 'permissions', 'keys', 'compartments', 'memory', 'preferences', 'audit']),
    RouteField('person_id', RouteKind.identifier),
  ],
  'own-agent': [
  ],
  'tasks': [
    RouteField('text', RouteKind.text),
    RouteField('sort', RouteKind.oneOf, ['updated', 'created', 'state', 'operation', 'mission']),
    RouteField('order', RouteKind.oneOf, ['asc', 'desc']),
  ],
};
