import 'word_pack.dart';

/// The words of ages, spans, sizes, rates and counts, under `measure.`, in English and Spanish: what stands where no
/// pack of the app's, the look's or a library's has the key.
const measureWords = WordPack(
  defaultLanguage: 'en',
  strings: {'en': _english, 'es': _spanish},
);

const _english = <String, String>{
  'measure.justNow': 'just now',
  'measure.soon': 'in a moment',
  'measure.ago': '{time} ago',
  'measure.ahead': 'in {time}',
  'measure.seconds.other': '{count} s',
  'measure.minutes.other': '{count} min',
  'measure.hours.other': '{count} h',
  'measure.days.one': '{count} day',
  'measure.days.other': '{count} days',
  'measure.pair': '{first} {second}',
  'measure.today': 'today at {time}',
  'measure.tomorrow': 'tomorrow at {time}',
  'measure.yesterday': 'yesterday at {time}',
  'measure.date': '{date} at {time}',
  'measure.bytes.one': '{count} byte',
  'measure.bytes.other': '{count} bytes',
  ..._units,
  'measure.thousand': '{n}k',
  'measure.million': '{n}M',
  'measure.billion': '{n}B',
  'measure.trillion': '{n}T',
};

const _spanish = <String, String>{
  'measure.justNow': 'ahora mismo',
  'measure.soon': 'en un momento',
  'measure.ago': 'hace {time}',
  'measure.ahead': 'dentro de {time}',
  'measure.seconds.other': '{count} s',
  'measure.minutes.other': '{count} min',
  'measure.hours.other': '{count} h',
  'measure.days.one': '{count} día',
  'measure.days.other': '{count} días',
  'measure.pair': '{first} {second}',
  // A comma: "a las" before most hours and "a la" before one of them.
  'measure.today': 'hoy, {time}',
  'measure.tomorrow': 'mañana, {time}',
  'measure.yesterday': 'ayer, {time}',
  'measure.date': '{date}, {time}',
  'measure.bytes.one': '{count} byte',
  'measure.bytes.other': '{count} bytes',
  ..._units,
  'measure.thousand': '{n} mil',
  'measure.million': '{n} M',
  'measure.billion': '{n} mil M',
  'measure.trillion': '{n} B',
};

/// The signs of the units, the same in both.
const _units = <String, String>{
  'measure.KiB': '{n} KiB',
  'measure.MiB': '{n} MiB',
  'measure.GiB': '{n} GiB',
  'measure.TiB': '{n} TiB',
  'measure.PiB': '{n} PiB',
  'measure.kB': '{n} kB',
  'measure.MB': '{n} MB',
  'measure.GB': '{n} GB',
  'measure.TB': '{n} TB',
  'measure.PB': '{n} PB',
  'measure.bps': '{n} bit/s',
  'measure.kbps': '{n} kbit/s',
  'measure.Mbps': '{n} Mbit/s',
  'measure.Gbps': '{n} Gbit/s',
  'measure.Tbps': '{n} Tbit/s',
};
