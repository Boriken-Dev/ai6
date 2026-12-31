// A secret provider written in JavaScript, served by guatiao's QuickJS source. The Station's
// kind descriptions are the host's: the test puts the text of `kinds.json` as the call's argument.
import { Provider } from 'guatiao/provide';
import { kindsOf } from 'guatiao/kinds';

const kinds = kindsOf(__KINDS__);

export class Echo extends Provider {
  static kinds = [kinds.guacara_secrets];

  describe() {
    return { title: 'Echo' };
  }

  read(request) {
    return { outcome: 'done', fields: [{ name: 'value', value: `js-secret:${request.item}` }] };
  }
}
