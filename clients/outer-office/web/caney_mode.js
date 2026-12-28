// The mode a person chose in a page built with caney, light or dark, for the first paint: before any of the app runs,
// caney_splash.css draws the splash by the `data-caney-mode` this sets. In the head, before that style sheet. The app
// keeps the mode (`Appearance`, of package:caney/appearance.dart); with none kept the system's colours are drawn.
(function () {
  try {
    var key = "caney.mode:" + new URL(document.baseURI).pathname;
    var mode = window.localStorage.getItem(key);
    if (mode === "light" || mode === "dark") document.documentElement.setAttribute("data-caney-mode", mode);
  } catch (error) {
    // A page that may keep nothing follows the system.
  }
})();
