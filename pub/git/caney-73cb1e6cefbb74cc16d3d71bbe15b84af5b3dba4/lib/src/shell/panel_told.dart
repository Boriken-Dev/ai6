// Not exported: what a layout was told about a panel, for a frame's window that waits for the frame's end.

final _told = Expando<Map<Object, int>>();

/// Notes that [layout] was told to close the panel [slot], or where to put it, whether or not that changed anything.
void tellPanel(Object layout, Object slot) =>
    (_told[layout] ??= {}).update(slot, (n) => n + 1, ifAbsent: () => 1);

/// How often [tellPanel] was called for them.
int panelTold(Object layout, Object slot) => _told[layout]?[slot] ?? 0;
