#!/usr/bin/env node
// Draws the README's screenshots with the real terminal UI, on a made-up home
// (crates/aioptim/tests/screenshots.rs). No session of this machine is read. Run from the
// workspace root after a screen changes, then look at the images before you commit them:
//
//   node tools/scripts/screenshots.mjs
//
// Writes assets/images/screenshots/<screen>-{dark,light}.png. Needs the JetBrains Mono font,
// which the devcontainer installs.

import { execFileSync } from 'node:child_process';
import {
    mkdirSync,
    mkdtempSync,
    readFileSync,
    readdirSync,
    rmSync,
    writeFileSync,
} from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import path from 'node:path';
import { Resvg } from '@resvg/resvg-js';

const OUT = 'assets/images/screenshots';
// NL: the font without ligatures, which would join cells.
const FONT = 'JetBrains Mono NL';
// The font's cell is 0.6 by 1.32 em, with the baseline at 1.02 em.
const SIZE = 50 / 3;
const [W, H, BASE] = [10, 22, 17];
const PAD = 12;
const ZOOM = 1.5;

const esc = (s) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;');

/** An SVG of `rows` of `[symbol, text colour, background, bold]`. */
function svg(rows) {
    const [w, h] = [rows[0].length * W, rows.length * H];
    const [fw, fh] = [w + 2 * PAD, h + 2 * PAD];
    const backs = [];
    const texts = [];
    rows.forEach((row, y) => {
        for (let x = 0; x < row.length; ) {
            const [, , bg] = row[x];
            let end = x;
            while (end < row.length && row[end][2] === bg) end++;
            backs.push(
                `<rect x="${x * W}" y="${y * H}" width="${(end - x) * W}" height="${H}" fill="${bg}"/>`,
            );
            x = end;
        }
        row.forEach(([symbol, fg, , bold], x) => {
            if (!symbol.trim()) return;
            const weight = bold ? ' font-weight="700"' : '';
            texts.push(
                `<text x="${x * W}" y="${y * H + BASE}" fill="${fg}"${weight}>${esc(symbol)}</text>`,
            );
        });
    });
    return (
        `<svg xmlns="http://www.w3.org/2000/svg" width="${fw}" height="${fh}" viewBox="0 0 ${fw} ${fh}" ` +
        `font-family="${FONT}" font-size="${SIZE}">` +
        `<rect width="${fw}" height="${fh}" rx="10" fill="${rows.at(-1).at(-1)[2]}"/>` +
        `<g transform="translate(${PAD} ${PAD})"><g shape-rendering="crispEdges">${backs.join('')}</g>` +
        `${texts.join('')}</g></svg>`
    );
}

const work = mkdtempSync(path.join(tmpdir(), 'aioptim-screenshots-'));
try {
    execFileSync(
        'cargo',
        [
            ...['test', '-q', '-p', 'aioptim', '--test', 'screenshots'],
            ...['--target-dir', 'dist/target/aioptim', '--', '--ignored'],
        ],
        {
            env: { ...process.env, AIOPTIM_SCREENSHOTS: work },
            stdio: 'inherit',
        },
    );
    mkdirSync(OUT, { recursive: true });
    for (const file of readdirSync(work).sort()) {
        const rows = JSON.parse(readFileSync(path.join(work, file), 'utf8'));
        const image = new Resvg(svg(rows), {
            fitTo: { mode: 'zoom', value: ZOOM },
            font: {
                fontDirs: [path.join(homedir(), '.local/share/fonts')],
                loadSystemFonts: true,
                defaultFontFamily: FONT,
            },
        });
        const out = path.join(OUT, file.replace('.json', '.png'));
        writeFileSync(out, image.render().asPng());
        console.log(`✓ ${out}`);
    }
} finally {
    rmSync(work, { recursive: true, force: true });
}
