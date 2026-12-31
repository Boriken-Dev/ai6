/// What the preview build (`OO_DEMO`) shows of the roster: one record of each kind a form opens,
/// a secret provider holding a secret, one kind with no record and one record with a very long
/// name, so the review of a change and the record as configuration can be looked at. Nothing is
/// saved: the preview refuses every change.
library;

import 'reported_providers.dart';
import 'roster_page.dart';

/// The secret the preview's Bitwarden provider holds; the gateway shows it as redacted.
const demoSecretProvider = 'bitwarden-main';

/// A role whose name is as long as a name can be, for how a long key sits in a list and a form.
const demoLongName =
    'case-officer-for-the-eastern-seaboard-liaison-and-archive-desk-on-extended-hours';

/// The kind with no record in the preview, to look at an empty list.
const demoEmptyKind = 'covers';

/// The records of [kind] the preview shows.
List<RosterRecord> demoRecords(String kind) => switch (kind) {
  'operations' => const [
    RosterRecord(
      key: 'operation-alpha',
      definition: {
        'roster': ['007'],
      },
    ),
  ],
  'agents' => const [
    RosterRecord(
      key: '007',
      definition: {
        'handler': 'claude',
        'model': 'opus',
        'roles': ['case-officer'],
        'priority': 5,
      },
    ),
    RosterRecord(
      key: 'moneypenny',
      definition: {
        'clearance': 'field',
        'balance': 'priority',
        'route': [
          {'handler': 'acp', 'model': 'grok-4.7', 'pool': 'grok-free'},
          {'handler': 'claude', 'model': 'gemini-free', 'effort': 'low'},
        ],
      },
    ),
  ],
  'roles' => const [
    RosterRecord(
      key: 'case-officer',
      definition: {
        'purpose': 'Runs a case from the brief to the review.',
        'require_approval_before_done': true,
        'loadouts': ['review-tools'],
      },
    ),
    RosterRecord(
      key: demoLongName,
      definition: {
        'purpose':
            'Keeps the liaison and archive desk of the eastern seaboard, whose '
            'name is as long as a name goes.',
      },
    ),
  ],
  'assistant' => const [
    RosterRecord(
      key: 'settings',
      definition: {
        'network': 'limited',
        'allowed_hosts': ['docs.example.invalid'],
      },
    ),
  ],
  'roster' => const [
    RosterRecord(key: 'settings', definition: {'max_operation_depth': 4}),
  ],
  'reviews' => const [
    RosterRecord(
      key: 'standard',
      definition: {
        'panel': [
          {'agent': '007', 'weight': 1},
        ],
        'rounds': 2,
      },
    ),
  ],
  'charges' => const [
    RosterRecord(
      key: 'm',
      definition: {
        'agent': 'moneypenny',
        'orders': 'Keep the board tidy and say what is blocked.',
      },
    ),
  ],
  'theaters' => const [
    RosterRecord(
      key: 'build-box',
      definition: {
        'access': {
          'ssh': {'host': 'build.example.invalid', 'user': 'ai6'},
        },
        'agents': 'auto',
      },
    ),
  ],
  'loadouts' => const [
    RosterRecord(
      key: 'review-tools',
      definition: {
        'sandbox': 'tight',
        'mcp': ['docs', 'filesystem'],
        'overlays': ['engineering'],
        'secrets': ['litellm', 'registry-token'],
        'env': {'LANG': 'en'},
      },
    ),
  ],
  'sandboxes' => const [
    RosterRecord(
      key: 'tight',
      definition: {
        'backend': 'bubblewrap',
        'read_write': [r'$WORKTREE'],
        'network': <String>[],
      },
    ),
  ],
  'mcps' => const [
    RosterRecord(
      key: 'filesystem',
      definition: {
        'command': ['mcp-server-filesystem', r'$WORKTREE'],
        'deny': ['delete_file'],
      },
    ),
  ],
  'overlays' => const [
    RosterRecord(
      key: 'engineering',
      definition: {
        'source': 'git+https://example.invalid/engineering@main',
        'pin': 'sha256:0123abcd',
      },
    ),
  ],
  'secrets' => const [
    RosterRecord(
      key: 'registry-token',
      definition: {
        'provider': demoSecretProvider,
        'key': 'registry/token',
        'targets': ['env'],
      },
    ),
  ],
  'secret_providers' => const [
    RosterRecord(
      key: demoSecretProvider,
      definition: {
        'provider': 'bitwarden',
        'server': 'https://vault.example.invalid',
        'client_id': 'user.demo',
        'client_secret': '<redacted>',
      },
    ),
  ],
  'pools' => const [
    RosterRecord(
      key: 'claude-team',
      definition: {
        'handler': 'claude',
        'operations': ['operation-alpha'],
        'strategy': 'headroom',
      },
    ),
  ],
  'station' => const [
    RosterRecord(
      key: 'settings',
      definition: {'max_concurrent_missions': 4, 'stall_timeout': 600},
    ),
  ],
  'unex' => const [
    RosterRecord(key: 'settings', definition: {'authenticators': []}),
  ],
  'registry' => const [
    RosterRecord(key: 'settings', definition: {'limits': {}}),
  ],
  'cache' => const [
    RosterRecord(key: 'settings', definition: {'charge_long_from': 3600}),
  ],
  'tls' => const [
    RosterRecord(
      key: 'settings',
      definition: {'check_validity': true, 'require_ems': true},
    ),
  ],
  'cables' => const [
    RosterRecord(
      key: 'settings',
      definition: {'max_fanout': 8, 'sender_rate': 5},
    ),
  ],
  'plugins' => const [
    RosterRecord(key: 'ai6_claude.dll', definition: {'pin': 'sha256:0123abcd'}),
  ],
  _ => const [],
};

/// What the preview's Stations report: the secret providers (Bitwarden takes a server and holds
/// a client secret), the handlers and terminals a form offers, and an account provider.
ProvidersReport demoProviders() => ProvidersReport.fromJson({
  'hosts': ['station-a'],
  'providers': [
    {
      'id': 'bitwarden',
      'name': 'Bitwarden',
      'kinds': ['guacara_secrets'],
      'hosts': ['station-a'],
      'schema': {
        'type': 'object',
        'properties': {
          'server': {
            'type': 'string',
            'title': 'Server',
            'description': 'The address of the vault, `https://vault.bitwarden.com` unless it is your own.',
          },
          'client_id': {'type': 'string', 'title': 'Client ID'},
          'client_secret': {
            'type': 'string',
            'title': 'Client secret',
            'x-sensitive': true,
          },
        },
        'required': ['client_id', 'client_secret'],
      },
    },
    {
      'id': 'system',
      'name': 'The system store',
      'kinds': ['guacara_secrets'],
      'hosts': ['station-a'],
    },
    for (final handler in ['claude', 'codex', 'acp'])
      {
        'id': handler,
        'name': handler,
        'kinds': ['ai6_agent_handler'],
        'hosts': ['station-a'],
      },
    for (final terminal in ['pty', 'pipe'])
      {
        'id': terminal,
        'name': terminal,
        'kinds': ['ai6_terminal'],
        'hosts': ['station-a'],
      },
    {
      'id': 'anthropic_accounts',
      'name': 'Anthropic accounts',
      'kinds': ['account_provider'],
      'hosts': ['station-a'],
      'account_kinds': [
        {
          'id': 'anthropic-api-key',
          'title': 'Anthropic API key',
          'provides': ['anthropic-api'],
          'settings': {
            'type': 'object',
            'properties': {
              'base_url': {'type': 'string', 'title': 'Address'},
              'api_key': {
                'type': 'string',
                'title': 'Key',
                'x-sensitive': true,
              },
            },
          },
        },
      ],
    },
  ],
});
