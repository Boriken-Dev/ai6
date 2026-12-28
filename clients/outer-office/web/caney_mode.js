// The mode of a page built with caney for the first paint: before any of the app runs, caney_splash.css draws the splash
// by the `data-caney-mode` this leaves on <html>. In the head, before that style sheet. The app keeps the mode in force
// (`Appearance`, of package:caney/appearance.dart): light, dark or system. Until it has, the page is drawn as it is
// written: in the system's colours, or in those of its own `<html data-caney-mode="dark">` (or "light").
(function () {
  try {
    var key = "caney.mode:" + new URL(document.baseURI).pathname;
    var mode = window.localStorage.getItem(key);
    if (mode === "light" || mode === "dark") document.documentElement.setAttribute("data-caney-mode", mode);
    else if (mode === "system") document.documentElement.removeAttribute("data-caney-mode");
  } catch (error) {
    // A page that may keep nothing is drawn as it is written.
  }
})();
