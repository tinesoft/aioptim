#!/usr/bin/env node
// Exports the logo sheet's vector mark (docs/design/Logos.dc.html) to the app icons and the
// README marks. Run from the workspace root after the logo sheet changes:
//
//   node tools/scripts/export-icons.mjs
//
// Writes:
//   assets/icons/aioptim.svg            app icon source: the dark mark on a rounded tile
//   assets/icons/{32,128,256,512}x*.png
//   assets/icons/icon.ico              16–256 px (BMP entries, PNG at 256), for the exe and MSI
//   assets/icons/icon.icns             16–1024 px PNG entries, for the macOS bundle
//   assets/images/aioptim-mark.svg      transparent mark, light theme colours
//   assets/images/aioptim-mark-dark.svg transparent mark, dark theme colours
//   crates/aioptim/wix/icon.ico         copy of icon.ico inside the crate (build.rs + MSI)

import { copyFileSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { Resvg } from '@resvg/resvg-js';

const SHEET = 'docs/design/Logos.dc.html';
const TILE_BG = '#101013'; // the logo sheet's dark card

// ── the marks, straight from the sheet ───────────────────────────────────────

const sheet = readFileSync(SHEET, 'utf8');
const marks = [
    ...sheet.matchAll(
        /<svg width="112"[^>]*aria-label="aioptim mark, 112 pixels">([\s\S]*?)<\/svg>/g,
    ),
].map((m) => m[1]);
if (marks.length !== 2) {
    console.error(
        `export-icons: expected a dark and a light 112px mark in ${SHEET}`,
    );
    process.exit(1);
}
const [darkMark, lightMark] = marks;

const svg = (body, size = 256) =>
    `<svg xmlns="http://www.w3.org/2000/svg" width="${size}" height="${size}" viewBox="0 0 256 256" fill="none">${body}</svg>\n`;

// The mark's ink spans 36..220 by 44..216: centre it on the tile.
const appIcon = svg(
    `<rect x="8" y="8" width="240" height="240" rx="52" fill="${TILE_BG}"/>` +
        `<g transform="translate(128 128) scale(0.72) translate(-128 -130)">${darkMark}</g>`,
);

mkdirSync('assets/icons', { recursive: true });
mkdirSync('assets/images', { recursive: true });
writeFileSync('assets/icons/aioptim.svg', appIcon);
writeFileSync('assets/images/aioptim-mark.svg', svg(lightMark));
writeFileSync('assets/images/aioptim-mark-dark.svg', svg(darkMark));

// README header: the mark, the wordmark and the tagline, per theme (the sheet's lockup).
const tagline = (mark, accent, ink, dim) =>
    `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 640 148" width="640" height="148" fill="none" font-family="'JetBrains Mono', ui-monospace, 'SFMono-Regular', Menlo, monospace">` +
    `<g transform="translate(6 6) scale(0.53125)">${mark}</g>` +
    `<text x="172" y="66" font-size="54" font-weight="700" letter-spacing="2.7" fill="${accent}">a i o p t i m</text>` +
    `<text x="174" y="104" font-size="18" fill="${dim}">spend less on</text>` +
    `<text x="174" y="128" font-size="18" fill="${dim}">every AI <tspan fill="${ink}">session</tspan></text>` +
    `</svg>\n`;
writeFileSync(
    'assets/images/aioptim-tagline.svg',
    tagline(lightMark, '#8f5c0c', '#2c2a26', '#625e57'),
);
writeFileSync(
    'assets/images/aioptim-tagline-dark.svg',
    tagline(darkMark, '#e6b552', '#d7d7dc', '#9a9aa5'),
);

// ── rasterise ────────────────────────────────────────────────────────────────

const render = (size) =>
    new Resvg(appIcon, {
        fitTo: { mode: 'width', value: size },
        background: 'rgba(0,0,0,0)',
    }).render();

const SIZES = [16, 24, 32, 48, 64, 128, 256, 512, 1024];
const png = {};
const rgba = {};
for (const n of SIZES) {
    const img = render(n);
    png[n] = img.asPng();
    rgba[n] = img.pixels;
}

for (const n of [32, 128, 256, 512]) {
    writeFileSync(`assets/icons/${n}x${n}.png`, png[n]);
}

// ── .ico ─────────────────────────────────────────────────────────────────────
// Classic 32-bit BMP entries below 256 px (every Windows resource compiler takes them) and a
// PNG entry at 256 px.

function dib(n) {
    const px = rgba[n];
    const maskRow = Math.ceil(n / 32) * 4;
    const out = Buffer.alloc(40 + n * n * 4 + maskRow * n);
    out.writeUInt32LE(40, 0); // BITMAPINFOHEADER
    out.writeInt32LE(n, 4);
    out.writeInt32LE(n * 2, 8); // XOR + AND masks
    out.writeUInt16LE(1, 12);
    out.writeUInt16LE(32, 14);
    for (let y = 0; y < n; y++) {
        const row = n - 1 - y; // bottom-up
        for (let x = 0; x < n; x++) {
            const s = (y * n + x) * 4;
            const d = 40 + (row * n + x) * 4;
            const a = px[s + 3];
            // resvg's pixels are premultiplied; a DIB's are not.
            const un = (c) =>
                a === 0 ? 0 : Math.min(255, Math.round((c * 255) / a));
            out[d] = un(px[s + 2]);
            out[d + 1] = un(px[s + 1]);
            out[d + 2] = un(px[s]);
            out[d + 3] = a;
        }
    }
    // The AND mask stays all zero: the alpha channel decides.
    return out;
}

function ico(sizes) {
    const images = sizes.map((n) => (n >= 256 ? png[n] : dib(n)));
    const header = Buffer.alloc(6 + 16 * sizes.length);
    header.writeUInt16LE(0, 0);
    header.writeUInt16LE(1, 2);
    header.writeUInt16LE(sizes.length, 4);
    let offset = header.length;
    sizes.forEach((n, i) => {
        const e = 6 + 16 * i;
        header[e] = n >= 256 ? 0 : n;
        header[e + 1] = n >= 256 ? 0 : n;
        header.writeUInt16LE(1, e + 4); // planes
        header.writeUInt16LE(32, e + 6); // bits per pixel
        header.writeUInt32LE(images[i].length, e + 8);
        header.writeUInt32LE(offset, e + 12);
        offset += images[i].length;
    });
    return Buffer.concat([header, ...images]);
}

const icoBytes = ico([16, 24, 32, 48, 64, 128, 256]);
writeFileSync('assets/icons/icon.ico', icoBytes);
copyFileSync('assets/icons/icon.ico', 'crates/aioptim/wix/icon.ico');

// ── .icns ────────────────────────────────────────────────────────────────────

const ICNS = [
    ['icp4', 16],
    ['icp5', 32],
    ['icp6', 64],
    ['ic07', 128],
    ['ic08', 256],
    ['ic09', 512],
    ['ic10', 1024],
    ['ic11', 32], // 16@2x
    ['ic12', 64], // 32@2x
    ['ic13', 256], // 128@2x
    ['ic14', 512], // 256@2x
];

const entries = ICNS.map(([kind, n]) => {
    const head = Buffer.alloc(8);
    head.write(kind, 0, 'ascii');
    head.writeUInt32BE(8 + png[n].length, 4);
    return Buffer.concat([head, png[n]]);
});
const icnsHead = Buffer.alloc(8);
icnsHead.write('icns', 0, 'ascii');
icnsHead.writeUInt32BE(8 + entries.reduce((sum, e) => sum + e.length, 0), 4);
writeFileSync('assets/icons/icon.icns', Buffer.concat([icnsHead, ...entries]));

console.log(
    '✓ icons exported to assets/icons, assets/images and crates/aioptim/wix/icon.ico',
);
