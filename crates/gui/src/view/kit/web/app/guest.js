// Runs in an app's page before its own scripts. A wheel the page does not use is
// the window's to scroll by, and so is every wheel over one in a session until
// the pointer moves on it: it may have scrolled in under a still pointer. A link
// out of the page is the browser's to open. What it logs is reported, and
// `app.run` in the host's page runs a script here.
(() => {
  const send = (method, params) =>
    parent.postMessage({ jsonrpc: "2.0", method, params }, "*");
  const scrolls = (event) => {
    const down = Math.abs(event.deltaY) >= Math.abs(event.deltaX);
    const delta = down ? event.deltaY : event.deltaX;
    for (let at = event.target; at instanceof Element; at = at.parentElement) {
      // The page itself scrolls unless it hides what overflows, as its body
      // says where its root does not. Without a doctype it scrolls by its body.
      const overflow = (of) => getComputedStyle(of)[down ? "overflowY" : "overflowX"];
      const root = document.documentElement;
      const page = overflow(root) === "visible" ? document.body : root;
      const open =
        at === document.scrollingElement
          ? !/hidden|clip/.test(overflow(page ?? root))
          : /auto|scroll/.test(overflow(at));
      if (!open) continue;
      const top = down ? at.scrollTop : at.scrollLeft;
      const room = down
        ? at.scrollHeight - at.clientHeight
        : at.scrollWidth - at.clientWidth;
      if (delta < 0 ? top > 0 : top < room - 1) return true;
    }
    return false;
  };
  const inline = "{mode}" === "inline";
  let attended = !inline;
  const attend = () => (attended = true);
  addEventListener("mousedown", attend, true);
  addEventListener(
    "mousemove",
    (event) => {
      // WebKit sends moves of no distance as what is under the pointer changes.
      if (event.movementX || event.movementY) attend();
    },
    true,
  );
  document.addEventListener("mouseleave", () => (attended = !inline));
  addEventListener(
    "wheel",
    (event) => {
      if (event.defaultPrevented || event.ctrlKey) return;
      if (scrolls(event)) {
        if (attended) return;
        event.preventDefault();
      }
      attended = !inline;
      const line = event.deltaMode === WheelEvent.DOM_DELTA_LINE ? 20 : 1;
      send("cydonia/wheel", { y: event.deltaY * line });
    },
    { passive: false },
  );
  addEventListener("click", (event) => {
    const link = event.composedPath().find((at) => at instanceof HTMLAnchorElement);
    if (event.defaultPrevented || !link || !/^(https?|mailto):$/.test(link.protocol))
      return;
    event.preventDefault();
    send("cydonia/link", { url: link.href });
  });

  const LOGGED = 4000;
  const text = (value) => {
    if (typeof value === "string") return value;
    if (value instanceof Error) return told(value);
    try {
      return JSON.stringify(value) ?? String(value);
    } catch {
      return String(value);
    }
  };
  // WebKit's stack leaves the message out.
  const told = (error) => {
    const stack = error?.stack;
    if (!stack) return String(error);
    return stack.includes(error.message) ? stack : `${error}\n${stack}`;
  };
  const log = (level, values) =>
    send("cydonia/console", {
      level,
      text: values.map(text).join(" ").slice(0, LOGGED),
    });
  for (const level of ["debug", "log", "info", "warn", "error"]) {
    const original = console[level];
    console[level] = function (...values) {
      log(level, values);
      return original.apply(this, values);
    };
  }
  addEventListener("error", (event) => log("error", [event.error ?? event.message]));
  addEventListener("unhandledrejection", (event) =>
    log("error", ["Uncaught (in promise)", event.reason]),
  );

  addEventListener("DOMContentLoaded", () => send("cydonia/ready", {}));

  // The page's policy takes a script in place but no `eval`.
  addEventListener("message", (event) => {
    const script = event.data?.["cydonia/run"];
    const [port] = event.ports;
    if (event.source !== parent || typeof script !== "string" || !port) return;
    event.stopImmediatePropagation();
    const key = `cydonia/${Math.random()}`;
    let started = false;
    window[key] = async (expression) => {
      started = true;
      try {
        const value = JSON.stringify((await expression()) ?? null);
        if (value === undefined) throw new Error("result has no JSON representation");
        port.postMessage({ value });
      } catch (error) {
        port.postMessage({ error: told(error) });
      }
    };
    let why = "the page's own policy does not let scripts run in it";
    const failed = (event) => {
      event.stopImmediatePropagation();
      why = event.message;
    };
    addEventListener("error", failed, true);
    const tag = document.createElement("script");
    tag.textContent = `window[${JSON.stringify(key)}](async () => (\n${script}\n))`;
    document.documentElement.append(tag);
    tag.remove();
    removeEventListener("error", failed, true);
    delete window[key];
    if (!started) port.postMessage({ error: why });
  });
})();
