#!/usr/bin/env node
// Draws the README's screenshots and demo GIFs with the real terminal UI, on a made-up home
// (crates/aioptim/tests/screenshots.rs). No session of this machine is read. Run from the
// workspace root after a screen changes, then look at the images before you commit them:
//
//   node tools/scripts/screenshots.mjs
//
// Writes assets/images/screenshots/<screen>-{dark,light}.png and assets/images/demo/<name>.gif.
// Needs the JetBrains Mono font, which the devcontainer installs, and ImageMagick's `magick`.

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
const DEMOS = 'assets/images/demo';
// NL: the font without ligatures, which would join cells.
const FONT = 'JetBrains Mono NL';
// The font's cell is 0.6 by 1.32 em, with the baseline at 1.02 em.
const SIZE = 50 / 3;
const [W, H, BASE] = [10, 22, 17];
const PAD = 12;
const ZOOM = 1.5;

const esc = (s) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;');

const KEYS = { up: '↑', down: '↓', left: '←', right: '→' };

/** The strip below a frame of a demo: the key that was pressed, and what it shows. */
function caption({ key, about }, y) {
    const name = KEYS[key] ?? key;
    const wide = name ? name.length * W + 2 * W : 0;
    const box = `<rect x="0" y="${y}" width="${wide}" height="28" rx="5" fill="#e6b450"/>`;
    const label = `<text x="${W}" y="${y + 20}" fill="#101012" font-weight="700">${esc(name)}</text>`;
    return (
        (name ? box + label : '') +
        `<text x="${name ? wide + 1.5 * W : 0}" y="${y + 20}" fill="#e6e6e6">${esc(about)}</text>`
    );
}

/** An SVG of `rows` of `[symbol, text colour, background, bold]`, with a strip below for a demo. */
function svg(rows, step) {
    const strip = step ? 40 : 0;
    const [w, h] = [rows[0].length * W, rows.length * H + strip];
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
        `<rect width="${fw}" height="${fh}" rx="10" fill="${step ? '#1b1b1f' : rows.at(-1).at(-1)[2]}"/>` +
        `<g transform="translate(${PAD} ${PAD})"><g shape-rendering="crispEdges">${backs.join('')}</g>` +
        `${texts.join('')}${step ? caption(step, h - 28) : ''}</g></svg>`
    );
}

function png(image, zoom) {
    const resvg = new Resvg(image, {
        fitTo: { mode: 'zoom', value: zoom },
        font: {
            fontDirs: [path.join(homedir(), '.local/share/fonts')],
            loadSystemFonts: true,
            defaultFontFamily: FONT,
        },
    });
    return resvg.render().asPng();
}

/** Joins the frames of a demo into a GIF that stores only what changes. */
function gif(frames, out) {
    const args = frames.flatMap((frame, i) => {
        const file = path.join(work, `${path.basename(out)}-${i}.png`);
        writeFileSync(file, png(svg(frame.rows, frame), 1));
        return ['-delay', String(frame.ms / 10), file];
    });
    execFileSync(
        'magick',
        [...args, '-loop', '0', '-layers', 'OptimizePlus', out],
        { stdio: 'inherit' },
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
    mkdirSync(DEMOS, { recursive: true });
    for (const file of readdirSync(work).sort()) {
        const drawn = JSON.parse(readFileSync(path.join(work, file), 'utf8'));
        const demo = file.endsWith('.demo.json');
        const out = demo
            ? path.join(DEMOS, file.replace('.demo.json', '.gif'))
            : path.join(OUT, file.replace('.json', '.png'));
        if (demo) gif(drawn, out);
        else writeFileSync(out, png(svg(drawn), ZOOM));
        console.log(`✓ ${out}`);
    }
} finally {
    rmSync(work, { recursive: true, force: true });
}
