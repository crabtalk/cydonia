// Runs in an app's page before its own scripts. The page is laid out whole, so
// a wheel it does not use is the window's to scroll by, and a link out of it is
// the browser's to open.
(() => {
  const send = (method, params) =>
    parent.postMessage({ jsonrpc: "2.0", method, params }, "*");
  const scrolls = (event) => {
    const down = Math.abs(event.deltaY) >= Math.abs(event.deltaX);
    const delta = down ? event.deltaY : event.deltaX;
    for (let at = event.target; at instanceof Element; at = at.parentElement) {
      const style = getComputedStyle(at);
      const root = at === document.documentElement;
      if (!root && !/auto|scroll/.test(down ? style.overflowY : style.overflowX))
        continue;
      const top = down ? at.scrollTop : at.scrollLeft;
      const room = down
        ? at.scrollHeight - at.clientHeight
        : at.scrollWidth - at.clientWidth;
      if (delta < 0 ? top > 0 : top < room - 1) return true;
    }
    return false;
  };
  addEventListener(
    "wheel",
    (event) => {
      if (event.defaultPrevented || event.ctrlKey || scrolls(event)) return;
      const line = event.deltaMode === WheelEvent.DOM_DELTA_LINE ? 20 : 1;
      send("cydonia/wheel", { y: event.deltaY * line });
    },
    { passive: true },
  );
  addEventListener("click", (event) => {
    const link = event.composedPath().find((at) => at instanceof HTMLAnchorElement);
    if (event.defaultPrevented || !link || !/^(https?|mailto):$/.test(link.protocol))
      return;
    event.preventDefault();
    send("cydonia/link", { url: link.href });
  });
})();
