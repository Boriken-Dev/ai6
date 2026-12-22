// The splash of a page built with caney: follows the stages caney_bootstrap.js reports and goes away at the app's first frame.
(function () {
  var splash = document.getElementById("caney-splash");
  if (!splash) return;
  var text = splash.querySelector(".caney-splash-text");
  var stages = ["script", "engine", "app"];
  // The stage is a number for the style sheet; the words for it are the page's (`data-text-script`, `data-text-engine`,
  // `data-text-app`), the text the page started with where it gives none.
  window.addEventListener("caney-load", function (event) {
    var index = stages.indexOf(event.detail);
    if (index < 0) return;
    splash.setAttribute("data-stage", String(index + 1));
    var words = splash.getAttribute("data-text-" + stages[index]);
    if (words && text) text.textContent = words;
  });
  function remove() {
    splash.classList.add("caney-done");
    // The fade lasts as long as the style sheet says, and nothing waits for the splash to go.
    setTimeout(function () {
      splash.remove();
    }, 200);
  }
  // Captured on the window, since the engine dispatches the event on an element that need not bubble it.
  window.addEventListener("flutter-first-frame", remove, { capture: true, once: true });
})();
