// Use the same find behavior in both website renderers.
function findInPage(query, index) {
  const selection = window.getSelection();
  if (!query) return [0, 0];
  if (!document.body) return [0, 0];
  const needle = new RegExp(query.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), "giu");
  const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  const matches = [];
  let scanned = 0;
  let nodes = 0;
  for (let node = walker.nextNode(); node && ++nodes <= 10000 && scanned < 524288 && matches.length < 1000; node = walker.nextNode()) {
    const raw = node.data.slice(0, 524288 - scanned);
    scanned += raw.length;
    needle.lastIndex = 0;
    let match = needle.exec(raw);
    if (!match) continue;
    const parent = node.parentElement;
    if (!parent || parent.closest("script,style,noscript,template,textarea,[hidden]")) continue;
    if (getComputedStyle(parent).visibility !== "visible" || !parent.getClientRects().length) continue;
    do {
      matches.push([node, match.index, match[0].length]);
    } while (matches.length < 1000 && (match = needle.exec(raw)));
  }
  if (!matches.length) return [0, 0];
  const current = ((index % matches.length) + matches.length) % matches.length;
  const [node, start, length] = matches[current];
  const range = document.createRange();
  range.setStart(node, start);
  range.setEnd(node, start + length);
  node.parentElement.scrollIntoView({ block: "center", inline: "nearest" });
  if (selection) {
    selection.removeAllRanges();
    selection.addRange(range);
  }
  return [current + 1, matches.length];
}
