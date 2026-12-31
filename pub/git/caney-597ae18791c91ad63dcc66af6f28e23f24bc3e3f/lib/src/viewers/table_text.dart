// CSV and TSV read, to a bound.

/// The cells of a table, its first row first. [cutRows]: there are rows that were not read; [cutColumns]: a row has
/// cells that were left out.
typedef ReadTable = ({List<List<String>> rows, bool cutRows, bool cutColumns});

/// The most cells that are read, and the most of one row.
const mostTableCells = 200000, mostTableColumns = 100;

/// What separates the cells of a CSV [text]: of a comma, a semicolon and a tab the one its first line has most of
/// outside quotes.
String csvSeparator(String text) {
  final counts = {',': 0, ';': 0, '\t': 0};
  var quoted = false;
  for (var i = 0; i < text.length && i < 65536; i++) {
    final c = text[i];
    if (c == '"') {
      quoted = !quoted;
    } else if (!quoted) {
      if (c == '\n') break;
      if (counts[c] case final count?) counts[c] = count + 1;
    }
  }
  var best = ',';
  for (final MapEntry(:key, :value) in counts.entries) {
    if (value > counts[best]!) best = key;
  }
  return best;
}

/// [text] in rows of cells. A cell in double quotes may hold the separator, line ends and doubled quotes.
ReadTable readTable(
  String text,
  String separator, {
  int most = mostTableCells,
  int columns = mostTableColumns,
}) {
  final rows = <List<String>>[];
  var row = <String>[];
  var cells = 0;
  var cutColumns = false;
  final sep = separator.codeUnitAt(0);
  var at = 0;
  final length = text.length;
  while (at < length) {
    if (cells >= most) {
      return (rows: rows, cutRows: true, cutColumns: cutColumns);
    }
    String cell;
    if (text.codeUnitAt(at) == 0x22) {
      final out = StringBuffer();
      var from = at + 1;
      while (true) {
        final quote = text.indexOf('"', from);
        if (quote < 0) {
          out.write(text.substring(from));
          at = length;
          break;
        }
        out.write(text.substring(from, quote));
        if (quote + 1 < length && text.codeUnitAt(quote + 1) == 0x22) {
          out.write('"');
          from = quote + 2;
          continue;
        }
        at = quote + 1;
        break;
      }
      // What follows the closing quote belongs to the cell.
      var end = at;
      while (end < length &&
          text.codeUnitAt(end) != sep &&
          text.codeUnitAt(end) != 0x0a) {
        end++;
      }
      var rest = text.substring(at, end);
      if (rest.endsWith('\r') && (end == length || text[end] == '\n')) {
        rest = rest.substring(0, rest.length - 1);
      }
      cell = '$out$rest';
      at = end;
    } else {
      var end = at;
      while (end < length &&
          text.codeUnitAt(end) != sep &&
          text.codeUnitAt(end) != 0x0a) {
        end++;
      }
      var stop = end;
      if (stop > at &&
          (end == length || text.codeUnitAt(end) == 0x0a) &&
          text.codeUnitAt(stop - 1) == 0x0d) {
        stop--;
      }
      cell = text.substring(at, stop);
      at = end;
    }
    if (row.length < columns) {
      row.add(cell);
      cells++;
    } else {
      cutColumns = true;
    }
    if (at >= length) break;
    if (text.codeUnitAt(at) == 0x0a) {
      rows.add(row);
      row = [];
      at++;
    } else {
      at++;
      // A separator at the very end has an empty cell after it.
      if (at == length && row.length < columns) row.add('');
    }
  }
  if (row.isNotEmpty) rows.add(row);
  return (rows: rows, cutRows: false, cutColumns: cutColumns);
}
