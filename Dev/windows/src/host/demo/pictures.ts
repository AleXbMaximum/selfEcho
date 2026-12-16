// Development only: the demo's image previews, drawn as SVG instead of read from a folder.

function dataUrl(svg: string) {
  return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
}

export const whiteboardText = "阵元 128\npitch 0.2 mm\nf0 = 7.5 MHz\n周五前重测 20 mm";

/** A whiteboard with a probe sketch and four lines of notes, as in the design. 3:2. */
export function whiteboard() {
  const hand = "font-family:'Segoe Print','Bradley Hand','KaiTi','Kaiti SC',cursive;font-weight:600";
  const lines = whiteboardText.split("\n");
  const notes = lines
    .map((line, i) => `<text x="352" y="${136 + i * 60}" fill="${i === 3 ? "#b3261e" : "#23408e"}" font-size="${i === 3 ? 32 : 34}" style="${hand}">${line}</text>`)
    .join("");
  const ticks = Array.from({ length: 13 }, (_, i) => `M${92 + i * 14} 148v46`).join("");
  return dataUrl(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 660 440" width="660" height="440">
<rect width="660" height="440" fill="#dfe3e2"/>
<rect x="26" y="22" width="608" height="392" fill="#f8f9f7" stroke="#b9bfbd" stroke-width="5"/>
<g fill="none" stroke="#23408e" stroke-width="3.5" stroke-linecap="round">
<path d="M80 148h196v46H80z${ticks}"/>
<path d="M80 206c36 84 60 120 98 168M276 206c-36 84-60 120-98 168"/>
<path d="M178 222v112" stroke-dasharray="5 9"/>
</g>
<g fill="none" stroke="#b3261e" stroke-width="3.5" stroke-linecap="round"><path d="M80 122h196M80 114v16M276 114v16M352 330c40-6 120-4 214-2"/></g>
${notes}
<text x="118" y="104" fill="#b3261e" font-size="26" style="${hand}">25.6 mm</text>
</svg>`);
}

const hues = ["#1a73d9", "#d9591a", "#33995a", "#8c4dbf"];

/** A plotted curve, so the image grid has more than one picture. 3:2. */
export function plot(title: string, seed: number) {
  const hue = hues[seed % hues.length];
  const grid = Array.from({ length: 9 }, (_, i) => `M100 ${100 + i * 75}H1100`).join("");
  const points = Array.from({ length: 201 }, (_, step) => {
    const t = (step / 200) * Math.PI * (4 + seed);
    const y = 400 - Math.sin(t) * Math.exp(-step / 140) * 260;
    return `${step === 0 ? "M" : "L"}${100 + step * 5} ${y.toFixed(1)}`;
  }).join("");
  return dataUrl(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1200 800" width="1200" height="800">
<rect width="1200" height="800" fill="#fafafa"/>
<path d="${grid}" stroke="#cccccc" stroke-width="2"/>
<path d="${points}" fill="none" stroke="${hue}" stroke-width="6"/>
<text x="100" y="80" font-size="48" fill="#333" font-family="Segoe UI, sans-serif">${title}</text>
</svg>`);
}

/** Not a readable code: only something that looks like one, for the pairing page. */
export function fakeQr(seed: string) {
  const size = 25;
  let state = [...seed].reduce((h, c) => (h * 31 + c.charCodeAt(0)) >>> 0, 7);
  const random = () => {
    state = (state * 1103515245 + 12345) >>> 0;
    return (state >>> 16) & 1;
  };
  const finder = (x: number, y: number) =>
    `<path d="M${x} ${y}h7v7h-7zM${x + 1} ${y + 1}v5h5v-5z" fill-rule="evenodd"/><rect x="${x + 2}" y="${y + 2}" width="3" height="3"/>`;
  const inFinder = (x: number, y: number) => (x < 8 && y < 8) || (x > size - 9 && y < 8) || (x < 8 && y > size - 9);
  let cells = "";
  for (let y = 0; y < size; y++) {
    for (let x = 0; x < size; x++) {
      if (!inFinder(x, y) && random()) cells += `M${x} ${y}h1v1h-1z`;
    }
  }
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="-2 -2 ${size + 4} ${size + 4}" shape-rendering="crispEdges"><rect x="-2" y="-2" width="${size + 4}" height="${size + 4}" fill="#fff"/><g fill="#000">${finder(0, 0)}${finder(size - 7, 0)}${finder(0, size - 7)}<path d="${cells}"/></g></svg>`;
}
