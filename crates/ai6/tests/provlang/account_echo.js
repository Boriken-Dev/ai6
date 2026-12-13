// An account provider written in JavaScript, served as `ai6_account_provider`: one kind, `test-echo`, which provides
// `anthropic-api` and takes `{ base_url, api_key }`, where `api_key` is a credential. The Station's kind descriptions
// are the host's: the test puts the text of `kinds.json` as the call's argument.
import { Provider } from 'guatiao/provide';
import { kindsOf } from 'guatiao/kinds';
import { BadValue, Unsupported } from 'guatiao';

const kinds = kindsOf(__KINDS__);

const KIND = 'test-echo';

// Slots hand the provider the objects of the call: it owns and destroys each.
function release(...handles) {
  for (const handle of handles) {
    if (handle && typeof handle.destroy === 'function') handle.destroy();
  }
}

export class Echo extends Provider {
  static kinds = [kinds.ai6_account_provider];

  describe() {
    return { title: 'Test echo accounts', description: 'Answers with the Station that asked.' };
  }

  offers() {
    return {
      kinds: [
        {
          id: KIND,
          title: 'Test echo',
          description: 'A key for a gateway that serves the Anthropic Messages API.',
          settings: {
            type: 'object',
            properties: {
              base_url: { type: 'string', format: 'uri' },
              api_key: { type: 'string', writeOnly: true, 'x-sensitive': true },
            },
            required: ['api_key'],
            additionalProperties: false,
          },
          endpoints: [{ purpose: 'model_api', key: 'base_url' }],
          rotates: false,
          history_portable: false,
          state_dir: false,
          renews: false,
          notices: [],
          provides: ['anthropic-api'],
          key: true,
        },
      ],
      logins: [],
      usage: [KIND],
      local: false,
    };
  }

  provides(account) {
    if (account.kind !== KIND) throw new BadValue('this provider keeps no account of that kind');
    return ['anthropic-api'];
  }

  login(request, spawner, prompter, host) {
    release(spawner, prompter, host);
    throw new Unsupported('this account provider has no login');
  }

  renew(request, spawner, host) {
    release(spawner, host);
    throw new Unsupported('this account kind cannot be renewed');
  }

  watch(request, spawner, keeper, host) {
    release(spawner, keeper, host);
    throw new Unsupported('this account kind has no watch');
  }

  usage(query, spawner, keeper, host) {
    const station = host.context().station;
    release(spawner, keeper, host);
    return {
      supported: true,
      unsupported_because: null,
      sources: [],
      account: station,
      revision: 1,
      observed_at: 1,
      buckets: [
        {
          id: 'echo',
          models: { kind: 'all' },
          unit: 'requests',
          used: 1,
          limit: 10,
          refill: { kind: 'unknown' },
          status: 'ok',
          observed_at: 1,
          source: 'reported',
        },
      ],
    };
  }

  models(query, spawner, keeper, host) {
    release(spawner, keeper, host);
    throw new Unsupported('this account kind lists no models');
  }

  signedIn(query, host) {
    release(host);
    throw new Unsupported('this provider offers no local account');
  }
}
