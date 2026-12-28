// Lifts a page's text off it, for `artifact::design::pptx`: answers each
// block's place and runs, and leaves the page drawn without them. Text a slide
// cannot hold as text (turned, filtered, clipped, filled with a gradient, in
// an SVG) stays in the page's picture.
(() => {
  for (const animation of document.getAnimations()) {
    try { animation.finish(); } catch { animation.pause(); }
  }
  scrollTo({ top: 0, left: 0, behavior: 'instant' });
  const style = document.createElement('style');
  style.textContent = `*, *::before, *::after { transition: none !important }
    *::before, *::after, *::marker { -webkit-text-fill-color: currentcolor }`;
  document.head.append(style);

  const pen = document.createElement('canvas').getContext('2d', { willReadFrequently: true });
  pen.canvas.width = pen.canvas.height = 1;
  const rgba = color => {
    pen.clearRect(0, 0, 1, 1);
    pen.fillStyle = color;
    pen.fillRect(0, 0, 1, 1);
    return [...pen.getImageData(0, 0, 1, 1).data];
  };

  // The names CSS has for the system's fonts, which a slide cannot name.
  const GENERIC = {
    'system-ui': 'Helvetica Neue', '-apple-system': 'Helvetica Neue', blinkmacsystemfont: 'Helvetica Neue',
    'ui-sans-serif': 'Helvetica Neue', 'ui-rounded': 'Helvetica Neue', 'sans-serif': 'Arial',
    'ui-serif': 'Times New Roman', serif: 'Times New Roman',
    'ui-monospace': 'Menlo', monospace: 'Courier New',
  };
  const fonts = new Map();
  const wide = font => {
    pen.font = `72px ${font}`;
    return pen.measureText('mmMwWli10@').width;
  };
  const installed = name => ['serif', 'monospace'].every(base => wide(`"${name}", ${base}`) !== wide(base));
  const face = family => {
    if (!fonts.has(family)) {
      const names = family.split(',').map(name => name.trim().replace(/^["']|["']$/g, ''));
      const name = names.find(name => GENERIC[name.toLowerCase()] || installed(name));
      fonts.set(family, name ? GENERIC[name.toLowerCase()] ?? name : 'Arial');
    }
    return fonts.get(family);
  };

  // What an element and all it is in make of its text: how opaque and how
  // large it is drawn, or null where a slide's text cannot be drawn as it is.
  const seen = new Map();
  const drawn = element => {
    if (!element) return { opacity: 1, scale: 1 };
    if (seen.has(element)) return seen.get(element);
    const css = getComputedStyle(element);
    const matrix = css.transform === 'none' ? null : new DOMMatrixReadOnly(css.transform);
    const plain = (!matrix || (matrix.is2D && matrix.a > 0 && Math.abs(matrix.a - matrix.d) < 1e-4 && !matrix.b && !matrix.c))
      && (css.rotate ?? 'none') === 'none' && (css.scale ?? 'none') === 'none'
      && css.filter === 'none' && css.mixBlendMode === 'normal'
      && css.writingMode === 'horizontal-tb'
      && (css.maskImage ?? css.webkitMaskImage ?? 'none') === 'none' && css.clipPath === 'none';
    const above = drawn(element.parentElement);
    const answer = plain && above
      ? { opacity: above.opacity * Number(css.opacity), scale: above.scale * (matrix?.a ?? 1) } : null;
    seen.set(element, answer);
    return answer;
  };

  const inline = element => /^(inline|contents|ruby)$/.test(getComputedStyle(element).display);
  const clipped = (element, box) => {
    for (let at = element; at && at !== document.body; at = at.parentElement) {
      const css = getComputedStyle(at);
      if (css.overflowX === 'visible' && css.overflowY === 'visible') continue;
      const edge = at.getBoundingClientRect();
      if (box.left < edge.left - 1 || box.right > edge.right + 1
        || box.top < edge.top - 1 || box.bottom > edge.bottom + 1) return true;
    }
    return box.left < -1 || box.top < -1 || box.right > innerWidth + 1 || box.bottom > innerHeight + 1;
  };

  // The text nodes and breaks that run together, block by block.
  const blocks = [];
  let open = null;
  const walk = node => {
    for (const child of node.childNodes) {
      if (child.nodeType === Node.TEXT_NODE) {
        if (!open) blocks.push(open = { block: null, parts: [] });
        open.parts.push(child);
      } else if (child instanceof HTMLElement) {
        if (child.tagName === 'BR') { open?.parts.push(child); continue; }
        if (/^(SCRIPT|STYLE|NOSCRIPT|TEMPLATE|TEXTAREA|SELECT|IFRAME|OBJECT|VIDEO|AUDIO|CANVAS)$/.test(child.tagName)) {
          open = null;
          continue;
        }
        const flows = inline(child);
        if (!flows) open = null;
        walk(child);
        if (!flows) open = null;
      } else if (child.nodeType === Node.ELEMENT_NODE) open = null;
    }
  };
  walk(document.body);

  const texts = [];
  const lifted = new Set();
  for (const { parts } of blocks) {
    const nodes = parts.filter(part => part.nodeType === Node.TEXT_NODE && part.data.trim());
    if (!nodes.length) continue;
    const rects = [];
    for (const node of nodes) {
      const range = document.createRange();
      range.selectNodeContents(node);
      rects.push(...[...range.getClientRects()].filter(rect => rect.width > 0 && rect.height > 0));
    }
    if (!rects.length) continue;
    const box = {
      left: Math.min(...rects.map(rect => rect.left)), right: Math.max(...rects.map(rect => rect.right)),
      top: Math.min(...rects.map(rect => rect.top)), bottom: Math.max(...rects.map(rect => rect.bottom)),
    };
    const liftable = nodes.every(node => {
      const css = getComputedStyle(node.parentElement);
      return drawn(node.parentElement) && css.visibility === 'visible'
        && !/text/.test(css.webkitBackgroundClip ?? css.backgroundClip ?? '')
        && !(parseFloat(css.webkitTextStrokeWidth) > 0)
        && rgba(css.webkitTextFillColor)[3] > 0;
    });
    const middle = rects[0];
    const over = document.elementFromPoint(middle.left + middle.width / 2, middle.top + middle.height / 2);
    const holder = nodes[0].parentElement;
    const covered = over && !over.contains(holder) && !holder.contains(over)
      && !nodes.some(node => over.contains(node));
    if (!liftable || covered || clipped(holder, box)) continue;

    let container = holder;
    while (container.parentElement && inline(container)) container = container.parentElement;
    const around = getComputedStyle(container);
    const runs = [];
    let after = true;
    for (const part of parts) {
      if (part.nodeType !== Node.TEXT_NODE) {
        if (runs.length) {
          const last = runs[runs.length - 1];
          last.text = last.text.replace(/ $/, '') + '\n';
        }
        after = true;
        continue;
      }
      const css = getComputedStyle(part.parentElement);
      let text = part.data;
      if (/^(pre|pre-wrap|break-spaces)$/.test(css.whiteSpace)) text = text.replace(/\r\n?/g, '\n');
      else {
        if (css.whiteSpace === 'pre-line') text = text.replace(/[ \t]*\n[ \t]*/g, '\n').replace(/[ \t]+/g, ' ');
        else text = text.replace(/[ \t\r\n\f]+/g, ' ');
        if (after) text = text.replace(/^ /, '');
      }
      if (!text) continue;
      after = /\s$/.test(text);
      if (css.textTransform === 'uppercase') text = text.toUpperCase();
      else if (css.textTransform === 'lowercase') text = text.toLowerCase();
      else if (css.textTransform === 'capitalize') text = text.replace(/(^|\s)(\S)/g, (_, gap, letter) => gap + letter.toUpperCase());
      const { opacity, scale } = drawn(part.parentElement);
      const [red, green, blue, alpha] = rgba(css.webkitTextFillColor);
      let lines = '';
      for (let at = part.parentElement; at; at = at.parentElement) {
        lines += ` ${getComputedStyle(at).textDecorationLine}`;
        if (at === container) break;
      }
      runs.push({
        text, font: face(css.fontFamily), size: parseFloat(css.fontSize) * scale, color: [red, green, blue],
        alpha: alpha / 255 * opacity, bold: Number(css.fontWeight) >= 600,
        italic: css.fontStyle !== 'normal', underline: /underline/.test(lines), strike: /line-through/.test(lines),
        spacing: (parseFloat(css.letterSpacing) || 0) * scale,
      });
    }
    while (runs.length && !(runs[runs.length - 1].text = runs[runs.length - 1].text.replace(/\s+$/, ''))) runs.pop();
    if (!runs.length) continue;

    // Lines share a bottom, near enough, whatever sizes they mix.
    const bottoms = rects.map(rect => rect.bottom).sort((a, b) => a - b);
    const tall = Math.max(...rects.map(rect => rect.height));
    const lines = bottoms.reduce((held, at) => at - held[held.length - 1] > tall / 2 ? [...held, at] : held, [bottoms[0]]).length;
    const broken = runs.reduce((count, run) => count + run.text.split('\n').length - 1, 1);
    const wraps = lines > broken;
    const natural = rects[0].height;
    const height = parseFloat(getComputedStyle(holder).lineHeight) * drawn(holder).scale;
    const align = around.textAlign.replace('-webkit-', '');
    const flipped = around.direction === 'rtl';
    texts.push({
      x: box.left, y: box.top, width: box.right - box.left + (wraps ? 2 : 0), height: box.bottom - box.top,
      wraps,
      align: /^(center|right|justify)$/.test(align) ? align : (align === 'end') !== (flipped && align !== 'left') ? 'right' : 'left',
      leading: lines > 1 && height ? height / natural : 1,
      runs,
    });
    nodes.forEach(node => lifted.add(node));
  }

  // The fill is inherited, so what holds text that stays is given its own.
  const holders = new Map();
  const every = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  while (every.nextNode()) {
    const holder = every.currentNode.parentElement;
    if (!holder || !every.currentNode.data.trim()) continue;
    holders.set(holder, holders.get(holder) || lifted.has(every.currentNode));
  }
  const fills = [...holders].map(([holder, gone]) => [holder, gone, getComputedStyle(holder).webkitTextFillColor]);
  for (const [holder, gone, fill] of fills) {
    if (!holder.style) continue;
    holder.style.setProperty('-webkit-text-fill-color', gone ? 'transparent' : fill, 'important');
    if (gone) {
      holder.style.setProperty('text-shadow', 'none', 'important');
      holder.style.setProperty('text-decoration-color', 'transparent', 'important');
    }
  }
  return texts;
})()
