/// A page is not told in time: see `main_end_io.dart`.
void Function()? watchMainEnd(void Function() ending) => null;

bool guardMainEnd() => false;

bool get appsEnd => false;

void Function()? watchSessionEnd(int view, void Function() ending) => null;

void Function()? hearCloses(int view, void Function() closing) => null;
