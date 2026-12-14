// An account provider written in JavaScript that uses the host the Station lends each call: kind `test-host`, which
// provides `anthropic-api` and takes `{ base_url, api_key, probe }`, where `api_key` is a credential.
//
// `usage` reads `GET {base_url}/usage` through the call's own egress (`host.egress('')`) with the account's secret
// (`host.secret('api_key')`) as a bearer token, and answers the numbers it was sent. The `probe` setting makes it try
// something it may not, and answer what the host said, in `account`, for a test to read.
import { Provider } from 'guatiao/provide';
import { kindsOf } from 'guatiao/kinds';
import { BadValue, Unsupported } from 'guatiao';

const kinds = kindsOf(__KINDS__);

const KIND = 'test-host';
const decoder = new TextDecoder();
const encoder = new TextEncoder();

// Slots hand the provider the objects of the call: it owns and destroys each.
function release(...handles) {
  for (const handle of handles) {
    if (handle && typeof handle.destroy === 'function') handle.destroy();
  }
}

// What the host answered a lookup, as one word: `ok`, or the name of the refusal.
function attempt(lookup) {
  try {
    lookup();
    return 'ok';
  } catch (error) {
    return `${error.name}: ${error.message}`;
  }
}

// Runs `lookup` 20 times and says how many answered and what refused the rest.
function count(lookup) {
  let answered = 0;
  let last = '';
  for (let i = 0; i < 20; i++) {
    try {
      lookup();
      answered++;
    } catch (error) {
      last = error.name;
    }
  }
  return `${answered} answered, then ${last}`;
}

function bucket(used, limit) {
  return {
    id: 'host',
    models: { kind: 'all' },
    unit: 'requests',
    used,
    limit,
    refill: { kind: 'unknown' },
    status: 'ok',
    observed_at: 1,
    source: 'reported',
  };
}

function answered(account, buckets) {
  return {
    supported: true,
    unsupported_because: null,
    sources: [],
    account,
    revision: 1,
    observed_at: 1,
    buckets,
  };
}

function bytesOf(body) {
  return body instanceof Uint8Array ? body : Uint8Array.from(body ?? []);
}

export class Host extends Provider {
  static kinds = [kinds.ai6_account_provider];

  describe() {
    return { title: 'Test host accounts', description: 'Reads usage through the host the Station lends.' };
  }

  offers() {
    return {
      kinds: [
        {
          id: KIND,
          title: 'Test host',
          description: 'A key for a gateway that serves the Anthropic Messages API.',
          settings: {
            type: 'object',
            properties: {
              base_url: { type: 'string', format: 'uri' },
              api_key: { type: 'string', writeOnly: true, 'x-sensitive': true },
              probe: { type: 'string' },
            },
            required: ['api_key'],
            additionalProperties: false,
          },
          endpoints: [
            { purpose: 'model_api', key: 'base_url' },
            { purpose: 'mirror', key: 'mirror', default: '__DECLARED__' },
          ],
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
    try {
      const settings = query.account.settings ?? {};
      const base = settings.base_url;
      switch (settings.probe ?? 'usage') {
        case 'usage': {
          const context = host.context();
          const key = host.secret('api_key');
          const answer = host.egress('').fetch({
            method: 'GET',
            url: `${base}/usage`,
            headers: [{ name: 'Authorization', value: `Bearer ${key}` }],
          });
          if (answer.status !== 200) throw new BadValue(`the gateway answered ${answer.status}`);
          const numbers = JSON.parse(decoder.decode(bytesOf(answer.body)));
          const who = [context.station, context.operation ?? '-', context.run ?? '-', context.egress ?? '-'].join(' ');
          return answered(who, [bucket(numbers.used, numbers.limit)]);
        }
        case 'context':
          return answered(JSON.stringify(host.context()), [bucket(1, 10)]);
        case 'other_egress':
          return answered(attempt(() => host.egress('other')), [bucket(1, 10)]);
        case 'other_secret':
          return answered(attempt(() => host.secret('somebody-elses-key')), [bucket(1, 10)]);
        case 'redirect': {
          const answer = host.egress('').fetch({ method: 'GET', url: `${base}/redirect` });
          return answered(`${answer.status}`, [bucket(1, 10)]);
        }
        case 'big':
          return answered(attempt(() => host.egress('').fetch({ method: 'GET', url: `${base}/big` })), [bucket(1, 10)]);
        case 'big_request':
          return answered(
            attempt(() => host.egress('').fetch({ method: 'POST', url: `${base}/big`, body: Array.from(encoder.encode('x'.repeat(2048))) })),
            [bucket(1, 10)],
          );
        case 'file':
          return answered(attempt(() => host.egress('').fetch({ method: 'GET', url: 'file:///etc/hostname' })), [bucket(1, 10)]);
        case 'elsewhere':
          return answered(
            attempt(() => host.egress('').fetch({
              method: 'GET',
              url: `${settings.elsewhere}/usage`,
              headers: [{ name: 'Authorization', value: `Bearer ${host.secret('api_key')}` }],
            })),
            [bucket(1, 10)],
          );
        case 'metadata':
          return answered(
            attempt(() => host.egress('').fetch({ method: 'GET', url: 'http://169.254.169.254/latest/meta-data/' })),
            [bucket(1, 10)],
          );
        case 'loop_secrets':
          return answered(count(() => host.secret('api_key')), [bucket(1, 10)]);
        case 'loop_fetches':
          return answered(count(() => host.egress('').fetch({ method: 'GET', url: `${base}/` })), [bucket(1, 10)]);
        case 'loop_refusals': {
          let notFound = 0;
          let busy = 0;
          for (let i = 0; i < 20; i++) {
            try {
              host.secret('nope');
            } catch (error) {
              if (error.name === 'NotFound') notFound++;
              if (error.name === 'Busy') busy++;
            }
          }
          return answered(`${notFound} NotFound, ${busy} Busy`, [bucket(1, 10)]);
        }
        default:
          throw new BadValue('no such probe');
      }
    } finally {
      release(spawner, keeper, host);
    }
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
