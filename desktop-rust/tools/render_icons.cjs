// Rebuild with Node 22+ and sharp@0.34.5. The checked-in ICO is used by
// winresource so normal Cargo builds have no JavaScript dependencies.
// npm install --prefix .qa/iconlab --no-save sharp@0.34.5
// $env:NODE_PATH=(Resolve-Path .qa/iconlab/node_modules).Path
// node tools/render_icons.cjs [--check]
const fs = require("node:fs");
const path = require("node:path");
const sharp = require("sharp");

const destination = path.join(__dirname, "../assets/dingdong.ico");
const sizes = [16, 20, 24, 28, 32, 36, 40, 48, 56, 60, 64, 72, 80, 96, 128, 256];

// Unmodified DingDong source artwork from Assets/DingDongIP/AgentToolIcon.png
// in the original desktop project. Keep a copy here for standalone ZIP builds.
const source = path.join(__dirname, "../assets/panda-wink.png");

// Optical tracing of the same artwork on a 16-unit grid. The larger eye and
// simplified wink keep the expression legible at 16–32px. On the smallest
// tray icons two clear orange strokes replace three faint ones.
function opticalWink(s) {
  const tiny = s <= 20;
  const eyes = tiny ? `<path d="M4.3 7.2l1.4.65-1.4.65M5.1 9.9Q5.8 10.7 6.9 10.5" stroke-width="1.08"/>`
      : `<path d="M4.3 7.25l1.4.58-1.4.59M4.95 9.8Q5.6 10.7 6.9 10.5" stroke-width=".83"/>`;
  const rays = tiny ? "M12.9 3.6l1-1.6M13.9 5l1.2-.5" :
      "M12.7 3.55l1.25-1.68M13.8 4.66l1.48-.6M14.15 5.96l1.03.08";
  return Buffer.from(`<svg xmlns="http://www.w3.org/2000/svg" width="512" height="512" viewBox="0 0 16 16" stroke-linecap="round" stroke-linejoin="round">
    <g stroke="#17293B" fill="none">
      <path d="M2.4 10Q1.5 14.7 5 14.8Q7 15.5 10.35 14.6L12.4 11Z" fill="#17293B" stroke-width=".55"/>
      <path d="M2.3 5.1Q1.8 6.7 1.93 8.05C.48 8.4 .58 10.25 2.55 10.26Q5.4 12.52 9.6 11.65L11.8 6.27L10.24 3.12Z" fill="white" stroke-width=".98"/>
      <path d="M2.15 7.07C.1 7.3 .07 2.56 4.6 1.76L4.4 1.3Q4.35 .5 4.9 .64Q5.35 .72 5.47 1.45C10.3 -.33 12.5 2.94 10.43 3.6Q5.95 4.84 2.15 7.07Z" fill="#17293B" stroke-width=".36"/>
      ${eyes}
      <path d="M9.3 12.62Q9.2 11.6 11.3 11.12C13.1 10.88 14.4 14.65 12.3 15.13Q10.4 15.65 9.3 12.62Z" fill="white" stroke-width=".84"/>
      <path d="M9.42 13.03Q10 12.27 11.48 12.27M10.5 14.04L11.68 13.76" stroke-width=".77"/>
      <circle cx="10.35" cy="8" r="3.15" fill="white" stroke-width="${tiny ? 1.24 : 1.04}"/>
      <ellipse cx="10.55" cy="8" rx="${tiny ? 0.95 : 0.82}" ry="1.22" fill="#17293B" stroke="none"/>
    </g>
    <path d="${rays}" stroke="#FF610C" stroke-width="${tiny ? 1.15 : 0.93}"/>
  </svg>`);
}

async function artwork(size) {
  if (size <= 32) return sharp(opticalWink(size)).png().toBuffer();
  // Trim only the transparent margin, leaving room for the keyline.
  return sharp(source)
    .extract({ left: 139, top: 144, width: 746, height: 736 })
    .resize(488, 488, { fit: "contain", background: "#0000" })
    .extend({ top: 12, bottom: 12, left: 12, right: 12, background: "#0000" })
    .ensureAlpha().png().toBuffer();
}

// A narrow white contour keeps the beret visible on dark taskbars.
// Eroding the black background expands the silhouette in the alpha mask.
async function outlined(size) {
  const image = await artwork(size);
  const coverage = await sharp(image).extractChannel("alpha").raw().toBuffer();
  const canvas = { width: 512, height: 512 };
  const alpha = await sharp(coverage, { raw: { ...canvas, channels: 1 } })
    .threshold(100).erode(size <= 32 ? 14 : 10).greyscale().raw().toBuffer();
  const white = Buffer.alloc(canvas.width * canvas.height * 4, 255);
  for (let i = 0; i < alpha.length; i++) white[4 * i + 3] = alpha[i];
  return sharp(white, { raw: { ...canvas, channels: 4 } })
    .composite([{ input: image }]).png().toBuffer();
}

async function frame(size, master) {
  const rendered = sharp(master).resize(size, size, { kernel: "lanczos3" });
  if (size >= 96) return rendered.png({ compressionLevel: 9 }).toBuffer();

  // Standalone 32-bit DIBs let shell consumers read small icons directly.
  // Color rows are bottom-up BGRA, followed by DWORD-aligned 1-bit AND rows.
  const rgba = await rendered.ensureAlpha().raw().toBuffer();
  const stride = Math.ceil(size / 32) * 4;
  const header = 40;
  const mask = header + rgba.length;
  const dib = Buffer.alloc(mask + size * stride);
  dib.writeUInt32LE(header, 0);
  dib.writeUInt32LE(size, 4);
  dib.writeUInt32LE(size * 2, 8);
  dib.writeUInt16LE(1, 12);
  dib.writeUInt16LE(32, 14);
  dib.writeUInt32LE(rgba.length, 20);
  for (let y = 0; y < size; y++) {
    for (let x = 0; x < size; x++) {
      const src = ((size - y - 1) * size + x) * 4;
      const dst = header + (y * size + x) * 4;
      dib[dst] = rgba[src + 2];
      dib[dst + 1] = rgba[src + 1];
      dib[dst + 2] = rgba[src];
      dib[dst + 3] = rgba[src + 3];
      if (rgba[src + 3] === 0) dib[mask + y * stride + (x >> 3)] |= 128 >> (x % 8);
    }
  }
  return dib;
}

async function main() {
  const table = Buffer.alloc(6 + 16 * sizes.length);
  table.writeUInt16LE(1, 2);
  table.writeUInt16LE(sizes.length, 4);
  const frames = [table];
  const [tray, small, large] = await Promise.all([16, 24, 48].map(outlined));
  let offset = table.length;
  for (const [i, size] of sizes.entries()) {
    const pixels = await frame(size, size <= 20 ? tray : size <= 32 ? small : large);
    const entry = 6 + 16 * i;
    table[entry] = table[entry + 1] = size === 256 ? 0 : size;
    table.writeUInt16LE(1, entry + 4);
    table.writeUInt16LE(32, entry + 6);
    table.writeUInt32LE(pixels.length, entry + 8);
    table.writeUInt32LE(offset, entry + 12);
    frames.push(pixels);
    offset += pixels.length;
  }
  const bytes = Buffer.concat(frames);
  if (process.argv.includes("--check")) {
    if (!fs.readFileSync(destination).equals(bytes)) throw Error("Stale DingDong ICO");
  } else if (!fs.existsSync(destination) || !fs.readFileSync(destination).equals(bytes)) {
    fs.writeFileSync(destination, bytes);
  }
}

main().catch(error => {
  console.error(error);
  process.exitCode = 1;
});
